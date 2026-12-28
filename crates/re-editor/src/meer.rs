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

// ── Der Exponentielle — Phillips-Zerfall, später Dunst & Tonhüllen ──

/// ln2, oberes und unteres Wort — dieselbe zweigliedrige Cody-Waite-
/// Manier wie beim Viertel-Umlauf: das obere Wort ist der
/// nächstliegende Double, das untere die auf den Punkt gepinnte
/// Reststelle der wahren ln2.
const LN2_OBEN: f64 = std::f64::consts::LN_2;
const LN2_UNTEN: f64 = 2.3190468138462996e-17;
/// 1/ln2 als nächstliegender Double.
const EIN_DURCH_LN2: f64 = std::f64::consts::LOG2_E;
/// Obergrenze: der logarithmierte größte Double; jenseits davon
/// gibt es ehrliche Absage statt stiller Unendlichkeit.
const EXP_MAX: f64 = 709.782712893384;
/// Unterhalb davon liegt das Ergebnis unter jeder Double-Normale —
/// es wird reiner Null-Abzug, dokumentiert und bitfest.
const EXP_UNTERHALT_NULL: f64 = -745.0;

/// 2^k für ganze k — reine Bitschieberei, kein Potenzieren, kein
/// Bibliothekszugriff: auf jeder IEEE-Maschine bitgleich.
fn zwei_hoch(k: i64) -> f64 {
    // Die Verschiebungs-Grundlagen erst vorzeichenrichtig addieren,
    // dann auf u64 wenden — `k as u64` mit negativem k wäre im Debug
    // ein Overflow-Panzer (und im Release Zufallswickel).
    if k > 1023 {
        f64::INFINITY
    } else if k >= -1022 {
        f64::from_bits(((k + 1023) as u64) << 52)
    } else if k >= -1074 {
        f64::from_bits(1u64 << ((k + 1074) as u64))
    } else {
        0.0
    }
}

/// Deterministischer Exponentialsatz e^x: Verringung auf
/// `x = k·ln2 + r` mit `|r| ≤ ln2/2`, Tayler-Polynom 13. Grades für
/// e^r (Restglied unter 3e-13), Skala 2^k aus reiner Bitschieberei.
/// Nur IEEE-exakte Operationen — Plattformgleichheit per Bauart,
/// wie beim Sinus. Der Phillips-Zerfall des Meers braucht ihn,
/// später Dunst-Froxel und Tonhüllen.
pub fn exponentiell(x: f64) -> Result<f64, String> {
    if !x.is_finite() {
        return Err("Exponentials-Argument ist nicht endlich (NaN oder unendlich)".into());
    }
    if x > EXP_MAX {
        return Err(format!(
            "Exponentials-Argument uebersteht den Double-Bereich ({EXP_MAX})"
        ));
    }
    if x < EXP_UNTERHALT_NULL {
        return Ok(0.0);
    }
    let kf = naechste_ganze(x * EIN_DURCH_LN2);
    let k = kf as i64;
    let mut r = x - kf * LN2_OBEN;
    r -= kf * LN2_UNTEN;
    // e^r = Σ r^n/n! bis n = 13, Horner-Kette — Koeffizienten als
    // kürzeste Round-Trip-Dezimalzahlen, r^12 bewusst 1/12! (nicht
    // die 13!-Stufe darunter, die hier schon stand).
    //
    // Hintereinander ausgeschrieben statt verschachtelt: die
    // Multiplikations-/Additions-Folge ist operationstreu dieselbe
    // (IEEE-kommutativ), aber 13-fache Klammerverschachtelung
    // bläst rustfmt exponentiell auf — der Formatter hing darin
    // schon nächtelang. Also eine Zeile pro Stufe.
    let mut p = 1.6059043836821613e-10; // 1/13!
    p = p * r + 2.08767569878681e-9; // 1/12!
    p = p * r + 2.505210838544172e-8; // 1/11!
    p = p * r + 2.755731922398589e-7; // 1/10!
    p = p * r + 2.7557319223985893e-6; // 1/9!
    p = p * r + 2.48015873015873e-5; // 1/8!
    p = p * r + 0.0001984126984126984; // 1/7!
    p = p * r + 0.001388888888888889; // 1/6!
    p = p * r + 0.008333333333333333; // 1/5!
    p = p * r + 0.041666666666666664; // 1/4!
    p = p * r + 0.16666666666666666; // 1/3!
    p = p * r + 0.5; // 1/2!
    p = p * r + 1.0; // 1/1!
    p = p * r + 1.0; // 1/0!
    let skaliert = if k == 1024 {
        // 2^1024 ist kein Double — die Skala in zwei Schritten anlegen
        // (Verdopplung ist exakt), damit der obergrenze-nahe Bereich
        // überhaupt berechenbar bleibt. Näher als eine Ulp an der
        // Absage-Kante kann der wahre Wert über den größten Double
        // wachsen — dann ist +unendlich die ehrliche Antwort.
        (p * zwei_hoch(1023)) * 2.0
    } else {
        p * zwei_hoch(k)
    };
    Ok(skaliert)
}

/// Deterministischer Sinus — [`sinus_kosinus`]s erste Komponente.
pub fn sinus(x: f64) -> Result<f64, String> {
    Ok(sinus_kosinus(x)?.0)
}

/// Deterministischer Kosinus — [`sinus_kosinus`]s zweite Komponente.
pub fn kosinus(x: f64) -> Result<f64, String> {
    Ok(sinus_kosinus(x)?.1)
}

// ── Das Phillips-Spektrum — der Energievorrat des Meers ──────────────

/// Referenz-Erdbeschleunigung (m/s²) — kürzestes exaktes Literal, die
/// Grundformel des Seegangs rechnet damit, nicht mit Bibliotheks-Laune.
pub const ERDBESCHLEUNIGUNG: f64 = 9.81;

/// Wellengrundlänge l aus Windgeschwindigkeit V (m/s): l = V²/g. Sie
/// sagt, wie lange die stärksten Wellen eines Seegangs sind — Sturm
/// macht lange Berge, Bise macht Kamm.
pub fn grundlaenge(v: f64) -> Result<f64, String> {
    if v.is_finite() && v > 0.0 {
        Ok(v * v / ERDBESCHLEUNIGUNG)
    } else {
        Err("Windgeschwindigkeit muss endlich und > 0 sein".into())
    }
}

/// Phillips-Energie P(k) eines Wellenvektors (kx, kz) (Phillips 1957,
/// die für Wellenbäder übliche Grundform):
///
/// `P = amp · |k̂·ŵ|² · exp(−1/(k·l)²) / k⁴`
///
/// Die Windrichtung (wx, wz) entscheidet über den Richtungsfaktor:
/// quer zum Wind steht keine See. Der Zerfall [`exponentiell`] ist
/// platformfest, der Rest sind Grundrechenarten — Plattformgleichheit
/// per Bauart, wie beim Sinus. `l` ist die [`grundlaenge`], `amp` die
/// Seegangsstärke (die *Signifikante* wächst mit ihrer Wurzel).
pub fn phillips(kx: f64, kz: f64, wx: f64, wz: f64, l: f64, amp: f64) -> Result<f64, String> {
    if !(kx.is_finite()
        && kz.is_finite()
        && wx.is_finite()
        && wz.is_finite()
        && l.is_finite()
        && amp.is_finite())
    {
        return Err("Phillips: nicht endliche Eingabe".into());
    }
    if l <= 0.0 {
        return Err("Phillips: Grundlaenge l muss > 0 sein".into());
    }
    if amp < 0.0 {
        return Err("Phillips: Staerke amp darf nicht negativ sein".into());
    }
    let k2 = kx * kx + kz * kz;
    // Die mittlere Wasserlinie (k ≈ 0) trägt keine Wellenenergie.
    if k2 <= 1e-12 {
        return Ok(0.0);
    }
    let wind2 = wx * wx + wz * wz;
    let richtung = if wind2 > 0.0 {
        let punkt = kx * wx + kz * wz;
        punkt * punkt / (k2 * wind2)
    } else {
        1.0 // Windstille-Richtung: redlich isotrop statt Zahlenspiel
    };
    let zerfall = exponentiell(-1.0 / (k2 * l * l))?;
    Ok(amp * richtung * zerfall / (k2 * k2))
}

/// Mittenamplitude h₀ eines Spektralmodus aus seiner Energie:
/// `h₀ = sqrt(2 · P · dkx · dkz)` — die Fläche des Spektralzellchens
/// geht ein, damit die Summe der Quadrate die Varianz des Seegangs
/// ergibt (Signifikante Wellenhöhe Hs = 4·sqrt(Varianz)).
pub fn modus_amplitude(energie: f64, flaeche: f64) -> Result<f64, String> {
    if energie.is_finite() && flaeche.is_finite() && energie >= 0.0 && flaeche >= 0.0 {
        Ok((2.0 * energie * flaeche).sqrt())
    } else {
        Err("Amplitude: negative oder nicht endliche Energie".into())
    }
}

/// Würfelfeste Zufallsphase in [0, 2π): Murmur-artige Mischung über
/// (samen, spalte, zeile), auf 52 Bits maskiert, mal τ. Deterministisch
/// wie die PCG-Würfel: ewig passiv, derselbe Same, dieselbe See — auf
/// jeder Maschine bitgleich, weil nur ganze Zahlen und eine Zweierpotenz
/// dividieren.
pub fn wuerfel_phase(samen: u64, spalte: usize, zeile: usize) -> f64 {
    let mut h = samen.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0xbf58_476d_1ce4_e5b9;
    let i = (spalte as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f) ^ (zeile as u64);
    h = h.wrapping_add(i).wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0x62a9_d9ed_7997_05f5);
    h ^= h >> 29;
    let anteil = (h >> 12) as f64 * (1.0 / (1u64 << 52) as f64);
    anteil * std::f64::consts::TAU
}

// ── Die deterministische FFT — des Meeres Stimmenmischer ─────────────

/// Iterative Radix-2-Cooley-Tukey-FFT auf zwei `f64`-Feldern (Real-/
/// Imaginärteil), Länge Zweierpotenz. Twiddle-Faktoren entstehen aus
/// der eigenen Polynom-Trigonometrie — kein Bibliothekszugriff, keine
/// Systemlaune. Die Reihenfolge der Schmetterlings-Rechnungen ist
/// fest: derselbe Ein gang, dieselbe Ausgabe, auf jeder Maschine
/// bitgleich. Rückwärts = Vorwärts mit konjugierten Imaginärteilen
/// und exakter 1/n-Teilung (Zweierpotenz teilt verlustfrei).
///
/// Das ist der CPU-Referenzkern der Paritäts-Doktrin: Die GPU-Kette
/// (spätere Scheibe) muss ihm in Toleranz gefallen.
pub fn fft_1d(re: &mut [f64], im: &mut [f64], rueckwaerts: bool) -> Result<(), String> {
    let n = re.len();
    if n != im.len() {
        return Err("FFT: Real- und Imaginärteil verschieden lang".into());
    }
    if n == 0 || n & n.saturating_sub(1) != 0 {
        return Err("FFT: Länge muss eine Zweierpotenz >= 1 sein".into());
    }
    if re.iter().chain(im.iter()).any(|w| !w.is_finite()) {
        return Err("FFT: nicht endliche Eingabe".into());
    }
    if rueckwaerts {
        for w in im.iter_mut() {
            *w = -*w;
        }
    }
    // Bit-Umkehrpermutation — klassische Zweier-Schieberei.
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    // Stufenweise Schmetterlinge; je Stufe ein Twiddle-Vorrat aus
    // eigener Kosinus-/Sinus-Kurve (Winkel -2πk/m).
    let mut m = 2usize;
    while m <= n {
        let halb = m / 2;
        let mut w_cos = Vec::with_capacity(halb);
        let mut w_sin = Vec::with_capacity(halb);
        for k in 0..halb {
            let (s, c) = sinus_kosinus(-2.0 * std::f64::consts::PI * k as f64 / m as f64)?;
            w_cos.push(c);
            w_sin.push(s);
        }
        let mut i = 0usize;
        while i < n {
            for k in 0..halb {
                let a = i + k;
                let b = a + halb;
                let xr = re[b] * w_cos[k] - im[b] * w_sin[k];
                let xi = re[b] * w_sin[k] + im[b] * w_cos[k];
                re[b] = re[a] - xr;
                im[b] = im[a] - xi;
                re[a] += xr;
                im[a] += xi;
            }
            i += m;
        }
        m *= 2;
    }
    if rueckwaerts {
        let teil = 1.0 / n as f64;
        for (r, i) in re.iter_mut().zip(im.iter_mut()) {
            *r *= teil;
            *i = -*i * teil;
        }
    }
    Ok(())
}

// ── Die Spektralkachel — aus Energie wird Wasser ─────────────────────

/// Baeckt ein periodisches N×N-Höhenfeld aus dem Phillips-Spektrum
/// (Tessendorf 2001 in Hausmanier): Für jeden Wellenvektor k trägt
/// die Hälfte jedes ±-Paares eine Amplitude A = sqrt(2·P(k)·dk²)
/// ([`modus_amplitude`]) mit würfelfester Phase [`wuerfel_phase`];
/// die Gegenprobe heißt Hermitesch-Symmetrie — die Rücktransformation
/// muss reines reelles Wasser liefern, sonst war die Konstruktion
/// krumm. Zeitentwicklung über die Dispersion ω(k) = sqrt(g·|k|)
/// (Tiefwasser), als Phasendrehung — nur Grundrechenarten, sqrt und
/// die eigene Trigonometrie, also platformfest per Bauart.
///
/// Konvention: Raster x_n = n·L/N, Wellenzahlen 2πi/L, Tile kachelt
/// nahtlos (Periode L). Die mittlere Wasserlinie (k = 0) ist fest 0 —
/// das Meer hebt sich nicht weg. Selbstständige Nyquist-Ränder
/// (−k ≡ k) bekommen rechte Anteile A·cos(φ), damit die Summe
/// sauber reell bleibt.
/// Die fertige Blattherrichtung (Kasten-5a-Schnitt): das hermitesche
/// Paar (re, im) und die Wellenzahl-Schrittweite dk.
type Blattspektrum = (Vec<f64>, Vec<f64>, f64);

/// Die eine Blattherrichtung (Kasten-5a-Schnitt): alle Wächter und der
/// Moduslauf, Zug für Zug wie zur 4a-Zeit. Liefert das hermitesche
/// Paar (re, im) und die Wellenzahl-Schrittweite dk; `None` meldet die
/// ruhige See (Staerke 0) — kein Spektrum, kein Seegang.
fn spektrum_bauen(
    kanten: usize,
    laenge: f64,
    wind_x: f64,
    wind_z: f64,
    staerke: f64,
    samen: u64,
    zeit: f64,
) -> Result<Option<Blattspektrum>, String> {
    if kanten < 2 || kanten & kanten.saturating_sub(1) != 0 {
        return Err("Kachel: Kantenlaenge muss Zweierpotenz >= 2 sein".into());
    }
    if !(laenge.is_finite() && laenge > 0.0 && zeit.is_finite()) {
        return Err("Kachel: Fliesenlaenge/Zeit nicht endlich oder Laenge <= 0".into());
    }
    if !(wind_x.is_finite() && wind_z.is_finite()) {
        return Err("Kachel: Wind nicht endlich".into());
    }
    if !(staerke.is_finite() && staerke >= 0.0) {
        return Err("Kachel: Staerke nicht endlich oder negativ".into());
    }
    let wind_v = (wind_x * wind_x + wind_z * wind_z).sqrt();
    if wind_v <= 0.0 {
        return Err("Kachel: ohne Wind kein Seegang".into());
    }
    let n = kanten;
    if staerke == 0.0 {
        return Ok(None);
    }
    let l_welle = grundlaenge(wind_v)?;
    let pi2 = 2.0 * std::f64::consts::PI;
    let dk = pi2 / laenge;
    let zelle = dk * dk;
    let halbe = n / 2;
    let mut fr = vec![0.0f64; n * n];
    let mut fi = vec![0.0f64; n * n];
    for a in 0..n {
        // Residue in gefaltete Wellenzahlzahlen: (n/2, n] -> (-n/2, 0].
        let ka = if a > halbe {
            a as f64 - n as f64
        } else {
            a as f64
        };
        for b in 0..n {
            let kb = if b > halbe {
                b as f64 - n as f64
            } else {
                b as f64
            };
            if a == 0 && b == 0 {
                continue; // mittlere Wasserlinie traegt nichts
            }
            let pa = (n - a) % n;
            let pb = (n - b) % n;
            // Jedes ±-Paar genau einmal: an dem mit dem kleineren
            // Speicherplatz, der Partner wird konjugiert gesetzt.
            if pa * n + pb < a * n + b {
                continue;
            }
            let kx = ka * dk;
            let kz = kb * dk;
            let energie = phillips(kx, kz, wind_x, wind_z, l_welle, staerke)?;
            let amplitude = modus_amplitude(energie, zelle)?;
            if amplitude == 0.0 {
                continue;
            }
            let phi = wuerfel_phase(samen, a, b);
            let betrag = (kx * kx + kz * kz).sqrt();
            let omega = (ERDBESCHLEUNIGUNG * betrag).sqrt();
            let phi_t = phi - omega * zeit;
            let (cos_t, sin_t) = sinus_kosinus(phi_t)?;
            if pa == a && pb == b {
                // Selbstgaenger (Nyquist-Rand, -k = +k): eine reisende
                // Rotation waere nur mit imaginraem Anteil ehrlich —
                // die Moduslaeufe bleiben statisch mit der Wuerfelphase
                // (dokumentierte Vereinfachung; bei Kacheln ab 64
                // Kanten ihr Anteil klein). Die Varianz des Feldes
                // bleibt so zeitlich exakt erhalten.
                let (cos_p, _) = sinus_kosinus(phi)?;
                fr[a * n + b] = amplitude * cos_p;
            } else {
                let (hr, hi) = (0.5 * amplitude * cos_t, 0.5 * amplitude * sin_t);
                fr[a * n + b] = hr;
                fi[a * n + b] = hi;
                fr[pa * n + pb] = hr;
                fi[pa * n + pb] = -hi;
            }
        }
    }
    Ok(Some((fr, fi, dk)))
}

/// Rückwärts-FFT 2D: Zeilen, dann Spalten; h = N² · ifft2(F). Die
/// Hermitesche Gegenprobe bleibt die ehrliche Konstruktionswache.
/// (Kasten-5a-Schnitt: aus `spektral_kachel` herausgezogen — Höhe und
/// Verschiebung laufen durch GENAU diese Transformation.)
fn rueckwaerts_2d(mut fr: Vec<f64>, fi: &mut [f64], n: usize) -> Result<Vec<f64>, String> {
    for a in 0..n {
        let von = a * n;
        let bis = von + n;
        fft_1d(&mut fr[von..bis], &mut fi[von..bis], true)?;
    }
    let mut spalte_r = vec![0.0f64; n];
    let mut spalte_i = vec![0.0f64; n];
    for b in 0..n {
        for (z, (sr, si)) in spalte_r.iter_mut().zip(spalte_i.iter_mut()).enumerate() {
            *sr = fr[z * n + b];
            *si = fi[z * n + b];
        }
        fft_1d(&mut spalte_r, &mut spalte_i, true)?;
        for z in 0..n {
            fr[z * n + b] = spalte_r[z];
            fi[z * n + b] = spalte_i[z];
        }
    }
    let skalierung = (n * n) as f64;
    for w in fr.iter_mut() {
        *w *= skalierung;
    }
    // Ehrliche Hermitesche Gegenprobe: wer Imaginaeres zuruecklaesst,
    // hat die Symmetrie verbockt — das ist ein Konstruktionsfehler.
    let meter = fr.iter().fold(0.0f64, |m, w| {
        let b = if w.is_sign_negative() { -*w } else { *w };
        if b > m {
            b
        } else {
            m
        }
    });
    let schranke = meter * 1e-6 + 1e-12;
    if fi.iter().any(|w| {
        let b = if w.is_sign_negative() { -*w } else { *w };
        b > schranke
    }) {
        return Err("Kachel: Hermitesche Symmetrie gebrochen".into());
    }
    Ok(fr)
}

/// Die Höhenkachel (Kiste 4a): Spektrum bauen und zurücktransformieren —
/// die Zwei-Schritt-Zerlegung des Kastens 5a ist bitgleich zum alten
/// Einzellauf (die Goldstempel der 4a/4b-Tests beweisen es).
pub fn spektral_kachel(
    kanten: usize,
    laenge: f64,
    wind_x: f64,
    wind_z: f64,
    staerke: f64,
    samen: u64,
    zeit: f64,
) -> Result<Vec<f64>, String> {
    let Some((fr, mut fi, _dk)) =
        spektrum_bauen(kanten, laenge, wind_x, wind_z, staerke, samen, zeit)?
    else {
        return Ok(vec![0.0; kanten * kanten]);
    };
    rueckwaerts_2d(fr, &mut fi, kanten)
}

// ── Normalen, Seegang-MAss und Sturm-Parameter ───────────────────────

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

use crate::pcg::hex16;

