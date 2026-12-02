//! Kontaktgeneratoren: Formpaar → Kontaktpunkte mit Fläche, Tiefe
//! und einem Bezugsnormalen-Punkt.
//!
//! Normalen-Konvention: `normal` zeigt von Körper A nach Körper B.
//! Ein positiver Normimpuls schiebt A entlang −normal und B entlang
//! +normal auseinander. Tiefen sind positiv bei Durchdringung.
//! Alle Generatoren sind reine f32-Folge aus Position/Drehung —
//! kein Zufall, keine Systembibliothek, feste Achsreihenfolgen.

use crate::rigid::Body;
use glam::{Mat3, Vec3};

/// Ein Kontaktpunkt mit allem, was der Löser braucht.
#[derive(Clone, Copy, Debug)]
pub struct Contact {
    pub a: usize,
    pub b: usize,
    /// Weltort des Punkts.
    pub point: Vec3,
    /// Einheitsflache, Richtung A → B.
    pub normal: Vec3,
    /// Durchdringungstiefe (>= 0).
    pub depth: f32,
    /// Kombinierter Sprungkoeffizient (max) und Reibung (Produkt).
    pub e: f32,
    pub mu: f32,
    /// Annäherungsgeschwindigkeit beim Erzeugen (negativ = aufeinander zu).
    pub vn0: f32,
    /// Vom Löser akkumuliert (Normal-/Tangentialimpuls echt und
    /// Pseudonormalimpuls des Positionspasses).
    pub jn: f32,
    pub jt: f32,
    pub pjn: f32,
    /// Tangentialrichtung, entlang der `jt` gesammelt wurde — wird
    /// mit `jt` in den nächsten Schritt hinübergenommen (Warmlauf).
    pub tang: Vec3,
    /// Soll-Trenntempo des Normalpasses (Sprungkraft, aus `vn0`
    /// einmal pro Schritt ermittelt — über alle Iterationen gleich).
    pub(crate) vziel: f32,
}

impl Contact {
    fn new(
        a: &Body,
        ai: usize,
        b: &Body,
        bi: usize,
        point: Vec3,
        normal: Vec3,
        depth: f32,
    ) -> Self {
        let ra = point - a.pos;
        let rb = point - b.pos;
        let dv = (b.lin + b.ang.cross(rb)) - (a.lin + a.ang.cross(ra));
        Self {
            a: ai,
            b: bi,
            point,
            normal,
            depth,
            e: a.restitution.max(b.restitution),
            mu: a.friction * b.friction,
            vn0: dv.dot(normal),
            jn: 0.0,
            jt: 0.0,
            pjn: 0.0,
            tang: Vec3::ZERO,
            vziel: 0.0,
        }
    }
}

/// Formpaar → Kontakte (leer, wenn keine Berührung).
pub(crate) fn generate(a: &Body, ai: usize, b: &Body, bi: usize) -> Vec<Contact> {
    use crate::rigid::Shape::*;
    match (a.shape, b.shape) {
        (Sphere { radius: ra }, Sphere { radius: rb }) => sphere_sphere(a, ai, b, bi, ra, rb),
        (Sphere { radius }, Plane { .. }) => sphere_plane(a, ai, b, bi, radius, false),
        (Plane { .. }, Sphere { radius }) => sphere_plane(b, bi, a, ai, radius, true),
        (Sphere { radius }, Cuboid { .. }) => sphere_cuboid(a, ai, b, bi, radius, false),
        (Cuboid { .. }, Sphere { radius }) => sphere_cuboid(b, bi, a, ai, radius, true),
        (Cuboid { half }, Plane { .. }) => cuboid_plane(a, ai, b, bi, half, false),
        (Plane { .. }, Cuboid { half }) => cuboid_plane(b, bi, a, ai, half, true),
        (Cuboid { .. }, Cuboid { .. }) => cuboid_cuboid(a, ai, b, bi),
        (Plane { .. }, Plane { .. }) => Vec::new(),
    }
}

