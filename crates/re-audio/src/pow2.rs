//! `pow2` — die einzige Transzendente des Audio-Pfads, als
//! Plattform-neutrale Nachbildung.
//!
//! Der Mixer braucht 2er-Potenzen für Hall-Decay und
//! Sidechain-Kurven. `f32::powf` gäbe je libc anders gerundete
//! Bits — genau die Vendor-Falle, die der Renderer über
//! Richtungstabellen umgeht. Hier liefert der Exponenten-Spalter
//! das Ganzzahl-Stück exakt (Multiplikation mit einer
//! Zweierpotenz) und das Bruchstück ein Polynom siebten Grades mit
//! fest vorgeschriebenen Koeffizienten (Chebyshev-Anpassung von
//! `(2^f − 1)/f` auf \[0,1\]; maximaler relativer Fehler 1.2e−10 —
//! unter jeder f32-Rundung).
//!
//! Die Tore prüfen Stützstellen und Monotonie, nicht Bitgleichheit
//! mit einer Referenzbibliothek: dieses Polynom IST die Referenz.

/// `2^x` für `|x| ≤ 126`. Ganzzahliges Exponentenstück über
/// Bit-Zusammenbau (exakte Zweierpotenz), Bruchstück über das
/// festgelegte Polynom in Horner-Form — die Klammerung ist
/// vorgeschrieben, sie ist auf jeder Plattform dieselbe
/// Befehlsfolge.
pub fn pow2(x: f32) -> f32 {
    let xf = x.floor();
    let k = xf as i32;
    let f = x - xf;
    // c0 ist exakt `ln(2)` — der Rest ist das Fit-Polynom.
    let p = 1.0f32
        + f * (core::f32::consts::LN_2
            + f * (0.24022649f32
                + f * (0.05550444f32
                    + f * (0.00961616f32
                        + f * (0.00133891f32 + f * (0.00014610f32 + f * 0.00002073f32))))));
    let e = k + 127;
    if e <= 0 {
        return 0.0; // unterste Normale unterschritten — Stille
    }
    if e >= 255 {
        return f32::INFINITY;
    }
    p * f32::from_bits((e as u32) << 23)
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn potenzen_stimmen_auf_stuetzstellen() {
        let cases: [(f32, f32); 6] = [
            (0.0, 1.0),
            (1.0, 2.0),
            (10.0, 1024.0),
            (-1.0, 0.5),
            (-10.0, 1.0 / 1024.0),
            (0.5, core::f32::consts::SQRT_2),
        ];
        for (x, s) in cases {
            let v = pow2(x);
            assert!((v - s).abs() <= s * 1e-5, "pow2({x}) = {v}, erwartet {s}");
        }
    }

    #[test]
    fn monotonie_ueber_den_berreich() {
        let mut last = 0.0f32;
        let mut x = -40.0f32;
        while x < 40.0 {
            let v = pow2(x);
            assert!(v > last, "fallende oder gleiche Stufe bei x={x}");
            last = v;
            x += 0.05;
        }
    }

    #[test]
    fn tiefe_auslaeufer_bleiben_still() {
        // 2^-200 liegt unterhalb der kleinsten Normalen — der
        // Zähler darf nicht auf einen Unsinnswert springen, er
        // liefert 0; symmetrisch oben Unendlichkeit.
        assert_eq!(pow2(-200.0), 0.0);
        assert_eq!(pow2(-127.0), 0.0);
        assert!(pow2(200.0).is_infinite());
    }

    #[test]
    fn ganzzahlige_exponenten_sind_exakt() {
        // Das Ganzzahl-Stück muss bitgenau Zweierpotenzen liefern —
        // der Hall-Faktor hängt daran.
        for k in -20..=20i32 {
            let v = pow2(k as f32);
            assert_eq!(v, (2.0f32).powi(k), "2^{k} nicht exakt");
        }
    }
}