/// Bit-treuer FNV-1a ueber ein f64-Feld — derselbe Stempelgang wie in
/// den Goldstempel-Tests: was die Tuer meldet, ist was die Funktion
/// backte (Paritaet: gebacken == gesampelt).
pub(crate) fn stempel(werte: &[f64]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for w in werte {
        for b in w.to_bits().to_le_bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// Aus einem periodischen N×N-Höhenfeld (eine [`spektral_kachel`]) die
/// Oberflächen-Normalen: y-oben, central differenziert mit Wicklung —
/// konsistent mit der Kachelperiode — und mit Haus-`sqrt` normiert.
/// Die Rückgabe ist 3·N² lang (nx, ny, nz verzahnt), jeder Vektor
/// endlich und einheitslang; ein flaches Feld liefert exakt (0, 1, 0).
pub fn wellen_normalen(hohen: &[f64], kanten: usize, laenge: f64) -> Result<Vec<f64>, String> {
    if kanten < 2 || kanten & kanten.saturating_sub(1) != 0 {
        return Err("Normalen: Kantenlaenge muss Zweierpotenz >= 2 sein".into());
    }
    if !(laenge.is_finite() && laenge > 0.0) {
        return Err("Normalen: Fliesenlaenge nicht endlich oder <= 0".into());
    }
    if hohen.len() != kanten * kanten {
        return Err(format!(
            "Normalen: {} Hohen passen nicht zur {}x{}-Kachel",
            hohen.len(),
            kanten,
            kanten
        ));
    }
    if hohen.iter().any(|w| !w.is_finite()) {
        return Err("Normalen: nicht endliche Hohen".into());
    }
    let masche = laenge / kanten as f64;
    let nenner = 2.0 * masche;
    let mut out = Vec::with_capacity(3 * hohen.len());
    for z in 0..kanten {
        for x in 0..kanten {
            let west = hohen[z * kanten + (x + kanten - 1) % kanten];
            let ost = hohen[z * kanten + (x + 1) % kanten];
            let nord = hohen[((z + kanten - 1) % kanten) * kanten + x];
            let sued = hohen[((z + 1) % kanten) * kanten + x];
            let dh_dx = (ost - west) / nenner;
            let dh_dz = (sued - nord) / nenner;
            if !(dh_dx.is_finite() && dh_dz.is_finite()) {
                return Err(
                    "Normalen: Differenzen uebersteigen den Double-Bereich — Feld zu extrem".into(),
                );
            }
            // (-dh/dx, 1, -dh/dz) normiert; die y-Komponente ist nie 0,
            // die Wurzel steht immer ueber 1 — keine lauernde Division.
            let betrag = (dh_dx * dh_dx + 1.0 + dh_dz * dh_dz).sqrt();
            out.push(-dh_dx / betrag);
            out.push(1.0 / betrag);
            out.push(-dh_dz / betrag);
        }
    }
    Ok(out)
}

/// Signifikante Wellenhohe Hs aus einem Höhenfeld: viermal die
/// Standardabweichung (die seemaennische Definition). Der Mittelwert
/// wird redlich abgezogen — beim Spektralfeld ist er ≈ 0, ein
/// authentes Feld darf aber driften.
pub fn wellen_hs(hohen: &[f64]) -> Result<f64, String> {
    let n = hohen.len();
    if n < 2 {
        return Err("Hs: mindestens zwei Hohen noetig".into());
    }
    if hohen.iter().any(|w| !w.is_finite()) {
        return Err("Hs: nicht endliche Hohen".into());
    }
    let mitte = hohen.iter().sum::<f64>() / n as f64;
    let streuung: f64 = hohen.iter().map(|w| (w - mitte) * (w - mitte)).sum::<f64>() / n as f64;
    Ok(4.0 * streuung.sqrt())
}

/// Sturm-Parameter-Set (M14-Plan: „Sturm als Parametersatz mit Hs"):
/// aus der Ziel-Wellenhohe wird die Phillips-Staerke — weil die
/// Kachelhoehen mit der Wurzel der Staerke skalieren (Ziegel-5-Test),
/// faellt dafuer kein Suchlauf an, es ist ein Closed-Form:
/// staerke = (ziel/hs1)², mit hs1 der am selben Samen bei Staerke 1
/// gemessenen signifikanten Wellenhohe. Gemeldet wird die Hs des
/// zweiten Backs — nachgemessen, nicht vorgerechnet.
pub fn sturm_setzung(
    ziel_hs: f64,
    wind_x: f64,
    wind_z: f64,
    kanten: usize,
    laenge: f64,
    samen: u64,
) -> Result<Value, String> {
    if !(ziel_hs.is_finite() && ziel_hs >= 0.0) {
        return Err("Sturm: Ziel-Hs nicht endlich oder negativ".into());
    }
    let wind_v = (wind_x * wind_x + wind_z * wind_z).sqrt();
    let grund = grundlaenge(wind_v)?;
    if ziel_hs == 0.0 {
        return Ok(json!({
            "staerke": 0.0,
            "hs_ziel": 0.0,
            "hs_gemessen": 0.0,
            "grundlaenge": grund,
        }));
    }
    let eichung = spektral_kachel(kanten, laenge, wind_x, wind_z, 1.0, samen, 0.0)?;
    let hs_eins = wellen_hs(&eichung)?;
    if !hs_eins.is_finite() {
        return Err("Sturm: Eichung bei Staerke 1 liefert keinen Seegang".into());
    }
    // M18 Kiste 1: Windstille-Nahe — bei winziger Windenergie unterläuft
    // die Eichung der Staerke-1-Kachel zu glatt (hs_eins == 0). Dort ist
    // der Seegang bereits Null, und die Ziel-Hs des ruhigen Windes ist
    // es auch: ehrliche Stille melden statt die Wetter-Bruecke ueber die
    // ruhige Stunde zu brechen. Jeder frueher gelungene Fall laeuft
    // unangetastet weiter (Pin-sicher).
    if hs_eins <= 0.0 {
        return Ok(json!({
            "staerke": 0.0,
            "hs_ziel": ziel_hs,
            "hs_gemessen": 0.0,
            "grundlaenge": grund,
        }));
    }
    let verhaeltnis = ziel_hs / hs_eins;
    let staerke = verhaeltnis * verhaeltnis;
    if !staerke.is_finite() {
        return Err("Sturm: Ziel-Hs uebersteigt den berechenbaren Bereich".into());
    }
    let feld = spektral_kachel(kanten, laenge, wind_x, wind_z, staerke, samen, 0.0)?;
    let hs = wellen_hs(&feld)?;
    Ok(json!({
        "staerke": staerke,
        "hs_ziel": ziel_hs,
        "hs_gemessen": hs,
        "grundlaenge": grund,
    }))
}

// ── Scrollendes Abtasten: die Kachel erreicht die Welt ────────────────
//
// Die Roadmap verlangt das „scrolling spectral patch around the
// camera". Dieses Meer ist periodisch — die Kachel muss also nicht
// neu gelegt werden, der Weltkoordinat-Abtaster wandert über sie
// hinweg: Verschiebung mit dem Wind (Schub in Flichtung), dazu die
// Zeitentwicklung, die schon im Back steckt. Zwei Zusagen:
//
// * **Gitterparity.** Die Texel sitzen auf ganzzahligen Maschen, und
//   die bilineare Mischung steht in `mix`-Form — auf dem Gitter ist
//   der Mischer-Faktor exakt 0, der Abtaster liefert das gebackene
//   Bitwort zurück. Gebacken == gesampelt, ohne Toleranz.
// * **Spiegelbarkeit.** Dieselben Schritte in f32 (der Upload aufs
//   Gerät verengt ohnehin auf f32) ergeben den Abtaster, den der
//   Compute-Kernel Wort für Wort spiegelt — das Parity-Tor prüft
//   gegen diesen, wie es die Wolken-Hash- und Clipmap-Tore halten.

// ── Kiste 5a: Brecher und Schaum ─────────────────────────────────────
//
// Die Roadmap nennt die Quelle der Weißen Hauben beim Namen: die Spur des
// Verschiebungs-Jacobians. Tessendorfs Verschiebungsfeld ist dieselbe
// Spektralflaeche, vor der Ruecktransformation mit -i·k̂ gedreht —
// eine Blattherrichtung, zwei Seiten ( Hoehe hier, Schaum dort ).
// Die Selbstgaenger-Modi (Nyquist-Ecken) tragen zur Verschiebung nichts
// bei: ihre Hoehe ist bereits als statisch dokumentiert, und eine
// Verschiebung waere dort nicht hermitesch treu darstellbar.

/// Verschiebungsfelder des Blattes (Tessendorf): D~(k) = −i·k̂·h~(k)
/// auf DEMSELBEN Spektrum wie die Höhe; danach dieselbe Rückwärts-FFT.
/// Auf den Nyquist-Ecken bleibt das Feld Null (ihre Höhe ist statisch
/// dokumentiert), auf den Nyquist-Linien (Index == n/2) die Achsen-
/// Komponente der Linie: ihr Vorzeichen ist dort nicht entscheidbar,
/// sonst bricht die hermitesche Symmetrie (dokumentierte Vereinfachung).
pub fn verschiebung_felder(
    kanten: usize,
    laenge: f64,
    wind_x: f64,
    wind_z: f64,
    staerke: f64,
    samen: u64,
    zeit: f64,
) -> Result<(Vec<f64>, Vec<f64>), String> {
    let n = kanten;
    let Some((fr, fi, dk)) = spektrum_bauen(kanten, laenge, wind_x, wind_z, staerke, samen, zeit)?
    else {
        return Ok((vec![0.0; n * n], vec![0.0; n * n]));
    };
    let halbe = n / 2;
    let mut dx_r = vec![0.0f64; n * n];
    let mut dx_i = vec![0.0f64; n * n];
    let mut dz_r = vec![0.0f64; n * n];
    let mut dz_i = vec![0.0f64; n * n];
    for a in 0..n {
        let ka = if a > halbe {
            a as f64 - n as f64
        } else {
            a as f64
        };
        for b in 0..n {
            let idx = a * n + b;
            if fr[idx] == 0.0 && fi[idx] == 0.0 {
                continue;
            }
            let kb = if b > halbe {
                b as f64 - n as f64
            } else {
                b as f64
            };
            let (pa, pb) = ((n - a) % n, (n - b) % n);
            if pa == a && pb == b {
                continue; // Selbstgaenger: dokumentierte Nullstelle
            }
            let kx = ka * dk;
            let kz = kb * dk;
            let betrag = (kx * kx + kz * kz).sqrt();
            let (hx, hi) = (fr[idx], fi[idx]);
            // −i·(hx + i·hi) = hi − i·hx, skaliert mit der k̂-Komponente.
            // Auf der Nyquist-Linie (Index == n/2) ist das Vorzeichen
            // der Achse nicht entscheidbar — ihre Komponente bleibt 0,
            // sonst bricht die hermitesche Symmetrie (dokumentierte
            // Vereinfachung, wie bei den Nyquist-Ecken der Höhe).
            let cx = if a == halbe { 0.0 } else { kx / betrag };
            let cz = if b == halbe { 0.0 } else { kz / betrag };
            dx_r[idx] = cx * hi;
            dx_i[idx] = -cx * hx;
            dz_r[idx] = cz * hi;
            dz_i[idx] = -cz * hx;
        }
    }
    let dx = rueckwaerts_2d(dx_r, &mut dx_i, n)?;
    let dz = rueckwaerts_2d(dz_r, &mut dz_i, n)?;
    Ok((dx, dz))
}

/// Schaumfeld und Jacobian-Grenzen in einem Zug: J =
/// (1+∂dx/∂x)·(1+∂dz/∂z) − ∂dx/∂z·∂dz/∂x; wo J unter die Schwelle
/// fällt, wirft die Oberfläche Kämme zusammen — Weiße Hauben bis zur
/// Falte (J ≤ 0) mit der Stärke 1. Gewickelte zentrale Differenzen wie
/// in `wellen_normalen` — dieselbe Blattmathematik, kein neuer Pfad.
fn schaum_und_grenzen(
    dx: &[f64],
    dz: &[f64],
    kanten: usize,
    laenge: f64,
    schwelle: f64,
) -> Result<(Vec<f64>, f64, f64), String> {
    if kanten < 2 || kanten & kanten.saturating_sub(1) != 0 {
        return Err("Schaum: Kantenlaenge muss Zweierpotenz >= 2 sein".into());
    }
    if !(laenge.is_finite() && laenge > 0.0) {
        return Err("Schaum: Fliesenlaenge nicht endlich oder <= 0".into());
    }
    if dx.len() != kanten * kanten || dz.len() != kanten * kanten {
        return Err(format!(
            "Schaum: Feldgroessen passen nicht zur {}x{}-Kachel",
            kanten, kanten
        ));
    }
    if dx.iter().chain(dz.iter()).any(|w| !w.is_finite()) {
        return Err("Schaum: nicht endliche Verschiebungen".into());
    }
    if !(schwelle.is_finite() && schwelle > 0.0) {
        return Err("Schaum: Schwelle nicht endlich oder <= 0".into());
    }
    let masche = laenge / kanten as f64;
    let nenner = 2.0 * masche;
    let mut schaum = Vec::with_capacity(kanten * kanten);
    let mut j_min = f64::INFINITY;
    let mut j_max = f64::NEG_INFINITY;
    for z in 0..kanten {
        for x in 0..kanten {
            let li = (x + kanten - 1) % kanten;
            let ri = (x + 1) % kanten;
            let ob = (z + kanten - 1) % kanten;
            let un = (z + 1) % kanten;
            let ddx_dx = (dx[z * kanten + ri] - dx[z * kanten + li]) / nenner;
            let ddx_dz = (dx[un * kanten + x] - dx[ob * kanten + x]) / nenner;
            let ddz_dx = (dz[z * kanten + ri] - dz[z * kanten + li]) / nenner;
            let ddz_dz = (dz[un * kanten + x] - dz[ob * kanten + x]) / nenner;
            let j = (1.0 + ddx_dx) * (1.0 + ddz_dz) - ddx_dz * ddz_dx;
            if j < j_min {
                j_min = j;
            }
            if j > j_max {
                j_max = j;
            }
            let s = if j >= schwelle {
                0.0
            } else {
                let w = (schwelle - j) / schwelle;
                if w > 1.0 {
                    1.0
                } else {
                    w
                }
            };
            schaum.push(s);
        }
    }
    Ok((schaum, j_min, j_max))
}

/// Nur das Schaumfeld (Werte 0..=1) aus den Verschiebungsfeldern.
pub fn schaum_feld(
    dx: &[f64],
    dz: &[f64],
    kanten: usize,
    laenge: f64,
    schwelle: f64,
) -> Result<Vec<f64>, String> {
    Ok(schaum_und_grenzen(dx, dz, kanten, laenge, schwelle)?.0)
}

/// Der Brecher-Kern: Verschiebungen, Schaumdecke, Jacobian-Grenzen und
/// Stempel — ein Backvorgang, alles Weitere liest davon.
pub struct BrecherKern {
    pub dx: Vec<f64>,
    pub dz: Vec<f64>,
    pub schaum: Vec<f64>,
    pub j_min: f64,
    pub j_max: f64,
    pub schaum_max: f64,
    pub stempel: u64,
}

#[allow(clippy::too_many_arguments)]
pub fn brecher_kern(
    kanten: usize,
    laenge: f64,
    wind_x: f64,
    wind_z: f64,
    staerke: f64,
    samen: u64,
    zeit: f64,
    schwelle: f64,
) -> Result<BrecherKern, String> {
    let (dx, dz) = verschiebung_felder(kanten, laenge, wind_x, wind_z, staerke, samen, zeit)?;
    let (schaum, j_min, j_max) = schaum_und_grenzen(&dx, &dz, kanten, laenge, schwelle)?;
    let schaum_max = schaum
        .iter()
        .fold(0.0f64, |m, w| if *w > m { *w } else { m });
    let stempel = stempel(&schaum);
    Ok(BrecherKern {
        dx,
        dz,
        schaum,
        j_min,
        j_max,
        schaum_max,
        stempel,
    })
}

/// Der Schaum-Abtaster (f32): delegiert an `re_render::ocean` — der
/// Allein-Wohnort des Blattmusters, hier nur die Editortür-Seite.
pub fn schaum_abtasten_f32(
    feld: &[f32],
    kanten: usize,
    laenge: f32,
    verschieb_x: f32,
    verschieb_z: f32,
    x: f32,
    z: f32,
) -> Result<f32, String> {
    re_render::ocean::schaum_abtasten(feld, kanten, laenge, verschieb_x, verschieb_z, x, z)
}

/// Das Schaumnetz: Dreiecke genau über den Maschen, deren Schaum in
/// einer der vier Ecken die Netzschwelle erreicht — Vorbild Flussband
/// aus Kiste 1: eigene Geometrie, eigenes Material, kein Shader-Touch.
/// Scheitel sind die See-Scheitel um `versatz` Meter gehoben.
pub struct SchaumNetz {
    pub positionen: Vec<[f64; 3]>,
    pub normalen: Vec<[f64; 3]>,
    pub index: Vec<u32>,
    pub stempel_schaum: u64,
}

pub fn schaum_netz(
    see: &SeeFlaeche,
    schaum: &[f64],
    kanten: usize,
    schwelle_netz: f64,
    versatz: f64,
) -> Result<SchaumNetz, String> {
    if kanten < 2 || kanten & kanten.saturating_sub(1) != 0 {
        return Err("Schaumnetz: Kantenlaenge muss Zweierpotenz >= 2 sein".into());
    }
    if schaum.len() != kanten * kanten {
        return Err(format!(
            "Schaumnetz: {} Schaumwerte passen nicht zur {}x{}-Kachel",
            schaum.len(),
            kanten,
            kanten
        ));
    }
    if see.positionen.len() != kanten * kanten || see.normalen.len() != kanten * kanten {
        return Err("Schaumnetz: See-Netz passt nicht zur Kachel".into());
    }
    if !(schwelle_netz.is_finite() && (0.0..=1.0).contains(&schwelle_netz)) {
        return Err("Schaumnetz: Netzschwelle muss zwischen 0 und 1 liegen".into());
    }
    if !versatz.is_finite() {
        return Err("Schaumnetz: Versatz nicht endlich".into());
    }
    // Ecken sammeln, Maschen verdrahten — Gitterordnung, keine Wicklung
    // (das Netz endet an der Kachelkante, Muster meeresflaeche).
    let nutzt = |x: usize, z: usize| {
        schaum[z * kanten + x] >= schwelle_netz
            || schaum[z * kanten + x + 1] >= schwelle_netz
            || schaum[(z + 1) * kanten + x] >= schwelle_netz
            || schaum[(z + 1) * kanten + x + 1] >= schwelle_netz
    };
    let mut nutzt_ecke = vec![false; kanten * kanten];
    for z in 0..kanten - 1 {
        for x in 0..kanten - 1 {
            if nutzt(x, z) {
                nutzt_ecke[z * kanten + x] = true;
                nutzt_ecke[z * kanten + x + 1] = true;
                nutzt_ecke[(z + 1) * kanten + x] = true;
                nutzt_ecke[(z + 1) * kanten + x + 1] = true;
            }
        }
    }
    let mut umkarte = vec![u32::MAX; kanten * kanten];
    let mut positionen = Vec::new();
    let mut normalen = Vec::new();
    for i in 0..kanten * kanten {
        if nutzt_ecke[i] {
            umkarte[i] = positionen.len() as u32;
            let mut p = see.positionen[i];
            p[1] += versatz;
            positionen.push(p);
            normalen.push(see.normalen[i]);
        }
    }
    let mut index = Vec::new();
    for z in 0..kanten - 1 {
        for x in 0..kanten - 1 {
            if !nutzt(x, z) {
                continue;
            }
            let a = umkarte[z * kanten + x];
            let b = umkarte[z * kanten + x + 1];
            let c = umkarte[(z + 1) * kanten + x];
            let d = umkarte[(z + 1) * kanten + x + 1];
            // Drehung wie beim See-Netz: die Oberseite (y+) zeigt nach oben.
            index.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    let stempel_schaum = stempel(schaum);
    Ok(SchaumNetz {
        positionen,
        normalen,
        index,
        stempel_schaum,
    })
}

/// Betrabere Obergrenze für Weltkoordinaten der Abtastung — jenseits
/// von 1e6 m verliert das Raster an Sinn (und die Phillips-Periode).
pub(crate) const POS_MAX: f64 = 1_000_000.0;

/// Schub-Kappe (m/s): die Oberfläche darf nicht schneller driften als
/// der Wind es erlauben kann — ehrliche Absage statt Wackelkandidat.
const SCHUB_MAX: f64 = 60.0;

/// Zweifache lineare Mischung in `mix`-Form — exakt dieselbe
/// Ausdrucksform, die der WGSL-Kern schreibt. Auf dem Gitter (a == 0)
/// liefert sie den linken Wert bit-treu zurück.
fn mischen(x: f64, y: f64, a: f64) -> f64 {
    x * (1.0 - a) + y * a
}

/// Schiebevektor des Blattes: Schub (m/s) die Zeit lang in Windrichtung.
pub(crate) fn schiebung(
    wind_x: f64,
    wind_z: f64,
    schub: f64,
    zeit: f64,
) -> Result<(f64, f64), String> {
    if !(schub.is_finite() && (0.0..=SCHUB_MAX).contains(&schub)) {
        return Err(format!("Schub muss zwischen 0 und {SCHUB_MAX} m/s liegen"));
    }
    if !(zeit.is_finite() && zeit.abs() <= 30.0 * 86_400.0) {
        return Err("Zeit ausserhalb von 30 Tagen".into());
    }
    if schub == 0.0 || zeit == 0.0 {
        return Ok((0.0, 0.0));
    }
    if !(wind_x.is_finite() && wind_z.is_finite()) {
        return Err("Wind nicht endlich".into());
    }
    let betrag = (wind_x * wind_x + wind_z * wind_z).sqrt();
    if betrag <= 0.0 {
        return Err("Schub in Windrichtung braucht Wind — Windstille schiebt nichts".into());
    }
    let f = schub * zeit / betrag;
    Ok((wind_x * f, wind_z * f))
}

/// Prüfgemeinschaft beider Abtaster: Parameter und Feld auf Hub und
/// Breite; gibt (Maschenzahl, Skalierung, Schiebevektor) zurück.
fn abtast_ruestzeug(
    hohen: &[f64],
    kanten: usize,
    laenge: f64,
    s_x: f64,
    s_z: f64,
) -> Result<f64, String> {
    if kanten < 2 || kanten & kanten.saturating_sub(1) != 0 {
        return Err("Abtaster: Kantenlaenge muss Zweierpotenz >= 2 sein".into());
    }
    if !(laenge.is_finite() && laenge > 0.0) {
        return Err("Abtaster: Fliesenlaenge nicht endlich oder <= 0".into());
    }
    if hohen.len() != kanten * kanten {
        return Err(format!(
            "Abtaster: {} Hohen passen nicht zur {}x{}-Kachel",
            hohen.len(),
            kanten,
            kanten
        ));
    }
    if hohen.iter().any(|w| !w.is_finite()) {
        return Err("Abtaster: nicht endliche Hohen".into());
    }
    if !(s_x.is_finite() && s_z.is_finite()) {
        return Err("Abtaster: Schiebevektor nicht endlich".into());
    }
    Ok(kanten as f64 / laenge)
}

/// Die Höhenader der See an der Weltstelle (x, z) zur Zeit, f64-Pfad:
/// Blatt um `schiebung` wandernd, bilinear gewickelt abgetastet. Die
/// Masche liegt bei ganzzahligen Vielfachen der Gitterweite (und bei
/// Masche + Schiebevektor), dort ist das Ergebnis bitgleich dem
/// Backwert — die Paritaetzaegel pruefen genau das.
pub fn see_abtasten(
    hohen: &[f64],
    kanten: usize,
    laenge: f64,
    verschieb_x: f64,
    verschieb_z: f64,
    x: f64,
    z: f64,
) -> Result<f64, String> {
    let skalen = abtast_ruestzeug(hohen, kanten, laenge, verschieb_x, verschieb_z)?;
    if !(x.is_finite() && z.is_finite() && x.abs() <= POS_MAX && z.abs() <= POS_MAX) {
        return Err(format!("Abtaster: Weltstelle jenseits von {POS_MAX} m"));
    }
    let u = (x - verschieb_x) * skalen;
    let w = (z - verschieb_z) * skalen;
    let i0 = u.floor();
    let j0 = w.floor();
    let fx = u - i0;
    let fz = w - j0;
    let n = kanten as i64;
    let ix0 = ((i0 as i64 % n) + n) % n;
    let iz0 = ((j0 as i64 % n) + n) % n;
    let ix1 = (ix0 + 1) % n;
    let iz1 = (iz0 + 1) % n;
    let h00 = hohen[(iz0 * n) as usize + ix0 as usize];
    let h10 = hohen[(iz0 * n) as usize + ix1 as usize];
    let h01 = hohen[(iz1 * n) as usize + ix0 as usize];
    let h11 = hohen[(iz1 * n) as usize + ix1 as usize];
    Ok(mischen(mischen(h00, h10, fx), mischen(h01, h11, fx), fz))
}

/// Der f32-Spiegel des Abtasters — delegiert an `re_render::ocean`, den
/// Allein-Wohnort dieses Kernels: Compute-Kern (`re_wgpu::MeerGpu`) und
/// Editortür spiegeln damit denselben Code, Divergenz ist ausgeschlossen
/// statt nur verhandelt. Auf dem Gitter (Faktor 0) ist die mix-Form die
/// Identität — Gitter-Parität ohne Toleranz.
pub fn see_abtasten_f32(
    hohen: &[f32],
    kanten: usize,
    laenge: f32,
    verschieb_x: f32,
    verschieb_z: f32,
    x: f32,
    z: f32,
) -> Result<f32, String> {
    re_render::ocean::abtasten(hohen, kanten, laenge, verschieb_x, verschieb_z, x, z)
}

// ── Das Oberflaechen-Netz: der Weg ins gestreamte Bild ───────────────

/// Die fertige See-Oberflaeche als Dreiecksn Netz: ein voller
/// Kachelzyklus (kanten² Gitterpunkte, `laenge` Meter Periode) um den
/// Weltursprung, Hoehen **bitgleich dem Backfeld** (Gitterparity: die
/// Netzpunkte sitzen exakt auf dem Gitter), Normalen aus
/// [`wellen_normalen`]. Was die Tuer `meer.flaeche` meldet und was
/// der Viewport unter `--meer` zeichnet, entspringt derselben
/// Funktion — Bild und Beweis tragen dasselbe Netz.
pub struct SeeFlaeche {
    /// Weltkoordinaten der Gitterpunkte (x, hoehe, z), zeilenmajor.
    pub positionen: Vec<[f64; 3]>,
    /// Einheitsnormalen, verzahnt wie die Positionen.
    pub normalen: Vec<[f64; 3]>,
    /// Dreiecke als Indexliste (2 pro Masche, drehungsaufwaerts).
    pub index: Vec<u32>,
    /// FNV-Stempel des Hoehenfeldes — identisch zum Kachel-Stempel.
    pub stempel_feld: u64,
    /// FNV-Stempel der Normalen — identisch zum Normalen-Stempel.
    pub stempel_normalen: u64,
    pub min: f64,
    pub max: f64,
}

/// Backt das Netz: Kachel Ruecktransformation, Normalen, Gitterpunkte
/// um den Ursprung zentriert. Deterministisch wie das Backfeld
/// selbst — gleicher Same, gleiche See, gleiches Netz.
pub fn meeresflaeche(
    kanten: usize,
    laenge: f64,
    wind_x: f64,
    wind_z: f64,
    staerke: f64,
    samen: u64,
    zeit: f64,
) -> Result<SeeFlaeche, String> {
    let feld = spektral_kachel(kanten, laenge, wind_x, wind_z, staerke, samen, zeit)?;
    let normalen = wellen_normalen(&feld, kanten, laenge)?;
    let masche = laenge / kanten as f64;
    let halb = laenge / 2.0;
    let mut positionen = Vec::with_capacity(kanten * kanten);
    for z in 0..kanten {
        for x in 0..kanten {
            positionen.push([
                x as f64 * masche - halb,
                feld[z * kanten + x],
                z as f64 * masche - halb,
            ]);
        }
    }
    let mut index = Vec::with_capacity(6 * (kanten - 1) * (kanten - 1));
    for z in 0..kanten - 1 {
        for x in 0..kanten - 1 {
            let a = (z * kanten + x) as u32;
            let b = a + 1;
            let c = a + kanten as u32;
            let d = c + 1;
            // Drehung so, dass die Oberseite (y+) zeigt: (a,c,b), (b,c,d).
            index.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    let normalen: Vec<[f64; 3]> = normalen.chunks(3).map(|n| [n[0], n[1], n[2]]).collect();
    let min = feld.iter().copied().fold(f64::INFINITY, f64::min);
    let max = feld.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    // Stempel vor dem Umzug rechnen — sie stammen aus demselben Netz.
    let stempel_feld = stempel(&feld);
    let stempel_normalen = stempel(&normalen.iter().flatten().copied().collect::<Vec<f64>>());
    Ok(SeeFlaeche {
        positionen,
        normalen,
        index,
        stempel_feld,
        stempel_normalen,
        min,
        max,
    })
}

// ── Die Tueren: das Meer wird adressierbar ───────────────────────────

/// Parameter-Lesebecher fuer die See-Tueren — ueberall dieselben
/// Grenzen, damit Maus und Agentin durch dieselbe Tuere gehen.
fn kanten_aus(args: &Value, vorgabe: usize) -> Result<usize, String> {
    let k = match args.get("kanten") {
        None => vorgabe as u64,
        Some(v) => v
            .as_u64()
            .ok_or("Parameter 'kanten' muss eine ganze Zahl sein")?,
    };
    if !(2..=64).contains(&k) || k & k.saturating_sub(1) != 0 {
        return Err("Parameter 'kanten' muss Zweierpotenz zwischen 2 und 64 sein".into());
    }
    Ok(k as usize)
}

fn laenge_aus(args: &Value) -> Result<f64, String> {
    let l = match args.get("laenge") {
        None => 200.0,
        Some(v) => v.as_f64().ok_or("Parameter 'laenge' keine Zahl")?,
    };
    if !(l.is_finite() && (1.0..=10_000.0).contains(&l)) {
        return Err("Parameter 'laenge' muss zwischen 1 und 10000 Metern liegen".into());
    }
    Ok(l)
}

fn wind_aus(args: &Value) -> Result<(f64, f64), String> {
    let wx = match args.get("wind_x") {
        None => 10.0,
        Some(v) => v.as_f64().ok_or("Parameter 'wind_x' keine Zahl")?,
    };
    let wz = match args.get("wind_z") {
        None => 0.0,
        Some(v) => v.as_f64().ok_or("Parameter 'wind_z' keine Zahl")?,
    };
    if !(wx.is_finite() && wz.is_finite()) {
        return Err("Wind nicht endlich".into());
    }
    let v = (wx * wx + wz * wz).sqrt();
    if v <= 0.0 {
        return Err("Ohne Wind kein Seegang — Ziel-Hs 0 ist als Sturm-Wert erlaubt".into());
    }
    if v > 75.0 {
        return Err("Wind ueber 75 m/s — da hoert die Phillips-Naeherung auf, ehrlich".into());
    }
    Ok((wx, wz))
}

fn samen_aus(args: &Value) -> Result<u64, String> {
    match args.get("samen") {
        None => Ok(0x5ea1),
        Some(v) => {
            if let Some(z) = v.as_u64() {
                return Ok(z);
            }
            if let Some(t) = v.as_str() {
                let kern = t.trim().trim_start_matches("0x").trim_start_matches("0X");
                return u64::from_str_radix(kern, 16)
                    .map_err(|_| "Parameter 'samen' keine Zahl und kein Hextext".to_string());
            }
            Err("Parameter 'samen' keine Zahl und kein Text".into())
        }
    }
}

fn feld_aus(args: &Value, feldname: &str, kanten: usize) -> Result<Vec<f64>, String> {
    let liste = args
        .get(feldname)
        .and_then(|v| v.as_array())
        .ok_or(format!(
            "Parameter '{feldname}' fehlt (flache Liste von Zahlen)"
        ))?;
    if liste.len() > 4096 {
        return Err(format!(
            "Parameter '{feldname}' uebersteigt 4096 Werte (Kappengrenze 64x64)"
        ));
    }
    let werte: Result<Vec<f64>, String> = liste
        .iter()
        .map(|w| w.as_f64().ok_or(format!("'{feldname}' traegt keine Zahl")))
        .collect();
    let werte = werte?;
    if werte.len() != kanten * kanten {
        return Err(format!(
            "Parameter '{feldname}': {} Werte passen nicht zur {}x{}-Kachel",
            werte.len(),
            kanten,
            kanten
        ));
    }
    Ok(werte)
}

/// Der Deskriptor der See-Stufe: alle Türen unter `meer.`.
pub fn meer_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-meer".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "meer.".into(),
        summary: "Deterministischer FFT-Seegang: Phillips-Spektrum auf eigener \
                  Polynom-Trigonometrie, periodische Hoehenkacheln ueber \
                  Ruecktransformation, Oberflaechen-Normalen, signifikante \
                  Wellenhohe Hs, Sturm-Parameter (Ziel-Hs -> Phillips-Staerke) \
                  und scrollendes Abtasten der Kachel in Weltkoordinaten \
                  — gleicher Same, gleiche See, auf jeder Maschine bitgleich"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `meer.*`-Werkzeuge ueber die
/// Naht. Reine Rechnungen ohne eigenen Zustand — der Seegrund sitzt
/// (noch) nicht im Dokument, jede Tür backt frisch und gleich.
pub struct MeerPlugin {
    desc: PluginDescriptor,
}

impl MeerPlugin {
    pub fn new() -> Self {
        Self {
            desc: meer_descriptor(),
        }
    }
}

impl Default for MeerPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for MeerPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_meer_tools(&mut seam);
        crate::flachwasser::register_flachwasser_tools(&mut seam);
        crate::wetter::register_wetter_tools(&mut seam);
        // Kiste UE11: das Meer bekommt eine eigene Fläche — eine
        // Werkbank, die alle See-Türen über dieselben Türen bedient,
        // die auch die Agentin nutzt. Nichts ist default-sichtbar:
        // die Fläche holt sich ihren Platz über `editor.panels.sicht`.
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "meer".into(),
                title: "Meer".into(),
                capabilities: vec![
                    "meer.kachel".into(),
                    "meer.truebung".into(),
                    "meer.walze".into(),
                    "meer.wetterkarte".into(),
                    "meer.flachwasser".into(),
                ],
                default_visible: false,
            },
        )?;
        Ok(())
    }
}

/// Haengt die See-Werkzeuge an die Naht — reine Funktionen, kein
/// eigener Zustand, alle Grenzen identisch zur Bibliothek.
pub fn register_meer_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "meer.kachel",
            "Eine periodische See-Kachel als Hoehenfeld backen: 'kanten' (Zweierpotenz 2..=64, Vorgabe 32), 'laenge' (Meter 1..=10000, Vorgabe 200), 'wind_x'/'wind_z' (m/s, Vorgabe 10/0, Betrag bis 75), 'staerke' (Phillips-Staerke 0..=100, Vorgabe 1), 'samen' (Zahl oder Hextext, Vorgabe 0x5ea1), optional 'zeit' (Sekunden, Vorgabe 0) und 'mit_hohen' (liefert das flache Feld zeilenweise mit) — meldet Stempel (FNV-1a ueber die Hoehenbits), Hs, Minimum und Maximum; gleicher Same, gleiche See, bitgleich auf jeder Maschine",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "wind_x": { "typ": "number" },
                "wind_z": { "typ": "number" },
                "staerke": { "typ": "number" },
                "samen": {},
                "zeit": { "typ": "number" },
                "mit_hohen": { "typ": "boolean" }
            } }),
        ),
        |args| {
            let kanten = kanten_aus(&args, 32)?;
            let laenge = laenge_aus(&args)?;
            let (wx, wz) = wind_aus(&args)?;
            let staerke = match args.get("staerke") {
                None => 1.0,
                Some(v) => v.as_f64().ok_or("Parameter 'staerke' keine Zahl")?,
            };
            if !(staerke.is_finite() && (0.0..=100.0).contains(&staerke)) {
                return Err("Parameter 'staerke' muss zwischen 0 und 100 liegen".into());
            }
            let samen = samen_aus(&args)?;
            let zeit = match args.get("zeit") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'zeit' keine Zahl")?,
            };
            if !(zeit.is_finite() && zeit.abs() <= 30.0 * 86_400.0) {
                return Err("Parameter 'zeit' ausserhalb von 30 Tagen".into());
            }
            let feld = spektral_kachel(kanten, laenge, wx, wz, staerke, samen, zeit)?;
            let min = feld.iter().copied().fold(f64::INFINITY, f64::min);
            let max = feld.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let mut antwort = json!({
                "kanten": kanten,
                "laenge": laenge,
                "staerke": staerke,
                "samen": hex16(samen),
                "zeit": zeit,
                "stempel": hex16(stempel(&feld)),
                "hs": wellen_hs(&feld)?,
                "min": min,
                "max": max,
            });
            if args.get("mit_hohen").and_then(|v| v.as_bool()).unwrap_or(false) {
                antwort["hoehen"] = json!(feld);
            }
            Ok(antwort)
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.normalen",
            "Normalen aus einem mitgebrachten Hoehenfeld: 'kanten' (Zweierpotenz 2..=64, Vorgabe 32), 'laenge' (Meter, Vorgabe 200), 'hoehen' (kanten² Zahlen, zeilenweise, hoechstens 4096 Werte) und optional 'mit_normalen' (liefert nx,ny,nz verzahnt mit) — central differenziert mit Wicklung, y-oben, normiert; meldet Stempel, Anzahl und die groesste Neigung",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "hoehen": {},
                "mit_normalen": { "typ": "boolean" }
            } }),
        ),
        |args| {
            let kanten = kanten_aus(&args, 32)?;
            let laenge = laenge_aus(&args)?;
            let hoehen = feld_aus(&args, "hoehen", kanten)?;
            let normalen = wellen_normalen(&hoehen, kanten, laenge)?;
            let neigung = normalen
                .chunks(3)
                .map(|n| (n[0] * n[0] + n[2] * n[2]).sqrt() / n[1])
                .fold(0.0f64, f64::max);
            let mut antwort = json!({
                "kanten": kanten,
                "stempel": hex16(stempel(&normalen)),
                "anzahl": kanten * kanten,
                "max_neigung": neigung,
            });
            if args
                .get("mit_normalen")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                antwort["normalen"] = json!(normalen);
            }
            Ok(antwort)
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.hs",
            "Die signifikante Wellenhohe eines Hoehenfeldes messen: 'hoehen' ( Liste von Zahlen, hoechstens 4096 Werte) — viermal die Standardabweichung um den gemittelten Wert; meldet Hs und den Mittelwert",
            json!({ "typ": "object", "felder": { "hoehen": {} } }),
        ),
        |args| {
            let liste = args
                .get("hoehen")
                .and_then(|v| v.as_array())
                .ok_or("Parameter 'hoehen' fehlt (Liste von Zahlen)")?;
            if liste.is_empty() || liste.len() > 4096 {
                return Err("Parameter 'hoehen': mindestens 2, hoechstens 4096 Werte".into());
            }
            let werte: Result<Vec<f64>, String> = liste
                .iter()
                .map(|w| w.as_f64().ok_or("'hoehen' traegt keine Zahl".to_string()))
                .collect();
            let werte = werte?;
            let hs = wellen_hs(&werte)?;
            let mitte = werte.iter().sum::<f64>() / werte.len() as f64;
            Ok(json!({ "hs": hs, "mittelwert": mitte, "anzahl": werte.len() }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.sturm",
            "Den Sturm-Parameter-Satz loesen: zielgebend ist die signifikante Wellenhohe — 'ziel_hs' (Meter, 0..=20, Pflicht; 0 = flache Pfuetze), dazu 'wind_x'/'wind_z' (Vorgabe 10/0), 'kanten' (Eichkachel, Vorgabe 32), 'laenge' (Vorgabe 200), 'samen' (Vorgabe 0x5ea1) — meldet die geforderte Phillips-'staerke' (Closed-Form ueber diesqrt-Skalierung der Kachel) und die nach dem zweiten Back nachgemessene 'hs_gemessen' samt Grundlaenge",
            json!({ "typ": "object", "felder": {
                "ziel_hs": { "typ": "number" },
                "wind_x": { "typ": "number" },
                "wind_z": { "typ": "number" },
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "samen": {}
            } }),
        ),
        |args| {
            let ziel = args
                .get("ziel_hs")
                .and_then(|v| v.as_f64())
                .ok_or("Parameter 'ziel_hs' (Meter) fehlt")?;
            if !(ziel.is_finite() && (0.0..=20.0).contains(&ziel)) {
                return Err("Parameter 'ziel_hs' muss zwischen 0 und 20 Metern liegen".into());
            }
            let (wx, wz) = wind_aus(&args)?;
            let kanten = kanten_aus(&args, 32)?;
            let laenge = laenge_aus(&args)?;
            let samen = samen_aus(&args)?;
            sturm_setzung(ziel, wx, wz, kanten, laenge, samen)
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.strom",
            "Die See an einer Weltstelle abtasten — das scrollende Spektralblatt: backt die Kachel ('kanten' Zweierpotenz 2..=64 Vorgabe 32, 'laenge' Meter Vorgabe 200, 'wind_x'/'wind_z' Vorgabe 10/0, 'staerke' 0..=100 Vorgabe 1, 'samen', 'zeit' Sekunden Vorgabe 0) und wandert ueber sie hinweg: 'schub' (m/s 0..=60, Vorgabe 0) schiebt das Blatt in Windrichtung, 'x'/'z' (Meter, Betrag bis 1e6) sind die Weltstelle; meldet die Hohe als 'hoehe' (f64-Pfad) und 'hoehe_f32' (Spiegel des Compute-Kerns), Schiebevektor, Gitterweite und Kachelstempel — auf dem Gitter (Weltstelle = Masche + Verschiebung) bitgleich dem Backwert: gebacken == gesampelt",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "wind_x": { "typ": "number" },
                "wind_z": { "typ": "number" },
                "staerke": { "typ": "number" },
                "samen": {},
                "zeit": { "typ": "number" },
                "schub": { "typ": "number" },
                "x": { "typ": "number" },
                "z": { "typ": "number" }
            } }),
        ),
        |args| {
            let kanten = kanten_aus(&args, 32)?;
            let laenge = laenge_aus(&args)?;
            let (wx, wz) = wind_aus(&args)?;
            let staerke = match args.get("staerke") {
                None => 1.0,
                Some(v) => v.as_f64().ok_or("Parameter 'staerke' keine Zahl")?,
            };
            if !(staerke.is_finite() && (0.0..=100.0).contains(&staerke)) {
                return Err("Parameter 'staerke' muss zwischen 0 und 100 liegen".into());
            }
            let samen = samen_aus(&args)?;
            let zeit = match args.get("zeit") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'zeit' keine Zahl")?,
            };
            let schub = match args.get("schub") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'schub' keine Zahl")?,
            };
            let (s_x, s_z) = schiebung(wx, wz, schub, zeit)?;
            let x = match args.get("x") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'x' keine Zahl")?,
            };
            let z = match args.get("z") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'z' keine Zahl")?,
            };
            if !(x.is_finite() && z.is_finite() && x.abs() <= POS_MAX && z.abs() <= POS_MAX) {
                return Err(format!("Parameter 'x'/'z' jenseits von {POS_MAX} Metern"));
            }
            let feld = spektral_kachel(kanten, laenge, wx, wz, staerke, samen, zeit)?;
            let hoehe = see_abtasten(&feld, kanten, laenge, s_x, s_z, x, z)?;
            let f32_feld: Vec<f32> = feld.iter().map(|w| *w as f32).collect();
            let hoehe_f32 = see_abtasten_f32(
                &f32_feld,
                kanten,
                laenge as f32,
                s_x as f32,
                s_z as f32,
                x as f32,
                z as f32,
            )?;
            Ok(json!({
                "kanten": kanten,
                "laenge": laenge,
                "zeit": zeit,
                "schub": schub,
                "verschiebung_x": s_x,
                "verschiebung_z": s_z,
                "gitterweite": laenge / kanten as f64,
                "x": x,
                "z": z,
                "hoehe": hoehe,
                "hoehe_f32": hoehe_f32 as f64,
                "kachel_stempel": hex16(stempel(&feld)),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.flaeche",
            "Die See-Oberflaeche als fertiges Netz backen — derselbe Weg, den der Viewport unter `--meer` geht: 'kanten' (Zweierpotenz 2..=64, Vorgabe 32), 'laenge' (Meter Vorgabe 200), 'wind_x'/'wind_z' (Vorgabe 10/0), 'staerke' (0..=100 Vorgabe 1), 'samen' (Vorgabe 0x5ea1), 'zeit' (Sekunden Vorgabe 0) und optional 'mit_netz' (liefert Positionen und Normalen als flache Listen mit) — meldet Scheitel- und Dreieckszahlen, Feld- und Normalenstempel (bitgleich zu `meer.kachel` und `meer.normalen` bei selben Parametern: Gitterparity) sowie Minimum und Maximum der Hoehen",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "wind_x": { "typ": "number" },
                "wind_z": { "typ": "number" },
                "staerke": { "typ": "number" },
                "samen": {},
                "zeit": { "typ": "number" },
                "mit_netz": { "typ": "boolean" }
            } }),
        ),
        |args| {
            let kanten = kanten_aus(&args, 32)?;
            let laenge = laenge_aus(&args)?;
            let (wx, wz) = wind_aus(&args)?;
            let staerke = match args.get("staerke") {
                None => 1.0,
                Some(v) => v.as_f64().ok_or("Parameter 'staerke' keine Zahl")?,
            };
            if !(staerke.is_finite() && (0.0..=100.0).contains(&staerke)) {
                return Err("Parameter 'staerke' muss zwischen 0 und 100 liegen".into());
            }
            let samen = samen_aus(&args)?;
            let zeit = match args.get("zeit") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'zeit' keine Zahl")?,
            };
            if !(zeit.is_finite() && zeit.abs() <= 30.0 * 86_400.0) {
                return Err("Parameter 'zeit' ausserhalb von 30 Tagen".into());
            }
            let fl = meeresflaeche(kanten, laenge, wx, wz, staerke, samen, zeit)?;
            let dreiecke = fl.index.len() / 3;
            let mut antwort = json!({
                "kanten": kanten,
                "laenge": laenge,
                "scheitel": fl.positionen.len(),
                "dreiecke": dreiecke,
                "feld_stempel": hex16(fl.stempel_feld),
                "normalen_stempel": hex16(fl.stempel_normalen),
                "min": fl.min,
                "max": fl.max,
            });
            if args.get("mit_netz").and_then(|v| v.as_bool()).unwrap_or(false) {
                antwort["positionen"] = json!(fl.positionen.iter().flatten().copied().collect::<Vec<f64>>());
                antwort["normalen"] = json!(fl.normalen.iter().flatten().copied().collect::<Vec<f64>>());
            }
            Ok(antwort)
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.brecher",
            "Das Brecherfeld der See backen — Tessendorfs Verschiebungsfelder auf DEMSELBEN Spektrum wie `meer.kachel` (ein Blatt, zwei Seiten: Hoehe hier, Weiße Hauben dort): 'kanten' (Zweierpotenz 2..=64, Vorgabe 32), 'laenge' (Meter, Vorgabe 200), 'wind_x'/'wind_z' (Vorgabe 10/0), 'staerke' (0..=100, Vorgabe 1), 'samen' (Vorgabe 0x5ea1), 'zeit' (Sekunden, Vorgabe 0) wie bei `meer.kachel`, dazu 'schwelle' (positive Jacobian-Schwelle, Vorgabe 0.3); meldet den Hoehenstempel (bitgleich `meer.kachel` bei selben Werten), Schaumstempel und Schaummaximum, die Jacobian-Grenzen (faellt er unter die Schwelle, wirft die Welle Kämme zusammen — bis zur Falte J <= 0 mit Staerke 1) und den Schaum in der Blatthaelfte",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "wind_x": { "typ": "number" },
                "wind_z": { "typ": "number" },
                "staerke": { "typ": "number" },
                "samen": {},
                "zeit": { "typ": "number" },
                "schwelle": { "typ": "number" }
            } }),
        ),
        |args| {
            let kanten = kanten_aus(&args, 32)?;
            let laenge = laenge_aus(&args)?;
            let (wx, wz) = wind_aus(&args)?;
            let staerke = match args.get("staerke") {
                None => 1.0,
                Some(v) => v.as_f64().ok_or("Parameter 'staerke' keine Zahl")?,
            };
            if !(staerke.is_finite() && (0.0..=100.0).contains(&staerke)) {
                return Err("Parameter 'staerke' muss zwischen 0 und 100 liegen".into());
            }
            let samen = samen_aus(&args)?;
            let zeit = match args.get("zeit") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'zeit' keine Zahl")?,
            };
            if !(zeit.is_finite() && zeit.abs() <= 30.0 * 86_400.0) {
                return Err("Parameter 'zeit' ausserhalb von 30 Tagen".into());
            }
            let schwelle = match args.get("schwelle") {
                None => 0.3,
                Some(v) => v.as_f64().ok_or("Parameter 'schwelle' keine Zahl")?,
            };
            if !(schwelle.is_finite() && schwelle > 0.0 && schwelle <= 10.0) {
                return Err("Parameter 'schwelle' muss zwischen 0 und 10 liegen".into());
            }
            let kern = brecher_kern(kanten, laenge, wx, wz, staerke, samen, zeit, schwelle)?;
            let feld = spektral_kachel(kanten, laenge, wx, wz, staerke, samen, zeit)?;
            let mitte = kernen_mitte(&kern.schaum, kanten);
            Ok(json!({
                "kanten": kanten,
                "laenge": laenge,
                "zeit": zeit,
                "schwelle": schwelle,
                "feld_stempel": hex16(stempel(&feld)),
                "schaum_stempel": hex16(kern.stempel),
                "schaum_max": kern.schaum_max,
                "mitte_schaum": mitte,
                "j_min": kern.j_min,
                "j_max": kern.j_max,
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.schaum",
            "Den Schaum an einer Weltstelle abtasten — dasselbe scrollende Blatt wie `meer.strom`, die andere Seite: backt das Schaumfeld ('kanten'/'laenge'/'wind_x'/'wind_z'/'staerke'/'samen'/'zeit' wie bei `meer.brecher`, 'schwelle' Vorgabe 0.3) und schiebt es mit 'schub' (m/s, Vorgabe 0) in Windrichtung; 'x'/'z' (Meter, Betrag bis 1e6) sind die Weltstelle; meldet 'schaum_f32' (Spiegel des Compute-Kerns, Geruest fuer das Geraet), 'auf_gitter' (Weltstelle = Masche + Verschiebung: dann ist der Wert bitgleich dem gebackenen Blatt) und den Blattstempel (bitgleich `meer.brecher` bei selben Werten)",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "wind_x": { "typ": "number" },
                "wind_z": { "typ": "number" },
                "staerke": { "typ": "number" },
                "samen": {},
                "zeit": { "typ": "number" },
                "schwelle": { "typ": "number" },
                "schub": { "typ": "number" },
                "x": { "typ": "number" },
                "z": { "typ": "number" }
            } }),
        ),
        |args| {
            let kanten = kanten_aus(&args, 32)?;
            let laenge = laenge_aus(&args)?;
            let (wx, wz) = wind_aus(&args)?;
            let staerke = match args.get("staerke") {
                None => 1.0,
                Some(v) => v.as_f64().ok_or("Parameter 'staerke' keine Zahl")?,
            };
            if !(staerke.is_finite() && (0.0..=100.0).contains(&staerke)) {
                return Err("Parameter 'staerke' muss zwischen 0 und 100 liegen".into());
            }
            let samen = samen_aus(&args)?;
            let zeit = match args.get("zeit") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'zeit' keine Zahl")?,
            };
            let schwelle = match args.get("schwelle") {
                None => 0.3,
                Some(v) => v.as_f64().ok_or("Parameter 'schwelle' keine Zahl")?,
            };
            if !(schwelle.is_finite() && schwelle > 0.0 && schwelle <= 10.0) {
                return Err("Parameter 'schwelle' muss zwischen 0 und 10 liegen".into());
            }
            let schub = match args.get("schub") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'schub' keine Zahl")?,
            };
            let (s_x, s_z) = schiebung(wx, wz, schub, zeit)?;
            let x = match args.get("x") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'x' keine Zahl")?,
            };
            let z = match args.get("z") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'z' keine Zahl")?,
            };
            if !(x.is_finite() && z.is_finite() && x.abs() <= POS_MAX && z.abs() <= POS_MAX) {
                return Err(format!("Parameter 'x'/'z' jenseits von {POS_MAX} Metern"));
            }
            let (dx, dz) = verschiebung_felder(kanten, laenge, wx, wz, staerke, samen, zeit)?;
            let schaum = schaum_feld(&dx, &dz, kanten, laenge, schwelle)?;
            let f32_feld: Vec<f32> = schaum.iter().map(|w| *w as f32).collect();
            let schaum_f32 = schaum_abtasten_f32(
                &f32_feld,
                kanten,
                laenge as f32,
                s_x as f32,
                s_z as f32,
                x as f32,
                z as f32,
            )?;
            // Gitternachweis: Weltstelle == Masche + Verschiebung? Dann
            // liefert der Abtaster den Backwert bit-treu (Mischung a == 0).
            let skalen = kanten as f64 / laenge;
            let auf_gitter = {
                let u = (x - s_x) * skalen;
                let w = (z - s_z) * skalen;
                u.fract() == 0.0 && w.fract() == 0.0
            };
            Ok(json!({
                "kanten": kanten,
                "laenge": laenge,
                "zeit": zeit,
                "schub": schub,
                "schwelle": schwelle,
                "verschiebung_x": s_x,
                "verschiebung_z": s_z,
                "gitterweite": laenge / kanten as f64,
                "x": x,
                "z": z,
                "schaum_f32": schaum_f32 as f64,
                "auf_gitter": auf_gitter,
                "blatt_stempel": hex16(stempel(&schaum)),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.schaumnetz",
            "Den Schaum als eigenes Netz backen — Dreiecke ueber den Maschen, deren Schaum in einer der vier Ecken die Netzschwelle 'schwelle_netz' (0..=1, Vorgabe 0.5) erreicht, Scheitel um 'versatz' Meter ueber der See (Vorgabe 0.02): Parameter wie `meer.brecher` (inklusive 'schwelle'); meldet Scheitel- und Dreieckszahlen und den Schaumstempel (bitgleich `meer.brecher` bei selben Werten) — Muster Flussband: eigene Geometrie, eigenes Material, kein Shader-Touch",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "wind_x": { "typ": "number" },
                "wind_z": { "typ": "number" },
                "staerke": { "typ": "number" },
                "samen": {},
                "zeit": { "typ": "number" },
                "schwelle": { "typ": "number" },
                "schwelle_netz": { "typ": "number" },
                "versatz": { "typ": "number" }
            } }),
        ),
        |args| {
            let kanten = kanten_aus(&args, 32)?;
            let laenge = laenge_aus(&args)?;
            let (wx, wz) = wind_aus(&args)?;
            let staerke = match args.get("staerke") {
                None => 1.0,
                Some(v) => v.as_f64().ok_or("Parameter 'staerke' keine Zahl")?,
            };
            if !(staerke.is_finite() && (0.0..=100.0).contains(&staerke)) {
                return Err("Parameter 'staerke' muss zwischen 0 und 100 liegen".into());
            }
            let samen = samen_aus(&args)?;
            let zeit = match args.get("zeit") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'zeit' keine Zahl")?,
            };
            if !(zeit.is_finite() && zeit.abs() <= 30.0 * 86_400.0) {
                return Err("Parameter 'zeit' ausserhalb von 30 Tagen".into());
            }
            let schwelle = match args.get("schwelle") {
                None => 0.3,
                Some(v) => v.as_f64().ok_or("Parameter 'schwelle' keine Zahl")?,
            };
            if !(schwelle.is_finite() && schwelle > 0.0 && schwelle <= 10.0) {
                return Err("Parameter 'schwelle' muss zwischen 0 und 10 liegen".into());
            }
            let schwelle_netz = match args.get("schwelle_netz") {
                None => 0.5,
                Some(v) => v.as_f64().ok_or("Parameter 'schwelle_netz' keine Zahl")?,
            };
            let versatz = match args.get("versatz") {
                None => 0.02,
                Some(v) => v.as_f64().ok_or("Parameter 'versatz' keine Zahl")?,
            };
            let kern = brecher_kern(kanten, laenge, wx, wz, staerke, samen, zeit, schwelle)?;
            let see = meeresflaeche(kanten, laenge, wx, wz, staerke, samen, zeit)?;
            let netz = schaum_netz(&see, &kern.schaum, kanten, schwelle_netz, versatz)?;
            Ok(json!({
                "kanten": kanten,
                "laenge": laenge,
                "zeit": zeit,
                "schwelle": schwelle,
                "schwelle_netz": schwelle_netz,
                "versatz": versatz,
                "scheitel": netz.positionen.len(),
                "dreiecke": netz.index.len() / 3,
                "schaum_stempel": hex16(kern.stempel),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.brechung",
            "Den Brechungs-Abtaster des Unterwassermotes (M25 Kiste 1): 'normale' [x,y,z] mit y als Lot (Pflicht — dieselbe Normale, die `meer.normalen` meldet), 'tiefe' (Wasserhoehe ueber dem Grund in Metern, Pflicht, 0..=10000) und 'cos' (Kosinus des Blickwinkels gegen das Lot, 0.02..=1, Vorgabe 1); optional 'optik' {rot, gruen, blau, truebung} (Extinktion 1/m und Klarheit 0..=1, Vorgabe klare Kueste). Meldet 'versatz' [x,z] in Metern (um den sampelt der Zuschauer das Zusatz-Bild der Szene OHNE Wasser — Schirm-Raum-Parallaxe), 'fresnel' (Anteil der Spiegelung) und 'durchlaessigkeit' [r,g,b] (Tiefen-Fade, Rot stirbt zuerst). Mit 'grund' und 'spiegelung' (je [r,g,b]) liefert die Tuer die fertige 'farbe': gedimmter Grund unter fresnel-gemischter Spiegelung — der ganze Durchgang durch eine opt-in-Tuer, der Viewport bleibt unangetastet",
            json!({ "typ": "object", "felder": {
                "normale": {},
                "tiefe": { "typ": "number" },
                "cos": { "typ": "number" },
                "optik": {},
                "grund": {},
                "spiegelung": {}
            } }),
        ),
        |args| {
            let vektor_aus = |name: &str| -> Result<[f64; 3], String> {
                let liste = args
                    .get(name)
                    .and_then(|v| v.as_array())
                    .ok_or(format!("Parameter '{name}' (Liste aus drei Zahlen) fehlt"))?;
                if liste.len() != 3 {
                    return Err(format!("Parameter '{name}' braucht genau drei Zahlen"));
                }
                let mut a = [0.0f64; 3];
                for (ziel, wert) in a.iter_mut().zip(liste) {
                    *ziel = wert
                        .as_f64()
                        .filter(|w| w.is_finite())
                        .ok_or(format!("Parameter '{name}' enthaelt keine endliche Zahl"))?;
                }
                Ok(a)
            };
            let normale = vektor_aus("normale")?;
            let tiefe = args
                .get("tiefe")
                .and_then(|v| v.as_f64())
                .ok_or("Parameter 'tiefe' (Meter) fehlt")?;
            let cos = match args.get("cos") {
                None => 1.0,
                Some(v) => v.as_f64().ok_or("Parameter 'cos' keine Zahl")?,
            };
            let mut optik = re_render::brechung::BrechungOptik::default();
            if let Some(o) = args.get("optik") {
                let obj = o
                    .as_object()
                    .ok_or("Parameter 'optik' ist kein Objekt")?;
                for (key, ziel) in [
                    ("rot", &mut optik.rot),
                    ("gruen", &mut optik.gruen),
                    ("blau", &mut optik.blau),
                    ("truebung", &mut optik.truebung),
                ] {
                    if let Some(w) = obj.get(key) {
                        *ziel = w
                            .as_f64()
                            .filter(|w| w.is_finite())
                            .ok_or(format!("Parameter 'optik.{key}' keine endliche Zahl"))?
                            as f32;
                    }
                }
            }
            let b = re_render::brechung::brechung(
                [normale[0] as f32, normale[1] as f32, normale[2] as f32],
                tiefe as f32,
                cos as f32,
                &optik,
            )?;
            let antwort = json!({
                "versatz": [b.versatz.0 as f64, b.versatz.1 as f64],
                "fresnel": b.fresnel as f64,
                "durchlaessigkeit": [
                    b.durchlaessigkeit[0] as f64,
                    b.durchlaessigkeit[1] as f64,
                    b.durchlaessigkeit[2] as f64,
                ],
                "wert_stempel": hex16(stempel(&[
                    b.versatz.0 as f64,
                    b.versatz.1 as f64,
                    b.fresnel as f64,
                    b.durchlaessigkeit[0] as f64,
                    b.durchlaessigkeit[1] as f64,
                    b.durchlaessigkeit[2] as f64,
                ])),
            });
            if args.get("grund").is_none() && args.get("spiegelung").is_none() {
                return Ok(antwort);
            }
            let grund = vektor_aus("grund")?;
            let spiegelung = vektor_aus("spiegelung")?;
            let a = b.fresnel as f64;
            let farbe: Vec<f64> = grund
                .iter()
                .zip(b.durchlaessigkeit.iter())
                .zip(spiegelung.iter())
                .map(|((g, d), s)| {
                    let x = *g * (*d as f64);
                    x * (1.0 - a) + *s * a
                })
                .collect();
            let mut v = antwort.as_object().unwrap().clone();
            v.insert("farbe".into(), json!(farbe));
            Ok(Value::Object(v))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.kaustik",
            "Das Sonnenmuster auf dem Grund (M25 Kiste 2, erster Schlag — ehrliche Echtzeit-Naeherung, kein getracktes Licht): backt das Spektralblatt wie `meer.strom` ('kanten' Zweierpotenz 2..=64 Vorgabe 32, 'laenge' Meter Vorgabe 200, 'wind_x'/'wind_z' Vorgabe 10/0, 'staerke' 0..=100 Vorgabe 1, 'samen', 'zeit' Sekunden Vorgabe 0, 'schub' m/s Vorgabe 0) und tastet an der Grundstelle 'x'/'z' (Meter, Betrag bis 1e6) die Woelbung der scrollenden Haut mit dem Fuenferstern des Ozean-Abtasters ab: 'laplace' (1/m, Kamme negativ), der paraxiale Fokus 'fokus' = 1 - 0.25 * 'tiefe' * laplace (Mulden reissen das Netz auf, Kamme ballen Adern — ungeklemmt, damit er durch null die Grenze der Naeherung zeigt), die geblendete 'helligkeit' (0..=6, die Kappe des Linienfokus) und das gefarbte 'muster' [r,g,b]: Helligkeit mal der Beer-Fade aus `meer.brechung` (Rot stirbt zuerst, mit der Truebung klingt das Netz aus). 'tiefe' (Wasserhoehe ueber dem Grund in Metern, Pflicht, 0..=10000) und optional 'optik' {rot, gruen, blau, truebung} wie dort; meldet dazu die Tiefen-Durchlaessigkeit einzeln, Schiebevektor, Gitterweite, Kachel- und Wertstempel",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "wind_x": { "typ": "number" },
                "wind_z": { "typ": "number" },
                "staerke": { "typ": "number" },
                "samen": {},
                "zeit": { "typ": "number" },
                "schub": { "typ": "number" },
                "x": { "typ": "number" },
                "z": { "typ": "number" },
                "tiefe": { "typ": "number" },
                "optik": {}
            } }),
        ),
        |args| {
            let kanten = kanten_aus(&args, 32)?;
            let laenge = laenge_aus(&args)?;
            let (wx, wz) = wind_aus(&args)?;
            let staerke = match args.get("staerke") {
                None => 1.0,
                Some(v) => v.as_f64().ok_or("Parameter 'staerke' keine Zahl")?,
            };
            if !(staerke.is_finite() && (0.0..=100.0).contains(&staerke)) {
                return Err("Parameter 'staerke' muss zwischen 0 und 100 liegen".into());
            }
            let samen = samen_aus(&args)?;
            let zeit = match args.get("zeit") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'zeit' keine Zahl")?,
            };
            let schub = match args.get("schub") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'schub' keine Zahl")?,
            };
            let (s_x, s_z) = schiebung(wx, wz, schub, zeit)?;
            let x = match args.get("x") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'x' keine Zahl")?,
            };
            let z = match args.get("z") {
                None => 0.0,
                Some(v) => v.as_f64().ok_or("Parameter 'z' keine Zahl")?,
            };
            if !(x.is_finite() && z.is_finite() && x.abs() <= POS_MAX && z.abs() <= POS_MAX) {
                return Err(format!("Parameter 'x'/'z' jenseits von {POS_MAX} Metern"));
            }
            let tiefe = args
                .get("tiefe")
                .and_then(|v| v.as_f64())
                .ok_or("Parameter 'tiefe' (Meter) fehlt")?;
            let mut optik = re_render::brechung::BrechungOptik::default();
            if let Some(o) = args.get("optik") {
                let obj = o.as_object().ok_or("Parameter 'optik' ist kein Objekt")?;
                for (key, ziel) in [
                    ("rot", &mut optik.rot),
                    ("gruen", &mut optik.gruen),
                    ("blau", &mut optik.blau),
                    ("truebung", &mut optik.truebung),
                ] {
                    if let Some(w) = obj.get(key) {
                        *ziel = w
                            .as_f64()
                            .filter(|w| w.is_finite())
                            .ok_or(format!("Parameter 'optik.{key}' keine endliche Zahl"))?
                            as f32;
                    }
                }
            }
            let feld = spektral_kachel(kanten, laenge, wx, wz, staerke, samen, zeit)?;
            let f32_feld: Vec<f32> = feld.iter().map(|w| *w as f32).collect();
            let b = re_render::kaustik::kaustik_boden(
                &f32_feld,
                kanten,
                laenge as f32,
                s_x as f32,
                s_z as f32,
                x as f32,
                z as f32,
                tiefe as f32,
                &optik,
            )
            .map_err(|e| e.replace("kaustik:", "Kaustik"))?;
            let licht = re_render::brechung::brechungsdurchlaessigkeit(tiefe as f32, &optik);
            Ok(json!({
                "kanten": kanten,
                "laenge": laenge,
                "zeit": zeit,
                "schub": schub,
                "verschiebung_x": s_x,
                "verschiebung_z": s_z,
                "gitterweite": laenge / kanten as f64,
                "x": x,
                "z": z,
                "tiefe": tiefe,
                "laplace": b.laplace as f64,
                "fokus": b.fokus as f64,
                "helligkeit": b.helligkeit as f64,
                "muster": [
                    b.farbe[0] as f64,
                    b.farbe[1] as f64,
                    b.farbe[2] as f64,
                ],
                "durchlaessigkeit": [
                    licht[0] as f64,
                    licht[1] as f64,
                    licht[2] as f64,
                ],
                "kachel_stempel": hex16(stempel(&feld)),
                "wert_stempel": hex16(stempel(&[
                    b.laplace as f64,
                    b.fokus as f64,
                    b.helligkeit as f64,
                    b.farbe[0] as f64,
                    b.farbe[1] as f64,
                    b.farbe[2] as f64,
                ])),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.tiefenlicht",
            "Das Tiefenlicht unterm Wasser (M25 Kiste 3, erster Schlag — ehrliche Echtzeit-Naeherung aus demselben Beer-Fade wie `meer.brechung`): der Blick 'blick' [x,y,z] mit y als Lot (Pflicht, jeder endliche Vektor außer null, intern normiert) und die Strecke 'strecke' zum getroffenen Grund in Metern (Vorgabe 0, 0..=10000) dampfen den Grund — 'dampfung' [r,g,b] ueber den Weg, laenger und quer kostet mehr, Rot stirbt zuerst; 'umgebung' [r,g,b] ist das Licht auf Kameratiefe 'tiefe' (Pflicht, 0..=10000) — mit der Tiefe blaut und dunkelt die Welt; der 'fenster'-Faktor 0..=1 misst, wie nah der Blick dem Lot durch die Haut ist (Snell-Fenster, Kosinus 0.75, jenseits: keine Haut), und 'haut' [r,g,b] ist das Umgebungslicht, von diesem Faktor geblendet. Optional 'optik' {rot, gruen, blau, truebung} wie bei `meer.brechung` (eine Wahrheit, nicht zwei Regler); meldet die Weg-Durchlaessigkeit zusätzlich als 'durchlaessigkeit' und einen Wertstempel",
            json!({ "typ": "object", "felder": {
                "blick": {},
                "strecke": { "typ": "number" },
                "tiefe": { "typ": "number" },
                "optik": {}
            } }),
        ),
        |args| {
            let liste = args
                .get("blick")
                .and_then(|v| v.as_array())
                .ok_or("Parameter 'blick' (Liste aus drei Zahlen) fehlt")?;
            if liste.len() != 3 {
                return Err("Parameter 'blick' braucht genau drei Zahlen".into());
            }
            let mut blick = [0.0f64; 3];
            for (ziel, wert) in blick.iter_mut().zip(liste) {
                *ziel = wert
                    .as_f64()
                    .filter(|w| w.is_finite())
                    .ok_or("Parameter 'blick' enthaelt keine endliche Zahl")?;
            }
            let strecke = match args.get("strecke") {
                None => 0.0,
                Some(v) => v
                    .as_f64()
                    .ok_or("Parameter 'strecke' keine Zahl")?,
            };
            let tiefe = args
                .get("tiefe")
                .and_then(|v| v.as_f64())
                .ok_or("Parameter 'tiefe' (Meter) fehlt")?;
            let mut optik = re_render::brechung::BrechungOptik::default();
            if let Some(o) = args.get("optik") {
                let obj = o
                    .as_object()
                    .ok_or("Parameter 'optik' ist kein Objekt")?;
                for (key, ziel) in [
                    ("rot", &mut optik.rot),
                    ("gruen", &mut optik.gruen),
                    ("blau", &mut optik.blau),
                    ("truebung", &mut optik.truebung),
                ] {
                    if let Some(w) = obj.get(key) {
                        *ziel = w
                            .as_f64()
                            .filter(|w| w.is_finite())
                            .ok_or(format!("Parameter 'optik.{key}' keine endliche Zahl"))?
                            as f32;
                    }
                }
            }
            let b = re_render::tiefenlicht::tiefen_blick(
                [blick[0] as f32, blick[1] as f32, blick[2] as f32],
                strecke as f32,
                tiefe as f32,
                &optik,
            )
            .map_err(|e| e.replace("tiefenlicht:", "Tiefenlicht"))?;
            Ok(json!({
                "strecke": strecke,
                "tiefe": tiefe,
                "fenster": b.fenster as f64,
                "dampfung": [
                    b.dampfung[0] as f64,
                    b.dampfung[1] as f64,
                    b.dampfung[2] as f64,
                ],
                "durchlaessigkeit": [
                    b.dampfung[0] as f64,
                    b.dampfung[1] as f64,
                    b.dampfung[2] as f64,
                ],
                "umgebung": [
                    b.umgebung[0] as f64,
                    b.umgebung[1] as f64,
                    b.umgebung[2] as f64,
                ],
                "haut": [
                    b.haut[0] as f64,
                    b.haut[1] as f64,
                    b.haut[2] as f64,
                ],
                "wert_stempel": hex16(stempel(&[
                    b.fenster as f64,
                    b.dampfung[0] as f64,
                    b.dampfung[1] as f64,
                    b.dampfung[2] as f64,
                    b.umgebung[0] as f64,
                    b.umgebung[1] as f64,
                    b.umgebung[2] as f64,
                    b.haut[0] as f64,
                    b.haut[1] as f64,
                    b.haut[2] as f64,
                ])),
            }))
        },
    );
    register_wasser_optik_tools(seam);
    register_stroemungs_tools(seam);
    register_wand_tools(seam);
    register_walzen_tools(seam);
    register_treiber_tools(seam);
    register_sediment_tools(seam);
}

