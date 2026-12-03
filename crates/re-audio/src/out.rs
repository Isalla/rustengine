//! Räumlicher Ausgang (M8 Sound Box A): Layouts und die Gesetze, die
//! eine Quelle in ihre Kanäle legen — Stereopaar, 5.1-Bett (VBAP),
//! 2D-FOA-Ambisonik und binaurales Kopfhörer-Panning.
//!
//! Die Gesetze sind reine, zustandslose Arithmetik (außer den
//! Verzögerungsleitungen, die der Mixer pro Stimme hält) und damit
//! headless prüfbar wie der ganze Kern. Winkelfunktionen kommen in
//! keinem Pfad vor: die Sprecher-Richtungen sitzen als eingefrorene
//! Literale im Text (dieselben f32-Werte, die `cos`/`sin` liefern),
//! die Richtungs-Gewichte entstehen aus Kreuzprodukten und einer
//! 2×2-Inversion mit `sqrt` — beides Bit-zu-Bit-verlässliche
//! Operationen nach der Determinismus-Doktrin des Crates.
//!
//! Was bewusst _nicht_ hierher gehört (Roadmap „Spatial output“):
//! Atmos-/DTS:X-Encoder und EAX-Senker laufen hinter dem privaten
//! NDA-Backend-Muster und werden von dieser offenen Kette nicht
//! vorweggenommen.

/// Ausgabebasen, die der Mixer direkt beschreiben kann.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// L, R — der Klassiker und Default (alle älteren Tore laufen
    /// auf diesem Pfad bitgleich weiter).
    Stereo,
    /// L, R für Kopfhörer: ILD + Laufzeitversatz + Kopfschatten
    /// pro Stimme (siehe [`binaural_law`]).
    Binaural,
    /// 5.1-Bett in RIEGEL-Reihenfolge: L, R, C, LFE, Ls, Rs.
    /// Pan-Platzierung über VBAP; das LFE-Kanälchen bleibt stumm,
    /// Bass-Management ist eine spätere Stufe.
    Surround51,
    /// 2D-FOA in ACN-Manier (W, X, Y) — first order, Ebene.
    Foa2D,
}

impl Layout {
    /// Kanalanzahl des Blocks.
    pub fn channels(self) -> usize {
        match self {
            Layout::Stereo | Layout::Binaural => 2,
            Layout::Surround51 => 6,
            Layout::Foa2D => 3,
        }
    }
}

// Sprecher-Richtungen im (Seite, Vorne)-Raum: Seite > 0 = rechts.
// Die Werte sind die bei ±30° und ±110° eingefrorenen f32-Literale —
// keine Winkelfunktion zur Laufzeit. Die volle Präzision von `cos`/
// `sin` ist Absicht, daher bleibt der Precision-Lint hier aus.
#[allow(clippy::excessive_precision)]
mod sprecher {
    pub const C: [f32; 2] = [0.0, 1.0];
    pub const L: [f32; 2] = [-0.5, 0.8660254]; // 30° links
    pub const R: [f32; 2] = [0.5, 0.8660254]; // 30° rechts
    pub const LS: [f32; 2] = [-0.93969265, -0.34202015]; // 110° links
    pub const RS: [f32; 2] = [0.93969265, -0.34202015]; // 110° rechts
}
use sprecher::{C, L, LS, R, RS};
/// Nachbarpaare im Uhrzeigersinn um den Hörer; jede Aufspannung
/// bleibt unter 180°, sonst ist VBAP nicht eindeutig lösbar. Die
/// Kanal-Indizes verweisen auf die Bett-Reihenfolge `[L, R, C, Ls, Rs]`.
const PAARE: [([f32; 2], [f32; 2], usize, usize); 5] = [
    (R, C, 1, 2),   // → R, C
    (C, L, 2, 0),   // → C, L
    (L, LS, 0, 3),  // → L, Ls
    (LS, RS, 3, 4), // → Ls, Rs (Heck)
    (RS, R, 4, 1),  // → Rs, R
];

#[inline]
fn kreuz(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}