fn sphere_sphere(a: &Body, ai: usize, b: &Body, bi: usize, ra: f32, rb: f32) -> Vec<Contact> {
    let d = b.pos - a.pos;
    let rr = ra + rb;
    let d2 = d.length_squared();
    if d2 >= rr * rr {
        return Vec::new();
    }
    let dist = d2.sqrt();
    // Exakte Deckung: feste Ausweichflache, nie Ratze.
    let n = if dist > 1e-9 { d / dist } else { Vec3::Y };
    let point = a.pos + n * (ra - 0.5 * (rr - dist));
    vec![Contact::new(a, ai, b, bi, point, n, rr - dist)]
}

/// Ebene `free`: die freie Seite zeigt entlang ihrer Normalen.
/// `swapped` heißt: A ist die Ebene, B der Würfel/die Kugel.
fn sphere_plane(
    sphere: &Body,
    si: usize,
    plane: &Body,
    pi: usize,
    radius: f32,
    sphere_is_b: bool,
) -> Vec<Contact> {
    let crate::rigid::Shape::Plane { normal, offset } = plane.shape else {
        return Vec::new();
    };
    let above = normal.dot(sphere.pos) - offset;
    let depth = radius - above;
    if depth <= 0.0 {
        return Vec::new();
    }
    // A→B-Fläche: vom Körper weg in die Ebene hinein = −normal.
    let n = if sphere_is_b { normal } else { -normal };
    let point = sphere.pos - normal * radius;
    let (a, ai, b, bi) = if sphere_is_b {
        (plane, pi, sphere, si)
    } else {
        (sphere, si, plane, pi)
    };
    vec![Contact::new(a, ai, b, bi, point, n, depth)]
}

fn cuboid_plane(
    cuboid: &Body,
    ci: usize,
    plane: &Body,
    pi: usize,
    half: Vec3,
    cuboid_is_b: bool,
) -> Vec<Contact> {
    let crate::rigid::Shape::Plane { normal, offset } = plane.shape else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for corner in corners(Mat3::from_quat(cuboid.quat), cuboid.pos, half) {
        let above = normal.dot(corner) - offset;
        if above >= 0.0 {
            continue;
        }
        let n = if cuboid_is_b { normal } else { -normal };
        let (a, ai, b, bi) = if cuboid_is_b {
            (plane, pi, cuboid, ci)
        } else {
            (cuboid, ci, plane, pi)
        };
        out.push(Contact::new(a, ai, b, bi, corner, n, -above));
    }
    out
}

fn sphere_cuboid(
    sphere: &Body,
    si: usize,
    boxy: &Body,
    bi: usize,
    radius: f32,
    sphere_is_b: bool,
) -> Vec<Contact> {
    let crate::rigid::Shape::Cuboid { half } = boxy.shape else {
        return Vec::new();
    };
    let rb = Mat3::from_quat(boxy.quat);
    let lp = rb.transpose() * (sphere.pos - boxy.pos);
    let c = lp.clamp(-half, half);
    let d = lp - c;
    let d2 = d.length_squared();
    let (u_loc, depth) = if d2 > 1e-12 {
        if d2 > radius * radius {
            return Vec::new();
        }
        let dist = d2.sqrt();
        (d / dist, radius - dist)
    } else {
        // Mittelpunkt im Quader: Achse kleinster Resttiefe nimmt's.
        let over = half - lp.abs();
        let j = if over.x <= over.y && over.x <= over.z {
            0
        } else if over.y <= over.z {
            1
        } else {
            2
        };
        let mut u = Vec3::ZERO;
        u[j] = if lp[j] < 0.0 { -1.0 } else { 1.0 };
        (u, radius + over[j])
    };
    let u = rb * u_loc; // Welt: von der Hülle zur Kugel
    let n = if sphere_is_b { u } else { -u }; // A→B-Fläche
    let point = boxy.pos + rb * c;
    let (a, ai, b, bi) = if sphere_is_b {
        (boxy, bi, sphere, si)
    } else {
        (sphere, si, boxy, bi)
    };
    vec![Contact::new(a, ai, b, bi, point, n, depth)]
}