/// Die Optik-Türen der M25-Kiste-5-Box (Trübung und Befeuchtung) —
/// dieselbe Naht wie das Meer, dieselbe Beer-Form, keine eigene Zelle.
pub fn register_wasser_optik_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "meer.truebung",
            "Die Klarheit des Wassers als Autoren-Regler (M25 Kiste 5, erster Schlag — dieselbe rationale Beer-Form wie `meer.brechung`, eine Wahrheit, nicht zwei Regler): 'klarheit' 0..=1 (Vorgabe 1 = kristallklar, 0 = Milch) setzt die Truebung der Optik; optional 'optik' {rot, gruen, blau, truebung} wie bei `meer.brechung` (Extinktion je Kanal in 1/m, einzeln ueberschreibbar, 'klarheit' gewinnt ueber 'optik.truebung'). Meldet die Optik in Kraft, die 'sicht_tiefe' je Kanal in Metern — die Saeule, die dem Kanal nur noch ein Viertel seines Lichts laesst (bei K 0: 'TIEFE_MAX' als ehrliches unbegrenzt) — die 'stufen' als Liste durchlaessigkeit je Muster-Saeule (0.25/1/4/16 Meter), das 'kleid' (klar, hell, getruebt, trib, milchig) und einen Wertstempel ueber allen Zahlen; zustandslos wie das Meer, zweimal gleiche Gaben geben bitgleich Meldung",
            json!({ "typ": "object", "felder": {
                "klarheit": { "typ": "number" },
                "optik": {}
            } }),
        ),
        |args| {
            let mut optik = re_render::brechung::BrechungOptik::default();
            fuehre_optik(&args, "meer.truebung", &mut optik)?;
            if let Some(klarheit) = zahl_aus(&args, "klarheit")? {
                if !(0.0..=1.0).contains(&klarheit) {
                    return Err("meer.truebung: 'klarheit' ausserhalb 0..=1".into());
                }
                optik.truebung = klarheit as f32;
            }
            optik
                .pruefe("meer.truebung")
                .map_err(|e| e.replace("optik", "Optik"))?;
            let sicht = re_render::brechung::sicht_tiefe(&optik);
            let stufen: Vec<Value> = [0.25f32, 1.0, 4.0, 16.0]
                .iter()
                .map(|t| {
                    let d = re_render::brechung::brechungsdurchlaessigkeit(*t, &optik);
                    json!({
                        "tiefe": *t as f64,
                        "durchlaessigkeit": [d[0] as f64, d[1] as f64, d[2] as f64],
                    })
                })
                .collect();
            let tr = optik.truebung;
            let kleid = if tr >= 0.85 {
                "klar"
            } else if tr >= 0.6 {
                "hell"
            } else if tr >= 0.35 {
                "getruebt"
            } else if tr >= 0.12 {
                "trib"
            } else {
                "milchig"
            };
            let mut werte = vec![
                tr as f64,
                optik.rot as f64,
                optik.gruen as f64,
                optik.blau as f64,
                sicht[0] as f64,
                sicht[1] as f64,
                sicht[2] as f64,
            ];
            for stufe in &stufen {
                for kanal in stufe["durchlaessigkeit"].as_array().unwrap() {
                    werte.push(kanal.as_f64().unwrap());
                }
            }
            Ok(json!({
                "optik": {
                    "rot": optik.rot as f64,
                    "gruen": optik.gruen as f64,
                    "blau": optik.blau as f64,
                    "truebung": tr as f64,
                },
                "sicht_tiefe": [sicht[0] as f64, sicht[1] as f64, sicht[2] as f64],
                "stufen": stufen,
                "kleid": kleid,
                "wert_stempel": hex16(stempel(&werte)),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.befeuchtung",
            "Der dunkler werdende Grund (M25 Kiste 5, erster Schlag — Look-Modell, keine gemessene BRDF): 'feuchte' 0..=1 (Pflicht, 0 = staubtrocken, 1 = Film steht), 'basis' [r,g,b] lineare trockene Albedo 0..=1 (Vorgabe Sand 0.62/0.55/0.42), optional 'saugkraft' 0..=1 (Vorgabe 0.55 — Sand 0.7, Fels 0.4, lackiertes Holz 0.05), 'beimischung' 0..=1 (Vorgabe 0.12, wie stark das kuehle Pfuetzenlicht in die Albedo zieht) und 'film_glanz' 0..=1 (Vorgabe 0.4, die Spiegelschicht ueber der rauen Haut). Meldet die nasse 'albedo', den 'glanz' des Films, den 'dunkel'-Faktor, das 'kleid' (trocken, dunkelt, feucht, naess) und einen Wertstempel; bei 'feuchte' 0 liegt die Basis bitgenau, der Glanz bei exakt null — die trockene Welt bleibt unbewegt. Fuehrt M16s Material-Graph als Szenen-Eingang 'feuchte'",
            json!({ "typ": "object", "felder": {
                "feuchte": { "typ": "number" },
                "basis": {},
                "saugkraft": { "typ": "number" },
                "beimischung": { "typ": "number" },
                "film_glanz": { "typ": "number" }
            } }),
        ),
        |args| {
            let feuchte = args
                .get("feuchte")
                .and_then(|v| v.as_f64())
                .ok_or("Parameter 'feuchte' (0..=1) fehlt")?;
            if !(0.0..=1.0).contains(&feuchte) {
                return Err("meer.befeuchtung: 'feuchte' ausserhalb 0..=1".into());
            }
            let basis = dreier_aus(&args, "basis", [0.62, 0.55, 0.42])?;
            let cfg = re_render::benetzt::BenetzCfg {
                feuchte: feuchte as f32,
                saugkraft: zahl_aus(&args, "saugkraft")?.map(|w| w as f32).unwrap_or(0.55),
                beimischung: zahl_aus(&args, "beimischung")?
                    .map(|w| w as f32)
                    .unwrap_or(0.12),
                film_glanz: zahl_aus(&args, "film_glanz")?
                    .map(|w| w as f32)
                    .unwrap_or(0.4),
            };
            let b = re_render::benetzt::benetzt(basis, &cfg)
                .map_err(|e| e.replace("benetzt:", "meer.befeuchtung"))?;
            let kleid = if cfg.feuchte < 0.05 {
                "trocken"
            } else if cfg.feuchte < 0.35 {
                "dunkelt"
            } else if cfg.feuchte < 0.7 {
                "feucht"
            } else {
                "naess"
            };
            Ok(json!({
                "feuchte": cfg.feuchte as f64,
                "albedo": [
                    b.albedo[0] as f64,
                    b.albedo[1] as f64,
                    b.albedo[2] as f64,
                ],
                "glanz": b.glanz as f64,
                "dunkel": b.dunkel as f64,
                "kleid": kleid,
                "wert_stempel": hex16(stempel(&[
                    b.albedo[0] as f64,
                    b.albedo[1] as f64,
                    b.albedo[2] as f64,
                    b.glanz as f64,
                    b.dunkel as f64,
                ])),
            }))
        },
    );
}

/// Die Strom-Tuer der M25-Struemebox (Tragen und Ziehen) — an
/// derselben Naht wie das Meer, Prefix `meer.`.
pub fn register_stroemungs_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "meer.stroemung",
            "Das Strombild an einer Stelle (M25 Stroemungs-Kiste, erster Schlag — dokumentierte grobe Stufe: Tiefe-Wasser-Relation, Stokes-Drift erster Ordnung, Sog als Melde-Zahl statt Wirbelfeld): 'abstand' Meter Landabstand (Pflicht, 0 = an der Brandungslinie, bis 1e6), 'wellenhoehe' 0..=30 (Vorgabe 1.0), 'wellenlaenge' 1..=20000 (Vorgabe 120), 'wind' [x,z] m/s (Vorgabe 0/0), 'seewaerts' Richtungszeiger aufs offene Meer [x,z] (Vorgabe 0/1, der Kern normiert selbst) und 'riss_dichte' 0..=1 (Vorgabe 0.3 — 0 = glatter Sandstrand, keiner rueckwaerts). Meldet 'fetch_faktor' (rationale Saettigung — bei 250 Metern exakt die Halfte), 'wind_drift' [x,z], 'wellen_drift' (Stokes erster Ordnung, immer landwaerts — als Betrag), 'riss' (m/s seewaerts, nur in Brandungsnahe), 'strom' [x,z] als Ueberlagerung samt 'betrag', den abwaerts gerichteten 'sog' (waechst mit dem Fetch — auf offener See am staerksten, Benutzerwunsch), das 'kleid' (kaum, sacht, maessig, stark, gefaehrlich) und einen Wertstempel; wind 0, glatte See und kein Riss geben bitgenau null — die ruhige Welt bleibt unbewegt, zweimal gleiche Gaben geben bitgleich Meldung. Kern `re_render::stroemung`; WGSL-Spiegel, `schwimmen`-Verbrauch und Treiber zapfen spaeter dieselbe Rechnung, Viewport und Bild bleiben unbewegt",
            json!({ "typ": "object", "felder": {
                "abstand": { "typ": "number" },
                "wellenhoehe": { "typ": "number" },
                "wellenlaenge": { "typ": "number" },
                "wind": {},
                "seewaerts": {},
                "riss_dichte": { "typ": "number" }
            } }),
        ),
        |args| {
            let abstand = args
                .get("abstand")
                .and_then(|v| v.as_f64())
                .filter(|w| w.is_finite())
                .ok_or("Parameter 'abstand' (Meter Landabstand) fehlt")?;
            let cfg = re_render::stroemung::StroemCfg {
                abstand: abstand as f32,
                wellenhoehe: zahl_aus(&args, "wellenhoehe")?
                    .map(|w| w as f32)
                    .unwrap_or(1.0),
                wellenlaenge: zahl_aus(&args, "wellenlaenge")?
                    .map(|w| w as f32)
                    .unwrap_or(120.0),
                wind: zweier_aus(&args, "wind", [0.0, 0.0])?,
                seewaerts: zweier_aus(&args, "seewaerts", [0.0, 1.0])?,
                riss_dichte: zahl_aus(&args, "riss_dichte")?
                    .map(|w| w as f32)
                    .unwrap_or(0.3),
            };
            let s = re_render::stroemung::stroemung(&cfg)
                .map_err(|e| e.replace("stroemung:", "meer.stroemung"))?;
            let betrag = (s.strom[0] * s.strom[0] + s.strom[1] * s.strom[1]).sqrt();
            let gefahr = betrag as f64 + s.sog as f64;
            let kleid = if gefahr < 0.03 {
                "kaum"
            } else if gefahr < 0.12 {
                "sacht"
            } else if gefahr < 0.3 {
                "maessig"
            } else if gefahr < 0.6 {
                "stark"
            } else {
                "gefaehrlich"
            };
            Ok(json!({
                "fetch_faktor": s.fetch_faktor as f64,
                "wind_drift": [s.wind_drift[0] as f64, s.wind_drift[1] as f64],
                "wellen_drift": s.wellen_drift as f64,
                "riss": s.riss as f64,
                "strom": [s.strom[0] as f64, s.strom[1] as f64],
                "betrag": betrag as f64,
                "sog": s.sog as f64,
                "kleid": kleid,
                "wert_stempel": hex16(stempel(&[
                    s.fetch_faktor as f64,
                    s.wellen_drift as f64,
                    s.riss as f64,
                    s.strom[0] as f64,
                    s.strom[1] as f64,
                    s.sog as f64,
                    s.wind_drift[0] as f64,
                    s.wind_drift[1] as f64,
                ])),
            }))
        },
    );
}

