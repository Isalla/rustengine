//! Räumlichkeit: Pan und Abstandsdämpfung — die 3D-Grundlage des
//! Mixers (Plan: `rendering.md` §6 „3D spatialization“).
//!
//! Beides rationale Arithmetik, keine Winkelfunktionen: konstante
//! Leistungs-Panung aus dem projizierten Seitenanteil und die
//! klassische Abstandsdämpfung mit Referenz- und
//! Maximal-Entfernung. Der Hör-Kegel ist horizontal (2D, wie in
//! jedem Spiel-Mixer); Höhenlage wirkt über den Abstand.

/// Hörposition mit Blick- und Rechtsvektor (2D, normiert oder
/// beliebig — `pan` normiert internally).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listener {
    pub pos: [f32; 2],
    pub forward: [f32; 2],
    pub right: [f32; 2],
}

impl Default for Listener {
    fn default() -> Self {
        Self {
            pos: [0.0, 0.0],
            forward: [0.0, -1.0],
            right: [1.0, 0.0],
        }
    }
}

/// Linearer Pan-Regler: -1 = ganz links, +1 = ganz rechts.
/// Konstante Leistung: `L²+R²` ist über den ganzen Bereich
/// annähernd konstant (hier exakt linear gebaut — dieselbe Formel
/// beidseitig, keine Wurzel).
#[inline]
pub fn pan_weights(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    ((1.0 - p) * 0.5, (1.0 + p) * 0.5)
}

/// Pan aus Weltkoordinaten: Projektion der Quelle-Richtung auf den
/// Rechtsvektor des Hörers, normiert. Quelle hinter/hörernah
/// (Richtungslänge ~ 0) gilt als mittig.
#[inline]
pub fn pan_of(listener: &Listener, source: [f32; 2]) -> f32 {
    let dx = source[0] - listener.pos[0];
    let dy = source[1] - listener.pos[1];
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-12 {
        return 0.0;
    }
    let r2 = listener.right[0] * listener.right[0] + listener.right[1] * listener.right[1];
    if r2 <= 1e-12 {
        return 0.0;
    }
    let side = (dx * listener.right[0] + dy * listener.right[1]) / (len2.sqrt() * r2.sqrt());
    side.clamp(-1.0, 1.0)
}

/// Richtung einer Weltquelle im Hörer-Raum: `(seite, vorne)`, beide
/// normiert — dieselbe Arithmetik wie `pan_of`, nur um den
/// Vorne-Anteil erweitert (für VBAP, FOA und binaurale Gesetze).
/// Entartete Geometrie gilt als frontal mittig `(0, 1)`.
#[inline]
pub fn dir_of(listener: &Listener, source: [f32; 2]) -> (f32, f32) {
    let dx = source[0] - listener.pos[0];
    let dy = source[1] - listener.pos[1];
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-12 {
        return (0.0, 1.0);
    }
    let len = len2.sqrt();
    let r2 = listener.right[0] * listener.right[0] + listener.right[1] * listener.right[1];
    let f2 = listener.forward[0] * listener.forward[0] + listener.forward[1] * listener.forward[1];
    if r2 <= 1e-12 || f2 <= 1e-12 {
        return (0.0, 1.0);
    }
    let side =
        ((dx * listener.right[0] + dy * listener.right[1]) / (len * r2.sqrt())).clamp(-1.0, 1.0);
    let front = ((dx * listener.forward[0] + dy * listener.forward[1]) / (len * f2.sqrt()))
        .clamp(-1.0, 1.0);
    (side, front)
}

/// Abstandsdämpfung: innerhalb von `ref_dist` unverändert (1),
/// danach quadratischer Fall (`(ref/d)²`), ab `max_dist` Stille.
/// Dieselbe Formel wie im Renderer-Pfad (invers square) — die
/// Doktrin „eine Formel, beide Zweige“ gilt hier zwischen den
/// Plattform-Builds.
#[inline]
pub fn attenuate(dist: f32, ref_dist: f32, max_dist: f32) -> f32 {
    if dist <= ref_dist {
        return 1.0;
    }
    if dist >= max_dist {
        return 0.0;
    }
    let r = ref_dist / dist;
    r * r
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pan_gesetze_am_rand_und_in_der_mitte() {
        assert_eq!(pan_weights(-1.0), (1.0, 0.0));
        assert_eq!(pan_weights(1.0), (0.0, 1.0));
        assert_eq!(pan_weights(0.0), (0.5, 0.5));
        // Übersteuerung klemmt, statt zu springen.
        assert_eq!(pan_weights(-3.0), (1.0, 0.0));
    }

    #[test]
    fn welt_pan_projiziert_seitwaerts() {
        let hoerer = Listener::default(); // blickt -y, rechts +x
                                          // Genau seitlich: Projektion ist die volle Richtung.
        assert_eq!(pan_of(&hoerer, [10.0, 0.0]), 1.0);
        assert_eq!(pan_of(&hoerer, [-10.0, 0.0]), -1.0);
        // Diagonal: nur der Seitenanteil zählt — 10/√125 ≈ 0.894.
        let d = pan_of(&hoerer, [10.0, -5.0]);
        assert!((d - 10.0 / 125.0f32.sqrt()).abs() < 1e-6, "Diagonale {d}");
        assert_eq!(pan_of(&hoerer, [0.0, -7.0]), 0.0);
        // Auf dem Hörer selbst: mittig statt NaN.
        assert_eq!(pan_of(&hoerer, [0.0, 0.0]), 0.0);
        // Rechtsvektor entartet: ebenfalls mittig, kein NaN.
        let kaputt = Listener {
            right: [0.0, 0.0],
            ..Default::default()
        };
        assert_eq!(pan_of(&kaputt, [3.0, 0.0]), 0.0);
    }

    #[test]
    fn daempfung_faellt_quadratisch_und_verstummt() {
        assert_eq!(attenuate(0.5, 1.0, 10.0), 1.0);
        assert_eq!(attenuate(1.0, 1.0, 10.0), 1.0);
        assert_eq!(attenuate(2.0, 1.0, 10.0), 0.25);
        assert_eq!(attenuate(10.0, 1.0, 10.0), 0.0);
        assert_eq!(attenuate(50.0, 1.0, 10.0), 0.0);
    }
}