// ── Quader gegen Quader: SAT-Achsenwahl + Referenz/Einfall-Clipping ──

/// Unterstuetzungsfunktion: weitester Punkt des Quaders entlang `dir`.
fn support(r: &Mat3, h: &Vec3, dir: Vec3) -> f32 {
    h.x * r.x_axis.dot(dir).abs() + h.y * r.y_axis.dot(dir).abs() + h.z * r.z_axis.dot(dir).abs()
}

/// Größte Achsentrennung der faces von A gegen B; liefert
/// (Trennung < 0 bei Überlappung, Achse, Flip).
fn max_face_sep(ra: &Mat3, ha: &Vec3, rb: &Mat3, hb: &Vec3, d: Vec3) -> (f32, usize, bool) {
    let axes = [ra.x_axis, ra.y_axis, ra.z_axis];
    let halves = [ha.x, ha.y, ha.z];
    let mut best = f32::NEG_INFINITY;
    let mut bi = 0;
    let mut bf = false;
    for i in 0..3 {
        let l = axes[i];
        let s1 = l.dot(d) - halves[i] - support(rb, hb, -l);
        if s1 > best {
            best = s1;
            bi = i;
            bf = false;
        }
        let s2 = -l.dot(d) - halves[i] - support(rb, hb, l);
        if s2 > best {
            best = s2;
            bi = i;
            bf = true;
        }
    }
    (best, bi, bf)
}

/// Die 8 Weltecken eines Quaders — feste Reihenfolge (x,y,z-Bits).
fn corners(r: Mat3, pos: Vec3, half: Vec3) -> [Vec3; 8] {
    let mut out = [Vec3::ZERO; 8];
    for (i, slot) in out.iter_mut().enumerate() {
        let s = Vec3::new(
            if i & 1 == 0 { -half.x } else { half.x },
            if i & 2 == 0 { -half.y } else { half.y },
            if i & 4 == 0 { -half.z } else { half.z },
        );
        *slot = pos + r * s;
    }
    out
}

/// Die vier Ecken der Face mit lokaler Achsnummer `axis`, im Ring
/// (Reihenfolge für Clip-Ecken egal, Hauptsache fest).
fn face_ring(r: &Mat3, pos: Vec3, half: Vec3, axis: usize, outward: bool) -> [Vec3; 4] {
    let (u, v) = match axis {
        0 => (r.y_axis, r.z_axis),
        1 => (r.z_axis, r.x_axis),
        _ => (r.x_axis, r.y_axis),
    };
    let (hu, hv) = match axis {
        0 => (half.y, half.z),
        1 => (half.z, half.x),
        _ => (half.x, half.y),
    };
    let n = match axis {
        0 => r.x_axis,
        1 => r.y_axis,
        _ => r.z_axis,
    };
    let c = pos + n * half[axis] * if outward { 1.0 } else { -1.0 };
    [
        c + u * hu + v * hv,
        c - u * hu + v * hv,
        c - u * hu - v * hv,
        c + u * hu - v * hv,
    ]
}

/// Halbraum-Clipping: behält Punkte mit `dir·p <= off`,
/// schneidet Kanten durch die Ebene exakt durch.
fn clip(pts: &mut Vec<Vec3>, dir: Vec3, off: f32) {
    if pts.is_empty() {
        return;
    }
    let n = pts.len();
    let mut out: Vec<Vec3> = Vec::with_capacity(n + 1);
    for i in 0..n {
        let p = pts[i];
        let q = pts[(i + 1) % n];
        let dp = dir.dot(p) - off;
        let dq = dir.dot(q) - off;
        if dp <= 0.0 {
            out.push(p);
        }
        if (dp < 0.0 && dq > 0.0) || (dp > 0.0 && dq < 0.0) {
            let t = dp / (dp - dq);
            out.push(p + (q - p) * t);
        }
    }
    *pts = out;
}