/// Liest den optionalen `optik`-Block einer Tür in eine Optik — dieselbe
/// Lesart wie bei `meer.tiefenlicht` (eine Wahrheit, nicht zwei Regler).
fn fuehre_optik(
    args: &Value,
    name: &str,
    optik: &mut re_render::brechung::BrechungOptik,
) -> Result<(), String> {
    let Some(o) = args.get("optik") else {
        return Ok(());
    };
    let obj = o
        .as_object()
        .ok_or(format!("Parameter 'optik' bei {name} ist kein Objekt"))?;
    for (key, ziel) in [
        ("rot", &mut optik.rot),
        ("gruen", &mut optik.gruen),
        ("blau", &mut optik.blau),
        ("truebung", &mut optik.truebung),
    ] {
        if let Some(w) = obj.get(key) {
            let zahl = w
                .as_f64()
                .filter(|w| w.is_finite())
                .ok_or(format!("Parameter 'optik.{key}' keine endliche Zahl"))?;
            *ziel = zahl as f32;
        }
    }
    Ok(())
}

/// Eine optionale Zahl der Tür — `None` meldet die Vorgabe des Aufrufers.
fn zahl_aus(args: &Value, feld: &str) -> Result<Option<f64>, String> {
    match args.get(feld) {
        None => Ok(None),
        Some(v) => match v.as_f64() {
            Some(w) if w.is_finite() => Ok(Some(w)),
            _ => Err(format!("Parameter '{feld}' keine endliche Zahl")),
        },
    }
}

/// Die Wand-Anschlag-Tuer der M25-Brandung-an-Waenden-Kiste (erster
/// Schlag) — an derselben Naht wie das Meer, Prefix `meer.`.
pub fn register_wand_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "meer.anschlag",
            "Den Anschlag einer laufenden Welle an Mauer, Buhnkopf oder Rumpf melden (M25 Brandung-an-Waenden-Kiste, erster Schlag — dokumentierte grobe Stufe: eine Welle, lotrechte Wand, Sprunghoehe als Mittelwert): 'wellenhoehe' 0..=30 (Vorgabe 1.5), 'wellenlaenge' 1..=20000 (Vorgabe 120), 'zeit' Sekunden 0..=1e6 (Vorgabe 0 — die Kamm-Ankunft folgt der Periode T = 2*PI/sqrt(G*k) als Dreieck, kein Sinus), 'wellenrichtung' [x,z] Ausbreitungsrichtung (Vorgabe 0/1), 'wandnormal' [x,z] Sicht der Wand (Vorgabe 0/-1; der Kern normiert beide selbst) und 'ueber_wasser' Meter ueber der Wasserlinie (Vorgabe 0 — die Wasserlinie selbst). Meldet 'periode', 'kamm' (Ankunft 0..=1), 'einfall' (1 senkrecht, 0 streift), 'schlag' (gesaettigt, glatte See gibt bitgenau null), 'sprunghoehe' (Meter, nie ueber ANLAUF mal Hoehe), 'treffer' und 'schaum' 0..=1 als Zahl fuer dieselbe Matte wie den Brecher-Schaum, das 'kleid' (keiner bis brechend) und einen Wertstempel; Zwillinge melden bitgleich. Kern `re_render::anschlag`; WGSL-Spiegel, Schaum-Matten-Verbrauch und Autor-Routine zapfen spaeter dieselbe Rechnung, Viewport und Bild bleiben unbewegt",
            json!({ "typ": "object", "felder": {
                "wellenhoehe": { "typ": "number" },
                "wellenlaenge": { "typ": "number" },
                "zeit": { "typ": "number" },
                "wellenrichtung": {},
                "wandnormal": {},
                "ueber_wasser": { "typ": "number" }
            } }),
        ),
        |args| {
            let cfg = re_render::anschlag::AnschlagCfg {
                wellenhoehe: zahl_aus(&args, "wellenhoehe")?
                    .map(|w| w as f32)
                    .unwrap_or(1.5),
                wellenlaenge: zahl_aus(&args, "wellenlaenge")?
                    .map(|w| w as f32)
                    .unwrap_or(120.0),
                zeit: zahl_aus(&args, "zeit")?
                    .map(|w| w as f32)
                    .unwrap_or(0.0),
                wellenrichtung: zweier_aus(&args, "wellenrichtung", [0.0, 1.0])?,
                wandnormal: zweier_aus(&args, "wandnormal", [0.0, -1.0])?,
                ueber_wasser: zahl_aus(&args, "ueber_wasser")?
                    .map(|w| w as f32)
                    .unwrap_or(0.0),
            };
            let a = re_render::anschlag::anschlag(&cfg)
                .map_err(|e| e.replace("anschlag:", "meer.anschlag"))?;
            let kleid = if a.schlag < 0.02 {
                "keiner"
            } else if a.schlag < 0.25 {
                "sacht"
            } else if a.schlag < 0.55 {
                "mittig"
            } else if a.schlag < 0.85 {
                "hart"
            } else {
                "brechend"
            };
            Ok(json!({
                "periode": a.periode as f64,
                "kamm": a.kamm as f64,
                "einfall": a.einfall as f64,
                "schlag": a.schlag as f64,
                "sprunghoehe": a.sprunghoehe as f64,
                "treffer": a.treffer as f64,
                "schaum": a.schaum as f64,
                "kleid": kleid,
                "wert_stempel": hex16(stempel(&[
                    a.periode as f64,
                    a.kamm as f64,
                    a.einfall as f64,
                    a.schlag as f64,
                    a.sprunghoehe as f64,
                    a.treffer as f64,
                    a.schaum as f64,
                ])),
            }))
        },
    );
}