/// VBAP über das 5.1-Bett: liefert die fünf Sprecher-Gewichte in
/// Kanalreihenfolge `[L, R, C, Ls, Rs]` (das LFE-Kanälchen ergänzt
/// der Mixer als Null). Das Richtungspaar `(seite, vorne)` muss
/// normiert sein (wie `spatial::dir_of` es liefert); entartete
/// Richtungen verstummen.
///
/// Bauart: das Nachbarpaar, das die Richtung einschließt, wird exakt
/// invertiert und die Gewichte L2-normiert — klassische VBAP-
/// Punktortung mit konstanter Leistung (`Σ w² = 1`).
pub fn vbap_51(seite: f32, vorne: f32) -> [f32; 5] {
    let d = [seite, vorne];
    let mut out = [0.0f32; 5];
    if seite * seite + vorne * vorne <= 1e-12 {
        return out;
    }
    for (a, b, ka, kb) in PAARE {
        // d liegt CCW zwischen a und b, wenn beide Kreuzprodukte
        // nicht-negativ sind (Rand: d zeigt exakt auf einen Sprecher).
        if kreuz(a, d) < -1e-6 || kreuz(d, b) < -1e-6 {
            continue;
        }
        let det = kreuz(a, b);
        if det.abs() <= 1e-6 {
            continue;
        }
        // g_a·a + g_b·b = d, Cramersche Regel.
        let ga = (d[0] * b[1] - b[0] * d[1]) / det;
        let gb = (a[0] * d[1] - d[0] * a[1]) / det;
        if ga < -1e-6 || gb < -1e-6 {
            continue;
        }
        let (ga, gb) = (ga.max(0.0), gb.max(0.0));
        let norm = (ga * ga + gb * gb).sqrt();
        if norm <= 1e-6 {
            continue;
        }
        out[ka] = ga / norm;
        out[kb] = gb / norm;
        return out;
    }
    out
}

/// 2D-FOA-Kodierung (ACN-Reihenfolge, SN3D-artig mit 2D-Norm):
/// `W = g`, `X = √2·g·seite`, `Y = √2·g·vorne`. Frontale Monoquelle
/// liegt damit bei (1, 0, 0) wie ein nicht-pannter Stereo-Ton.
pub fn foa_encode(seite: f32, vorne: f32, gain: f32) -> [f32; 3] {
    let w2 = std::f32::consts::SQRT_2 * gain;
    [gain, w2 * seite, w2 * vorne]
}

/// Grundlegender Druck-Anpassungs-Decoder FOA → Stereopaar:
/// `L = W + √2/2·X`, `R = W − √2/2·X`. Bei voller Seite ergibt das
/// exakt Stille auf der fernen Seite — das ist das Rundlauf-Tor.
pub fn foa_decode_stereo(w: f32, x: f32) -> (f32, f32) {
    let m = x * std::f32::consts::FRAC_1_SQRT_2;
    (w + m, w - m)
}

/// Binaurale Parameter einer Stimme: die ferne Seite trägt weniger
/// (ILD), hört später (ITD) und dunkler (Kopfschatten als Einpol-
/// Tiefpass). Alles rationale Arithmetik mit eingefrorenen
/// Konstanten; `seite` ist die Hörer-relativ normierte Seite
/// (> 0 = rechts).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BinauralLaw {
    /// Gewicht der nahen Seite (0..=1).
    pub w_near: f32,
    /// Gewicht der fernen Seite (0..=1), `w_near² + w_far²` ist
    /// annähernd konstante Leistung wie beim Stereo-Pan.
    pub w_far: f32,
    /// true = die rechte Seite ist die ferne (Quelle links).
    pub right_is_far: bool,
    /// Einpol-Koeffizient der fernen Seite (1 = ungefiltert);
    /// `y += a·(x − y)`.
    pub shadow: f32,
    /// Laufzeitversatz der fernen Seite in Samples (fraktional;
    /// 0 bei mittiger Quelle).
    pub delay: f32,
}

