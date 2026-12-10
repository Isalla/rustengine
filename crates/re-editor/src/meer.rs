//! M14 Kasten 4 — das Meer: deterministische Trigonometrie zuerst.
//!
//! Der Nutzer-Beschluss vom 2026-12-10: Plattformen, die kommen,
//! sind x86 (Linux/Windows), ARM (macOS, Windows-on-ARM, die nächste
//! Konsolengeneration) und Wasm im Browser. Die `sin`/`cos` der
//! C-Bibliothek sind ULP-kleiner Laune überlassen — woher auch immer
//! — und dürften damit die Paritäts-Doktrin (*jede Maschine dasselbe
//! Bild*) leise aushöhlen. Also gilt für das Meer, was für Relief und
//! Streuung schon galt: gerechnet wird nur mit `+ - * /` (und `sqrt`,
//! wo es braucht) — lauter laut IEEE 754 **exakt gerundete**
//! Operationen, die auf jeder konformen Maschine bitgleich ausfallen.
//!
//! Dieser Baustein liefert [`sinus`], [`kosinus`] und [`sinus_kosinus`]:
//! Cody-Waite-Verringung auf den Hauptwert (`n = nächster ganzzahliger
//! Viertel-Umlauf`, Restwinkel `|r| ≤ π/4`) plus Tayler-Polynome
//! dreizehnten bzw. vierzehnten Grades. Die Approximation trifft die
//! wahre Sinusfunktion auf besser als 2e-14 (Restwinkel) — die
//! Goldstempel in den Tests pinnen *unsere* Werte, nicht die der
//! libm: bewiesen wird Plattformgleichheit, nicht Exaktheit.

/// 2/π als nächstliegender Double — die Viertel-Umlaufs-Zahl.
const ZWEI_DURCH_PI: f64 = std::f64::consts::FRAC_2_PI;
/// π/2, oberes und unteres Wort — zweigliedrige Cody-Waite-Verringung:
/// das obere Wort ist der nächstliegende Double, das untere die auf
/// den Punkt gepinnte Reststelle. Zusammen halten sie den
/// Viertel-Umlauf auf unter 1e-16 relativ.
/// Magie 2^52 + 2^51: addieren/kontrolliert runden auf ganze Werte,
/// ohne jede Bibliotheks-Rundung (Round-to-Nearest-Even ist Teil
/// jeder IEEE-754-konformen Addition).
const MAGIE: f64 = 6755399441055744.0;
const HALB_PI_OBEN: f64 = std::f64::consts::FRAC_PI_2;
const HALB_PI_UNTEN: f64 = 6.123233995736766e-17;
/// Betragsobergrenze: jenseits von 1e6 würde die Verringung Ziffern
/// fressen; Aufrufer müssen den Winkel selbst auf den Hauptwert
/// ziehen (zwei Subtraktionen genügen). Ehrliche Absage statt
/// stiller Qualitätsminderung.
const WINKEL_MAX: f64 = 1_000_000.0;

// Tayler-Koeffizienten: sin r = r·(1 + Σ (−1)^m r^(2m)/(2m+1)!),
// cos r = 1 + Σ (−1)^m r^(2m)/(2m)!. Abbruch bei r^13 bzw. r^14 —
// Restglied über |r| ≤ π/4 kleiner 2e-14 bzw. 1e-15.
const SIN_1: f64 = -0.16666666666666666; //  −1/3!
const SIN_2: f64 = 0.008333333333333333; //   +1/5!
const SIN_3: f64 = -0.0001984126984126984; // −1/7!
const SIN_4: f64 = 2.7557319223985893e-06; //   +1/9!
const SIN_5: f64 = -2.505210838544172e-08; // −1/11!
const SIN_6: f64 = 1.6059043836821613e-10; // +1/13!
const COS_1: f64 = -0.5; //                   −1/2!
const COS_2: f64 = 0.041666666666666664; //  +1/4!
const COS_3: f64 = -0.001388888888888889; // −1/6!
const COS_4: f64 = 2.48015873015873e-05; //  +1/8!
const COS_5: f64 = -2.755731922398589e-07; // −1/10!
const COS_6: f64 = 2.08767569878681e-09; //  +1/12!
const COS_7: f64 = -1.1470745597729725e-11; // −1/14!