/// Die Walzen-Tuer der M25-Tubes-Kiste (Brecher-Typ und Röhre) — an
/// derselben Naht wie das Meer, Prefix `meer.`.
pub fn register_walzen_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "meer.walze",
            "Den Brecher-Typ und die stehende Walze am Punkt melden (M25 Tubes-Kiste, erster Schlag — ehrlich als Silhouetten-Modell, nicht als getrackte Luftöhle: ein gemeldetes Volumen-Geruest, keine wandernde Blase): 'wellenhoehe' 0..=30 (Vorgabe 2.0), 'wassertiefe' 0.2..=100 Meter am Brecherpunkt (Vorgabe 3.5). Meldet 'rel' (relative Tiefe als Scheide), 'typus' (spuelend/rollend/stossend), die drei Zelt-Gewichte 'spuelend'/'rollend'/'stossend' (0..=1), 'woelbung' (0..=1 — nur rollend wölbt), 'roehrenlaenge' und 'roehrenhoehe' in Metern als Melde- und Autor-Zahlen fuer Kamera, Silhouette und Surfer-Station sowie einen Wertstempel; glatte See heißt spuelend und steht bitgenau ohne Walze, zweimal gleiche Gaben geben bitgleich Meldung. Kern `re_render::walze`; WGSL-Spiegel und Surfer-Station zapfen spaeter dieselbe Rechnung, Viewport und Bild bleiben unbewegt",
            json!({ "typ": "object", "felder": {
                "wellenhoehe": { "typ": "number" },
                "wassertiefe": { "typ": "number" }
            } }),
        ),
        |args| {
            let cfg = re_render::walze::WalzenCfg {
                wellenhoehe: zahl_aus(&args, "wellenhoehe")?
                    .map(|w| w as f32)
                    .unwrap_or(2.0),
                wassertiefe: zahl_aus(&args, "wassertiefe")?
                    .map(|w| w as f32)
                    .unwrap_or(3.5),
            };
            let w = re_render::walze::walze(&cfg)
                .map_err(|e| e.replace("walze:", "meer.walze"))?;
            Ok(json!({
                "rel": w.rel as f64,
                "typus": w.typus.name(),
                "spuelend": w.spuelend as f64,
                "rollend": w.rollend as f64,
                "stossend": w.stossend as f64,
                "woelbung": w.woelbung as f64,
                "roehrenlaenge": w.roehrenlaenge as f64,
                "roehrenhoehe": w.roehrenhoehe as f64,
                "wert_stempel": hex16(stempel(&[
                    w.rel as f64,
                    w.spuelend as f64,
                    w.rollend as f64,
                    w.stossend as f64,
                    w.roehrenlaenge as f64,
                    w.roehrenhoehe as f64,
                ])),
            }))
        },
    );
}

/// Die Treiber-Tuer der M25-Treiber-Kiste (Treibgut, das die Stroemung
/// mitnimmt) — an derselben Naht wie das Meer, Prefix `meer.`.
pub fn register_treiber_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "meer.treiber",
            "Einen Treiber ein Stueck durch das Stromfeld treiben und seinen neuen Zustand melden (M25 Treiber-Kiste, erster Schlag — ehrlich ohne Eigentraegheit und Rotation: das Objekt reitet den Strom, wie es ist): Zustand 'x' und 'z' (Weltstelle, |.| bis 1e6), 'tiefe' unter der Oberflaeche (ab 0), 'dichte' relativ zu Wasser 0.1..=8 (1 schwebt mit dem Wasser, Vorgabe 0.6 = Blatt); das Feld wie bei `meer.stroemung`: 'abstand' (Vorgabe 0), 'wellenhoehe', 'wellenlaenge', 'wind', 'seewaerts', 'riss_dichte'; dazu 'sohle' in Metern 0.5..=10000 (Vorgabe 10), 'dt' Sekunden 0..=10 (Vorgabe 1) und 'schritte' 0..=1024 (Vorgabe 1). Meldet den neuen 'zustand' [x,z,tiefe,dichte], die gerittene 'geschwindigkeit' [x,z], die 'sinkrate' (positiv tiefer, negativ herauf), den 'status' (schwimmt, schwebt, sackt, liegt) und einen Wertstempel; ruhiges Feld bei Dichte 1 liegt bitgenau still, zweimal gleiche Gaben geben bitgleich Meldung. Zapft denselben Kern `re_render::stroemung` wie die Strom-Tuer; Schwimmen-Verbrauch und Partikel-Pfad zapfen spaeter dieselbe Rechnung, Viewport und Bild bleiben unbewegt",
            json!({ "typ": "object", "felder": {
                "x": { "typ": "number" },
                "z": { "typ": "number" },
                "tiefe": { "typ": "number" },
                "dichte": { "typ": "number" },
                "abstand": { "typ": "number" },
                "wellenhoehe": { "typ": "number" },
                "wellenlaenge": { "typ": "number" },
                "wind": {},
                "seewaerts": {},
                "riss_dichte": { "typ": "number" },
                "sohle": { "typ": "number" },
                "dt": { "typ": "number" },
                "schritte": { "typ": "integer" }
            } }),
        ),
        |args| {
            let state = re_render::treiber::aussetzen(
                zahl_aus(&args, "x")?.unwrap_or(0.0) as f32,
                zahl_aus(&args, "z")?.unwrap_or(0.0) as f32,
                zahl_aus(&args, "tiefe")?.unwrap_or(0.0) as f32,
                zahl_aus(&args, "dichte")?.unwrap_or(0.6) as f32,
            )
            .map_err(|e| e.replace("aussetzen:", "meer.treiber"))?;
            let feld = re_render::stroemung::StroemCfg {
                abstand: zahl_aus(&args, "abstand")?.unwrap_or(0.0) as f32,
                wellenhoehe: zahl_aus(&args, "wellenhoehe")?
                    .map(|w| w as f32)
                    .unwrap_or(1.0),
                wellenlaenge: zahl_aus(&args, "wellenlaenge")?
                    .map(|w| w as f32)
                    .unwrap_or(120.0),
                wind: zweier_aus(&args, "wind", [0.0, 0.0])?,
                seewaerts: zweier_aus(&args, "seewaerts", [0.0, 1.0])?,
                riss_dichte: zahl_aus(&args, "riss_dichte")?
                    .map(|w| w as f32)
                    .unwrap_or(0.3),
            };
            let sohle = zahl_aus(&args, "sohle")?.unwrap_or(10.0) as f32;
            let dt = zahl_aus(&args, "dt")?.unwrap_or(1.0) as f32;
            let schritte = match args.get("schritte") {
                None => 1u32,
                Some(v) => v
                    .as_u64()
                    .and_then(|s| u32::try_from(s).ok())
                    .ok_or("Parameter 'schritte' (ganze Zahl ab 0) fehlt")?,
            };
            let t = re_render::treiber::treiben(&state, &feld, sohle, dt, schritte)
                .map_err(|e| e.replace("treiben:", "meer.treiber"))?;
            Ok(json!({
                "zustand": [
                    t.state.x as f64,
                    t.state.z as f64,
                    t.state.tiefe as f64,
                    t.state.dichte as f64,
                ],
                "geschwindigkeit": [t.v[0] as f64, t.v[1] as f64],
                "sinkrate": t.sink as f64,
                "status": t.status,
                "wert_stempel": hex16(stempel(&[
                    t.state.x as f64,
                    t.state.z as f64,
                    t.state.tiefe as f64,
                    t.state.dichte as f64,
                    t.v[0] as f64,
                    t.v[1] as f64,
                    t.sink as f64,
                ])),
            }))
        },
    );
}

/// Die Sediment-Tuer der M25-Strand-Sediment-Kiste (Grundlast,
/// Resuspension, Ablagerung) — an derselben Naht wie das Meer,
/// Prefix `meer.`.
pub fn register_sediment_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "meer.sediment",
            "Das Sedimentbild an einem Punkt melden (M25 Strand-Sediment-Kiste, erster Schlag — ehrlich als grobe Stufe: stationaere Loesung statt gefuehrter Karte, keine Sortierung nach Korn): 'wellenhoehe' 0..=30 (Vorgabe 2.0), 'wassertiefe' 0.2..=100 Meter (Vorgabe 3.5), 'boden_sandig' 0..=1 (Vorgabe 1 — 0 = Fels, wirbelt bitgenau nichts auf), 'strom_betrag' 0..=10 m/s Grundschub (Vorgabe 0 — nimm denselben Wert, den `meer.stroemung` unter 'betrag' meldet: eine Wahrheit, nicht zwei Regler). Meldet 'brandung' (Brechen-Gewicht rollend+stossend aus demselben Walzen-Zelt), 'resuspension' (Nachschub der Fahne), 'absetzrate' (Verlust ins Ruhewasser — null ab Ruhe-Geschwindigkeit), 'konzentration' (0..1 — das ist DIE Truebung), 'klarheit' (1 − Konzentration, exakt komplementaer — genau die Zahl, die `meer.truebung` als 'klarheit' nimmt), 'grundlast' (quadratischer Schub, bei voller Last geclampt) und 'aufbau' (was absetzt, baut den Grund auf) sowie das 'kleid' (klar, dunstig, truebe, milchig, sandbrei) und einen Wertstempel; glatte See oder Felsboden wirbeln bitgenau nichts auf, die Klarheit bleibt bitgenau 1.0, zweimal gleiche Gaben geben bitgleich Meldung. Kern `re_render::sediment`; Verbraucher-Schritte fuehren die Zeit und spaeter das Feld — Viewport und Bild bleiben unbewegt",
            json!({ "typ": "object", "felder": {
                "wellenhoehe": { "typ": "number" },
                "wassertiefe": { "typ": "number" },
                "boden_sandig": { "typ": "number" },
                "strom_betrag": { "typ": "number" }
            } }),
        ),
        |args| {
            let cfg = re_render::sediment::SedimentCfg {
                wellenhoehe: zahl_aus(&args, "wellenhoehe")?
                    .map(|w| w as f32)
                    .unwrap_or(2.0),
                wassertiefe: zahl_aus(&args, "wassertiefe")?
                    .map(|w| w as f32)
                    .unwrap_or(3.5),
                boden_sandig: zahl_aus(&args, "boden_sandig")?
                    .map(|w| w as f32)
                    .unwrap_or(1.0),
                strom_betrag: zahl_aus(&args, "strom_betrag")?
                    .map(|w| w as f32)
                    .unwrap_or(0.0),
            };
            let s = re_render::sediment::sediment(&cfg)
                .map_err(|e| e.replace("sediment:", "meer.sediment"))?;
            let k = s.konzentration as f64;
            let kleid = if k < 0.02 {
                "klar"
            } else if k < 0.1 {
                "dunstig"
            } else if k < 0.3 {
                "truebe"
            } else if k < 0.6 {
                "milchig"
            } else {
                "sandbrei"
            };
            Ok(json!({
                "brandung": s.brandung as f64,
                "resuspension": s.resuspension as f64,
                "absetzrate": s.absetzrate as f64,
                "konzentration": s.konzentration as f64,
                "klarheit": s.klarheit as f64,
                "grundlast": s.grundlast as f64,
                "aufbau": s.aufbau as f64,
                "kleid": kleid,
                "wert_stempel": hex16(stempel(&[
                    s.brandung as f64,
                    s.resuspension as f64,
                    s.absetzrate as f64,
                    s.konzentration as f64,
                    s.grundlast as f64,
                    s.aufbau as f64,
                ])),
            }))
        },
    );
}

/// Eine optionale Liste aus zwei Zahlen (Vektor), sonst die Vorgabe.
fn zweier_aus(args: &Value, feld: &str, vorgabe: [f32; 2]) -> Result<[f32; 2], String> {
    match args.get(feld) {
        None => Ok(vorgabe),
        Some(v) => {
            let liste = v
                .as_array()
                .ok_or(format!("Parameter '{feld}' (Liste aus zwei Zahlen) fehlt"))?;
            if liste.len() != 2 {
                return Err(format!("Parameter '{feld}' braucht genau zwei Zahlen"));
            }
            let mut out = [0.0f32; 2];
            for (ziel, wert) in out.iter_mut().zip(liste) {
                *ziel = wert
                    .as_f64()
                    .filter(|w| w.is_finite())
                    .ok_or(format!("Parameter '{feld}' enthaelt keine endliche Zahl"))?
                    as f32;
            }
            Ok(out)
        }
    }
}

/// Eine optionale Liste aus drei Zahlen 0..=1 (Farbe), sonst die Vorgabe.
fn dreier_aus(args: &Value, feld: &str, vorgabe: [f32; 3]) -> Result<[f32; 3], String> {
    match args.get(feld) {
        None => Ok(vorgabe),
        Some(v) => {
            let liste = v
                .as_array()
                .ok_or(format!("Parameter '{feld}' (Liste aus drei Zahlen) fehlt"))?;
            if liste.len() != 3 {
                return Err(format!("Parameter '{feld}' braucht genau drei Zahlen"));
            }
            let mut out = [0.0f32; 3];
            for (ziel, wert) in out.iter_mut().zip(liste) {
                *ziel = wert
                    .as_f64()
                    .filter(|w| w.is_finite())
                    .ok_or(format!("Parameter '{feld}' enthaelt keine endliche Zahl"))?
                    as f32;
            }
            Ok(out)
        }
    }
}

