//! Ton-Kit Kiste 2 — das Noten-Lattice: ein Halbton-Kamm (note → Hz),
//! Skalen zum Einrasten und ein Zeit-Raster zum Quantisieren.
//!
//! Die Doktrin des Hauses gilt auch hier: kein Logarithmus, kein `pow`.
//! [`note_hz`] zerlegt den Halbton-Abstand zur Kammerton-Achte (69 = A4
//! = 440 Hz) in ganze Oktaven und Zwölftel — die Oktaven sind exakte
//! Bitmuster-Potenzen von 2 (`zwei_hoch`), die Zwölftel stehen als
//! auswendig gelernte Zwölf-Tel-Tafel da. Damit ist die Leiter
//! platformfest: Zwillinge würfeln dieselbe Bitschnur.
//!
//! [`schnappe`] rastet einen Halbton in eine Skala (Knüpfpunkt: der
//! nächste Ton, Gleichstand fällt nach unten), [`naechster_halbton`]
//! findet per Suchlauf — nicht per Logarithmus — den nächsten Kammzahn
//! zu einer Frequenz, und [`raster_zeit`] rundet Zeiten auf ein Treppen-
//! raster. Alles `f32`-Hausarithmetik.

/// Die Zwölftel 2^(r/12) für r 0..=11 — als Literale gesetzt, nicht
/// berechnet; was hier steht, mischt jede Plattform bitgleich.
const ZWOELF_TAFEL: [f64; 12] = [
    1.0,
    1.059_463_094_359_295_3,
    1.122_462_048_309_373,
    1.189_207_115_002_721,
    1.259_921_049_894_873_2,
    1.334_839_854_170_034_4,
    std::f64::consts::SQRT_2, // 2^(6/12) — bitgleich mit dem Nachbarn der Tafel
    1.498_307_076_876_681_5,
    1.587_401_051_968_199_4,
    1.681_792_830_507_429,
    1.781_797_436_280_678_5,
    1.887_748_625_489_264_9,
];

/// Der Kammerton: Halbton 69 ist A4 mit 440 Hz.
pub const KAMMERTON: i32 = 69;

/// Die Leiter endet nicht im Unendlichen: Kammzähne 0..=127.
pub const TIEFSTER: i32 = 0;
/// Der höchste Kammzahn (≈ 12 544 Hz).
pub const HOECHSTER: i32 = 127;

/// 2^q als exaktes Bitmuster: umgebauter Exponent, kein `pow`.
/// Für jedes q, das ein Kammzahn je verlangt (-6..=4), weit im gültigen
/// Feld; auch Grenzen 0..=127 klemmen, bleibt der Vorrat riesig.
fn zwei_hoch(q: i32) -> f64 {
    let exponent = (1023 + q) as u64;
    f64::from_bits(exponent << 52)
}

/// Kammzahn -> Frequenz in Hz: 69 = 440, jede Oktave exakt doppelt.
/// Klemmt auf 0..=127 — Müll gibt es nicht, nur Randzähne.
pub fn note_hz(note: i32) -> f32 {
    let n = note.clamp(TIEFSTER, HOECHSTER);
    let abstand = i64::from(n) - i64::from(KAMMERTON);
    let oktaven = abstand.div_euclid(12);
    let zwoelftel = abstand.rem_euclid(12) as usize;
    // Die Potenz-zwei-Multiplikation ist exakt (nur Exponentenspiel),
    // die Rundung fällt einmal, deterministisch, auf f32.
    (440.0 * ZWOELF_TAFEL[zwoelftel] * zwei_hoch(oktaven as i32)) as f32
}

/// Bekannte Skalen: Name -> Stufen als Halbtöne in der Oktave.
pub fn skala(name: &str) -> Option<&'static [i32]> {
    match name {
        "chromatisch" => Some(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
        "dur" => Some(&[0, 2, 4, 5, 7, 9, 11]),
        "moll" => Some(&[0, 2, 3, 5, 7, 8, 10]),
        "pentatonisch" => Some(&[0, 3, 5, 7, 10]),
        "blues" => Some(&[0, 3, 5, 6, 7, 10]),
        _ => None,
    }
}

/// Die Namen, die [`skala`] kennt — für Meldungen, die beim Namen nennen.
pub const SKALEN_NAMEN: [&str; 5] = ["chromatisch", "dur", "moll", "pentatonisch", "blues"];

