//! Kameramathematik — bewusst GPU-API-frei, damit jedes Backend sie nutzt.

use glam::{Mat4, Vec3};

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub view: Mat4,
    pub proj: Mat4,
    /// RGBA, sRGB-0..1 wie im Szenen-Editor.
    pub clear_color: [f32; 4],
}

const NEAR: f32 = 0.1;
const FAR: f32 = 4000.0;

impl Camera {
    /// Perspektive (rechtshändig, Blick von `eye` nach `target`).
    pub fn perspective(eye: Vec3, target: Vec3, up: Vec3, fovy_rad: f32, aspect: f32) -> Self {
        Self {
            view: Mat4::look_at_rh(eye, target, up),
            proj: Mat4::perspective_rh(fovy_rad, aspect.max(1e-6), NEAR, FAR),
            clear_color: [0.02, 0.03, 0.05, 1.0],
        }
    }

    /// Orthografisch — Draufsicht fuer Maps und Minimap-Renderer.
    pub fn orthographic(eye: Vec3, target: Vec3, up: Vec3, height: f32, aspect: f32) -> Self {
        let h = height * 0.5;
        let w = h * aspect.max(1e-6);
        Self {
            view: Mat4::look_at_rh(eye, target, up),
            proj: Mat4::orthographic_rh(-w, w, -h, h, NEAR, FAR),
            clear_color: [0.0, 0.0, 0.0, 1.0],
        }
    }

    /// View*Proj — die einzige Matrix, die die meisten Shader sehen.
    pub fn view_proj(&self) -> Mat4 {
        self.proj * self.view
    }

    /// Lineare Tiefen-Spanne `(near, far)` einer Perspektiv-Projektion,
    /// aus der Matrix zurueckgewonnen — die Cluster-Scheiben brauchen
    /// sie, und der Renderer kennt nur die Matrix, nicht die Konstanten.
    ///
    /// fuer `perspective_rh` (Depth 0..1) gilt: `z_axis.z = f/(n-f)`,
    /// `w_axis.z = n*f/(n-f)`, `z_axis.w = -1`. Daraus folgt
    /// `n = w_axis.z / z_axis.z` und `f = w_axis.z / (z_axis.z + 1)`.
    /// `near` ist damit auf die Rundung der Division genau; `far`
    /// traegt eine Ausloeschung (nahe -1 plus 1) und erreicht nur
    /// ~1e-3 relative Genauigkeit — fuer logarithmische Cluster-
    /// Scheiben und konservatives Culling genuegend, weil CPU und GPU
    /// dieselben Werte teilen. Orthografische oder entartete Matrizen
    /// ergeben `None`.
    pub fn depth_range(&self) -> Option<(f32, f32)> {
        let zz = self.proj.z_axis.z;
        let wz = self.proj.w_axis.z;
        if self.proj.z_axis.w != -1.0 || !zz.is_finite() || !wz.is_finite() || zz >= 0.0 {
            return None;
        }
        let n = wz / zz;
        let f = wz / (zz + 1.0);
        if n > 0.0 && f > n {
            Some((n, f))
        } else {
            None
        }
    }
}

/// Ein Pixelrechteck auf dem Ziel: Ursprung oben links, Y-Achse nach
/// unten (wie im Bildpuffer und bei wgpu). Mehrere Viewports teilen die
/// Fläche — geteilter Bildschirm ist genau das: jede Kamera bekommt einen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Viewport {
    /// Die ganze Fläche — der Fall „ein Spieler".
    pub fn full(w: u32, h: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width: w,
            height: h,
        }
    }

    /// Breite/Höhe — als `aspect` in [`Camera::perspective`] geben, damit
    /// jeder Teil auch über der Naht proportional richtig aussieht.
    pub fn aspect(&self) -> f32 {
        self.width as f32 / self.height.max(1) as f32
    }

    /// Liegt der Pixel (x rechts, y unten) in diesem Viewport?
    pub fn contains(&self, x: i64, y: i64) -> bool {
        x >= self.x as i64
            && x < (self.x + self.width) as i64
            && y >= self.y as i64
            && y < (self.y + self.height) as i64
    }
}