/// Der Schaumwert in der Blatthaelfte (fester Pruefpunkt der Tuer
/// `meer.brecher`) — der Kern hat alle Wächter, hier nur Abtasten.
fn kernen_mitte(schaum: &[f64], kanten: usize) -> f64 {
    schaum[(kanten / 2) * kanten + kanten / 2]
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLD_STEMPEL: &str = "3d170274fb386c1b";
    const GOLD_STEMPEL_EXP: &str = "8d903fec9c92b83b";
    const GOLD_STEMPEL_FFT: &str = "6afaa76be54639dc";
    const GOLD_STEMPEL_KACHEL: &str = "321eea1e1749b884";
    // Kiste 5a: Verschiebung und Schaum (16 Kanten, 256 m, Wind 10/2,
    // Staerke 8, Samen 0x5ea1, Zeit 0, Schwelle 0.3) — gemessen am
    // echten Lauf 2026-12-12. Wer die Mathematik umlaufen laeuft,
    // faellt hier zuerst durch.
    const GOLD_STEMPEL_DX: &str = "a49aee98c4db15f7";
    const GOLD_STEMPEL_DZ: &str = "8ec9ec9cf483436f";
    const GOLD_STEMPEL_SCHAUM: &str = "ee012ff69f7e5537";

    #[test]
    fn goldstempel_kiste_5a_haelt() {
        let kern = brecher_kern(16, 256.0, 10.0, 2.0, 8.0, 0x5ea1, 0.0, 0.3).unwrap();
        assert_eq!(hex16(stempel(&kern.dx)), GOLD_STEMPEL_DX);
        assert_eq!(hex16(stempel(&kern.dz)), GOLD_STEMPEL_DZ);
        assert_eq!(hex16(kern.stempel), GOLD_STEMPEL_SCHAUM);
    }

    #[test]
    fn editor_kachel_traegt_schaum_haube() {
        // Vorbild des dritten Beweis-Shots (32 Kanten, 200 m, Wind
        // 10/0, Staerke 8, Schwelle 0.3): die Editor-Kachel wirft bei
        // dieser Staerke Weiße Hauben — der Jacobian faellt unter die
        // Null (Falte), und das Schaumnetz ist gefüllt. Die festen
        // Zahlen sind am echten Lauf 2026-12-12 gemessen: wer sie
        // aendert, aendert das Beweisbild.
        let kern = brecher_kern(32, 200.0, 10.0, 0.0, 8.0, 0x5ea1, 0.0, 0.3).unwrap();
        assert!(
            kern.j_min < 0.0,
            "bei Staerke 8 muss das Blatt bis zur Falte laufen: j_min = {}",
            kern.j_min
        );
        let see = meeresflaeche(32, 200.0, 10.0, 0.0, 8.0, 0x5ea1, 0.0).unwrap();
        let netz = schaum_netz(&see, &kern.schaum, 32, 0.5, 0.02).unwrap();
        assert_eq!(netz.positionen.len(), 940);
        assert_eq!(netz.index.len() / 3, 1428);
    }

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

    fn fnv(hash: u64, byte: u8) -> u64 {
        (hash ^ byte as u64).wrapping_mul(0x100_0000_01b3)
    }

    #[test]
    fn goldstempel_pinnt_unsere_werte_plattformuebergreifend() {
        // 4096 Samples, auf Nano trunciert, FNV über die Bytes — der
        // gleiche Strom auf jeder Maschine, per Bauart.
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

    #[test]
    fn exponentiell_null_ln2_und_libm_toleranz() {
        assert_eq!(exponentiell(0.0).unwrap(), 1.0);
        let zwei = exponentiell(std::f64::consts::LN_2).unwrap();
        assert!((zwei - 2.0).abs() < 1e-14, "e^ln2 = {zwei}");
        let halb = exponentiell(-std::f64::consts::LN_2).unwrap();
        assert!((halb - 0.5).abs() < 1e-14, "e^-ln2 = {halb}");
        for x in [-30.0, -3.0, -0.5, 0.5, 1.0, 10.0, 20.0] {
            let e = exponentiell(x).unwrap();
            let relativ = ((e - x.exp()) / x.exp()).abs();
            assert!(
                relativ < 1e-13,
                "e^{x}: {e} vs {}, relativ {relativ}",
                x.exp()
            );
        }
    }

    #[test]
    fn exponentiell_halbiert_sich_konsistent_und_waechst_monoton() {
        for x in [-40.0, -7.5, -0.25, 3.25, 19.0] {
            let ganz = exponentiell(x).unwrap();
            let halb = exponentiell(x / 2.0).unwrap();
            let relativ = ((halb * halb - ganz) / ganz).abs();
            assert!(relativ < 1e-12, "Halbungsidentitaet bei {x}: {relativ}");
        }
        let mut letztes = 0.0;
        for i in 0..200 {
            let x = i as f64 * 0.5 - 50.0;
            let e = exponentiell(x).unwrap();
            assert!(e >= letztes, "monoton gebrochen bei {x}");
            letztes = e;
        }
    }

    #[test]
    fn exponentiell_sagt_ehrlich_ab_und_unterflieht_sauber() {
        assert!(exponentiell(f64::NAN).is_err());
        assert!(exponentiell(f64::INFINITY).is_err());
        assert!(exponentiell(710.0).unwrap_err().contains("Bereich"));
        assert_eq!(exponentiell(-800.0).unwrap(), 0.0);
        // Am Rand rechnet die Zweischritt-Skala noch endlich. Erst
        // näher als eine Ulp an der Absage-Kante kann +unendlich
        // stehen — über dem größten Double ist sie die ehrliche
        // Antwort, kein Zahlenspiel.
        assert!(exponentiell(EXP_MAX - 0.001).unwrap().is_finite());
        assert!(exponentiell(EXP_MAX).unwrap().is_sign_positive());
        // Die negative Seite darf nirgends panicen — die alte
        // `k as u64`-Umwandlung war ein Debug-Overflow-Panzer.
        assert!(exponentiell(-700.0).unwrap().is_finite());
    }

    #[test]
    fn goldstempel_exp_pinnt_unsere_kurve() {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for i in 0..4096u32 {
            let x = i as f64 * 0.015625 - 40.0;
            let e = exponentiell(x).unwrap();
            for b in e.to_bits().to_le_bytes() {
                hash = fnv(hash, b);
            }
        }
        let stempel = format!("{hash:016x}");
        assert_eq!(
            stempel, GOLD_STEMPEL_EXP,
            "Goldstempel geaendert oder pinnen"
        );
    }

    // ── Phillips-Spektrum: Seegangs-Proben des Ziegels 3 ──────────────

    #[test]
    fn grundlaenge_waechst_quadratisch_mit_dem_wind() {
        // l = V²/g — reine Division, auf jeder Plattform bitgleich.
        assert_eq!(grundlaenge(10.0).unwrap(), 10.0 * 10.0 / ERDBESCHLEUNIGUNG);
        assert!(grundlaenge(20.0).unwrap() > grundlaenge(10.0).unwrap()); // Sturm macht lange Berge
        assert!(grundlaenge(0.0).is_err());
        assert!(grundlaenge(-1.0).is_err());
        assert!(grundlaenge(f64::NAN).is_err());
    }

    #[test]
    fn phillips_quer_zum_wind_steht_still() {
        let l = 10.0;
        // Wind fest in x; ein Wellevektor quer dazu trägt keine Energie.
        assert_eq!(phillips(0.0, 1.0, 1.0, 0.0, l, 1.0).unwrap(), 0.0);
        // 3-4-5-Dreieck: Kosinus = 3/5, Richtungsfaktor = 9/25. Der
        // Vergleich läuft gegen die Welle im Wind bei gleichem |k|.
        let schraeg = phillips(3.0, 4.0, 1.0, 0.0, l, 1.0).unwrap();
        let im_wind = phillips(5.0, 0.0, 1.0, 0.0, l, 1.0).unwrap();
        assert!((schraeg / im_wind - 0.36).abs() < 1e-12);
        assert!(im_wind > 0.0 && im_wind.is_finite());
    }

    #[test]
    fn phillips_huetet_eingaben_und_mittlere_wasserlinie() {
        // Auf der mittleren Wasserlinie (k ≈ 0) stehen keine Wellen.
        assert_eq!(phillips(0.0, 0.0, 1.0, 0.0, 10.0, 1.0).unwrap(), 0.0);
        assert_eq!(phillips(1e-7, 0.0, 1.0, 0.0, 10.0, 1.0).unwrap(), 0.0);
        assert!(phillips(1.0, 0.0, 1.0, 0.0, 0.0, 1.0).is_err()); // Grundlänge 0
        assert!(phillips(1.0, 0.0, 1.0, 0.0, 10.0, -1.0).is_err()); // negative Stärke
        assert!(phillips(f64::INFINITY, 0.0, 1.0, 0.0, 10.0, 1.0).is_err());
        // Windstille bleibt redlich isotrop statt Zahlenspiel.
        let isotrop = phillips(1.0, 0.0, 0.0, 0.0, 10.0, 1.0).unwrap();
        assert!(isotrop > 0.0 && isotrop.is_finite());
    }

    #[test]
    fn phillips_hat_einen_buckel_und_laeuft_aus() {
        // Ein Wellenband trägt die Energie: von kleinem k rising,
        // Maximum im Mittelfeld, großes k sinkt gegen Null.
        let l = 10.0;
        let mut k = 0.01;
        let mut best_k = 0.0;
        let mut best = -1.0;
        let mut einsatz = 0.0;
        let mut ende = 0.0;
        let mut erster = true;
        while k <= 30.0 {
            let e = phillips(k, 0.0, 1.0, 0.0, l, 1.0).unwrap();
            assert!(e.is_finite() && e >= 0.0);
            if erster {
                einsatz = e;
                erster = false;
            }
            ende = e;
            if e > best {
                best = e;
                best_k = k;
            }
            k *= 1.25;
        }
        assert!(best_k > 0.05 && best_k < 10.0); // nirgends am Rand
        assert!(einsatz < best && ende * 100.0 < best);
    }

    #[test]
    fn modus_amplitude_wurzelt_die_spektralflaeche() {
        // h0 = sqrt(2·P·A); dieselbe Rechnung, bitgleich gegenüber.
        assert_eq!(modus_amplitude(2.0, 0.5).unwrap(), (2.0f64).sqrt());
        assert_eq!(modus_amplitude(0.0, 0.5).unwrap(), 0.0);
        assert!(modus_amplitude(-1.0, 1.0).is_err());
        assert!(modus_amplitude(1.0, f64::NAN).is_err());
    }

    #[test]
    fn wuerfel_phase_haelt_sich_an_den_kreis() {
        let tau = std::f64::consts::TAU;
        let mut summe = 0.0;
        for zeile in 0..64usize {
            for spalte in 0..64usize {
                let phi = wuerfel_phase(0x5eed, spalte, zeile);
                assert!(phi >= 0.0 && phi < tau);
                assert_eq!(phi, wuerfel_phase(0x5eed, spalte, zeile)); // deterministisch
                summe += phi;
            }
        }
        // Der Mittelwert von 4096 Phasen liegt nahe der Kreismitte.
        assert!((summe / 4096.0 - std::f64::consts::PI).abs() < 0.3);
        // Anderer Same, andere See.
        assert_ne!(wuerfel_phase(0x5eed, 3, 7), wuerfel_phase(0xb0ab, 3, 7));
    }

    // ── FFT: Proben des Stimmenmischers ───────────────────────────────

    #[test]
    fn fft_delta_wird_flache_kueste() {
        let n = 64usize;
        let mut re = vec![0.0; n];
        let mut im = vec![0.0; n];
        re[0] = 1.0;
        fft_1d(&mut re, &mut im, false).unwrap();
        for k in 0..n {
            assert!((re[k] - 1.0).abs() < 1e-12);
            assert!(im[k].abs() < 1e-12);
        }
    }

    #[test]
    fn fft_kosinus_gipfelt_in_zwei_wehen() {
        let n = 64usize;
        let m = 7usize;
        let mut re = vec![0.0; n];
        let mut im = vec![0.0; n];
        for (t, welle) in re.iter_mut().enumerate() {
            *welle = kosinus(2.0 * std::f64::consts::PI * m as f64 * t as f64 / n as f64).unwrap();
        }
        fft_1d(&mut re, &mut im, false).unwrap();
        let grenze = (n as f64) * 1e-10;
        assert!((re[m] - n as f64 / 2.0).abs() < grenze);
        assert!((re[n - m] - n as f64 / 2.0).abs() < grenze);
        for k in 0..n {
            if k != m && k != n - m && k != 0 {
                assert!(re[k].abs() < grenze && im[k].abs() < grenze);
            }
        }
    }

    #[test]
    fn fft_hin_und_zurueck_traegt_dieselbe_see() {
        let n = 128usize;
        let mut ur = Vec::with_capacity(n);
        let mut ui = Vec::with_capacity(n);
        for t in 0..n {
            ur.push(wuerfel_phase(0xc0ffee, t, 1) * 2.0 / std::f64::consts::TAU - 1.0);
            ui.push(wuerfel_phase(0xbeef, t, 2) * 2.0 / std::f64::consts::TAU - 1.0);
        }
        let (mut re, mut im) = (ur.clone(), ui.clone());
        fft_1d(&mut re, &mut im, false).unwrap();
        fft_1d(&mut re, &mut im, true).unwrap();
        for t in 0..n {
            assert!((re[t] - ur[t]).abs() < 1e-9);
            assert!((im[t] - ui[t]).abs() < 1e-9);
        }
    }

    #[test]
    fn fft_erhaelt_energie_nach_parseval() {
        let n = 64usize;
        let mut re = Vec::with_capacity(n);
        let mut im = vec![0.0; n];
        for t in 0..n {
            re.push(wuerfel_phase(0xfeed, t, 3) * 2.0 / std::f64::consts::TAU - 1.0);
        }
        let zeit: f64 =
            re.iter().map(|w| w * w).sum::<f64>() + im.iter().map(|w| w * w).sum::<f64>();
        fft_1d(&mut re, &mut im, false).unwrap();
        let haeufig: f64 =
            re.iter().map(|w| w * w).sum::<f64>() + im.iter().map(|w| w * w).sum::<f64>();
        // Σ|X|² = n · Σ|x|²
        assert!((haeufig - zeit * n as f64).abs() < zeit * n as f64 * 1e-9);
    }

    #[test]
    fn fft_huetet_eingaben() {
        let mut re = vec![1.0, 2.0, 3.0]; // keine Zweierpotenz
        let mut im = vec![0.0; 3];
        assert!(fft_1d(&mut re, &mut im, false).is_err());
        let (mut r2, mut i2) = (vec![1.0; 4], vec![0.0; 3]);
        assert!(fft_1d(&mut r2, &mut i2, false).is_err()); // Längen differn
        let (mut r3, mut i3) = (vec![f64::NAN, 0.0, 0.0, 0.0], vec![0.0; 4]);
        assert!(fft_1d(&mut r3, &mut i3, false).is_err());
        let (mut r4, mut i4) = (vec![1.0], vec![0.0]); // n = 1 ist erlaubt
        assert!(fft_1d(&mut r4, &mut i4, false).is_ok());
    }

    #[test]
    fn goldstempel_fft_pinnt_unseren_mischer() {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let n = 128usize;
        let mut re = Vec::with_capacity(n);
        let mut im = Vec::with_capacity(n);
        for t in 0..n {
            re.push(wuerfel_phase(0x5ea1, t, 4) * 2.0 / std::f64::consts::TAU - 1.0);
            im.push(wuerfel_phase(0xdea1, t, 5) * 2.0 / std::f64::consts::TAU - 1.0);
        }
        fft_1d(&mut re, &mut im, false).unwrap();
        fft_1d(&mut re, &mut im, true).unwrap();
        for w in re.iter().chain(im.iter()) {
            for b in w.to_bits().to_le_bytes() {
                hash ^= b as u64;
                hash = hash.wrapping_mul(0x100_0000_01b3);
            }
        }
        let stempel = format!("{hash:016x}");
        assert_eq!(
            stempel, GOLD_STEMPEL_FFT,
            "Goldstempel geaendert oder pinnen"
        );
    }

    // ── Spektralkachel: Proben des gebackenen Wassers ─────────────────

    #[test]
    fn kachel_backt_endlich_und_wiederholbar() {
        let a = spektral_kachel(16, 200.0, 10.0, 2.0, 1.0, 0x5ea1, 0.0).unwrap();
        let b = spektral_kachel(16, 200.0, 10.0, 2.0, 1.0, 0x5ea1, 0.0).unwrap();
        assert_eq!(a.len(), 16 * 16);
        assert_eq!(a, b); // bitglich, kein Wrfeln zur Laufzeit
        assert!(a.iter().all(|w| w.is_finite()));
    }

    #[test]
    fn kachel_haelt_die_mittlere_wasserlinie() {
        let h = spektral_kachel(16, 200.0, 10.0, 0.0, 1.0, 0x5ea1, 0.0).unwrap();
        let mitte = h.iter().sum::<f64>() / h.len() as f64;
        let wellen = h.iter().map(|w| w * w).sum::<f64>() / h.len() as f64;
        assert!(mitte.abs() < 1e-9 * wellen.sqrt().max(1e-30));
    }

    #[test]
    fn kachel_skaliert_mit_der_wurzel_der_staerke() {
        // A ~ sqrt(P) und P ~ amp: Vierfache Staerke verdoppelt die Height.
        let schwach = spektral_kachel(16, 200.0, 8.0, 0.0, 1.0, 0xfeed, 0.0).unwrap();
        let stark = spektral_kachel(16, 200.0, 8.0, 0.0, 4.0, 0xfeed, 0.0).unwrap();
        let meter = schwach
            .iter()
            .fold(0.0f64, |m, w| if w.abs() > m { w.abs() } else { m });
        for (s, t) in schwach.iter().zip(stark.iter()) {
            assert!((t - 2.0 * s).abs() < 1e-6 * meter.max(1e-12));
        }
    }

    #[test]
    fn kachel_huetet_eingaben() {
        assert!(spektral_kachel(15, 200.0, 10.0, 0.0, 1.0, 1, 0.0).is_err()); // keine Zweierpotenz
        assert!(spektral_kachel(16, 0.0, 10.0, 0.0, 1.0, 1, 0.0).is_err()); // Laenge 0
        assert!(spektral_kachel(16, 200.0, 0.0, 0.0, 1.0, 1, 0.0).is_err()); // kein Wind
        assert!(spektral_kachel(16, 200.0, 10.0, 0.0, -1.0, 1, 0.0).is_err()); // negative Staerke
        assert!(spektral_kachel(16, 200.0, 10.0, 0.0, 1.0, 1, f64::NAN).is_err());
        let stille = spektral_kachel(16, 200.0, 10.0, 0.0, 0.0, 1, 0.0).unwrap();
        assert!(stille.iter().all(|w| *w == 0.0)); // flaiche Pftze, ehrlich null
    }

    #[test]
    fn kachel_welle_mit_der_zeit() {
        // Nach 30 s hat die Dispersion das Bild umgeworfelt — aber
        // beide Zeitpunkte sind frische, endliche, deterministische See.
        {
            let vorher = spektral_kachel(16, 200.0, 10.0, 3.0, 1.0, 0xbeef, 0.0).unwrap();
            let nachher = spektral_kachel(16, 200.0, 10.0, 3.0, 1.0, 0xbeef, 30.0).unwrap();
            assert_ne!(vorher, nachher);
            assert!(nachher.iter().all(|w| w.is_finite()));
            // Varianz erhaelt sich: Phasendrehung ndert nichts an der Energie.
            let v = |h: &[f64]| h.iter().map(|w| w * w).sum::<f64>();
            let (vv, vn) = (v(&vorher), v(&nachher));
            assert!((vv - vn).abs() < 1e-6 * vv.max(1e-30));
        }
    }

    #[test]
    fn goldstempel_kachel_pinnt_unsere_see() {
        let h = spektral_kachel(32, 200.0, 10.0, 2.0, 1.0, 0x5ea1, 0.0).unwrap();
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for w in h.iter() {
            for b in w.to_bits().to_le_bytes() {
                hash ^= b as u64;
                hash = hash.wrapping_mul(0x100_0000_01b3);
            }
        }
        let stempel = format!("{hash:016x}");
        assert_eq!(
            stempel, GOLD_STEMPEL_KACHEL,
            "Goldstempel geaendert oder pinnen"
        );
    }

    // ── Normalen, Hs und Sturm: Proben der Kasten-4b-Scheibe ──────────

    #[test]
    fn normalen_auf_flachwasser_zeigen_exakt_nach_oben() {
        let n = 16usize;
        let flach = vec![0.0; n * n];
        let normalen = wellen_normalen(&flach, n, 100.0).unwrap();
        assert_eq!(normalen.len(), 3 * n * n);
        for brocken in normalen.chunks(3) {
            assert_eq!(brocken[0], 0.0);
            assert_eq!(brocken[1], 1.0);
            assert_eq!(brocken[2], 0.0);
        }
    }

    #[test]
    fn normalen_folgen_dem_zentralen_kamm() {
        // Kammstrasse in x, konstant in z: h(i) = cos(2 pi i/N).
        // Die zentrale Differenz ist exakt -sin(theta)·sin(delta)/masche —
        // der Test rechnet die Erwartung auf diesem Weg und prueft
        // Einheitslaenge bis 1e-12.
        let n = 32usize;
        let l = 128.0f64;
        let masche = l / n as f64;
        let delta = std::f64::consts::TAU / n as f64;
        let hohen: Vec<f64> = (0..n * n)
            .map(|i| (std::f64::consts::TAU * (i % n) as f64 / n as f64).cos())
            .collect();
        let normalen = wellen_normalen(&hohen, n, l).unwrap();
        for i in 0..n {
            let theta = std::f64::consts::TAU * i as f64 / n as f64;
            let dh_dx = -(theta.sin() * delta.sin()) / masche;
            let betrag = (dh_dx * dh_dx + 1.0).sqrt();
            let brocken = &normalen[3 * i..3 * i + 3];
            assert!((brocken[0] - -dh_dx / betrag).abs() < 1e-12);
            assert!((brocken[1] - 1.0 / betrag).abs() < 1e-12);
            assert_eq!(brocken[2], 0.0); // konstant in z
            let laenge =
                brocken[0] * brocken[0] + brocken[1] * brocken[1] + brocken[2] * brocken[2];
            assert!((laenge - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn normalen_hueten_wie_die_bibliothek() {
        assert!(wellen_normalen(&[0.0; 4], 3, 10.0).is_err()); // kanten keine Zweierpotenz
        assert!(wellen_normalen(&[0.0; 4], 2, 0.0).is_err()); // Laenge 0
        assert!(wellen_normalen(&[0.0; 5], 2, 10.0).is_err()); // Laenge passt nicht
        assert!(wellen_normalen(&[f64::NAN, 0.0, 0.0, 0.0], 2, 10.0).is_err());
    }

    #[test]
    fn hs_einer_puren_kosinuswelle() {
        // Sigma = A/sqrt(2) ueber eine Periode, Hs = 4 Sigma.
        let n = 256usize;
        let a = 1.5;
        let hohen: Vec<f64> = (0..n)
            .map(|i| a * (std::f64::consts::TAU * i as f64 / n as f64).cos())
            .collect();
        let hs = wellen_hs(&hohen).unwrap();
        let erwart = 4.0 * (a * a / 2.0).sqrt();
        assert!((hs - erwart).abs() < 1e-9 * erwart);
        assert!(wellen_hs(&[1.0]).is_err());
        assert!(wellen_hs(&[1.0, f64::INFINITY]).is_err());
    }

    #[test]
    fn sturm_trifft_die_zielhoehe_geschlossen() {
        let eins = sturm_setzung(1.5, 10.0, 0.0, 32, 300.0, 0x5ea1).unwrap();
        let ziel = eins["hs_ziel"].as_f64().unwrap();
        let gemessen = eins["hs_gemessen"].as_f64().unwrap();
        assert!(
            (gemessen / ziel - 1.0).abs() < 1e-6,
            "Hs-Fehlschuss: {gemessen}"
        );
        let staerke = eins["staerke"].as_f64().unwrap();
        assert!(staerke > 0.0 && staerke.is_finite());
        // Zielverdopplung vervierfacht die Staerke (sqrt-Gesetz).
        let zwei = sturm_setzung(3.0, 10.0, 0.0, 32, 300.0, 0x5ea1).unwrap();
        let s2 = zwei["staerke"].as_f64().unwrap();
        assert!((s2 / staerke - 4.0).abs() < 1e-9);
        // Flache Pfuetze meldet ehrlich Null statt Backarbeit.
        let null = sturm_setzung(0.0, 10.0, 0.0, 32, 300.0, 0x5ea1).unwrap();
        assert_eq!(null["staerke"].as_f64().unwrap(), 0.0);
        assert_eq!(null["hs_gemessen"].as_f64().unwrap(), 0.0);
    }

    #[test]
    fn sturm_huetet_eingaben() {
        assert!(sturm_setzung(-1.0, 10.0, 0.0, 32, 300.0, 1).is_err());
        assert!(sturm_setzung(1.0, 0.0, 0.0, 32, 300.0, 1).is_err()); // Windstille
        assert!(sturm_setzung(f64::NAN, 10.0, 0.0, 32, 300.0, 1).is_err());
    }

    // ── Die meertueren: Maus und Agentin, dieselbe See ────────────────

    fn welt(name: &str) -> crate::EditorContext {
        let ordner = std::env::temp_dir().join(format!("re-meer-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        crate::EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }

    #[test]
    fn meertuer_backt_dieselbe_see_wie_die_funktion() {
        // Paritaet gebacken == gesampelt: der Weg durch die Tuer liefert
        // bitgleich dasselbe Feld wie der direkte Bibliotheksanruf.
        let ctx = welt("paritaet");
        let meldung = ctx
            .call(
                "meer.kachel",
                json!({
                    "kanten": 16, "laenge": 200.0, "wind_x": 10.0, "wind_z": 2.0,
                    "staerke": 1.0, "samen": "5ea1", "mit_hohen": true
                }),
            )
            .unwrap();
        let direkt = spektral_kachel(16, 200.0, 10.0, 2.0, 1.0, 0x5ea1, 0.0).unwrap();
        let durch_tuer: Vec<f64> = meldung["hoehen"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w.as_f64().unwrap())
            .collect();
        assert_eq!(durch_tuer, direkt, "Tuer und Bibliothek divergieren");
        assert_eq!(
            meldung["stempel"].as_str().unwrap(),
            hex16(stempel(&direkt))
        );
        // Zweiter Anruf, gleicher Stempel — keine Laufzeitwuerfel.
        let nochmal = ctx
            .call(
                "meer.kachel",
                json!({
                    "kanten": 16, "laenge": 200.0, "wind_x": 10.0, "wind_z": 2.0,
                    "staerke": 1.0, "samen": "5ea1"
                }),
            )
            .unwrap();
        assert_eq!(meldung["stempel"], nochmal["stempel"]);
    }

    #[test]
    fn meertuer_misst_und_normiert_wie_die_felder() {
        let ctx = welt("masse");
        let n = 16usize;
        let feld = spektral_kachel(n, 200.0, 12.0, 0.0, 1.0, 0xfeed, 0.0).unwrap();
        let messung = ctx.call("meer.hs", json!({ "hoehen": feld })).unwrap();
        assert_eq!(messung["hs"].as_f64().unwrap(), wellen_hs(&feld).unwrap());
        let normalen = wellen_normalen(&feld, n, 200.0).unwrap();
        let meldung = ctx
            .call(
                "meer.normalen",
                json!({ "kanten": 16, "laenge": 200.0, "hoehen": feld }),
            )
            .unwrap();
        assert_eq!(
            meldung["stempel"].as_str().unwrap(),
            hex16(stempel(&normalen))
        );
        assert!(meldung["max_neigung"].as_f64().unwrap() > 0.0);
    }

    #[test]
    fn meertuer_huetet_wie_die_bibliothek() {
        let ctx = welt("hueter");
        assert!(ctx.call("meer.kachel", json!({ "kanten": 3 })).is_err());
        assert!(ctx.call("meer.kachel", json!({ "kanten": 128 })).is_err());
        assert!(ctx
            .call("meer.kachel", json!({ "wind_x": 0.0, "wind_z": 0.0 }))
            .is_err());
        assert!(ctx.call("meer.hs", json!({ "hoehen": [1.0] })).is_err());
        let nullen = vec![0.0; 16];
        assert!(ctx
            .call("meer.normalen", json!({ "kanten": 16, "hoehen": nullen }))
            .is_err());
        assert!(ctx.call("meer.sturm", json!({ "wind_x": 10.0 })).is_err()); // ziel_hs fehlt
                                                                             // Der Sturmweg durch die Tuer == der direkte Aufruf, bitgleich.
        let tuer = ctx
            .call("meer.sturm", json!({ "ziel_hs": 1.5, "wind_x": 10.0 }))
            .unwrap();
        let direkt = sturm_setzung(1.5, 10.0, 0.0, 32, 200.0, 0x5ea1).unwrap();
        assert_eq!(tuer, direkt);
    }

    // ── Scrollendes Abtasten: Gitterparity und Spiegel ─────────────────

    #[test]
    fn gitter_parity_gebacken_ist_gesampelt() {
        // Zweierpotenz-Laenge: Masche 16.0 exakt darstellbar, die
        // Gitterpunkte fallen auf exakte doubles — Paritaet ohne
        // Toleranz, bit fuer Bit.
        let n = 16usize;
        let l = 256.0f64;
        let masche = l / n as f64;
        let feld = spektral_kachel(n, l, 10.0, 0.0, 1.0, 0x5ea1, 0.0).unwrap();
        for z in 0..n {
            for x in 0..n {
                let h = see_abtasten(&feld, n, l, 0.0, 0.0, x as f64 * masche, z as f64 * masche)
                    .unwrap();
                assert_eq!(h, feld[z * n + x], "Ruhe-Paritaet bei ({x},{z})");
            }
        }
        // Scrollend: Weltstelle = Schiebevektor + Masche. Wind (4,0),
        // Schub 4 m/s, 2 s — Schiebung 8.0 exakt.
        let (sx, sz) = schiebung(4.0, 0.0, 4.0, 2.0).unwrap();
        assert_eq!(sx, 8.0);
        assert_eq!(sz, 0.0);
        for z in 0..n {
            for x in 0..n {
                let h = see_abtasten(
                    &feld,
                    n,
                    l,
                    sx,
                    sz,
                    sx + x as f64 * masche,
                    sz + z as f64 * masche,
                )
                .unwrap();
                assert_eq!(h, feld[z * n + x], "Scroll-Paritaet bei ({x},{z})");
            }
        }
        // Wicklung: -8 m ist dieselbe Stelle wie 248 m (Periode 256).
        let links = see_abtasten(&feld, n, l, 0.0, 0.0, -8.0, 0.0).unwrap();
        let rechts = see_abtasten(&feld, n, l, 0.0, 0.0, 248.0, 0.0).unwrap();
        assert_eq!(links, rechts, "periodische Wicklung");
    }

    #[test]
    fn abtaster_spiegel_und_hueter() {
        let n = 16usize;
        let l = 256.0f64;
        let masche = l / n as f64;
        let feld = spektral_kachel(n, l, 10.0, 2.0, 1.0, 0xc0ffee, 0.0).unwrap();
        // Der f32-Spiegel liefert auf dem Gitter bitgleich den
        // Upload-Wert — die mix-Form ist bei Faktor 0 die Identitaet.
        let f32_feld: Vec<f32> = feld.iter().map(|w| *w as f32).collect();
        for z in 0..n {
            for x in 0..n {
                let h = see_abtasten_f32(
                    &f32_feld,
                    n,
                    l as f32,
                    0.0,
                    0.0,
                    (x as f64 * masche) as f32,
                    (z as f64 * masche) as f32,
                )
                .unwrap();
                assert_eq!(h, f32_feld[z * n + x], "f32-Gitterparity bei ({x},{z})");
            }
        }
        // Hueter: beider Pfadformen.
        assert!(see_abtasten(&[0.0; 4], 3, 10.0, 0.0, 0.0, 1.0, 1.0).is_err());
        assert!(see_abtasten(&[0.0; 5], 2, 10.0, 0.0, 0.0, 1.0, 1.0).is_err());
        assert!(see_abtasten(&[f64::NAN, 0.0, 0.0, 0.0], 2, 10.0, 0.0, 0.0, 1.0, 1.0).is_err());
        assert!(see_abtasten(&[0.0; 4], 2, 10.0, 0.0, 0.0, 2e6, 0.0).is_err());
        assert!(see_abtasten_f32(&[0.0f32; 4], 3, 10.0, 0.0, 0.0, 1.0, 1.0).is_err());
        assert!(schiebung(10.0, 0.0, -1.0, 1.0).is_err());
        assert!(schiebung(10.0, 0.0, 61.0, 1.0).is_err());
        assert!(schiebung(0.0, 0.0, 5.0, 1.0).is_err()); // Windstille + Schub
        assert_eq!(schiebung(0.0, 0.0, 0.0, 1.0).unwrap(), (0.0, 0.0)); // ohne Schub egal
    }

    #[test]
    fn meertuer_strom_ist_paritaet_und_dasselbe_blatt() {
        let ctx = welt("strom");
        let feld = spektral_kachel(16, 256.0, 10.0, 0.0, 1.0, 0x5ea1, 0.0).unwrap();
        let meldung = ctx
            .call(
                "meer.strom",
                json!({
                    "kanten": 16, "laenge": 256.0, "wind_x": 10.0, "wind_z": 0.0,
                    "staerke": 1.0, "samen": "5ea1", "zeit": 0.0, "schub": 0.0,
                    "x": 48.0, "z": 0.0
                }),
            )
            .unwrap();
        // Tuer == Bibliothek, bitgleich, auf dem Gitter == Backwert.
        let direkt = see_abtasten(&feld, 16, 256.0, 0.0, 0.0, 48.0, 0.0).unwrap();
        assert_eq!(meldung["hoehe"].as_f64().unwrap(), direkt);
        assert_eq!(meldung["hoehe"].as_f64().unwrap(), feld[3]);
        let f32_feld: Vec<f32> = feld.iter().map(|w| *w as f32).collect();
        let spiegel = see_abtasten_f32(&f32_feld, 16, 256.0, 0.0, 0.0, 48.0, 0.0).unwrap();
        assert_eq!(meldung["hoehe_f32"].as_f64().unwrap(), spiegel as f64);
        // Dasselbe Blatt wie die Kachel-Tuere: gleicher Stempel.
        let kachel = ctx
            .call(
                "meer.kachel",
                json!({
                    "kanten": 16, "laenge": 256.0, "wind_x": 10.0, "wind_z": 0.0,
                    "staerke": 1.0, "samen": "5ea1", "zeit": 0.0
                }),
            )
            .unwrap();
        assert_eq!(meldung["kachel_stempel"], kachel["stempel"]);
        // Hueter hinter der Tuer.
        assert!(ctx
            .call("meer.strom", json!({ "x": 2e6, "wind_x": 10.0 }))
            .is_err());
        assert!(ctx
            .call("meer.strom", json!({ "schub": 61.0, "wind_x": 10.0 }))
            .is_err());
    }

    // ── Oberflaechen-Netz: Bild und Beweis, dasselbe Netz ─────────────

    #[test]
    fn netz_sitzt_bitgleich_auf_dem_backfeld() {
        let n = 16usize;
        let l = 256.0f64;
        let fl = meeresflaeche(n, l, 10.0, 0.0, 1.0, 0x5ea1, 0.0).unwrap();
        let feld = spektral_kachel(n, l, 10.0, 0.0, 1.0, 0x5ea1, 0.0).unwrap();
        let normalen = wellen_normalen(&feld, n, l).unwrap();
        assert_eq!(fl.positionen.len(), n * n);
        assert_eq!(fl.normalen.len(), n * n);
        assert_eq!(fl.index.len(), 6 * (n - 1) * (n - 1));
        // Hohen und Normalen bitgleich auf allen Punkten — das Netz
        // sitzt auf dem Gitter, die Paritaet gilt ohne Toleranz.
        for z in 0..n {
            for x in 0..n {
                assert_eq!(fl.positionen[z * n + x][1], feld[z * n + x]);
                let b = fl.normalen[z * n + x];
                let k = 3 * (z * n + x);
                assert_eq!(
                    [b[0], b[1], b[2]],
                    [normalen[k], normalen[k + 1], normalen[k + 2]]
                );
            }
        }
        assert_eq!(fl.stempel_feld, stempel(&feld));
        assert_eq!(fl.stempel_normalen, stempel(&normalen));
        // Indexliste bleibt in den Schranken und deckt die Randpunkte.
        assert_eq!(*fl.index.iter().max().unwrap() as usize, n * n - 1);
        assert_eq!(*fl.index.iter().min().unwrap(), 0);
    }

    #[test]
    fn meertuer_flaeche_meldet_dasselbe_netz() {
        let ctx = welt("flaeche");
        let direkt = meeresflaeche(16, 256.0, 10.0, 2.0, 1.0, 0xbeef, 0.0).unwrap();
        let meldung = ctx
            .call(
                "meer.flaeche",
                json!({
                    "kanten": 16, "laenge": 256.0, "wind_x": 10.0, "wind_z": 2.0,
                    "samen": "beef"
                }),
            )
            .unwrap();
        assert_eq!(meldung["scheitel"].as_u64().unwrap(), (16 * 16) as u64);
        assert_eq!(meldung["dreiecke"].as_u64().unwrap(), (2 * 15 * 15) as u64);
        assert_eq!(
            meldung["feld_stempel"].as_str().unwrap(),
            hex16(direkt.stempel_feld)
        );
        assert_eq!(
            meldung["normalen_stempel"].as_str().unwrap(),
            hex16(direkt.stempel_normalen)
        );
        // Feldstempel == meer.kachel bei denselben Parametern —
        // Gitterparity ueber die Tueren hinweg.
        let kachel = ctx
            .call(
                "meer.kachel",
                json!({
                    "kanten": 16, "laenge": 256.0, "wind_x": 10.0, "wind_z": 2.0,
                    "samen": "beef"
                }),
            )
            .unwrap();
        assert_eq!(meldung["feld_stempel"], kachel["stempel"]);
        assert!(ctx.call("meer.flaeche", json!({ "kanten": 3 })).is_err());
    }

    // ── Kiste 5a: Brecher und Schaum ─────────────────────────────────────

    #[test]
    fn verschiebung_und_schaum_tragen_dasselbe_blatt() {
        // Goldzusage: Verschiebung und Schaum laufen durch dieselbe
        // Blattmathematik wie die Hoehe — Hermitesche Gegenprobe,
        // Determinismus und endliche Werte gelten fuer sie genauso.
        let n = 16usize;
        let l = 256.0f64;
        let kern = brecher_kern(n, l, 10.0, 2.0, 8.0, 0x5ea1, 0.0, 0.3).unwrap();
        assert_eq!(kern.dx.len(), n * n);
        assert_eq!(kern.dz.len(), n * n);
        assert_eq!(kern.schaum.len(), n * n);
        assert!(kern.dx.iter().all(|w| w.is_finite()));
        assert!(kern.dz.iter().all(|w| w.is_finite()));
        assert!(kern.schaum.iter().all(|w| (0.0..=1.0).contains(w)));
        // Der Jacobian mittelt um 1 (die Wasserlinie hebt das Blatt
        // nicht), streut aber mit der Staerke nach beiden Seiten: bei
        // Staerke 8 reicht er bis weit ueber 1 und unter die Schwelle —
        // genau dorthin, wo die Weißen Hauben entstehen.
        assert!(
            kern.j_max > 1.0 && kern.j_max < 50.0,
            "j_max = {}",
            kern.j_max
        );
        assert!(
            kern.j_min < 0.3,
            "bei Staerke 8 muss der Jacobian unter die Schwelle fallen: j_min = {}",
            kern.j_min
        );
        assert!(kern.schaum_max > 0.0, "Schaum bei Staerke 8 erwartet");
        let nochmal = brecher_kern(n, l, 10.0, 2.0, 8.0, 0x5ea1, 0.0, 0.3).unwrap();
        assert_eq!(
            kern.stempel, nochmal.stempel,
            "Schaum muss deterministisch sein"
        );
        assert_eq!(kern.j_min, nochmal.j_min);
        // Hueter: Zweierpotenz, endliche Schwelle.
        assert!(verschiebung_felder(3, l, 10.0, 0.0, 1.0, 0x5ea1, 0.0).is_err());
        assert!(schaum_feld(&kern.dx, &kern.dz, n, l, 0.0).is_err());
        assert!(schaum_feld(&kern.dx, &kern.dz, n, l, f64::NAN).is_err());
        assert!(schaum_feld(&kern.dx, &kern.dz, n + 1, l, 0.3).is_err());
    }

    #[test]
    fn schaumnetz_nur_ueber_schaum_und_einen_ring_hoeher() {
        let n = 16usize;
        let l = 256.0f64;
        let see = meeresflaeche(n, l, 10.0, 0.0, 1.0, 0x5ea1, 0.0).unwrap();
        // Ruhiges Blatt: keine Masche nutzt — das Netz bleibt leer.
        let still = vec![0.0f64; n * n];
        let netz = schaum_netz(&see, &still, n, 0.5, 0.02).unwrap();
        assert_eq!(netz.positionen.len(), 0);
        assert_eq!(netz.index.len(), 0);
        // Eine Schaum-Masche bei (x=7, z=5): der Punkt ist Ecke von
        // vier Maschen — sie werden getragen, mit ihren neun Gitter-
        // punkten und zwei Dreiecken je Masche (Muster Flussband).
        let mut punk = still.clone();
        punk[5 * n + 7] = 1.0;
        let netz = schaum_netz(&see, &punk, n, 0.5, 0.02).unwrap();
        assert_eq!(netz.positionen.len(), 9);
        assert_eq!(netz.index.len(), 8 * 3);
        let mut j = 0usize;
        for z in 4..=6 {
            for x in 6..=8 {
                let e = z * n + x;
                assert_eq!(netz.positionen[j][0], see.positionen[e][0]);
                assert_eq!(netz.positionen[j][1], see.positionen[e][1] + 0.02);
                assert_eq!(netz.positionen[j][2], see.positionen[e][2]);
                assert_eq!(netz.normalen[j], see.normalen[e]);
                j += 1;
            }
        }
        assert_eq!(*netz.index.iter().max().unwrap(), 8);
        assert_eq!(*netz.index.iter().min().unwrap(), 0);
        assert_eq!(netz.stempel_schaum, stempel(&punk));
        // Hueter.
        assert!(schaum_netz(&see, &still, n, 1.5, 0.02).is_err());
        assert!(schaum_netz(&see, &still, 3, 0.5, 0.02).is_err());
        assert!(schaum_netz(&see, &[0.0; 8], n, 0.5, 0.02).is_err());
    }

    #[test]
    fn meertueren_brecher_schaum_netz_ist_dasselbe_blatt() {
        let ctx = welt("brecher");
        let stamm = json!({
            "kanten": 16, "laenge": 256.0, "wind_x": 10.0, "wind_z": 0.0,
            "staerke": 8.0, "samen": "5ea1"
        });
        let brecher = ctx.call("meer.brecher", stamm.clone()).unwrap();
        let kachel = ctx.call("meer.kachel", stamm.clone()).unwrap();
        // Ein Blatt, zwei Seiten: der Hoehenstempel des Brechers ist
        // bitgleich der Kachel-Stempel.
        assert_eq!(brecher["feld_stempel"], kachel["stempel"]);
        assert!(brecher["schaum_max"].as_f64().unwrap() > 0.0);
        // Der Schaum-Abtaster: Tür == Bibliothek, auf dem Gitter ==
        // Backwert (Masche 3×2 auf 16 m Gitterweite = (48, 32)).
        let mut schaum_param = stamm.clone();
        schaum_param["x"] = json!(48.0);
        schaum_param["z"] = json!(32.0);
        let schaum = ctx.call("meer.schaum", schaum_param.clone()).unwrap();
        assert!(schaum["auf_gitter"].as_bool().unwrap());
        let (dx, dz) = verschiebung_felder(16, 256.0, 10.0, 0.0, 8.0, 0x5ea1, 0.0).unwrap();
        let feld = schaum_feld(&dx, &dz, 16, 256.0, 0.3).unwrap();
        let f32_feld: Vec<f32> = feld.iter().map(|w| *w as f32).collect();
        let spiegel = schaum_abtasten_f32(&f32_feld, 16, 256.0, 0.0, 0.0, 48.0, 32.0).unwrap();
        assert_eq!(schaum["schaum_f32"].as_f64().unwrap(), spiegel as f64);
        assert_eq!(
            schaum["schaum_f32"].as_f64().unwrap(),
            f32_feld[2 * 16 + 3] as f64
        );
        assert_eq!(schaum["blatt_stempel"], brecher["schaum_stempel"]);
        // Nicht auf dem Gitter: Zwischenstelle meldet honest Nein.
        schaum_param["x"] = json!(47.0);
        assert!(
            !ctx.call("meer.schaum", schaum_param).unwrap()["auf_gitter"]
                .as_bool()
                .unwrap()
        );
        // Das Netz: Schaumstempel bitgleich zum Brecher, Masche > 0.
        let netz = ctx.call("meer.schaumnetz", stamm.clone()).unwrap();
        assert_eq!(netz["schaum_stempel"], brecher["schaum_stempel"]);
        assert!(netz["scheitel"].as_u64().unwrap() > 0);
        assert!(netz["dreiecke"].as_u64().unwrap() > 0);
        // Hueter hinter allen drei Tueren.
        assert!(ctx
            .call("meer.brecher", json!({ "kanten": 3, "wind_x": 10.0 }))
            .is_err());
        assert!(ctx
            .call("meer.brecher", json!({ "schwelle": 0.0, "wind_x": 10.0 }))
            .is_err());
        assert!(ctx
            .call("meer.schaum", json!({ "x": 2e6, "wind_x": 10.0 }))
            .is_err());
        assert!(ctx
            .call(
                "meer.schaumnetz",
                json!({ "schwelle_netz": 1.5, "wind_x": 10.0 })
            )
            .is_err());
    }

    // ── M25 Kiste 1: `meer.brechung` — der Durchgang unters Wasser ──

    #[test]
    fn brechung_eben_lotrecht_ohne_allotria() {
        let ctx = welt("brechung-eben");
        let v = ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.0, 1.0, 0.0], "tiefe": 3.0 }),
            )
            .unwrap();
        assert_eq!(v["versatz"][0].as_f64().unwrap(), 0.0);
        assert_eq!(v["versatz"][1].as_f64().unwrap(), 0.0);
        // Die Tuer meldet den f32-Kern als f64 — genagelt wird der
        // Gleitpunkt-treue Uebergang, nicht die f64-Schreibweise.
        assert_eq!(v["fresnel"].as_f64().unwrap(), 0.02f32 as f64);
        let d = v["durchlaessigkeit"].as_array().unwrap();
        assert!(d[0].as_f64().unwrap() < d[1].as_f64().unwrap());
        assert!(d[1].as_f64().unwrap() < d[2].as_f64().unwrap());
        assert!(d
            .iter()
            .all(|w| w.as_f64().unwrap() > 0.0 && w.as_f64().unwrap() < 1.0));
        assert_eq!(v["wert_stempel"].as_str().unwrap().len(), 16);
    }

    #[test]
    fn brechung_kippung_und_schiefer_blick_treiben_den_versatz() {
        let ctx = welt("brechung-kipp");
        let probes = |nx: f64, cos: f64| {
            ctx.call(
                "meer.brechung",
                json!({ "normale": [nx, 1.0, 0.0], "tiefe": 2.0, "cos": cos }),
            )
            .unwrap()
        };
        assert!(
            probes(0.3, 1.0)["versatz"][0].as_f64().unwrap()
                > probes(0.1, 1.0)["versatz"][0].as_f64().unwrap()
        );
        assert!(
            probes(0.2, 0.4)["versatz"][0].as_f64().unwrap()
                > probes(0.2, 1.0)["versatz"][0].as_f64().unwrap()
        );
        assert!(
            probes(0.2, 0.4)["fresnel"].as_f64().unwrap()
                > probes(0.2, 1.0)["fresnel"].as_f64().unwrap()
        );
    }

    #[test]
    fn brechung_mischung_dimmt_und_spiegelt() {
        let ctx = welt("brechung-mix");
        // Spieglung allein: schwarzer Grund — die Farbe ist pur Fresnel.
        let v = ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.0, 1.0, 0.0], "tiefe": 5.0,
                        "grund": [0.0, 0.0, 0.0], "spiegelung": [1.0, 1.0, 1.0] }),
            )
            .unwrap();
        let f = v["fresnel"].as_f64().unwrap();
        let farbe = v["farbe"].as_array().unwrap();
        for k in farbe {
            assert!((k.as_f64().unwrap() - f).abs() < 1e-9);
        }
        // Tiebes Wasser mit weissem Grund: der Grund stirbt, die
        // Farbe sinkt unter den Fresnel-Anteil ins Gedimmte.
        let tief = ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.0, 1.0, 0.0], "tiefe": 400.0,
                        "grund": [1.0, 1.0, 1.0], "spiegelung": [0.0, 0.0, 0.0] }),
            )
            .unwrap();
        let farbe = tief["farbe"].as_array().unwrap();
        assert!(farbe[0].as_f64().unwrap() < farbe[2].as_f64().unwrap());
        assert!(
            farbe[2].as_f64().unwrap() < 0.1,
            "tiefe Laenge loescht das Licht"
        );
        // Grund ohne Spiegelung ist eine halbe Wahrheit — Absage.
        assert!(ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.0, 1.0, 0.0], "tiefe": 1.0, "grund": [1.0, 0.0, 0.0] })
            )
            .is_err());
    }

    #[test]
    fn brechung_waechter_wachend() {
        let ctx = welt("brechung-waechter");
        assert!(ctx.call("meer.brechung", json!({ "tiefe": 1.0 })).is_err());
        assert!(ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.0, 1.0], "tiefe": 1.0 })
            )
            .is_err());
        assert!(ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.0, 0.0, 0.0], "tiefe": 1.0 })
            )
            .is_err());
        assert!(ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.0, 1.0, 0.0], "tiefe": -1.0 })
            )
            .is_err());
        assert!(ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.0, 1.0, 0.0], "tiefe": 1.0, "cos": 0.0 })
            )
            .is_err());
        assert!(ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.0, 1.0, 0.0], "tiefe": 1.0, "optik": [1.0] })
            )
            .is_err());
        assert!(ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.0, 1.0, 0.0], "tiefe": 1.0,
                        "optik": { "rot": -0.5 } })
            )
            .is_err());
        // Klare Vorgabe und explizite Optik divergieren sichtbar.
        let klar = ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.0, 1.0, 0.0], "tiefe": 8.0 }),
            )
            .unwrap();
        let trueb = ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.0, 1.0, 0.0], "tiefe": 8.0,
                        "optik": { "truebung": 0.2 } }),
            )
            .unwrap();
        assert!(
            trueb["durchlaessigkeit"][0].as_f64().unwrap()
                < klar["durchlaessigkeit"][0].as_f64().unwrap()
        );
    }

    #[test]
    fn brechung_spricht_dem_kern() {
        // Tuer-Kern-Paritaet: dieselbe Sonde, bitgleiche Zahlen.
        let ctx = welt("brechung-kern");
        let v = ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.4, 1.0, -0.25], "tiefe": 2.5, "cos": 0.7 }),
            )
            .unwrap();
        let b = re_render::brechung::brechung(
            [0.4f32, 1.0, -0.25],
            2.5,
            0.7,
            &re_render::brechung::BrechungOptik::default(),
        )
        .unwrap();
        assert_eq!(v["versatz"][0].as_f64().unwrap(), b.versatz.0 as f64);
        assert_eq!(v["versatz"][1].as_f64().unwrap(), b.versatz.1 as f64);
        assert_eq!(v["fresnel"].as_f64().unwrap(), b.fresnel as f64);
        for k in 0..3 {
            assert_eq!(
                v["durchlaessigkeit"][k].as_f64().unwrap(),
                b.durchlaessigkeit[k] as f64
            );
        }
    }

    #[test]
    fn brechung_goldstempel_sitzen() {
        // Festgenagelt aus dem ersten ehrlichen Lauf dieser Maschine
        // (2026-12-23, x86_64): geneigte Sonde mit Mischung.
        let ctx = welt("brechung-gold");
        let v = ctx
            .call(
                "meer.brechung",
                json!({ "normale": [0.35, 1.0, -0.2], "tiefe": 3.25, "cos": 0.8,
                        "grund": [0.8, 0.7, 0.5], "spiegelung": [0.4, 0.5, 0.6] }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("07d55079c8adabb8"));
        assert_eq!(
            v["farbe"].as_array().unwrap()[0].as_f64().unwrap(),
            0.3263991877994559
        );
    }

    #[test]
    fn kaustik_ruhrige_haut_ist_nur_der_tiefen_fade() {
        // staerke 0 backt eine glatte Haut: keine Kurve, Fokus eins —
        // das Muster ist bitgenau das sterbende Sonnenlicht.
        let ctx = welt("kaustik-ruhig");
        let v = ctx
            .call(
                "meer.kaustik",
                json!({ "staerke": 0.0, "x": 12.5, "z": -30.0, "tiefe": 4.0 }),
            )
            .unwrap();
        assert_eq!(v["laplace"].as_f64().unwrap(), 0.0);
        assert_eq!(v["fokus"].as_f64().unwrap(), 1.0);
        assert_eq!(v["helligkeit"].as_f64().unwrap(), 1.0);
        for k in 0..3 {
            assert_eq!(
                v["muster"][k].as_f64().unwrap(),
                v["durchlaessigkeit"][k].as_f64().unwrap()
            );
        }
        // Die Wächter wachen: Tiefe fehlt, ist negativ, zu tief; die
        // Weltstelle liegt jenseits der Erlaubnis.
        assert!(ctx.call("meer.kaustik", json!({ "x": 1.0 })).is_err());
        assert!(ctx.call("meer.kaustik", json!({ "tiefe": -1.0 })).is_err());
        assert!(ctx.call("meer.kaustik", json!({ "tiefe": 1e9 })).is_err());
        assert!(ctx
            .call("meer.kaustik", json!({ "tiefe": 2.0, "x": 2e6 }))
            .is_err());
        assert!(ctx
            .call(
                "meer.kaustik",
                json!({ "tiefe": 2.0, "optik": { "rot": -1.0 } })
            )
            .is_err());
    }

    #[test]
    fn kaustik_spricht_dem_kern() {
        // Tuer-Kern-Paritaet: dieselbe krause Sonde, bitgleiche Zahlen.
        let ctx = welt("kaustik-kern");
        let v = ctx
            .call(
                "meer.kaustik",
                json!({ "kanten": 32, "laenge": 120.0, "wind_x": 8.0, "wind_z": 3.0,
                        "staerke": 6.0, "samen": 0x2502, "zeit": 41.0, "schub": 3.0,
                        "x": 7.5, "z": -11.25, "tiefe": 4.5,
                        "optik": { "truebung": 0.7 } }),
            )
            .unwrap();
        let (s_x, s_z) = schiebung(8.0, 3.0, 3.0, 41.0).unwrap();
        let feld = spektral_kachel(32, 120.0, 8.0, 3.0, 6.0, 0x2502, 41.0).unwrap();
        let f32_feld: Vec<f32> = feld.iter().map(|w| *w as f32).collect();
        let optik = re_render::brechung::BrechungOptik {
            truebung: 0.7,
            ..re_render::brechung::BrechungOptik::default()
        };
        let b = re_render::kaustik::kaustik_boden(
            &f32_feld, 32, 120.0, s_x as f32, s_z as f32, 7.5, -11.25, 4.5, &optik,
        )
        .unwrap();
        assert_eq!(v["laplace"].as_f64().unwrap(), b.laplace as f64);
        assert_eq!(v["fokus"].as_f64().unwrap(), b.fokus as f64);
        assert_eq!(v["helligkeit"].as_f64().unwrap(), b.helligkeit as f64);
        for k in 0..3 {
            assert_eq!(v["muster"][k].as_f64().unwrap(), b.farbe[k] as f64);
        }
        // Und das Blatt wandert: dieselbe Sonde spaeter zeigt anderes
        // Licht (bis auf seltene Gleichtaender mindestens eine Zahl weg).
        let spaeter = ctx
            .call(
                "meer.kaustik",
                json!({ "kanten": 32, "laenge": 120.0, "wind_x": 8.0, "wind_z": 3.0,
                        "staerke": 6.0, "samen": 0x2502, "zeit": 53.0, "schub": 3.0,
                        "x": 7.5, "z": -11.25, "tiefe": 4.5,
                        "optik": { "truebung": 0.7 } }),
            )
            .unwrap();
        assert_ne!(
            v["wert_stempel"].as_str().unwrap(),
            spaeter["wert_stempel"].as_str().unwrap(),
            "das Muster tanzt nicht mit der Zeit"
        );
    }

    #[test]
    fn kaustik_goldstempel_sitzen() {
        // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-23).
        let ctx = welt("kaustik-gold");
        let v = ctx
            .call(
                "meer.kaustik",
                json!({ "kanten": 32, "laenge": 120.0, "wind_x": 8.0, "wind_z": 3.0,
                        "staerke": 6.0, "samen": 0x2502, "zeit": 41.0, "schub": 3.0,
                        "x": 7.5, "z": -11.25, "tiefe": 4.5,
                        "optik": { "truebung": 0.7 } }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("300c581885e23f9c"));
    }

    #[test]
    fn tiefenlicht_waechter_wachen() {
        let ctx = welt("tiefenlicht-wachen");
        // Blick fehlt oder taugt nichts, Tiefe fehlt, Streckebock:
        // alles ein Fehler, kein Schweigen.
        assert!(ctx
            .call("meer.tiefenlicht", json!({ "tiefe": 2.0 }))
            .is_err());
        assert!(ctx
            .call(
                "meer.tiefenlicht",
                json!({ "blick": [0.0, 1.0], "tiefe": 2.0 })
            )
            .is_err());
        assert!(ctx
            .call(
                "meer.tiefenlicht",
                json!({ "blick": [0.0, 0.0, 0.0], "tiefe": 2.0 })
            )
            .is_err());
        assert!(ctx
            .call("meer.tiefenlicht", json!({ "blick": [0.0, 1.0, 0.0] }))
            .is_err());
        assert!(ctx
            .call(
                "meer.tiefenlicht",
                json!({ "blick": [0.0, 1.0, 0.0], "tiefe": 2.0, "strecke": -1.0 })
            )
            .is_err());
        assert!(ctx
            .call(
                "meer.tiefenlicht",
                json!({ "blick": [0.0, 1.0, 0.0], "tiefe": 1e9 })
            )
            .is_err());
        assert!(ctx
            .call(
                "meer.tiefenlicht",
                json!({ "blick": [0.0, 1.0, 0.0], "tiefe": 2.0, "optik": { "blau": -0.5 } })
            )
            .is_err());
    }

    #[test]
    fn tiefenlicht_lot_und_dach() {
        // Im Lot steht die Haut weit offen, waagerecht bleibt sie zu;
        // bei null Strecke kommt der Grund ungedaempft an.
        let ctx = welt("tiefenlicht-lot");
        let hell = ctx
            .call(
                "meer.tiefenlicht",
                json!({ "blick": [0.0, 1.0, 0.0], "tiefe": 0.0 }),
            )
            .unwrap();
        assert_eq!(hell["fenster"], json!(1.0));
        assert_eq!(hell["haut"], json!([1.0, 1.0, 1.0]));
        assert_eq!(hell["dampfung"], json!([1.0, 1.0, 1.0]));
        assert_eq!(hell["durchlaessigkeit"], hell["dampfung"]);
        let quer = ctx
            .call(
                "meer.tiefenlicht",
                json!({ "blick": [1.0, 0.0, 0.0], "tiefe": 30.0, "strecke": 12.0 }),
            )
            .unwrap();
        assert_eq!(quer["fenster"], json!(0.0));
        assert_eq!(quer["haut"], json!([0.0, 0.0, 0.0]));
        // Mit der Tiefe blaut die Welt — und der Wertstempel tanzt
        // mit der Strecke.
        let tief = ctx
            .call(
                "meer.tiefenlicht",
                json!({ "blick": [1.0, 0.0, 0.0], "tiefe": 30.0, "strecke": 40.0 }),
            )
            .unwrap();
        assert_ne!(
            tief["wert_stempel"].as_str().unwrap(),
            quer["wert_stempel"].as_str().unwrap(),
            "der laengere Weg kostet nichts"
        );
    }

    #[test]
    fn tiefenlicht_spricht_dem_kern() {
        // Tuer-Kern-Paritaet: dieselbe Sonde, bitgleiche Zahlen.
        let ctx = welt("tiefenlicht-kern");
        let v = ctx
            .call(
                "meer.tiefenlicht",
                json!({ "blick": [0.3, 1.2, -0.9], "strecke": 12.5, "tiefe": 7.25,
                        "optik": { "truebung": 0.7 } }),
            )
            .unwrap();
        let optik = re_render::brechung::BrechungOptik {
            truebung: 0.7,
            ..re_render::brechung::BrechungOptik::default()
        };
        let b = re_render::tiefenlicht::tiefen_blick([0.3, 1.2, -0.9], 12.5, 7.25, &optik).unwrap();
        assert_eq!(v["fenster"], json!(b.fenster as f64));
        assert_eq!(
            v["dampfung"],
            json!([
                b.dampfung[0] as f64,
                b.dampfung[1] as f64,
                b.dampfung[2] as f64
            ])
        );
        assert_eq!(
            v["umgebung"],
            json!([
                b.umgebung[0] as f64,
                b.umgebung[1] as f64,
                b.umgebung[2] as f64
            ])
        );
        assert_eq!(
            v["haut"],
            json!([b.haut[0] as f64, b.haut[1] as f64, b.haut[2] as f64])
        );
    }

    #[test]
    fn tiefenlicht_goldstempel_sitzen() {
        // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-23).
        let ctx = welt("tiefenlicht-gold");
        let v = ctx
            .call(
                "meer.tiefenlicht",
                json!({ "blick": [0.3, 1.2, -0.9], "strecke": 12.5, "tiefe": 7.25,
                        "optik": { "truebung": 0.7 } }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("b0366321ddf6dcc4"));
    }

    // ── M25 Kiste 5: `meer.truebung` und `meer.befeuchtung` ──────────

    #[test]
    fn truebung_meldet_sicht_und_kleid() {
        let ctx = welt("truebung-melden");
        let klar = ctx
            .call("meer.truebung", json!({ "klarheit": 1.0 }))
            .unwrap();
        let halb = ctx
            .call("meer.truebung", json!({ "klarheit": 0.5 }))
            .unwrap();
        assert_eq!(klar["kleid"], json!("klar"));
        assert_eq!(halb["kleid"], json!("getruebt"));
        // Die Klarheit halbiert die Saeulen bitgenau (Halbierung rundet
        // exakt), und Rot sieht am kürzesten, Blau am längsten.
        let k = klar["sicht_tiefe"].as_array().unwrap();
        let h = halb["sicht_tiefe"].as_array().unwrap();
        let kt: Vec<f64> = k.iter().map(|w| w.as_f64().unwrap()).collect();
        assert!(kt[0] < kt[1] && kt[1] < kt[2], "{k:?}");
        for i in 0..3 {
            let halbiert = h[i].as_f64().unwrap() * 2.0;
            assert!(
                (halbiert - k[i].as_f64().unwrap()).abs() <= 1e-6,
                "Kanal {i}: {halb} vs {klar}"
            );
        }
        // Nach der Meldung ist bei der Sicht-Tiefe genau ein Viertel da.
        let stufe16 = klar["stufen"][3]["durchlaessigkeit"].as_array().unwrap();
        let blaulich = stufe16[2].as_f64().unwrap();
        let rot_nah = klar["stufen"][0]["durchlaessigkeit"][0].as_f64().unwrap();
        let rot_fern = stufe16[0].as_f64().unwrap();
        assert!(blaulich > 0.4);
        assert!(rot_nah > rot_fern, "der Weg dunkelt");
    }

    #[test]
    fn truebung_kleid_stufenweise_dichter() {
        let ctx = welt("truebung-kleid");
        let mut letztes = String::new();
        for (klarheit, kleid) in [
            (1.0, "klar"),
            (0.84, "hell"),
            (0.5, "getruebt"),
            (0.2, "trib"),
            (0.05, "milchig"),
        ] {
            let v = ctx
                .call("meer.truebung", json!({ "klarheit": klarheit }))
                .unwrap();
            assert_eq!(v["kleid"], json!(kleid), "bei Klarheit {klarheit}");
            let sicht = v["sicht_tiefe"][2].as_f64().unwrap();
            assert!(
                letztes.is_empty() || sicht < letztes.parse::<f64>().unwrap(),
                "milchiger sieht weniger: {klarheit}"
            );
            letztes = sicht.to_string();
        }
    }

    #[test]
    fn truebung_goldstempel_sitzen() {
        // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-23).
        let ctx = welt("truebung-gold");
        let v = ctx
            .call("meer.truebung", json!({ "klarheit": 1.0 }))
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("3cd2b93434cfa5ab"));
        let v = ctx
            .call("meer.truebung", json!({ "klarheit": 0.4 }))
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("42701db0f42fdf36"));
        let v = ctx
            .call(
                "meer.truebung",
                json!({ "optik": { "rot": 0.4, "gruen": 0.3, "blau": 0.2, "truebung": 0.15 } }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("6b6584b94ed86cf6"));
        // 'klarheit' gewinnt ueber 'optik.truebung' — eine Wahrheit.
        let v = ctx
            .call(
                "meer.truebung",
                json!({ "klarheit": 0.05,
                        "optik": { "rot": 0.9, "gruen": 0.5, "blau": 0.25, "truebung": 0.9 } }),
            )
            .unwrap();
        assert_eq!(v["optik"]["truebung"], json!(0.05000000074505806));
        assert_eq!(v["wert_stempel"], json!("314ab3c897750961"));
    }

    #[test]
    fn befeuchtung_trocken_bleibt_unbewegt() {
        let ctx = welt("befeuchtung-trocken");
        let v = ctx
            .call("meer.befeuchtung", json!({ "feuchte": 0.0 }))
            .unwrap();
        // Die Vorgabe-Basis liegt bitgenau, der Glanz bei exakt null.
        assert_eq!(
            v["albedo"],
            json!([0.6200000047683716, 0.550000011920929, 0.41999998688697815])
        );
        assert_eq!(v["glanz"], json!(0.0));
        assert_eq!(v["dunkel"], json!(1.0));
        assert_eq!(v["kleid"], json!("trocken"));
    }

    #[test]
    fn befeuchtung_nass_dunkelt_und_glaenzt() {
        let ctx = welt("befeuchtung-nass");
        let vorher = ctx
            .call("meer.befeuchtung", json!({ "feuchte": 0.0 }))
            .unwrap();
        let mut letzter_dunkel = 1.0f64;
        let mut letzter_glanz = 0.0f64;
        for (feuchte, kleid) in [(0.2, "dunkelt"), (0.5, "feucht"), (0.9, "naess")] {
            let v = ctx
                .call("meer.befeuchtung", json!({ "feuchte": feuchte }))
                .unwrap();
            assert_eq!(v["kleid"], json!(kleid), "bei Nässe {feuchte}");
            let dunkel = v["dunkel"].as_f64().unwrap();
            let glanz = v["glanz"].as_f64().unwrap();
            assert!(dunkel < letzter_dunkel, "monoton dunkler: {v}");
            assert!(glanz > letzter_glanz, "monoton glatter: {v}");
            letzter_dunkel = dunkel;
            letzter_glanz = glanz;
        }
        // Der nasse Sand wirft weniger zurück als der trockene, und
        // das Pfützenlicht hebt Blau relativ über Rot.
        let nass = ctx
            .call("meer.befeuchtung", json!({ "feuchte": 1.0 }))
            .unwrap();
        let summe = |v: &Value| -> f64 {
            v["albedo"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| w.as_f64().unwrap())
                .sum()
        };
        let anteil = |v: &Value| -> (f64, f64) {
            let a = v["albedo"].as_array().unwrap();
            (a[2].as_f64().unwrap(), a[0].as_f64().unwrap())
        };
        assert!(summe(&nass) < summe(&vorher), "{nass} vs {vorher}");
        let (nb, nr) = anteil(&nass);
        let (tb, tr) = anteil(&vorher);
        assert!(nb * tr > nr * tb, "kühl bei: {nass}");
    }

    #[test]
    fn befeuchtung_goldstempel_sitzen() {
        // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-23).
        let ctx = welt("befeuchtung-gold");
        let v = ctx
            .call("meer.befeuchtung", json!({ "feuchte": 0.0 }))
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("59011b53745b04cc"));
        let v = ctx
            .call("meer.befeuchtung", json!({ "feuchte": 0.2 }))
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("aac52e85820309f8"));
        let v = ctx
            .call("meer.befeuchtung", json!({ "feuchte": 1.0 }))
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("a1a284e42b099e22"));
        let v = ctx
            .call(
                "meer.befeuchtung",
                json!({ "feuchte": 0.8, "basis": [0.4, 0.35, 0.3], "saugkraft": 0.7,
                        "beimischung": 0.2, "film_glanz": 0.55 }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("75e21f8461cf9b21"));
    }

    #[test]
    fn optik_tueren_zwillinge_bitgleich() {
        // Zweimal gleiche Gaben, zweimal bitgleiche Meldung — die
        // Türen sind zustandslos wie das Meer.
        let ctx = welt("optik-zwillinge");
        for (tuer, gabe) in [
            ("meer.truebung", json!({ "klarheit": 0.62 })),
            (
                "meer.truebung",
                json!({ "optik": { "rot": 0.35, "truebung": 0.8 } }),
            ),
            ("meer.befeuchtung", json!({ "feuchte": 0.45 })),
            (
                "meer.befeuchtung",
                json!({ "feuchte": 0.75, "basis": [0.5, 0.4, 0.3], "saugkraft": 0.3 }),
            ),
        ] {
            let a = ctx.call(tuer, gabe.clone()).unwrap();
            let b = ctx.call(tuer, gabe).unwrap();
            assert_eq!(a, b, "{tuer} meldete zwei verschiedene Wahrheiten");
        }
    }

    #[test]
    fn optik_tueren_waechter_wachen() {
        let ctx = welt("optik-wachen");
        // Truebungs-Tuer: Klarheit fehlt nie (Vorgabe 1), aber Muell
        // und Randzahlen gehen als Fehler, nicht als Schweigen.
        assert!(ctx.call("meer.truebung", json!({})).is_ok());
        for gabe in [
            json!({ "klarheit": 1.5 }),
            json!({ "klarheit": -0.1 }),
            json!({ "klarheit": "klar" }),
            json!({ "klarheit": null }),
            json!({ "optik": "milchig" }),
            json!({ "optik": { "rot": "blut" } }),
            json!({ "optik": { "gruen": -1.0 } }),
            json!({ "optik": { "truebung": 1e300 } }),
        ] {
            assert!(
                ctx.call("meer.truebung", gabe.clone()).is_err(),
                "abgelehnt? {gabe}"
            );
        }
        // Befeuchtung: Nässe ist Pflicht, Basis eine Liste aus drei.
        for gabe in [
            json!({}),
            json!({ "feuchte": 2.0 }),
            json!({ "feuchte": "nass" }),
            json!({ "feuchte": 0.5, "basis": [0.4, 0.3] }),
            json!({ "feuchte": 0.5, "basis": "sand" }),
            json!({ "feuchte": 0.5, "basis": [0.4, 0.3, 5.0] }),
            json!({ "feuchte": 0.5, "saugkraft": -0.2 }),
            json!({ "feuchte": 0.5, "film_glanz": 1.5 }),
        ] {
            assert!(
                ctx.call("meer.befeuchtung", gabe.clone()).is_err(),
                "abgelehnt? {gabe}"
            );
        }
    }

    // ── M25 Struemebox: `meer.stroemung` ─────────────────────────────

    #[test]
    fn stroemung_saettigt_und_saugt() {
        let ctx = welt("stroemung-saettigt");
        // Die rationale Fetch-Kurve: bei 250 Metern exakt die Haelfte,
        // bei 0 null, auf grober See nahe eins — und der Sog waechst
        // mit dem Fetch (Benutzerwunsch: auf offener See am staerksten).
        let nahe = ctx
            .call("meer.stroemung", json!({ "abstand": 0.0 }))
            .unwrap();
        let halb = ctx
            .call("meer.stroemung", json!({ "abstand": 250.0 }))
            .unwrap();
        let offen = ctx
            .call("meer.stroemung", json!({ "abstand": 50000.0 }))
            .unwrap();
        assert_eq!(nahe["fetch_faktor"], json!(0.0));
        assert_eq!(halb["fetch_faktor"], json!(0.5));
        assert!(offen["fetch_faktor"].as_f64().unwrap() > 0.99);
        assert_eq!(nahe["sog"], json!(0.0));
        let s_nahe = nahe["sog"].as_f64().unwrap();
        let s_halb = halb["sog"].as_f64().unwrap();
        let s_offen = offen["sog"].as_f64().unwrap();
        assert!(
            s_nahe < s_halb && s_halb < s_offen,
            "Sog waechst: {s_offen}"
        );
        // Der Riss dagegen steht an der Brandung und verweht auf See.
        let rand = ctx
            .call(
                "meer.stroemung",
                json!({ "abstand": 0.0, "wellenhoehe": 0.0, "riss_dichte": 1.0 }),
            )
            .unwrap();
        assert!(
            (rand["riss"].as_f64().unwrap() - 0.9).abs() < 1e-6,
            "{rand}"
        );
        assert!(
            offen["riss"].as_f64().unwrap() * 100.0 < rand["riss"].as_f64().unwrap(),
            "auf See verweht: {offen} vs {rand}"
        );
        // Und er zeigt seewaerts (+z beim Zeiger [0,1]).
        assert!(rand["strom"][1].as_f64().unwrap() > 0.0, "{rand}");
    }

    #[test]
    fn stroemung_ruhige_welt_ist_null() {
        let ctx = welt("stroemung-ruhig");
        let v = ctx
            .call(
                "meer.stroemung",
                json!({ "abstand": 700.0, "wellenhoehe": 0.0, "riss_dichte": 0.0 }),
            )
            .unwrap();
        assert_eq!(v["strom"], json!([0.0, 0.0]));
        assert_eq!(v["betrag"], json!(0.0));
        assert_eq!(v["sog"], json!(0.0));
        assert_eq!(v["kleid"], json!("kaum"));
    }

    #[test]
    fn stroemung_kleid_stufenweise_gefaehrlicher() {
        let ctx = welt("stroemung-kleid");
        let ruhig = ctx
            .call(
                "meer.stroemung",
                json!({ "abstand": 10.0, "wellenhoehe": 0.0, "riss_dichte": 0.0 }),
            )
            .unwrap();
        assert_eq!(ruhig["kleid"], json!("kaum"));
        let sacht = ctx
            .call(
                "meer.stroemung",
                json!({ "abstand": 10.0, "wellenhoehe": 0.0, "riss_dichte": 0.0,
                        "wind": [5.0, 0.0] }),
            )
            .unwrap();
        assert_eq!(sacht["kleid"], json!("sacht"));
        let gefaehrlich = ctx
            .call(
                "meer.stroemung",
                json!({ "abstand": 0.0, "wellenhoehe": 0.0, "riss_dichte": 1.0 }),
            )
            .unwrap();
        assert_eq!(gefaehrlich["kleid"], json!("gefaehrlich"));
        assert!(gefaehrlich["betrag"].as_f64().unwrap() > sacht["betrag"].as_f64().unwrap());
    }

    #[test]
    fn stroemung_goldstempel_sitzen() {
        // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-23).
        let ctx = welt("stroemung-gold");
        let v = ctx
            .call("meer.stroemung", json!({ "abstand": 0.0 }))
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("525369dea8d1bd55"));
        let v = ctx
            .call(
                "meer.stroemung",
                json!({ "abstand": 250.0, "wind": [10.0, 0.0] }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("b1c8604faac406a0"));
        let v = ctx
            .call(
                "meer.stroemung",
                json!({ "abstand": 5000.0, "wellenhoehe": 2.5, "wellenlaenge": 180.0,
                        "wind": [-4.5, 7.25], "seewaerts": [1.0, 1.0], "riss_dichte": 0.8 }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("180bd3c42716fe28"));
        let v = ctx
            .call(
                "meer.stroemung",
                json!({ "abstand": 40.0, "wellenhoehe": 0.0, "riss_dichte": 1.0 }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("5a082bb7f67c77d5"));
    }

    #[test]
    fn stroemung_waechter_wachen() {
        let ctx = welt("stroemung-wachen");
        // 'abstand' ist Pflicht; Muell und Randzahlen gehen als
        // Fehler, nicht als Schweigen.
        for gabe in [
            json!({}),
            json!({ "abstand": -1.0 }),
            json!({ "abstand": "sand" }),
            json!({ "abstand": null }),
            json!({ "abstand": 1e9 }),
            json!({ "abstand": 100.0, "wellenhoehe": 31.0 }),
            json!({ "abstand": 100.0, "wellenlaenge": 0.0 }),
            json!({ "abstand": 100.0, "wind": [101.0, 0.0] }),
            json!({ "abstand": 100.0, "wind": [1.0] }),
            json!({ "abstand": 100.0, "wind": "brisant" }),
            json!({ "abstand": 100.0, "seewaerts": [0.0, 0.0] }),
            json!({ "abstand": 100.0, "riss_dichte": 1.5 }),
        ] {
            assert!(
                ctx.call("meer.stroemung", gabe.clone()).is_err(),
                "abgelehnt? {gabe}"
            );
        }
        // Zwillinge: zweimal gleiche Gaben, bitgleich Meldung.
        for gabe in [
            json!({ "abstand": 321.0 }),
            json!({ "abstand": 4000.0, "wellenhoehe": 3.25, "riss_dichte": 0.6,
                    "wind": [2.5, -6.75] }),
        ] {
            let a = ctx.call("meer.stroemung", gabe.clone()).unwrap();
            let b = ctx.call("meer.stroemung", gabe).unwrap();
            assert_eq!(a, b, "meer.stroemung meldete zwei Wahrheiten");
        }
    }

    // ── M25 Brandung-an-Waenden: `meer.anschlag` ──────────────────────

    #[test]
    fn anschlag_kamm_und_einfall_melden() {
        let ctx = welt("anschlag-kamm");
        // Zeitnull und senkrechter Anlauf: volle Krone, volle Wucht.
        let v = ctx.call("meer.anschlag", json!({})).unwrap();
        assert_eq!(v["schlag"], json!(1.0));
        assert_eq!(v["einfall"], json!(1.0));
        assert_eq!(v["kleid"], json!("brechend"));
        // Bei halber Periode (T/2 im Binären exakt) herrscht Ruhe.
        let periode = v["periode"].as_f64().unwrap();
        let stille = ctx
            .call("meer.anschlag", json!({ "zeit": periode / 2.0 }))
            .unwrap();
        assert_eq!(stille["kamm"], json!(0.0));
        assert_eq!(stille["schlag"], json!(0.0));
        assert_eq!(stille["schaum"], json!(0.0));
        // Parallel streift die See — Einfall und Schlag exakt null.
        let streif = ctx
            .call(
                "meer.anschlag",
                json!({ "wellenrichtung": [1.0, 0.0], "wandnormal": [0.0, -1.0] }),
            )
            .unwrap();
        assert_eq!(streif["einfall"], json!(0.0));
        assert_eq!(streif["schlag"], json!(0.0));
        assert_eq!(streif["kleid"], json!("keiner"));
        // Glatte See schlägt nicht an, auch zur Kammzeit.
        let glatt = ctx
            .call("meer.anschlag", json!({ "wellenhoehe": 0.0 }))
            .unwrap();
        assert_eq!(glatt["schlag"], json!(0.0));
        assert_eq!(glatt["sprunghoehe"], json!(0.0));
        assert_eq!(glatt["treffer"], json!(0.0));
        assert_eq!(glatt["schaum"], json!(0.0));
    }

    #[test]
    fn anschlag_sprung_und_rampe() {
        let ctx = welt("anschlag-rampe");
        // Volle Wucht bei 2 m See: 0,8 · 2 = 1,6 m Anlauf.
        let fuss = ctx
            .call(
                "meer.anschlag",
                json!({ "wellenhoehe": 2.0, "zeit": 0.0, "wellenrichtung": [0.0, 2.0],
                        "wandnormal": [0.0, -8.0] }),
            )
            .unwrap();
        assert!(
            (fuss["sprunghoehe"].as_f64().unwrap() - 1.6).abs() < 1e-6,
            "{fuss}"
        );
        assert_eq!(fuss["treffer"], json!(1.0));
        assert_eq!(fuss["schaum"], json!(1.0));
        // Ueber der Sprunggrenze plus Zehenbreit bleibt die Wand trocken.
        let hoch = ctx
            .call(
                "meer.anschlag",
                json!({ "wellenhoehe": 2.0, "zeit": 0.0, "ueber_wasser": 1.65 }),
            )
            .unwrap();
        assert_eq!(hoch["treffer"], json!(0.0));
        assert_eq!(hoch["schaum"], json!(0.0));
        // Nie ueber das Ziel: 30 m Sturmsee laufen hoechstens 24 m an.
        let sturm = ctx
            .call("meer.anschlag", json!({ "wellenhoehe": 30.0, "zeit": 0.0 }))
            .unwrap();
        assert!(
            sturm["sprunghoehe"].as_f64().unwrap() <= 24.000001,
            "{sturm}"
        );
    }

    #[test]
    fn anschlag_goldstempel_sitzen() {
        // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-24).
        let ctx = welt("anschlag-gold");
        let v = ctx.call("meer.anschlag", json!({})).unwrap();
        assert_eq!(v["wert_stempel"], json!("3b571e6562373cca"));
        let v = ctx
            .call("meer.anschlag", json!({ "zeit": 4.4, "wellenhoehe": 2.0 }))
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("e47f9d285980020a"));
        let v = ctx
            .call(
                "meer.anschlag",
                json!({ "wellenhoehe": 3.25, "wellenlaenge": 90.0, "zeit": 1.0,
                        "wellenrichtung": [1.0, 1.0], "wandnormal": [0.0, -1.0],
                        "ueber_wasser": 0.8 }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("92072252fe8157e3"));
        let v = ctx
            .call("meer.anschlag", json!({ "wellenhoehe": 0.0, "zeit": 0.0 }))
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("233c1db507582ad3"));
    }

    #[test]
    fn anschlag_waechter_wachen() {
        let ctx = welt("anschlag-wachen");
        for gabe in [
            json!({ "wellenhoehe": 31.0 }),
            json!({ "wellenhoehe": "sand" }),
            json!({ "wellenlaenge": 0.0 }),
            json!({ "zeit": -1.0 }),
            json!({ "zeit": 1e7 }),
            json!({ "wellenrichtung": [0.0, 0.0] }),
            json!({ "wandnormal": [0.0, 0.0] }),
            json!({ "wellenrichtung": [1.0] }),
            json!({ "wandnormal": "lotrecht" }),
            json!({ "ueber_wasser": 101.0 }),
        ] {
            assert!(
                ctx.call("meer.anschlag", gabe.clone()).is_err(),
                "abgelehnt? {gabe}"
            );
        }
        // Zwillinge: zweimal gleiche Gaben, bitgleich Meldung.
        for gabe in [
            json!({ "zeit": 3.5 }),
            json!({ "wellenhoehe": 2.75, "wellenlaenge": 77.0, "zeit": 5.25,
                    "wellenrichtung": [-1.0, 2.0], "ueber_wasser": 0.5 }),
        ] {
            let a = ctx.call("meer.anschlag", gabe.clone()).unwrap();
            let b = ctx.call("meer.anschlag", gabe).unwrap();
            assert_eq!(a, b, "meer.anschlag meldete zwei Wahrheiten");
        }
    }

    // ── M25 Tubes: `meer.walze` ──────────────────────────────────────

    #[test]
    fn walze_typus_und_roehre() {
        let ctx = welt("walze-typus");
        // Vorgabe (2 m See in 3,5 m Wasser, rel 4/7): die Walze steht
        // mit voller Wölbung — Länge 1,6·H, Höhe 0,55·H.
        let v = ctx.call("meer.walze", json!({})).unwrap();
        assert_eq!(v["typus"], json!("rollend"));
        assert_eq!(v["rollend"], json!(1.0));
        assert_eq!(v["woelbung"], json!(1.0));
        assert_eq!(v["spuelend"], json!(0.0));
        assert_eq!(v["stossend"], json!(0.0));
        assert!(
            (v["roehrenlaenge"].as_f64().unwrap() - 3.2).abs() < 1e-6,
            "{v}"
        );
        // Tiefe See, niedrige Welle: spülend, keine Walze.
        let tief = ctx
            .call(
                "meer.walze",
                json!({ "wellenhoehe": 1.0, "wassertiefe": 10.0 }),
            )
            .unwrap();
        assert_eq!(tief["typus"], json!("spuelend"));
        assert_eq!(tief["woelbung"], json!(0.0));
        assert_eq!(tief["roehrenlaenge"], json!(0.0));
        // Sehr seicht: stoßend, keine Walze.
        let flach = ctx
            .call(
                "meer.walze",
                json!({ "wellenhoehe": 3.0, "wassertiefe": 0.6 }),
            )
            .unwrap();
        assert_eq!(flach["typus"], json!("stossend"));
        assert_eq!(flach["woelbung"], json!(0.0));
        // Glatte See: spülend und bitgenau ohne Walze.
        let glatt = ctx
            .call("meer.walze", json!({ "wellenhoehe": 0.0 }))
            .unwrap();
        assert_eq!(glatt["typus"], json!("spuelend"));
        assert_eq!(glatt["woelbung"], json!(0.0));
        assert_eq!(glatt["roehrenhoehe"], json!(0.0));
    }

    #[test]
    fn walze_goldstempel_sitzen() {
        // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-24).
        let ctx = welt("walze-gold");
        let v = ctx.call("meer.walze", json!({})).unwrap();
        assert_eq!(v["wert_stempel"], json!("68cd4a2d07657299"));
        let v = ctx
            .call(
                "meer.walze",
                json!({ "wellenhoehe": 1.0, "wassertiefe": 10.0 }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("1efab8a35ddc683e"));
        let v = ctx
            .call(
                "meer.walze",
                json!({ "wellenhoehe": 2.75, "wassertiefe": 4.0 }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("7f85a3bdc2dbec23"));
        let v = ctx
            .call(
                "meer.walze",
                json!({ "wellenhoehe": 3.0, "wassertiefe": 0.6 }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("bfd9c918819e7bec"));
    }

    #[test]
    fn walze_waechter_wachen() {
        let ctx = welt("walze-wachen");
        for gabe in [
            json!({ "wellenhoehe": 31.0 }),
            json!({ "wellenhoehe": "sand" }),
            json!({ "wellenhoehe": -0.5 }),
            json!({ "wassertiefe": 0.1 }),
            json!({ "wassertiefe": 101.0 }),
            json!({ "wassertiefe": null }),
        ] {
            assert!(
                ctx.call("meer.walze", gabe.clone()).is_err(),
                "abgelehnt? {gabe}"
            );
        }
        // Zwillinge: zweimal gleiche Gaben, bitgleich Meldung.
        for gabe in [
            json!({ "wellenhoehe": 2.25, "wassertiefe": 3.75 }),
            json!({ "wellenhoehe": 1.5 }),
        ] {
            let a = ctx.call("meer.walze", gabe.clone()).unwrap();
            let b = ctx.call("meer.walze", gabe).unwrap();
            assert_eq!(a, b, "meer.walze meldete zwei Wahrheiten");
        }
    }

    // ── M25 Treiber: `meer.treiber` ─────────────────────────────────

    #[test]
    fn treiber_reiten_und_sinken() {
        let ctx = welt("treiber-reiten");
        // Wind 10 m/s schiebt ein Blatt 10 Sekunden lang: 0,02 · 10
        // · 10 = 2 m Drift — die Marke aus dem Strom-Kern.
        let v = ctx
            .call(
                "meer.treiber",
                json!({ "x": 10.0, "z": -4.0, "wind": [10.0, 0.0], "wellenhoehe": 0.0,
                        "riss_dichte": 0.0, "schritte": 10 }),
            )
            .unwrap();
        assert_eq!(v["status"], json!("schwimmt"));
        let zustand = v["zustand"].as_array().unwrap();
        assert!((zustand[0].as_f64().unwrap() - 12.0).abs() < 1e-4, "{v}");
        assert_eq!(zustand[1], json!(-4.0));
        assert_eq!(zustand[2], json!(0.0));
        // Quarz-Koernchen (Dichte 2,6) sackt in ruhiger Brandung und
        // liegt am Ende auf der 5-m-Sohle — liegen rueettelt nicht.
        let sackt = ctx
            .call(
                "meer.treiber",
                json!({ "tiefe": 1.0, "dichte": 2.6, "wellenhoehe": 0.0,
                        "riss_dichte": 0.0, "sohle": 5.0, "schritte": 30 }),
            )
            .unwrap();
        assert_eq!(sackt["status"], json!("sackt"));
        assert_eq!(sackt["sinkrate"], json!(0.07999999821186066));
        let fest = ctx
            .call(
                "meer.treiber",
                json!({ "tiefe": sackt["zustand"][2], "dichte": 2.6, "wellenhoehe": 0.0,
                        "riss_dichte": 0.0, "sohle": 5.0, "schritte": 60 }),
            )
            .unwrap();
        assert_eq!(fest["status"], json!("liegt"));
        assert_eq!(fest["zustand"][2], json!(5.0));
    }

    #[test]
    fn treiber_ruhr_sich_nicht_wo_ruhe_herrscht() {
        let ctx = welt("treiber-ruhe");
        // Ruhiges Feld, Dichte exakt 1: bitgenau still — Ort, Tiefe,
        // Geschwindigkeit und Sinkrate bleiben, wie sie waren.
        let v = ctx
            .call(
                "meer.treiber",
                json!({ "x": 3.25, "z": -7.5, "tiefe": 2.0, "dichte": 1.0,
                        "wellenhoehe": 0.0, "riss_dichte": 0.0,
                        "sohle": 10.0, "dt": 0.25, "schritte": 100 }),
            )
            .unwrap();
        assert_eq!(v["zustand"][0], json!(3.25));
        assert_eq!(v["zustand"][1], json!(-7.5));
        assert_eq!(v["zustand"][2], json!(2.0));
        assert_eq!(v["geschwindigkeit"], json!([0.0, 0.0]));
        assert_eq!(v["sinkrate"], json!(0.0));
    }

    #[test]
    fn treiber_goldstempel_sitzen() {
        // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-24).
        let ctx = welt("treiber-gold");
        let v = ctx.call("meer.treiber", json!({})).unwrap();
        assert_eq!(v["wert_stempel"], json!("04d1d552c44128c3"));
        let v = ctx
            .call(
                "meer.treiber",
                json!({ "x": 10.0, "z": -4.0, "wind": [10.0, 0.0], "wellenhoehe": 0.0,
                        "riss_dichte": 0.0, "schritte": 10 }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("dbdf5463838eed68"));
        let v = ctx
            .call(
                "meer.treiber",
                json!({ "tiefe": 1.0, "dichte": 2.6, "wellenhoehe": 0.0,
                        "riss_dichte": 0.0, "sohle": 5.0, "schritte": 30 }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("33ab5950dc7dd49f"));
        let v = ctx
            .call(
                "meer.treiber",
                json!({ "dichte": 1.0, "wellenhoehe": 0.0, "riss_dichte": 0.0,
                        "schritte": 100 }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("b89d5602464bd018"));
    }

    #[test]
    fn treiber_waechter_wachen() {
        let ctx = welt("treiber-wachen");
        for gabe in [
            json!({ "x": 2e6 }),
            json!({ "tiefe": -0.5 }),
            json!({ "dichte": 0.05 }),
            json!({ "dichte": 9.0 }),
            json!({ "dichte": "blei" }),
            json!({ "sohle": 0.1 }),
            json!({ "dt": -0.5 }),
            json!({ "dt": 11.0 }),
            json!({ "schritte": 1025 }),
            json!({ "schritte": -1 }),
            json!({ "schritte": 1.5 }),
            json!({ "abstand": -1.0 }),
            json!({ "wellenhoehe": 31.0 }),
            json!({ "wind": [1.0] }),
        ] {
            assert!(
                ctx.call("meer.treiber", gabe.clone()).is_err(),
                "abgelehnt? {gabe}"
            );
        }
        // Zwillinge: zweimal gleiche Gaben, bitgleich Meldung.
        for gabe in [
            json!({ "x": 5.0, "z": -5.0, "tiefe": 0.5, "dichte": 1.8,
                    "abstand": 400.0, "wellenhoehe": 2.25, "wellenlaenge": 111.0,
                    "wind": [-3.5, 6.25], "riss_dichte": 0.5, "dt": 0.5, "schritte": 40 }),
            json!({ "dichte": 0.4, "schritte": 5 }),
        ] {
            let a = ctx.call("meer.treiber", gabe.clone()).unwrap();
            let b = ctx.call("meer.treiber", gabe).unwrap();
            assert_eq!(a, b, "meer.treiber meldete zwei Wahrheiten");
        }
    }

    // ── M25 Strand-Sediment: `meer.sediment` ────────────────────────

    #[test]
    fn sediment_eine_wahrheit_der_truebung() {
        let ctx = welt("sediment-wahrheit");
        // Vorgabe (2 m See in 3,5 m Wasser ueber Sand, ruhiger
        // Grund): die Walze wirbelt auf, die Fahne steht.
        let v = ctx.call("meer.sediment", json!({})).unwrap();
        assert_eq!(v["brandung"], json!(1.0));
        let k = v["konzentration"].as_f64().unwrap();
        let l = v["klarheit"].as_f64().unwrap();
        assert!(k > 0.0 && k < 1.0, "{v}");
        // Klarheit und Konzentration sind exakt komplementaer —
        // dieselbe Wahrheit, nicht zwei Regler.
        assert!((k + l - 1.0).abs() < 1e-7, "{v}");
        // Glatte See und Felsboden wirbeln bitgenau nichts auf:
        // Klarheit bleibt 1.0 — dieselbe Zahl, die `meer.truebung`
        // als Vorgabe hat.
        let glatt = ctx
            .call("meer.sediment", json!({ "wellenhoehe": 0.0 }))
            .unwrap();
        assert_eq!(glatt["konzentration"], json!(0.0));
        assert_eq!(glatt["klarheit"], json!(1.0));
        assert_eq!(glatt["kleid"], json!("klar"));
        let fels = ctx
            .call("meer.sediment", json!({ "boden_sandig": 0.0 }))
            .unwrap();
        assert_eq!(fels["brandung"], json!(1.0), "die See bricht trotzdem");
        assert_eq!(fels["konzentration"], json!(0.0));
        assert_eq!(fels["klarheit"], json!(1.0));
        assert_eq!(fels["grundlast"], json!(0.0));
        // Wo das Wasser ruht, baut der Grund auf; ab der
        // Ruhe-Geschwindigkeit rieselt nichts mehr — dafuer bleibt
        // die Fahne in der Schwebe.
        let ruh = &v;
        assert!(ruh["aufbau"].as_f64().unwrap() > 0.0, "{ruh}");
        let zieht = ctx
            .call("meer.sediment", json!({ "strom_betrag": 0.25 }))
            .unwrap();
        assert_eq!(zieht["absetzrate"], json!(0.0));
        assert_eq!(zieht["aufbau"], json!(0.0));
        assert!(
            zieht["konzentration"].as_f64().unwrap() > k,
            "{zieht} vs {ruh}"
        );
    }

    #[test]
    fn sediment_goldstempel_sitzen() {
        // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-24).
        let ctx = welt("sediment-gold");
        let v = ctx.call("meer.sediment", json!({})).unwrap();
        assert_eq!(v["wert_stempel"], json!("12c4636c58823212"));
        let v = ctx
            .call("meer.sediment", json!({ "wellenhoehe": 0.0 }))
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("7d2059a8b8203268"));
        let v = ctx
            .call("meer.sediment", json!({ "boden_sandig": 0.0 }))
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("e2302cf1dda5ad95"));
        let v = ctx
            .call(
                "meer.sediment",
                json!({ "wellenhoehe": 4.0, "wassertiefe": 7.0, "strom_betrag": 0.75 }),
            )
            .unwrap();
        assert_eq!(v["wert_stempel"], json!("689074e9d6e7f4f3"));
    }

    #[test]
    fn sediment_waechter_wachen() {
        let ctx = welt("sediment-wachen");
        for gabe in [
            json!({ "wellenhoehe": 31.0 }),
            json!({ "wellenhoehe": "schlick" }),
            json!({ "wassertiefe": 0.1 }),
            json!({ "wassertiefe": 101.0 }),
            json!({ "boden_sandig": 1.5 }),
            json!({ "boden_sandig": -0.5 }),
            json!({ "strom_betrag": 11.0 }),
            json!({ "strom_betrag": null }),
        ] {
            assert!(
                ctx.call("meer.sediment", gabe.clone()).is_err(),
                "abgelehnt? {gabe}"
            );
        }
        // Zwillinge: zweimal gleiche Gaben, bitgleich Meldung.
        for gabe in [
            json!({ "wellenhoehe": 2.75, "wassertiefe": 4.25, "strom_betrag": 0.75 }),
            json!({ "boden_sandig": 0.5, "wellenhoehe": 3.0, "wassertiefe": 3.6 }),
        ] {
            let a = ctx.call("meer.sediment", gabe.clone()).unwrap();
            let b = ctx.call("meer.sediment", gabe).unwrap();
            assert_eq!(a, b, "meer.sediment meldete zwei Wahrheiten");
        }
    }
}