/// Einen Halbton in die Skala einrasten: der nächste Stufen-Ton zählt,
/// über Oktavgrenzen hinweg; wer genau zwischen zwei Stufen steht,
/// rastet nach unten. Unendliche Skalen gibt es nicht, leere Stufen
/// lassen den Ton unverändert.
pub fn schnappe(note: i32, stufen: &[i32]) -> i32 {
    if stufen.is_empty() {
        return note;
    }
    let oktave = i64::from(note).div_euclid(12);
    let rest = i64::from(note).rem_euclid(12);
    let (mut best, mut abstand) = (rest, i64::MAX);
    for &s in stufen {
        let s = i64::from(s).rem_euclid(12);
        // Jede Stufe tritt als ihr selbst und eine Oktave tiefer an;
        // der Aufsteig-Beschluss hält den ersten Fund, Gleichstand
        // gewinnt darum die tiefere Kandidatur.
        for kandidaten in [s, s - 12] {
            let a = (kandidaten - rest).abs();
            if a < abstand {
                abstand = a;
                best = kandidaten;
            }
        }
    }
    (oktave * 12 + best) as i32
}

/// Der nächste Kammzahn zu einer Frequenz — Suchlauf über die Leiter,
/// kein Logarithmus; Gleichstand rastet nach unten. Nicht-endliche und
/// nicht-positive Frequenzen haben keinen Zahn.
pub fn naechster_halbton(freq: f32) -> Option<i32> {
    if !freq.is_finite() || freq <= 0.0 {
        return None;
    }
    let ziel = freq as f64;
    let (mut best, mut abstand) = (TIEFSTER, f64::INFINITY);
    for n in TIEFSTER..=HOECHSTER {
        let a = (note_hz(n) as f64 - ziel).abs();
        if a < abstand {
            abstand = a;
            best = n;
        }
    }
    Some(best)
}

/// Eine Zeit auf ein Trittleiter-Raster runden: die nächste Stufe,
/// Gleichstand rundet vom Nullpunkt weg. Ohne endlichen Schritt oder
/// endliche Zeit bleibt die Zeit, wie sie war.
pub fn raster_zeit(t: f32, schritt: f32) -> f32 {
    if t.is_finite() && schritt.is_finite() && schritt > 0.0 {
        (t / schritt).round() * schritt
    } else {
        t
    }
}

// ── Das Takt-Dokument: Reiten auf dem Schlag-Raster ────────────────

/// Das Haus-Tempo, wenn Muell fragt: 120 Schlaege pro Minute.
pub const STANDARD_BPM: f32 = 120.0;
/// Das Tempo klemmt zwischen 20 und 300 — weiter atmet kein Takt.
const BPM_UNTEN: f32 = 20.0;
const BPM_OBEN: f32 = 300.0;
/// Stufen pro Schlag (Unterteilung) klemmen von 1 bis 16.
const STUFEN_OBEN: u32 = 16;

/// Sekunden pro Schlag: 60 geteilt durchs Tempo. Nicht-endliches Tempo
/// faellt aufs Haus-Tempo, endliches klemmt auf 20..=300 — die Leiter
/// hat Rander, keine Abgruende.
pub fn schlag_zeit(bpm: f32) -> f32 {
    if !bpm.is_finite() {
        return 60.0 / STANDARD_BPM;
    }
    60.0 / bpm.clamp(BPM_UNTEN, BPM_OBEN)
}

/// Sekunden pro Rasterstufe: der Schlag, gleichmaessig in `stufen`
/// Teile geschnitten (Unterteilung 1..=16, 0 gilt als 1).
pub fn stufen_zeit(bpm: f32, stufen: u32) -> f32 {
    let n = stufen.clamp(1, STUFEN_OBEN) as f32;
    schlag_zeit(bpm) / n
}

/// Eine Schlagzahl in Sekunden: Position 0 ist der Anfang, 4 liegt
/// nach vier Schlaegen. Negative und nicht-endliche Zahlen reiten
/// nicht — sie sitzen beim Anfang fest.
pub fn schlag_zu_zeit(schlag: f32, bpm: f32) -> f32 {
    if !schlag.is_finite() || schlag <= 0.0 {
        return 0.0;
    }
    schlag * schlag_zeit(bpm)
}