/// Teilt die Fläche (w, h) in n Viewports: 1 = ganz; 2 = linke/rechte
/// Hälfte; 3 = ganze linke Hälfte plus rechte Hälfte oben/unten;
/// 4 = Viertel (Lesereihenfolge: oben links, oben rechts, unten links,
/// unten rechts). n = 0 liefert die leere Liste, n > 4 bleibt bei 4 —
/// die Vierer-Konvention des lokalen Zusammenspiels. Bei ungerader
/// Breite/Höhe bekommt der niedriger nummerierte Teil das Extra-Pixel,
/// damit liegt die Naht auf allen Plattformen gleich. Die Viewports
/// kacheln lückenlos und überlappungsfrei; auf einer 1-Pixel-Achse kann
/// ein Teil leer (breite/höhe 0) werden — ehrlicher als ein halbierter
/// Pixel.
pub fn split_views(n: usize, w: u32, h: u32) -> Vec<Viewport> {
    match n {
        0 => Vec::new(),
        1 => vec![Viewport::full(w, h)],
        2 => {
            let a = w.div_ceil(2);
            vec![
                Viewport {
                    x: 0,
                    y: 0,
                    width: a,
                    height: h,
                },
                Viewport {
                    x: a,
                    y: 0,
                    width: w - a,
                    height: h,
                },
            ]
        }
        3 => {
            let a = w.div_ceil(2);
            let b = h.div_ceil(2);
            vec![
                Viewport {
                    x: 0,
                    y: 0,
                    width: a,
                    height: h,
                },
                Viewport {
                    x: a,
                    y: 0,
                    width: w - a,
                    height: b,
                },
                Viewport {
                    x: a,
                    y: b,
                    width: w - a,
                    height: h - b,
                },
            ]
        }
        _ => {
            let a = w.div_ceil(2);
            let b = h.div_ceil(2);
            vec![
                Viewport {
                    x: 0,
                    y: 0,
                    width: a,
                    height: b,
                },
                Viewport {
                    x: a,
                    y: 0,
                    width: w - a,
                    height: b,
                },
                Viewport {
                    x: 0,
                    y: b,
                    width: a,
                    height: h - b,
                },
                Viewport {
                    x: a,
                    y: b,
                    width: w - a,
                    height: h - b,
                },
            ]
        }
    }
}

