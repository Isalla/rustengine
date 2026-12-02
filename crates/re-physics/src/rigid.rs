//! Starrkörper: Form, Masse, Trägheit, Hülle.
//!
//! Ein Körper ist rein wertend — der Welt-Löser trägt die Liste.
//! Massennull bedeutet statisch (unverschieblich, unverdrehbar).
//! Die Trägheitstensoren sind die kanonischen Vollkörper-Werte
//! (Kugel 2/5·m·r², Quader 1/12·m·kantenweise) — lokale Diagonale,
//! die Weltlage wird pro Schritt als `R · diag · Rᵀ` geholt.

use glam::{Mat3, Quat, Vec3};

/// Eine Kollisionstracht.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Kugel mit Radius.
    Sphere { radius: f32 },
    /// Quader um den Ursprung mit halben Kantenlängen.
    Cuboid { half: Vec3 },
    /// Unendliche Ebene: Punkte mit `n·x = offset`; freie Seite
    /// ist die, in die `n` zeigt. Immer statisch.
    Plane { normal: Vec3, offset: f32 },
}

/// Achsenparallele Hülle (Min/Max) für die Broadphase.
#[derive(Clone, Copy, Debug)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    fn disjoint(&self, o: &Aabb) -> bool {
        self.max.x < o.min.x
            || self.max.y < o.min.y
            || self.max.z < o.min.z
            || self.min.x > o.max.x
            || self.min.y > o.max.y
            || self.min.z > o.max.z
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub pos: Vec3,
    pub quat: Quat,
    pub lin: Vec3,
    pub ang: Vec3,
    pub shape: Shape,
    /// Kehrwert der Masse — 0 = statisch.
    pub inv_mass: f32,
    /// Diagonale des lokalen Trägheitstensoren (Kehrwerte).
    pub inv_inertia: Vec3,
    /// Sprungkraft 0..=1 (1 = voll elastisch).
    pub restitution: f32,
    /// Haft-/Gleitreibung — kombiniert wird das Produkt.
    pub friction: f32,
    /// Pro-Schritt-Multiplikatoren (1 = keine Dämpfung). Die Welt
    /// rechnet keine Exponentiale im Takt — wer 60-Hz-Dämpfung
    /// will, setzt den Faktor einmal beim Bauen.
    pub lin_damp: f32,
    pub ang_damp: f32,
    /// Schlafend: keine Kraft, keine Lageänderung, bis ein Kontakt
    /// mit Schwung sie weckt.
    pub sleeping: bool,
    /// Pseudogeschwindigkeit des Positionspasses — läuft nur in die
    /// Lageintegration und wird danach verworfen.
    pub(crate) plin: Vec3,
    pub(crate) pang: Vec3,
    pub(crate) sleep_timer: u32,
    pub(crate) aabb: Aabb,
    /// `R · diag(inv_inertia) · Rᵀ`, pro Schritt neu gesetzt.
    pub(crate) inv_inertia_world: Mat3,
}

impl Body {
    /// Statische Ebene (Boden, Wand) — die freie Seite zeigt entlang `n`.
    pub fn plane(normal: Vec3, offset: f32) -> Self {
        Self::blank(Shape::Plane { normal, offset }, f32::INFINITY)
    }

    /// Kugel; `mass == 0` macht sie statisch.
    pub fn sphere(pos: Vec3, radius: f32, mass: f32) -> Self {
        let mut b = Self::blank(Shape::Sphere { radius }, mass);
        b.pos = pos;
        if mass > 0.0 {
            let i = 0.4 * mass * radius * radius;
            b.inv_inertia = Vec3::splat(1.0 / i);
        }
        b
    }

    /// Quader; `mass == 0` macht ihn statisch. `half` sind halbe
    /// Kantenlängen.
    pub fn cuboid(pos: Vec3, quat: Quat, half: Vec3, mass: f32) -> Self {
        let mut b = Self::blank(Shape::Cuboid { half }, mass);
        b.pos = pos;
        b.quat = quat;
        if mass > 0.0 {
            // Vollkörper: I_x = (1/12)·m·((2hy)² + (2hz)²) = (1/3)·m·(hy²+hz²)
            b.inv_inertia = Vec3::new(
                1.0 / ((1.0 / 3.0) * mass * (half.y * half.y + half.z * half.z)),
                1.0 / ((1.0 / 3.0) * mass * (half.x * half.x + half.z * half.z)),
                1.0 / ((1.0 / 3.0) * mass * (half.x * half.x + half.y * half.y)),
            );
        }
        b
    }

    fn blank(shape: Shape, mass: f32) -> Self {
        let inv_mass = if mass > 0.0 { 1.0 / mass } else { 0.0 };
        Self {
            pos: Vec3::ZERO,
            quat: Quat::IDENTITY,
            lin: Vec3::ZERO,
            ang: Vec3::ZERO,
            shape,
            inv_mass,
            inv_inertia: Vec3::ZERO,
            restitution: 0.0,
            friction: 0.5,
            lin_damp: 1.0,
            ang_damp: 1.0,
            sleeping: false,
            plin: Vec3::ZERO,
            pang: Vec3::ZERO,
            sleep_timer: 0,
            aabb: Aabb {
                min: Vec3::splat(-1e30),
                max: Vec3::splat(1e30),
            },
            inv_inertia_world: Mat3::ZERO,
        }
    }

