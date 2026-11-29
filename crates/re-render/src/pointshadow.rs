//! Punktlicht-Schatten (M5, Shadow 2.0 clustered): CPU-Referenz.
//!
//! Die Sonne ist kaskadiert ( [`shadow`](crate::shadow)); Punktlichter
//! brauchen sechs Gesichter. Der Kern projiziert einen Welt-Punkt in
//! das dominante Würfel-Gesicht einer Lichtposition — dieselbe
//! Formel-Kette, die der GPU-Pass `d-pshadow` in die Depth-Array-Map
//! schreibt und die `cluster_light_sum` im Lighting-Tap vergleicht:
//!
//! 1. **Gesichtswahl**: die Achse mit dem größten Betrag der
//!    Lichtichtung entscheidet (Face 0..=5 = +X −X +Y −Y +Z −Z);
//!    Gleichstand gewinnt in dieser Reihenfolge — GPU und CPU wenden
//!    exakt dieselche Fallunterscheidung an, nicht eine äquivalente.
//! 2. **Gesicht-Kamera**: `look_at_rh` entlang der Achse, Perspektive
//!    90° bei Seitenverhältnis 1, Depth-Bereich 0..=1 wie die
//!    Hauptkamera (`perspective_rh`).
//! 3. **Projektion**: NDC → uv in Kern-Konvention (Zeile 0 = v 0,
//!    dieselbe wie [`project_shadow`](crate::shadow::project_shadow)) und lineare Vergleichstiefe.
//!
//! Der Vergleich selbst nutzt [`pcf_box3x3`] und [`depth_bias`] aus
//! dem Kaskaden-Kern — ein Schatten-Term ist ein Schatten-Term, egal
//! aus welcher Map er stammt. Die Zuordnung Licht→Atlas-Schicht
//! (Slot·6 + Gesicht) trifft der Aufruhr; der Kern rechnet pro Slot.

use crate::shadow::{depth_bias, pcf_box3x3};
use glam::{Mat4, Vec3};

/// Obergrenze der Atlas-Slots (4 Punktlichter mit Schatten je Frame —
/// mehr zieht die GPU nicht; die Vergabe ist CPU-seitig und
/// Reihenfolge-treu).
pub const PS_MAX_SLOTS: usize = 4;

/// Blickrichtung je Gesicht (Index = Face): +X −X +Y −Y +Z −Z.
pub const FACE_DIR: [[f32; 3]; 6] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
];

/// Up-Vektor je Gesicht — bei ±Y kippt die Blickachse auf −Z bzw. +Z,
/// damit die Kamera nie parallel zum Up steht.
pub const FACE_UP: [[f32; 3]; 6] = [
    [0.0, 1.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, -1.0],
    [0.0, 0.0, 1.0],
    [0.0, 1.0, 0.0],
    [0.0, 1.0, 0.0],
];

/// Dominantes Gesicht der Richtung `rel` (Vom Licht zum Punkt). Die
/// Fallunterscheidung ist die Blaupause für den WGSL-Zwilling — die
/// Achsreihenfolge x, y, z und `>=` entscheiden bei Gleichstand.
pub fn face_of(rel: Vec3) -> usize {
    let (x, y, z) = (rel.x.abs(), rel.y.abs(), rel.z.abs());
    if x >= y && x >= z {
        if rel.x >= 0.0 {
            0
        } else {
            1
        }
    } else if y >= z {
        if rel.y >= 0.0 {
            2
        } else {
            3
        }
    } else if rel.z >= 0.0 {
        4
    } else {
        5
    }
}

/// Ein Atlas-Slot: die Lichtposition in Weltkoordinaten und die
/// Gesicht-Spanne. `far` ist die Reichweite des Lichts — jenseits
/// davon attenuiert der Falloff ohnehin auf null, eine weitere Tiefe
/// würde nur Precision verschenken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointShadowFit {
    pub position: Vec3,
    pub near: f32,
    pub far: f32,
}

impl PointShadowFit {
    pub fn new(position: Vec3, near: f32, far: f32) -> Self {
        Self {
            position,
            near: near.max(1e-4),
            far: far.max(near * 1.01),
        }
    }

    /// Sicht des Gesichts: vom Licht entlang der Achse, Up aus
    /// [`FACE_UP`] — dieselbe Konstruktion wie der GPU-Hochlauf.
    pub fn face_view(&self, face: usize) -> Mat4 {
        let dir = Vec3::from_array(FACE_DIR[face % 6]);
        let up = Vec3::from_array(FACE_UP[face % 6]);
        Mat4::look_at_rh(self.position, self.position + dir, up)
    }

    /// Perspektive 90°, Seitenverhältnis 1 — für alle Gesichter gleich.
    pub fn face_proj(&self) -> Mat4 {
        Mat4::perspective_rh(std::f32::consts::FRAC_PI_2, 1.0, self.near, self.far)
    }