/// Ovale Kopf-Geometrie in Zahlen: max. ITD 0,9 ms, ILD bis 75 %
/// Ausschlag, Kopfschatten bis auf Koeffizient 0,4 abgedunkelt.
pub fn binaural_law(seite: f32, rate: u32) -> BinauralLaw {
    let s = seite.clamp(-1.0, 1.0);
    let k = s.abs() * 0.75;
    BinauralLaw {
        w_near: (1.0 + k) * 0.5,
        w_far: (1.0 - k) * 0.5,
        right_is_far: s < 0.0,
        shadow: 1.0 - 0.6 * s.abs(),
        delay: rate as f32 * 0.0009 * s.abs(),
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn summe_q(w: &[f32; 5]) -> f32 {
        w.iter().map(|x| x * x).sum()
    }

    #[test]
    fn vbap_punktort_sprecher_und_konstante_leistung() {
        // Exakt auf einem Sprecher: dieser trägt allein.
        let w = vbap_51(R[0], R[1]);
        assert!((w[1] - 1.0).abs() < 1e-5, "R-Punktort: {w:?}");
        assert!((w[0] + w[2] + w[3] + w[4]).abs() < 1e-5, "Nachbarn: {w:?}");
        // Zwölf Richtungen um den Hörer: immer konstante Leistung,
        // nie ein negatives Gewicht. Die Einheitsvektoren hier sind
        // Test-Eingänge (nicht der Audio-Pfad), dürfen also aus
        // Winkeln entstehen.
        let tafel: [(f32, f32); 12] = std::array::from_fn(|k| {
            let a = k as f32 * std::f32::consts::FRAC_PI_6;
            (a.sin(), a.cos())
        });
        for (s, f) in tafel {
            let w = vbap_51(s, f);
            assert!(w.iter().all(|g| *g >= 0.0), "negativ bei ({s},{f}): {w:?}");
            assert!(
                (summe_q(&w) - 1.0).abs() < 1e-4,
                "Leistung bei ({s},{f}): {w:?}"
            );
        }
        // Heckmitte: nur die beiden Back-Lautsprecher, symmetrisch.
        let w = vbap_51(0.0, -1.0);
        assert!(w[0].abs() < 1e-6 && w[1].abs() < 1e-6 && w[2].abs() < 1e-6);
        assert!((w[3] - w[4]).abs() < 1e-6, "Heckasymmetrie: {w:?}");
        // Entartete Richtung: Stille, kein NaN.
        assert!(vbap_51(0.0, 0.0).iter().all(|g| *g == 0.0));
    }

    #[test]
    fn foa_kodiert_rundlauf_durch_den_decoder() {
        // Frontale Quelle: reine W-Komponente, Stereodeckung mittig.
        let [w, x, y] = foa_encode(0.0, 1.0, 0.6);
        assert!(
            (w - 0.6).abs() < 1e-7 && x == 0.0 && (y - 0.6 * std::f32::consts::SQRT_2).abs() < 1e-6
        );
        // Volle rechts: Der Decoder muss links exakt auf null tragen.
        let [w, x, _y] = foa_encode(1.0, 0.0, 0.8);
        let (l, r) = foa_decode_stereo(w, x);
        assert!(l > 0.0, "L stumm bei rechts: {l}");
        assert!(r.abs() < 1e-6, "R trägt mit: {r}");
        // Spiegelprobe: links spiegelt rechts.
        let [wl, xl, _] = foa_encode(-1.0, 0.0, 0.8);
        let (fl, fr) = foa_decode_stereo(wl, xl);
        assert!((fl - r).abs() < 1e-6 && (fr - l).abs() < 1e-6);
    }

    #[test]
    fn binaural_gesetz_waechst_mit_der_seite() {
        let rate = 48000;
        // Mitte: unverzögert, halbe Leistung beidseitig, kein Schatten.
        let m = binaural_law(0.0, rate);
        assert_eq!((m.w_near, m.w_far), (0.5, 0.5));
        assert_eq!(m.delay, 0.0);
        assert_eq!(m.shadow, 1.0);
        // Volle Seite rechts: rechts ist nah, links fern, verzögert
        // und gedämpft.
        let r = binaural_law(1.0, rate);
        assert!(r.w_near > r.w_far);
        assert!(!r.right_is_far, "bei Seite +1 ist links die Ferne");
        assert!(
            r.delay > 40.0 && r.delay < 48.0,
            "ITD bei 48 kHz: {}",
            r.delay
        );
        assert!(r.shadow < 0.5, "Kopfschatten fehlt: {}", r.shadow);
        // Monotonie in beide Richtungen.
        assert!(binaural_law(0.3, rate).delay < binaural_law(0.8, rate).delay);
        assert!(binaural_law(-0.3, rate).right_is_far);
        // Summe der Gewichte bleibt 1 (Leistung nahestereo-kompatibel).
        for s in [-1.0, -0.4, 0.0, 0.4, 1.0] {
            let g = binaural_law(s, rate);
            assert!((g.w_near + g.w_far - 1.0).abs() < 1e-6, "Seite {s}");
        }
    }
}