/// Nächste ganze Zahl (Round-to-Nearest-Even) mit dem Magie-Trick —
/// nur eine Addition, nur Subtraktion, keine Rundungs-Bibliothek.
fn naechste_ganze(w: f64) -> f64 {
    if w >= 0.0 {
        (w + MAGIE) - MAGIE
    } else {
        (w - MAGIE) + MAGIE
    }
}

/// Kern beider Funktionen: (Sinus, Kosinus) des Winkels `x`, beide
/// aus einer einzigen Verringung — das Meer braucht fast immer beide
/// zugleich (Drehwinkel, Spektral-Zweige). Absage bei nicht endlichen
/// Winkeln und jenseits von 1e6 Betrag.
pub fn sinus_kosinus(x: f64) -> Result<(f64, f64), String> {
    if !x.is_finite() {
        return Err("Winkel ist nicht endlich (NaN oder unendlich)".into());
    }
    if x.abs() > WINKEL_MAX {
        return Err(format!(
            "Betrag uebersteigt {WINKEL_MAX:.0} — Winkel vorher auf den Hauptwert ziehen"
        ));
    }
    let n = naechste_ganze(x * ZWEI_DURCH_PI);
    let mut r = x - n * HALB_PI_OBEN;
    r -= n * HALB_PI_UNTEN;
    let z = r * r;
    let s =
        r * (1.0 + z * (SIN_1 + z * (SIN_2 + z * (SIN_3 + z * (SIN_4 + z * (SIN_5 + z * SIN_6))))));
    let c = 1.0
        + z * (COS_1
            + z * (COS_2 + z * (COS_3 + z * (COS_4 + z * (COS_5 + z * (COS_6 + z * COS_7))))));
    // Viertel-Umlauf zeigen: n modulo 4 dreht (s, c) durch die Achsen.
    Ok(match (n as i64).rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    })
}

/// Deterministischer Sinus — [`sinus_kosinus`]s erste Komponente.
pub fn sinus(x: f64) -> Result<f64, String> {
    Ok(sinus_kosinus(x)?.0)
}