/// Eine Zeit aufs Takt-Raster hobeln: die naechste Rasterstufe des
/// gegebenen Tempos und der Unterteilung (`raster_zeit` tut den Tritt).
pub fn zeit_auf_stufe(t: f32, bpm: f32, stufen: u32) -> f32 {
    raster_zeit(t, stufen_zeit(bpm, stufen))
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn der_kamm_hat_einen_kammerton() {
        // Anker und Oktaven: Zweierpotenzen rechnen exakt, kein Toleranzspiel.
        assert_eq!(note_hz(69), 440.0);
        assert_eq!(note_hz(81), 880.0, "die Oktave nimmt exakt doppelt");
        assert_eq!(note_hz(57), 220.0);
        assert_eq!(note_hz(93), 1760.0);
        // Kalibrierung gegen auswendig gelernte Referenzen (gleichstuemig).
        assert!(
            (note_hz(60) as f64 - 261.625_6).abs() < 0.01,
            "middle C: {}",
            note_hz(60)
        );
        assert!(
            (note_hz(64) as f64 - 329.627_6).abs() < 0.01,
            "E ueber C: {}",
            note_hz(64)
        );
        // Klemmung: ueber die Leiter hinaus gibt es nur die Randzaehne.
        assert_eq!(note_hz(-99), note_hz(TIEFSTER));
        assert_eq!(note_hz(9999), note_hz(HOECHSTER));
        // Monoton: jeder Schritt geht spuerbar hinauf.
        for n in 1..=HOECHSTER {
            assert!(note_hz(n) > note_hz(n - 1), "Stufe {n} steht tiefer");
        }
    }

    #[test]
    fn die_skala_faengt_jeden_halbton() {
        let dur = skala("dur").unwrap();
        assert_eq!(schnappe(69, dur), 69, "ein Stufen-Ton bleibt");
        assert_eq!(schnappe(70, dur), 69, "GIS schnappt abwaerts");
        assert_eq!(schnappe(71, dur), 71, "H ist Stufen-Ton");
        assert_eq!(schnappe(68, dur), 67, "GIS zwischen G und A: abwaerts");
        // Gleichstand rastet nach unten: D# (63) steht zwischen C# und D.
        assert_eq!(schnappe(63, dur), 62);
        // Ueber die Stufengrenze greift die Skala in die Nachbaroktave.
        let penta = skala("pentatonisch").unwrap();
        assert_eq!(schnappe(71, penta), 70, "H schnappt zum G#-Ton");
        assert_eq!(schnappe(61, penta), 60, "CIS schnappt zum C");
        // Chromatisch ist die Identitaet, unbekannte Namen sind keine.
        let ch = skala("chromatisch").unwrap();
        for n in TIEFSTER..=HOECHSTER {
            assert_eq!(schnappe(n, ch), n);
        }
        assert!(skala("maulorgel").is_none());
        assert_eq!(schnappe(64, &[]), 64, "leere Stufen lassen stehn");
    }

    #[test]
    fn der_suchlauf_findet_den_zahn() {
        assert_eq!(naechster_halbton(440.0), Some(69));
        assert_eq!(naechster_halbton(443.0), Some(69), "knapp drueber");
        assert_eq!(naechster_halbton(466.1637), Some(70), "B flach");
        assert_eq!(naechster_halbton(1.0), Some(TIEFSTER), "Stummel tief");
        assert_eq!(
            naechster_halbton(f32::INFINITY),
            None,
            "Unendlich hat keinen Zahn"
        );
        assert_eq!(naechster_halbton(0.0), None, "Stille hat keinen Zahn");
        assert_eq!(naechster_halbton(f32::NAN), None);
        // Hin und zurueck: jeder Zahn meldet sich selbst als nachsten.
        for n in TIEFSTER..=HOECHSTER {
            assert_eq!(naechster_halbton(note_hz(n)), Some(n), "Zahn {n}");
        }
    }

    #[test]
    fn das_raster_baut_stufen() {
        assert_eq!(raster_zeit(0.6, 0.25), 0.5);
        assert_eq!(raster_zeit(0.63, 0.25), 0.75, "rundet hinauf");
        assert_eq!(raster_zeit(0.5, 0.25), 0.5, "eine Stufe bleibt");
        assert_eq!(raster_zeit(0.375, 0.25), 0.5, "Gleichstand rundet weg");
        assert_eq!(raster_zeit(-0.375, 0.25), -0.5, "vom Nullpunkt weg");
        // Muell rastert nicht: ohne Schritt keine Stufe, ohne Zeit kein Rund.
        assert_eq!(raster_zeit(0.6, 0.0), 0.6);
        assert_eq!(raster_zeit(0.6, -0.25), 0.6);
        assert_eq!(raster_zeit(0.6, f32::NAN), 0.6);
        assert_eq!(raster_zeit(f32::INFINITY, 0.25), f32::INFINITY);
    }

    #[test]
    fn der_kamm_klingt_doppelt_gleich() {
        let leiter = || {
            (TIEFSTER..=HOECHSTER)
                .map(|n| note_hz(n).to_bits())
                .collect::<Vec<u32>>()
        };
        let rastern = || {
            (0..40)
                .map(|i| raster_zeit(i as f32 * 0.031, 0.125).to_bits())
                .collect::<Vec<u32>>()
        };
        assert_eq!(leiter(), leiter(), "der Kamm meldete zwei Wahrheiten");
        assert_eq!(rastern(), rastern(), "das Raster meldete zwei Wahrheiten");
    }

    #[test]
    fn der_takt_atmet_stufenweise() {
        // Anker: 120 bpm sind halbe Sekunden pro Schlag, viertelt
        // achtel-Achtel (0,125 s). Zweierpotenzen rechnen exakt.
        assert_eq!(schlag_zeit(120.0), 0.5);
        assert_eq!(stufen_zeit(120.0, 4), 0.125);
        assert_eq!(schlag_zeit(60.0), 1.0);
        // Klemmung und Muell: die Leiter hat Rander, keine Abgruende.
        // Geteilt durchs Tempo kehr sich die Welt um: tiefe Klemme =
        // langster Schlag, hohe Klemme = kurzesten.
        assert_eq!(schlag_zeit(1.0), 60.0 / BPM_UNTEN);
        assert_eq!(schlag_zeit(9999.0), 60.0 / BPM_OBEN);
        assert_eq!(schlag_zeit(0.0), 60.0 / BPM_UNTEN);
        assert_eq!(schlag_zeit(f32::NAN), 0.5, "Muell atmet Haus-Tempo");
        assert_eq!(schlag_zeit(f32::INFINITY), 0.5);
        assert_eq!(stufen_zeit(120.0, 0), 0.5, "null Stufen sind eine");
        assert_eq!(stufen_zeit(120.0, 999), schlag_zeit(120.0) / 16.0);
        // Reiten: Schlagzahlen werden Sekunden, Muell sitzt beim Anfang.
        assert_eq!(schlag_zu_zeit(0.0, 120.0), 0.0);
        assert_eq!(schlag_zu_zeit(4.0, 120.0), 2.0);
        // Das Reiten folgt der Schlagzeit auf dem Fuss — identische Rechnung.
        for b in [20.0f32, 60.0, 100.0, 120.0, 137.0, 300.0] {
            assert_eq!(schlag_zu_zeit(4.0, b), 4.0 * schlag_zeit(b));
        }
        assert_eq!(schlag_zu_zeit(-1.0, 120.0), 0.0);
        assert_eq!(schlag_zu_zeit(f32::NAN, 120.0), 0.0);
        // Hobeln: die Zeit sucht die naechste Taktstufe.
        assert_eq!(zeit_auf_stufe(0.6, 120.0, 4), 0.625);
        assert_eq!(zeit_auf_stufe(0.6, 120.0, 2), 0.5);
        assert_eq!(zeit_auf_stufe(f32::INFINITY, 120.0, 4), f32::INFINITY);
    }

    #[test]
    fn der_takt_klingt_doppelt_gleich() {
        let atmen = || {
            [20.0f32, 60.0, 100.0, 120.0, 177.0, 300.0]
                .iter()
                .flat_map(|&b| (1..=16).map(move |s| (b, s)))
                .map(|(b, s)| (schlag_zeit(b).to_bits(), stufen_zeit(b, s).to_bits()))
                .collect::<Vec<(u32, u32)>>()
        };
        let reiten = || {
            (0..64)
                .map(|i| {
                    let schlag = i as f32 * 0.35;
                    (
                        schlag_zu_zeit(schlag, 137.0).to_bits(),
                        zeit_auf_stufe(schlag, 137.0, 4).to_bits(),
                    )
                })
                .collect::<Vec<(u32, u32)>>()
        };
        assert_eq!(atmen(), atmen(), "der Takt meldete zwei Wahrheiten");
        assert_eq!(reiten(), reiten(), "das Reiten meldete zwei Wahrheiten");
    }
}