fn cuboid_cuboid(a: &Body, ai: usize, b: &Body, bi: usize) -> Vec<Contact> {
    let (crate::rigid::Shape::Cuboid { half: ha }, crate::rigid::Shape::Cuboid { half: hb }) =
        (a.shape, b.shape)
    else {
        return Vec::new();
    };
    let ra = Mat3::from_quat(a.quat);
    let rb = Mat3::from_quat(b.quat);
    let d = b.pos - a.pos;
    let (sep_a, axis_a, flip_a) = max_face_sep(&ra, &ha, &rb, &hb, d);
    let (sep_b, axis_b, flip_b) = max_face_sep(&rb, &hb, &ra, &ha, -d);
    if sep_a.max(sep_b) > 0.0 {
        return Vec::new();
    }
    // Referenzface = die tiefere Trennfläche; Einfallface die Gegenface.
    // ref_n zeigt aus dem Referenzkörper heraus (zum anderen hin).
    let (ref_r, ref_pos, ref_half, ref_axis, ref_on_a, ref_n, _tiefe) = if sep_a >= sep_b {
        let n = if flip_a {
            -face_axis(&ra, axis_a)
        } else {
            face_axis(&ra, axis_a)
        };
        (ra, a.pos, ha, axis_a, true, n, -sep_a)
    } else {
        // Die Siegerface zeigt bei flip_b entlang −Achse — dieselbe
        // Konvention wie bei A; sonst steht die A→B-Normale kopfüber.
        let n = if flip_b {
            -face_axis(&rb, axis_b)
        } else {
            face_axis(&rb, axis_b)
        };
        (rb, b.pos, hb, axis_b, false, n, -sep_b)
    };
    // Einfallface: am anderen Körper die Face mit der stärksten
    // Gegenläufigkeit zu ref_n.
    let (oth_r, oth_pos, oth_half) = if ref_on_a {
        (rb, b.pos, hb)
    } else {
        (ra, a.pos, ha)
    };
    let mut best_dot = f32::INFINITY;
    let mut inc_axis = 0;
    let mut inc_outward = true;
    for i in 0..3 {
        for f in [1.0f32, -1.0] {
            let n = face_axis(&oth_r, i) * f;
            let dt = n.dot(ref_n);
            if dt < best_dot {
                best_dot = dt;
                inc_axis = i;
                inc_outward = f > 0.0;
            }
        }
    }
    let mut incident = face_ring(&oth_r, oth_pos, oth_half, inc_axis, inc_outward).to_vec();

    // Tangentenrahmen der Referenzface (fest, Achse kleinster Länge zuerst).
    let t0 = smallest_axis(ref_n);
    let t = ref_n.cross(t0).normalize();
    let s = ref_n.cross(t);
    let ring = face_ring(
        &ref_r,
        ref_pos,
        ref_half,
        ref_axis,
        ref_n.dot(face_axis(&ref_r, ref_axis)) > 0.0,
    );
    let hr = ref_n.dot(ring[0]);
    let (mut ta, mut tb) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut sa, mut sb) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in ring {
        ta = ta.min(t.dot(p));
        tb = tb.max(t.dot(p));
        sa = sa.min(s.dot(p));
        sb = sb.max(s.dot(p));
    }
    clip(&mut incident, t, tb);
    clip(&mut incident, -t, -ta);
    clip(&mut incident, s, sb);
    clip(&mut incident, -s, -sa);
    clip(&mut incident, ref_n, hr);

    // Kontaktflache immer A→B.
    let n_ab = if ref_on_a { ref_n } else { -ref_n };
    let mut out = Vec::new();
    for p in incident {
        let dp = hr - ref_n.dot(p);
        if dp > 0.0 && out.len() < 4 {
            out.push(Contact::new(a, ai, b, bi, p, n_ab, dp));
        }
    }
    out
}