/// Welcher Viewport den Pixel (x, y) traegt — die Tür der Eingabe-
/// verteilung: Maus, Touch oder der Cursor des Gastfensters gehören dem
/// Spieler, dessen Fläche den Punkt trägt. Da [`split_views`] lückenlos
/// legt, hoechstens einer trifft; außerhalb aller ergibt `None`.
pub fn view_at(views: &[Viewport], x: i64, y: i64) -> Option<usize> {
    views.iter().position(|v| v.contains(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_kacheln_luecken_und_ueberlappungsfrei() {
        for &(w, h) in &[(64u32, 32u32), (37u32, 23u32), (3u32, 5u32), (1u32, 1u32)] {
            for n in 1..=4usize {
                let v = split_views(n, w, h);
                assert_eq!(v.len(), n, "{n} Teile bei {w}x{h}");
                let flaeche: u64 = v.iter().map(|r| r.width as u64 * r.height as u64).sum();
                assert_eq!(flaeche, w as u64 * h as u64, "{n} deckt {w}x{h} ganz");
                // Jeder Pixel gehoert genau einem Teil (kein Loch, kein
                // Ueberlappen — die Flaechensumme oben faengt beides).
                for py in 0..h as i64 {
                    for px in 0..w as i64 {
                        let treffer = v.iter().filter(|r| r.contains(px, py)).count();
                        assert_eq!(treffer, 1, "Pixel ({px},{py}) bei {n}/{w}x{h}");
                    }
                }
            }
        }
    }

    #[test]
    fn split_regeln_liegen_wie_beschrieben() {
        // 2: linke Haelfte bekommt das Extra-Pixel, Naht bei (w+1)/2.
        let v = split_views(2, 37, 23);
        assert_eq!((v[0].x, v[0].width, v[1].x, v[1].width), (0, 19, 19, 18));
        // 3: links ganz hoch, rechts oben/unten geteilt.
        let v = split_views(3, 64, 30);
        assert_eq!((v[0].width, v[0].height), (32, 30));
        assert_eq!((v[1].x, v[1].y, v[1].height), (32, 0, 15));
        assert_eq!((v[2].x, v[2].y, v[2].height), (32, 15, 15));
        // 4: Viertel in Lesereihenfolge.
        let v = split_views(4, 40, 24);
        assert_eq!(
            v.iter().map(|r| (r.x, r.y)).collect::<Vec<_>>(),
            vec![(0, 0), (20, 0), (0, 12), (20, 12)]
        );
        // 0 und > 4: leere Liste bzw. Vierer-Konvention.
        assert!(split_views(0, 8, 8).is_empty());
        assert_eq!(split_views(6, 8, 8).len(), 4);
    }

    #[test]
    fn view_at_traegt_eingaben_zum_richtigen_spieler() {
        let v = split_views(2, 64, 32);
        assert_eq!(view_at(&v, 10, 16), Some(0), "links hoert Spieler 1");
        assert_eq!(view_at(&v, 50, 16), Some(1), "rechts hoert Spieler 2");
        assert_eq!(view_at(&v, 31, 0), Some(0), "Naht-Pixel zaehlt zur linken");
        assert_eq!(view_at(&v, 32, 0), Some(1));
        assert_eq!(view_at(&v, -1, 5), None, "außerhalb: niemand");
        assert_eq!(view_at(&v, 64, 5), None, "rand aussen ist aussen");
        assert_eq!(view_at(&[], 5, 5), None);
        // Aspekt je Flaeche: die Hälften stehen schmaler als das Ganze.
        assert!((Viewport::full(64, 32).aspect() - 2.0).abs() < 1e-6);
        assert!((v[0].aspect() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn perspektiv_matrix_ist_nicht_entartet() {
        let cam = Camera::perspective(
            Vec3::Z * 10.0,
            Vec3::ZERO,
            Vec3::Y,
            std::f32::consts::FRAC_PI_3,
            1.6,
        );
        let p = cam.view_proj().transform_point3(Vec3::ZERO);
        // Ursprung vor der Kamera landet im sichtbaren Clip-Bereich (-1..1 in NDC-xy).
        assert!(p.x.abs() < 1e-3 && p.y.abs() < 1e-3);
    }

    #[test]
    fn depth_range_gibt_perspektive_zurueck_ortho_ist_none() {
        let cam = Camera::perspective(
            Vec3::Z * 2.0,
            Vec3::ZERO,
            Vec3::Y,
            std::f32::consts::FRAC_PI_3,
            1.0,
        );
        let (n, f) = cam
            .depth_range()
            .expect("Perspektive hat eine Tiefen-Spanne");
        // Die Konstanten des Konstruktors (0.1 .. 4000). near ist auf
        // Divisionsrundung genau; far traegt die dokumentierte
        // Ausloeschung der Rueckgewinnung (~1e-3 relativ, gemessen
        // 3994.7) — Scheibengrenzen und Culling bleiben konsistent,
        // weil beide Seiten denselben Wert nutzen.
        assert!((n - 0.1).abs() < 1e-6, "near {n}");
        assert!((f - 4000.0).abs() / 4000.0 < 5e-3, "far {f}");
        let ortho = Camera::orthographic(Vec3::Z * 2.0, Vec3::ZERO, Vec3::Y, 2.0, 1.0);
        assert_eq!(ortho.depth_range(), None, "orthografisch hat keine");
    }
}