    pub fn is_static(&self) -> bool {
        self.inv_mass == 0.0
    }

    /// Weltlage des Kehrwert-Trägheitstensors.
    pub(crate) fn sync_inertia(&mut self) {
        if self.is_static() {
            return;
        }
        let r = Mat3::from_quat(self.quat);
        self.inv_inertia_world = r * Mat3::from_diagonal(self.inv_inertia) * r.transpose();
    }

    /// Achsenparallele Hülle neu einmessen.
    pub(crate) fn sync_aabb(&mut self) {
        match self.shape {
            Shape::Sphere { radius } => {
                let r = Vec3::splat(radius);
                self.aabb = Aabb {
                    min: self.pos - r,
                    max: self.pos + r,
                };
            }
            Shape::Cuboid { half } => {
                let r = Mat3::from_quat(self.quat);
                let a = r.x_axis.abs();
                let b = r.y_axis.abs();
                let c = r.z_axis.abs();
                let ext = Vec3::new(
                    a.x * half.x + b.x * half.y + c.x * half.z,
                    a.y * half.x + b.y * half.y + c.y * half.z,
                    a.z * half.x + b.z * half.y + c.z * half.z,
                );
                self.aabb = Aabb {
                    min: self.pos - ext,
                    max: self.pos + ext,
                };
            }
            Shape::Plane { .. } => {
                self.aabb = Aabb {
                    min: Vec3::splat(-1e30),
                    max: Vec3::splat(1e30),
                };
            }
        }
    }

    pub(crate) fn aabb_disjoint(&self, o: &Body) -> bool {
        self.aabb.disjoint(&o.aabb)
    }

    /// Welt-Drehimpuls-Kehrwert für einen Hebelarm: `I⁻¹ · (r × n)`.
    #[inline]
    pub(crate) fn w_inertia(&self, v: Vec3) -> Vec3 {
        self.inv_inertia_world * v
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statisch_ohne_traegheit() {
        let b = Body::sphere(Vec3::ZERO, 1.0, 0.0);
        assert!(b.is_static());
        assert_eq!(b.inv_inertia, Vec3::ZERO);
        let p = Body::plane(Vec3::Y, 0.0);
        assert!(p.is_static());
    }

    #[test]
    fn kugel_inertia_kanonisch() {
        // m = 2, r = 1 → I = 0.8 → I⁻¹ = 1.25, in jeder Achse gleich.
        let b = Body::sphere(Vec3::ZERO, 1.0, 2.0);
        assert!((b.inv_inertia.x - 1.25).abs() < 1e-6);
        assert_eq!(b.inv_inertia.x, b.inv_inertia.y);
    }

    #[test]
    fn quader_inertia_achsenrichtig() {
        // m = 1, half = (1,1,1): I_x = (1/3)(1+1) = 2/3 → I⁻¹ = 1.5
        let b = Body::cuboid(Vec3::ZERO, Quat::IDENTITY, Vec3::ONE, 1.0);
        assert!((b.inv_inertia.x - 1.5).abs() < 1e-6);
        // Gestreckter Stab in x: um die eigene Achse leicht
        // (I_x winzig → Kehrwert groß), seitlich träge.
        let s = Body::cuboid(Vec3::ZERO, Quat::IDENTITY, Vec3::new(2.0, 0.1, 0.1), 1.0);
        assert!(s.inv_inertia.x > 10.0 && s.inv_inertia.y < 1.0);
    }

    #[test]
    fn identitaetstragheit_ist_diagonale() {
        let mut b = Body::sphere(Vec3::ZERO, 1.0, 2.0);
        b.sync_inertia();
        let w = b.inv_inertia_world;
        assert_eq!(w.x_axis, Vec3::new(1.25, 0.0, 0.0));
        assert_eq!(w.y_axis, Vec3::new(0.0, 1.25, 0.0));
    }

    #[test]
    fn gedrehte_quaderhuelle_umfasst_ecken() {
        // 45° um z: die Hülle eines Quadrats wächst auf halbe
        // Diagonale √2 · h.
        let q = Quat::from_axis_angle(Vec3::Z, std::f32::consts::FRAC_PI_4);
        let mut b = Body::cuboid(Vec3::ZERO, q, Vec3::splat(1.0), 1.0);
        b.sync_aabb();
        let want = 2.0f32.sqrt();
        assert!((b.aabb.max.x - want).abs() < 1e-5, "{:?}", b.aabb.max);
        assert!((b.aabb.min.z + 1.0).abs() < 1e-6); // z bleibt unverdreht
    }

    #[test]
    fn huellen_trennen_und_uberschneiden() {
        let mut a = Body::sphere(Vec3::ZERO, 1.0, 1.0);
        a.sync_aabb();
        let mut b = Body::sphere(Vec3::new(5.0, 0.0, 0.0), 1.0, 1.0);
        b.sync_aabb();
        assert!(a.aabb_disjoint(&b));
        let mut c = Body::sphere(Vec3::new(1.5, 0.0, 0.0), 1.0, 1.0);
        c.sync_aabb();
        assert!(!a.aabb_disjoint(&c));
    }
}