    /// Kombinierte Gesicht-Matrix (Upload- und Projektionsform des
    /// Kaskaden-Kerns: proj · view, Spalten-major).
    pub fn face_view_proj(&self, face: usize) -> Mat4 {
        self.face_proj() * self.face_view(face)
    }

    /// Projektion eines Welt-Punkts in sein dominantes Gesicht.
    /// Gibt (Gesicht, uv in Kern-Konvention, Tiefe 0..=1) zurück;
    /// `None` hinter dem Licht (w ≤ 0) — dort gibt es keinen Eintrag,
    /// derselbe Fall, in dem der Shader „kein Schatten“ liefert.
    pub fn project(&self, world: Vec3) -> Option<(usize, [f32; 2], f32)> {
        let rel = world - self.position;
        if rel.length_squared() <= 1e-12 {
            return None; // im Licht selbst — keine Richtung
        }
        let face = face_of(rel);
        let h = self.face_view_proj(face) * world.extend(1.0);
        if h.w <= 1e-7 {
            return None;
        }
        let ndc = h.truncate() / h.w;
        Some((face, [ndc.x * 0.5 + 0.5, ndc.y * 0.5 + 0.5], ndc.z))
    }

    /// Schatten-Term eines Welt-Punkts gegen eine gelesene Gesichts-
    /// Map (Zeilen-major, `size`×`size`, Tiefen 0..=1 — das Format von
    /// `read_point_shadow_map`): 0.0 = voll im Schatten, 1.0 = frei.
    /// `uv` außerhalb der Map gilt als frei, wie im Kaskaden-Kern.
    ///
    /// Die Referenz ist die eigene Tiefe minus [`depth_bias`] — die
    /// Richtung (Subtraktion) ist die des Kaskaden-Pass: der Empfänger
    /// rutscht Richtung Licht und schattiert sich nicht selbst.
    pub fn visibility(
        &self,
        map: &[f32],
        size: usize,
        world: Vec3,
        normal: Vec3,
        constant: f32,
        slope: f32,
    ) -> f32 {
        let Some((_, uv, depth)) = self.project(world) else {
            return 1.0;
        };
        if uv[0] < 0.0 || uv[0] > 1.0 || uv[1] < 0.0 || uv[1] > 1.0 {
            return 1.0; // außerhalb des Gesichts — kein Schattenwurf
        }
        // depth_bias erwartet die Fallrichtung des Lichts (vom Licht weg)
        // und rechnet intern dot(N, −fall) — so trifft es dieselbe
        // ndotl wie der Shader (dot(N, zum Licht)).
        let fall = world - self.position;
        let fall = if fall.length_squared() > 1e-12 {
            fall.normalize()
        } else {
            Vec3::ZERO
        };
        let bias = depth_bias(normal, fall, constant, slope);
        pcf_box3x3(map, size, uv, depth - bias)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn gesichter_decken_alle_achsen_und_vorzeichen() {
        assert_eq!(face_of(v(2.0, 1.0, -1.0)), 0); // +X
        assert_eq!(face_of(v(-2.0, 0.0, 0.5)), 1); // −X
        assert_eq!(face_of(v(1.0, 3.0, 0.0)), 2); // +Y
        assert_eq!(face_of(v(0.0, -3.0, 2.9)), 3); // −Y
        assert_eq!(face_of(v(1.0, 1.0, 5.0)), 4); // +Z
        assert_eq!(face_of(v(0.0, -0.5, -9.0)), 5); // −Z
    }

    #[test]
    fn gleichstand_gewinnt_in_achsenreihenfolge() {
        // x = y = z: +X schlägt +Y schlägt +Z — die GPU-Zwillinge
        // müssen exakt diese Kaskade treffen, nicht eine äquivalente.
        assert_eq!(face_of(v(1.0, 1.0, 1.0)), 0);
        assert_eq!(face_of(v(-1.0, 1.0, 1.0)), 1);
        assert_eq!(face_of(v(0.0, -1.0, -1.0)), 3); // y vor z bei Gleichstand
        assert_eq!(face_of(v(0.0, 0.0, -1.0)), 5);
    }

    #[test]
    fn achsenpunkt_landet_gesichtsmittig() {
        let fit = PointShadowFit::new(Vec3::ZERO, 0.1, 10.0);
        for (face, dir) in FACE_DIR.iter().enumerate() {
            let p = Vec3::from_array(*dir) * 4.0;
            let (f, uv, depth) = fit.project(p).unwrap_or_else(|| panic!("Face {face}"));
            assert_eq!(f, face, "Projektion muss das dominante Gesicht treffen");
            assert!(
                (uv[0] - 0.5).abs() < 1e-5 && (uv[1] - 0.5).abs() < 1e-5,
                "Achsenpunkt muss mittig landen: {uv:?}"
            );
            // Tiefe nach perspective_rh (0..1): z = f(d−n)/(d(f−n)) mit
            // d = 4.0 entlang der Blickachse.
            let (n, fr, d) = (fit.near, fit.far, 4.0);
            let expected = fr * (d - n) / (d * (fr - n));
            assert!(
                (depth - expected).abs() < 1e-5,
                "Tiefe {depth} ungleich {expected}"
            );
        }
    }

    #[test]
    fn tiefe_waechst_monoton_mit_der_entfernung() {
        let fit = PointShadowFit::new(Vec3::ZERO, 0.25, 20.0);
        let mut last = -1.0;
        for d in [0.5, 1.0, 2.0, 5.0, 12.0, 19.0] {
            let (f, _, depth) = fit.project(v(d, 0.0, 0.0)).unwrap();
            assert_eq!(f, 0);
            assert!(depth > last && depth < 1.0, "Monotonie bei d={d}: {depth}");
            last = depth;
        }
    }

    #[test]
    fn seitenwechsel_spiegeln_die_uv_achse() {
        let fit = PointShadowFit::new(Vec3::ZERO, 0.1, 8.0);
        // +Y-Gesicht: Welt-+Z zeigt dort nach unten (Up ist −Z), also
        // muss ein Punkt bei +Z unter der Mitte liegen, bei −Z drueber.
        let (_, uv_up, _) = fit.project(v(0.0, 4.0, -1.0)).unwrap();
        let (_, uv_dn, _) = fit.project(v(0.0, 4.0, 1.0)).unwrap();
        assert!(uv_up[1] > 0.5 && uv_dn[1] < 0.5, "{uv_up:?} {uv_dn:?}");
        // ±X/±Z-Gesichter: hoch-displayseitig = +Y, und die Kern-
        // Konvention zaehlt v von unten (Zeile 0 = v 0).
        let (_, uv_hi, _) = fit.project(v(4.0, 1.0, 0.0)).unwrap();
        let (_, uv_lo, _) = fit.project(v(4.0, -1.0, 0.0)).unwrap();
        assert!(uv_hi[1] > uv_lo[1], "y muss achsengleich zeigen");
    }

    #[test]
    fn rueckseite_trifft_anderes_gesicht_im_licht_kein_eintrag() {
        let fit = PointShadowFit::new(v(0.0, 2.0, 0.0), 0.1, 10.0);
        // Auf der +X-Achse liegt der Punkt hinter dem −X-Lichtkegel …
        let (f, _, _) = fit.project(v(-3.0, 2.0, 0.0)).unwrap();
        assert_eq!(f, 1, "hinter dem Licht ist eine eigene Gesichtseite");
        // … im Licht selbst (Relativabstand null) gibt es nichts zu
        // projizieren — visibility liefert „frei“.
        let flat = [0.5f32; 16];
        assert_eq!(
            fit.visibility(&flat, 4, fit.position, v(0.0, 1.0, 0.0), 0.0, 0.0),
            1.0
        );
    }

    #[test]
    fn visibility_vergleicht_tiefe_gegen_map_wie_der_kaskadenkern() {
        // Eine flache Map bei 0.5: Punkte naeher als die Map (kleinere
        // Tiefe) sind beleuchtet, Punkte dahinter im Schatten — die
        // LessEqual-Richtung uebernimmt pcf_box3x3.
        let size = 16;
        let fit = PointShadowFit::new(Vec3::ZERO, 1.0, 100.0);
        let map = vec![0.5f32; size * size];
        // d = 3.0: z = 100(3−1)/(3·99) = 0.673… > 0.5 -> dahinter.
        let behind = fit.visibility(&map, size, v(3.0, 0.0, 0.0), v(-1.0, 0.0, 0.0), 0.0, 0.0);
        assert!(behind < 0.05, "dahinter muss Schatten sein: {behind}");
        // d = 1.5: z = 100(0.5)/(1.5·99) = 0.337 < 0.5 -> davor.
        let front = fit.visibility(&map, size, v(1.5, 0.0, 0.0), v(-1.0, 0.0, 0.0), 0.0, 0.0);
        assert!(front > 0.95, "davor muss Licht sein: {front}");
        // Der Bias verschiebt die Referenz Richtung Licht (Subtraktion):
        // mit großem Bias rutscht der hintere Punkt unter die Map.
        let biased = fit.visibility(&map, size, v(3.0, 0.0, 0.0), v(0.0, 1.0, 0.0), 0.3, 0.0);
        assert!(biased > 0.95, "Bias muss Acne loesen: {biased}");
    }

    #[test]
    fn uv_grenzen_fuehren_aus_der_map() {
        // 45°-Richtung bei nahem near: der Punkt steht au?erhalb des
        // 90°-Gesichts? Bei exakt dominanter Achse bleibt er drin —
        // sichbar wird die Grenze erst durch starke Off-Achs-Anteile
        // knapp unterhalb des Achsenwechsels.
        let fit = PointShadowFit::new(Vec3::ZERO, 0.5, 16.0);
        let (f, uv, _) = fit.project(v(4.0, 3.9, 0.0)).unwrap();
        assert_eq!(f, 0);
        assert!(
            uv[1] > 0.5 && uv[1] <= 1.0001,
            "knapp unter der Achse muss uv.y in [0,1] bleiben: {uv:?}"
        );
    }
}