/// Deterministischer Kosinus — [`sinus_kosinus`]s zweite Komponente.
pub fn kosinus(x: f64) -> Result<f64, String> {
    Ok(sinus_kosinus(x)?.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLD_STEMPEL: &str = "3d170274fb386c1b";

    #[test]
    fn naechste_ganze_rundet_auf_gerade_wie_ieee() {
        // Round-to-Nearest-Even, wie IEEE sie liefert — auch bei .5.
        for (w, erwart) in [
            (0.4, 0.0),
            (0.6, 1.0),
            (2.5, 2.0),
            (-0.6, -1.0),
            (-2.5, -2.0),
            (7.499, 7.0),
        ] {
            assert_eq!(naechste_ganze(w), erwart, "naechste_ganze({w})");
        }
    }

    #[test]
    fn sinus_kosinus_null_und_grobe_rasten() {
        assert_eq!(sinus(0.0).unwrap(), 0.0);
        assert_eq!(kosinus(0.0).unwrap(), 1.0);
        // Die groben Rasten treffen ihre Geraewerte auf 1e-12.
        let (s, c) = sinus_kosinus(std::f64::consts::FRAC_PI_2).unwrap();
        assert!((s - 1.0).abs() < 1e-12, "sin(π/2) = {s}");
        assert!(c.abs() < 1e-12, "cos(π/2) = {c}");
        let (s, c) = sinus_kosinus(std::f64::consts::PI).unwrap();
        assert!(s.abs() < 1e-12, "sin(π) = {s}");
        assert!((c + 1.0).abs() < 1e-12, "cos(π) = {c}");
        let (s, c) = sinus_kosinus(3.0 * std::f64::consts::FRAC_PI_2).unwrap();
        assert!((s + 1.0).abs() < 1e-12, "sin(3π/2) = {s}");
        assert!(c.abs() < 1e-12, "cos(3π/2) = {c}");
    }

    #[test]
    fn sinus_kosinus_treffen_die_libm_innerhalb_der_toleranz() {
        // Die libm darf nur mit Toleranz verglichen werden: unser
        // Ziel ist Plattformgleichheit, nicht ihre letzte Bitstelle.
        for x in [
            -12.345,
            -3.0,
            -1.0,
            -0.25,
            0.25,
            1.0,
            2.0,
            std::f64::consts::PI,
            12.345,
        ] {
            let (s, c) = sinus_kosinus(x).unwrap();
            assert!((s - x.sin()).abs() < 1e-12, "sin({x}) = {s} vs {}", x.sin());
            assert!((c - x.cos()).abs() < 1e-12, "cos({x}) = {c} vs {}", x.cos());
        }
    }

    #[test]
    fn sinus_und_kosinus_erfuellen_die_pythagoreische_identitaet() {
        for k in 0..4096 {
            let x = k as f64 * 0.0123456789 - 20.0;
            let (s, c) = sinus_kosinus(x).unwrap();
            let q = s * s + c * c;
            assert!((q - 1.0).abs() < 1e-12, "x={x}: s^2+c^2 = {q}");
            assert!(s.abs() <= 1.0 + 1e-12 && c.abs() <= 1.0 + 1e-12);
        }
    }

    #[test]
    fn sinus_ist_periode_2pi_und_ungerade() {
        for basis in [0.3, 1.7, 5.5, -4.2] {
            let (s0, c0) = sinus_kosinus(basis).unwrap();
            for k in 1..=3 {
                let drehung = basis + k as f64 * 2.0 * std::f64::consts::PI;
                let (s, c) = sinus_kosinus(drehung).unwrap();
                assert!((s - s0).abs() < 1e-11, "Periode +{k} bei {basis}");
                assert!((c - c0).abs() < 1e-11, "Periode +{k} bei {basis}");
                let (sn, cn) = sinus_kosinus(-drehung).unwrap();
                assert!((sn + s0).abs() < 1e-11, "Sinus ungerade");
                assert!((cn - c0).abs() < 1e-11, "Kosinus gerade");
            }
        }
    }

    #[test]
    fn grosse_winkel_bleiben_sauber_und_kleine_sagen_ehrlich_ab() {
        // Am Rand der Obergrenze bleibt das Ergebnis brauchbar.
        for x in [-999_999.0, 999_999.0] {
            let (s, c) = sinus_kosinus(x).unwrap();
            assert!(s.abs() <= 1.0 + 1e-9 && c.abs() <= 1.0 + 1e-9);
        }
        // Jenseits und krumm: ehrliche Absage, kein stiller Quatsch.
        assert!(sinus_kosinus(f64::NAN).is_err());
        assert!(sinus_kosinus(f64::INFINITY).is_err());
        assert!(sinus_kosinus(1_000_001.0)
            .unwrap_err()
            .contains("Hauptwert"));
    }

    #[test]
    fn goldstempel_pinnt_unsere_werte_plattformuebergreifend() {
        // 4096 Samples, auf Nano gerundet trunciert, FNV über die
        // Bytes — der gleiche Strom auf jeder Maschine, per Bauart.
        fn fnv(hash: u64, byte: u8) -> u64 {
            (hash ^ byte as u64).wrapping_mul(0x100_0000_01b3)
        }
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for i in 0..4096u32 {
            let x = i as f64 * 0.01 - 20.48;
            let (s, c) = sinus_kosinus(x).unwrap();
            for wert in [s, c] {
                let nano = (wert * 1e9) as i64; // Sättigungs-Guss, definiert
                for b in nano.to_le_bytes() {
                    hash = fnv(hash, b);
                }
            }
        }
        let stempel = format!("{hash:016x}");
        assert_eq!(stempel, GOLD_STEMPEL, "Goldstempel geaendert oder pinnen");
    }
}