fn face_axis(r: &Mat3, i: usize) -> Vec3 {
    match i {
        0 => r.x_axis,
        1 => r.y_axis,
        _ => r.z_axis,
    }
}

/// Die Weltachse, entlang der die Normale am wenigsten zeigt —
/// Ausgangspunkt für einen deterministischen Tangentenrahmen.
fn smallest_axis(n: Vec3) -> Vec3 {
    let (ax, ay, az) = (n.x.abs(), n.y.abs(), n.z.abs());
    if ax <= ay && ax <= az {
        Vec3::X
    } else if ay <= az {
        Vec3::Y
    } else {
        Vec3::Z
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    fn sph(p: Vec3, r: f32) -> Body {
        Body::sphere(p, r, 1.0)
    }
    fn boxy(p: Vec3, h: Vec3) -> Body {
        Body::cuboid(p, Quat::IDENTITY, h, 1.0)
    }

    #[test]
    fn kugeln_ueberlappt_nur_kontaktiert() {
        let a = sph(Vec3::ZERO, 1.0);
        let b = sph(Vec3::new(2.5, 0.0, 0.0), 1.0);
        assert!(generate(&a, 0, &b, 1).is_empty(), "Abstand als Kontakt");
        let c = sph(Vec3::new(1.6, 0.0, 0.0), 1.0);
        let m = generate(&a, 0, &c, 1);
        assert_eq!(m.len(), 1);
        assert!((m[0].depth - 0.4).abs() < 1e-6);
        assert_eq!(m[0].normal, Vec3::X);
    }

    #[test]
    fn kugel_auf_ebene_drueckt_von_oben() {
        let g = Body::plane(Vec3::Y, 0.0);
        let s = sph(Vec3::new(0.0, 0.8, 0.0), 1.0);
        let m = generate(&s, 1, &g, 0);
        assert_eq!(m.len(), 1);
        assert!((m[0].depth - 0.2).abs() < 1e-6);
        assert_eq!(m[0].normal, -Vec3::Y, "A=Kugel: Fläche zur Ebene");
    }

    #[test]
    fn ecke_des_quaders_findet_kugel() {
        let b = boxy(Vec3::ZERO, Vec3::ONE);
        // Kugel schräg auf der +x-Ecke: Normale zeigt diagonal
        // (Abstand der Ecke 0.866 < Radius 1).
        let s = sph(Vec3::new(1.5, 1.5, 1.5), 1.0);
        let m = generate(&s, 1, &b, 0);
        assert_eq!(m.len(), 1);
        let want = Vec3::new(1.0, 1.0, 1.0).normalize();
        // Kugel ist A, Fläche A→B = −u (u = Hülle→Kugel = +diagonal).
        assert!((m[0].normal + want).length() < 1e-5, "{:?}", m[0].normal);
        assert!(m[0].depth > 0.0 && m[0].depth < 1.0);
    }

    /// Regressionstor: die A→B-Normale muss ihre Konvention halten,
    /// gleichgültig welche Körperseite die Referenzface stellt und in
    /// welcher Reihenfolge ich die Paare durchlaufe.
    #[test]
    fn nachbar_normalen_kehren_sich_mit_der_paarreihenfolge() {
        let u = boxy(Vec3::new(0.0, 0.5, 0.0), Vec3::splat(0.5));
        let o = boxy(Vec3::new(0.001, 1.497, 0.0), Vec3::splat(0.5)); // tiefer eingesackt
        let vor = generate(&u, 0, &o, 1);
        let zurück = generate(&o, 1, &u, 0);
        assert!(!vor.is_empty() && !zurück.is_empty());
        for c in &vor {
            assert!(
                c.normal.dot(Vec3::Y) > 0.9,
                "u→o zeigt nicht aufwärts: {:?}",
                c.normal
            );
        }
        for c in &zurück {
            assert!(
                c.normal.dot(Vec3::Y) < -0.9,
                "o→u zeigt nicht abwärts: {:?}",
                c.normal
            );
        }
        // Auch seitlich vertauscht: Stirnkontakt A→B = +X bzw. −X.
        let a = boxy(Vec3::ZERO, Vec3::ONE);
        let b = boxy(Vec3::new(-1.7, 0.02, 0.0), Vec3::ONE);
        assert!(generate(&a, 0, &b, 1).iter().all(|c| c.normal.x < -0.9));
        assert!(generate(&b, 1, &a, 0).iter().all(|c| c.normal.x > 0.9));
    }

    #[test]
    fn stapel_manifold_zeigt_sauber_nach_oben() {
        // Unterer Quader ruht, oberer sinkt 0.05 ein: vier Punkte,
        // alle mit Flache +Y (A unten → B oben) und Tiefe 0.05.
        let u = boxy(Vec3::new(0.0, 0.5, 0.0), Vec3::splat(0.5));
        let o = boxy(Vec3::new(0.0, 1.45, 0.0), Vec3::splat(0.5));
        let m = generate(&u, 0, &o, 1);
        assert_eq!(m.len(), 4, "Stapel-Kontakt zählt {}", m.len());
        for c in &m {
            assert!(
                c.normal.dot(Vec3::Y) > 0.9,
                "Flache zeigt weg: {:?}",
                c.normal
            );
            assert!((c.depth - 0.05).abs() < 1e-5, "Tiefe {:?}", c.depth);
            assert!(
                c.point.y < 1.05 && c.point.y > 0.95,
                "Punkt fliegt: {:?}",
                c.point
            );
        }
    }

    #[test]
    fn quader_stirns_seitlich_kontaktiert_mit_axenflache() {
        let a = boxy(Vec3::ZERO, Vec3::ONE);
        let b = boxy(Vec3::new(1.8, 0.0, 0.0), Vec3::ONE);
        let m = generate(&a, 0, &b, 1);
        assert!(!m.is_empty(), "Stirnüberlappung ohne Kontakt");
        assert!(m.iter().all(|c| (c.normal - Vec3::X).length() < 1e-5));
        assert!(m.iter().all(|c| (c.depth - 0.2).abs() < 1e-5));
        // Die Einfallface hat vier Ecken, alle tiefengleich.
        assert_eq!(m.len(), 4, "Flächenkontakt sollte vier Punkte stellen");
    }

    #[test]
    fn quader_schwebt_kontaktlos_ueber_ebene() {
        let g = Body::plane(Vec3::Y, 0.0);
        let b = boxy(Vec3::new(0.0, 2.0, 0.0), Vec3::ONE);
        assert!(generate(&b, 1, &g, 0).is_empty());
        let low = boxy(Vec3::new(0.0, 0.5, 0.0), Vec3::ONE);
        let m = generate(&low, 1, &g, 0);
        assert_eq!(m.len(), 4, "vier bodenführende Ecken erwartet");
        assert!(m.iter().all(|c| (c.depth - 0.5).abs() < 1e-6));
    }

    #[test]
    fn gedrehte_kiste_in_der_ecke_klemmt_nicht_zu_tief() {
        let wall = Body::cuboid(Vec3::ZERO, Quat::IDENTITY, Vec3::new(0.5, 5.0, 5.0), 0.0);
        let mut q = boxy(Vec3::new(2.0, 0.0, 0.0), Vec3::splat(0.5));
        q.quat = Quat::from_axis_angle(Vec3::Z, 0.3);
        let m = generate(&wall, 0, &q, 1);
        assert!(m.iter().all(|c| c.depth < 1.0), "Tiefe unrealistisch");
    }
}
