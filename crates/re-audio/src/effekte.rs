//! Ton-Kit Kiste 4 — der Effekte-Baukasten: Klangrezepte für
//! Soundeffekte, die das Spiel ruft und der Spieler selbst backt.
//!
//! Ein [`Rezept`] beschreibt einen Ton im Baukasten-Sinne: wie viel
//! Ton und wie viel Rauschen er trägt, welche Frequenz er wo startet
//! und wohin gleitet, wie lang er ist, wie er ansteigt, wie dumpf er
//! klingt und ob er schwankt. [`Rezept::backen`] braut daraus Sample-Rahmen —
//! ganz in der Doktrin des Hauses: nur stücklineare Rechnung, kein
//! Transzendentes, kein System-Zufall. Das Rauschen würfelt eine
//! SplitMix64-Saat (wie die Event-Bank in [`crate::sfx`]), darum
//! würfelt derselbe Samen bitgleich denselben Klang.
//!
//! Die [`vorrat`]-Tafel nennt die fertigen Rezepte des Kastens —
//! Klick, Schritt, Schlag, Explosion, Surren, Piep, Platscher,
//! Wischen — und jeder darf eigene Rezepte dazulegen: alle Zahlen
//! klemmen in [`Rezept::genormt`] in ihre Bereiche, Müll backt nicht,
//! sondern wird Hausmaß.

use crate::wellen::{Welle, SEK_KAPPE};

/// SplitMix64-Schritt (Stahl-Golden-Ratio-Konstante) — dieselbe Quelle
/// wie in [`crate::sfx`]: reine `u64`-Ganzzahlarithmetik, platformfest.
const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

/// Ein SplitMix64-Tritt: neuer Zustand und würfelnischer Wert.
fn wuerfeln(zustand: u64) -> (u64, u64) {
    let z = zustand.wrapping_add(GOLDEN);
    let mut x = z;
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (z, x)
}

/// Das Klangrezept: neun Zahlen, die allesamt klemmen, nie stolpern.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rezept {
    /// Die Tonform des tonalen Anteils.
    pub welle: Welle,
    /// Töner Anteil 0..=1 — der Rest ist Rauschen.
    pub ton: f32,
    /// Startfrequenz in Hz.
    pub freq: f32,
    /// Zielfrequenz in Hz — linear über die Länge geglitten.
    pub freq_ziel: f32,
    /// Länge in Sekunden (0.01..=10).
    pub dauer: f32,
    /// Anstiegszeit in Sekunden (0 = sofort hell).
    pub angriff: f32,
    /// Dämpfung 0..=1 — der Einpol-Filter, 0 hell, 1 dumpf.
    pub klang: f32,
    /// Schwanktiefe 0..=1 (Zittern der Lautstärke).
    pub wanken: f32,
    /// Schwankfrequenz in Hz (0..=40).
    pub wanken_hz: f32,
    /// Stimmton 0..=1 (Autotune-lite, Kiste 7): wie hart die beiden
    /// Frequenzen auf die nächste Stufe der Stimmung gerast werden;
    /// 0 = frei, wie das Rezept sie nennt.
    pub stimmton: f32,
    /// Die Stimmung als Stufen-Tafel (Kiste 7): None = chromatisch
    /// (jede Halbtontufe), Some = eine der Skalen aus
    /// [`crate::noten::skala`]. Wirkt nur mit Stimmton über Null.
    pub stimmung: Option<&'static [i32]>,
}

impl Default for Rezept {
    /// Der schlichte Ton: rechteck, rein tonal, 440 Hz, eine halbe
    /// Sekunde, ohne Rand und ohne Schwank.
    fn default() -> Self {
        Self {
            welle: Welle::Rechteck,
            ton: 1.0,
            freq: 440.0,
            freq_ziel: 440.0,
            dauer: 0.5,
            angriff: 0.0,
            klang: 0.0,
            wanken: 0.0,
            wanken_hz: 0.0,
            stimmton: 0.0,
            stimmung: None,
        }
    }
}

impl Rezept {
    /// Klemmt jede Zahl in ihren Bereich; nicht-endliche Werte fallen
    /// auf das Default-Rezept-Feld zurück (Kiste-1-Disziplin).
    pub fn genormt(mut self) -> Self {
        self.ton = endlich(self.ton, 1.0).clamp(0.0, 1.0);
        self.freq = endlich(self.freq, 440.0).clamp(1.0, 20_000.0);
        self.freq_ziel = endlich(self.freq_ziel, self.freq).clamp(1.0, 20_000.0);
        self.dauer = endlich(self.dauer, 0.5).clamp(0.01, SEK_KAPPE);
        self.angriff = endlich(self.angriff, 0.0).clamp(0.0, SEK_KAPPE);
        self.klang = endlich(self.klang, 0.0).clamp(0.0, 1.0);
        self.wanken = endlich(self.wanken, 0.0).clamp(0.0, 1.0);
        self.wanken_hz = endlich(self.wanken_hz, 0.0).clamp(0.0, 40.0);
        self.stimmton = endlich(self.stimmton, 0.0).clamp(0.0, 1.0);
        self
    }

    /// Setzt die Stimmung (Kiste 7): Stimmton-Anteil und Stufen-Tafel;
    /// Muell beim Anteil fällt auf frei, eine leere Tafel ist chromatisch.
    #[must_use]
    pub fn gestimmt(mut self, anteil: f32, stufen: Option<&'static [i32]>) -> Self {
        self.stimmton = endlich(anteil, 0.0).clamp(0.0, 1.0);
        self.stimmung = stufen.filter(|s| !s.is_empty());
        self
    }

    /// Eine Frequenz in die Stimmung rasten (Kiste 7): der nächste
    /// Stufen-Ton, zu `anteil` überstimmt — der Grundpfad bleibt Stück-
    /// linear, die Suchtafel in [`crate::noten`] braucht kein Transzen-
    /// dentes. Ohne Stimmton oder ohne Zahn bleibt die Frequenz, wie
    /// sie war.
    fn gerast(&self, freq: f32) -> f32 {
        if self.stimmton <= 0.0 {
            return freq;
        }
        let chromatisch = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
        let stufen = self.stimmung.unwrap_or(&chromatisch);
        match crate::noten::naechster_halbton(freq) {
            Some(zahn) => {
                let ziel = crate::noten::note_hz(crate::noten::schnappe(zahn, stufen));
                freq + (ziel - freq) * self.stimmton
            }
            None => freq,
        }
    }

    /// Baut das Rezept aus rohen Zahlen — die Sprache der Tueren:
    /// die acht Zahlen in Feldreihenfolge (`ton, freq, freq_ziel,
    /// dauer, angriff, klang, wanken, wanken_hz`), jede klemmt,
    /// Muell wird Hausmass.
    pub fn baue(welle: Welle, roh: [f32; 8]) -> Self {
        let [ton, freq, freq_ziel, dauer, angriff, klang, wanken, wanken_hz] = roh;
        Self {
            welle,
            ton,
            freq,
            freq_ziel,
            dauer,
            angriff,
            klang,
            wanken,
            wanken_hz,
            stimmton: 0.0,
            stimmung: None,
        }
        .genormt()
    }

    /// Braut die Sample-Rahmen bei der gegebenen Satzrate:
    /// gleitender Ton, würfelndes Rauschen, Einpol-Dämpfung,
    /// Schwankzittern und eine dreieckige Hülle (Anstieg, Verklang).
    /// Stets in -1..=1 — das Spiel darf sich nicht die Ohren brechen.
    pub fn backen(&self, seed: u64, rate: u32) -> Vec<f32> {
        let r = self.genormt();
        // Die Stimmung (Kiste 7): beide Enden der Gleitbahn rasten
        // ein; bei Stimmton 0 bleibt die Bahn, wie sie gerufen war.
        let (start, ziel) = (r.gerast(r.freq), r.gerast(r.freq_ziel));
        let rate = rate.max(1_000) as usize;
        let ramen = ((r.dauer * rate as f32) as usize).max(1);
        let angriff_ram = ((r.angriff * rate as f32) as usize).min(ramen - 1);
        let schritt = 1.0 / rate as f32;
        let mut out = Vec::with_capacity(ramen);
        let (mut ph, mut lfo, mut tief, mut zustand) = (0.0f32, 0.0f32, 0.0f32, seed);
        for i in 0..ramen {
            // Der Ton: Frequenz linear geglitten, Phase stücklinear.
            let anteil = i as f32 / ramen as f32;
            let f = start + (ziel - start) * anteil;
            ph += f * schritt;
            ph -= ph.floor();
            let saege = r.welle.puls(ph);
            // Das Rauschen: ein Wurf je Rahmen, auf -1..=1 gemünzt.
            let (z, wert) = wuerfeln(zustand);
            zustand = z;
            let zischen = (wert >> 40) as f32 / 8_388_608.0 - 1.0;
            let s = r.ton * saege + (1.0 - r.ton) * zischen;
            // Der Einpol-Daempfer: klang = 0 laesst durch, klang = 1
            // schliesst die Eigenecke bis auf ein Hundertstel — der
            // langsame Rest bleibt hörbar, Hausmass backt nie stumm.
            if r.klang > 0.0 {
                tief += (1.0 - r.klang * 0.99) * (s - tief);
            } else {
                tief = s;
            }
            // Der Schwank: ein Dreieck-Zittern hobelt den Pegel.
            lfo += r.wanken_hz * schritt;
            lfo -= lfo.floor();
            let zitter = 1.0 - r.wanken * (0.5 - 0.5 * Welle::Dreieck.puls(lfo));
            // Die Hülle: Anstieg, dann linearer Verklang bis zur letzten Rahm.
            let huelle = if angriff_ram > 0 && i < angriff_ram {
                i as f32 / angriff_ram as f32
            } else {
                (ramen - i) as f32 / (ramen - angriff_ram) as f32
            };
            out.push((tief * zitter * huelle).clamp(-1.0, 1.0));
        }
        out
    }
}

/// Nicht-endliche Zahlen fallen aufs Hausmaß, endliche bleiben.
fn endlich(wert: f32, heil: f32) -> f32 {
    if wert.is_finite() {
        wert
    } else {
        heil
    }
}

/// Die Rezepte des Kastens, mit Namen.
pub fn vorrat() -> &'static [(&'static str, &'static str)] {
    &[
        ("klick", "trockener Nuss-Kurzschlag"),
        ("schritt", "Leder auf Stein"),
        ("schlag", "dumpfer Holzhieb"),
        ("explosion", "Grollen mit Sausende"),
        ("surren", "Werkstattmaschine"),
        ("piep", "heller Melodiebiss"),
        ("platscher", "Wasser vom Kiel"),
        ("wischen", "Besen über Pflaster"),
    ]
}

/// Der Name -> das Rezept; unbekannte Namen finden keins.
pub fn rezept(name: &str) -> Option<Rezept> {
    let r = match name {
        "klick" => Rezept::baue(Welle::Rechteck, [0.0, 1.0, 1.0, 0.02, 0.0, 0.0, 0.0, 0.0]),
        "schritt" => Rezept::baue(
            Welle::Dreieck,
            [0.15, 180.0, 60.0, 0.09, 0.002, 0.6, 0.0, 0.0],
        ),
        "schlag" => Rezept::baue(
            Welle::Saegezahn,
            [0.6, 120.0, 40.0, 0.25, 0.001, 0.75, 0.0, 0.0],
        ),
        "explosion" => Rezept::baue(
            Welle::Saegezahn,
            [0.25, 90.0, 25.0, 1.4, 0.02, 0.9, 0.3, 6.0],
        ),
        "surren" => Rezept::baue(
            Welle::Rechteck,
            [1.0, 110.0, 110.0, 0.8, 0.02, 0.3, 0.6, 24.0],
        ),
        "piep" => Rezept::baue(
            Welle::Dreieck,
            [1.0, 880.0, 880.0, 0.15, 0.01, 0.0, 0.0, 0.0],
        ),
        "platscher" => Rezept::baue(
            Welle::Saegezahn,
            [0.3, 600.0, 90.0, 0.3, 0.005, 0.5, 0.25, 14.0],
        ),
        "wischen" => Rezept::baue(Welle::Rechteck, [0.0, 1.0, 1.0, 0.35, 0.08, 0.85, 0.0, 0.0]),
        _ => return None,
    };
    Some(r)
}

// ── Ton-Kit Kiste 6: neue Künste ───────────────────────────────────
//
// Fünf Klünste auf fertigen Rahmen — dieselbe Doktrin wie das Backen:
// nur stücklineare Rechnung, kein Transzendentes, kein System-Zufall.
// Jede Kunst gibt bei neutraler Zahl genau die Rahmen zurück, die sie
// fand, so daß jeder ältere Weg bitgleich weiterläuft.

/// Ein voller Kreis — die exakte Konstante, kein Transzendentes im Pfad.
const KREIS: f32 = core::f32::consts::TAU;

/// Kehrt die Rahmen um — der Klang läuft rückwärts.
pub fn ruckwaerts(mut wellen: Vec<f32>) -> Vec<f32> {
    wellen.reverse();
    wellen
}

/// Sättigung: hebt leise Töne sanft an und bricht laute weich ab
/// (Stücklinear-KnicksSoftclip mit Knee bei 0,7). `anteil` 0..=1
/// mischt zwischen rein und gesättigt; 0 läßt jede Rahme ungetreten.
pub fn saettige(mut wellen: Vec<f32>, anteil: f32) -> Vec<f32> {
    let a = if anteil.is_finite() {
        anteil.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if a <= 0.0 {
        return wellen;
    }
    for w in wellen.iter_mut() {
        if !w.is_finite() {
            *w = 0.0;
            continue;
        }
        let x = w.abs();
        // weicher Begrenzer: unter dem Knee linear, darüber fallend
        let geknickt = if x <= 0.7 {
            x * (1.0 + a * 0.4)
        } else {
            let ueber = x - 0.7;
            0.7 * (1.0 + a * 0.4) + ueber / (1.0 + ueber * (1.0 + a * 3.0))
        };
        let ziel = geknickt.min(1.0);
        *w = if *w < 0.0 { -ziel } else { ziel };
    }
    wellen
}

/// Einpaß-Ecke: alpha für eine Einpol-Folge bei `hz` Rahmen pro
/// Sekunde — ohne Exponenten, nur Kehrwert (`x / (1 + x)`).
fn alpha(hz: f32, rate: u32) -> f32 {
    let x = KREIS * hz.max(0.0) / rate.max(1) as f32;
    if x.is_finite() {
        x / (1.0 + x)
    } else {
        0.0
    }
}

/// Tiefpaß: nimmt die Höhen (0 = Durchlaß, 1 = harte Dämpfung).
/// `hz` ist die Ecke; Müll und 0 lassen die Rahmen unberührt.
pub fn tiefpass(mut wellen: Vec<f32>, hz: f32, rate: u32) -> Vec<f32> {
    let a = alpha(hz, rate);
    if a <= 0.0 {
        return wellen;
    }
    let mut tief = 0.0f32;
    for w in wellen.iter_mut() {
        let s = if w.is_finite() { *w } else { 0.0 };
        tief += a * (s - tief);
        *w = tief;
    }
    wellen
}

/// Hochpaß: das Gegenstück — der Rest nach dem Abzug. Bei 0 Hz bleibt
/// alles stehen, was reinkam.
pub fn hochpass(wellen: Vec<f32>, hz: f32, rate: u32) -> Vec<f32> {
    if alpha(hz, rate) <= 0.0 {
        return wellen;
    }
    let vor = wellen.clone();
    let tief = tiefpass(wellen, hz, rate);
    vor.iter()
        .zip(tief.iter())
        .map(|(x, t)| (x - t).clamp(-1.0, 1.0))
        .collect()
}

/// Echo: Wiederhall mit eigener Nachklang-Zeit — `zeit` Sekunden bis
/// zum ersten Wurf, `ruck` 0..=1 alshall der Echos, bis einer unter
/// den hörbaren Rand fällt (hart gekappt, damit niemand endlos hallt).
/// Deterministisch und ohne Transzendentes.
pub fn echo(wellen: Vec<f32>, zeit: f32, ruck: f32, rate: u32) -> Vec<f32> {
    let rate = rate.max(1_000) as usize;
    let verz = if zeit.is_finite() {
        (zeit.max(0.0) * rate as f32) as usize
    } else {
        0
    };
    let g = if ruck.is_finite() {
        ruck.clamp(0.0, 0.999)
    } else {
        0.0
    };
    if verz == 0 || g <= 0.0 || wellen.is_empty() {
        return wellen;
    }
    // Der Nachhall: so viele Würfe, bis einer unter den hörbaren Rand
    // fällt — ohne ln, nur wiederholt multipliziert, und der Schwanz
    // ist auf acht Sekunden gedeckelt, damit niemand das RAM zerlegt.
    let mut pegel = 1.0f32;
    let mut wuerfe = 0usize;
    while pegel > 0.01 && wuerfe < 64 {
        pegel *= g;
        wuerfe += 1;
    }
    let schwanz = (verz * wuerfe.max(1)).min(8 * rate);
    let n = wellen.len() + schwanz;
    let mut out = vec![0.0f32; n];
    for (i, w) in wellen.iter().enumerate() {
        out[i] = if w.is_finite() { *w } else { 0.0 };
    }
    for i in verz..n {
        out[i] = (out[i] + ruck * out[i - verz]).clamp(-1.0, 1.0);
    }
    out
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn der_vorrat_kennt_seine_namen() {
        assert_eq!(vorrat().len(), 8);
        for (name, _) in vorrat() {
            let r = rezept(name).unwrap_or_else(|| panic!("Rezept '{name}' fehlt"));
            assert_eq!(r, r.genormt(), "'{name}' steht nicht im Hausmaß");
            assert!(r.ton >= 0.0 && r.ton <= 1.0);
            assert!(r.dauer >= 0.01 && r.dauer <= SEK_KAPPE);
        }
        assert!(rezept("maulorgel").is_none(), "erfundene Namen backt nicht");
    }

    #[test]
    fn das_backen_haelt_laenge_und_rahmen() {
        for (name, _) in vorrat() {
            let r = rezept(name).unwrap();
            for rate in [22_050u32, 44_100, 48_000] {
                let wellen = r.backen(7, rate);
                let soll = (r.dauer * rate as f32) as usize;
                assert!(
                    wellen.len().abs_diff(soll) <= 1,
                    "'{name}' bei {rate}: {} statt ~{soll}",
                    wellen.len()
                );
                for v in &wellen {
                    assert!(
                        v.is_finite() && (-1.0..=1.0).contains(v),
                        "'{name}' malt über den Rand"
                    );
                }
            }
        }
        // Der Ton ist nicht stumm: jedes Rezept hebt die Hand.
        for (name, _) in vorrat() {
            let peak = rezept(name)
                .unwrap()
                .backen(7, 44_100)
                .iter()
                .fold(0.0f32, |m, v| m.max(v.abs()));
            assert!(peak > 0.1, "'{name}' klingt nach nichts ({peak})");
        }
    }

    #[test]
    fn der_samen_mahlt_gleich_und_anders() {
        for (name, _) in vorrat() {
            let r = rezept(name).unwrap();
            let a = r.backen(11, 44_100);
            let b = r.backen(11, 44_100);
            assert_eq!(
                a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                b.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                "'{name}' würfelte dem Samen zwei Wahrheiten"
            );
            if r.ton < 1.0 {
                // Rausch-Träger müssen auf anderer Saat anders klingen.
                let c = r.backen(12, 44_100);
                assert_ne!(
                    a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    c.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    "'{name}' ignoriert seinen Samen"
                );
            }
        }
    }

    #[test]
    fn der_muell_wird_hausmass() {
        let mull = Rezept {
            welle: Welle::Saegezahn,
            ton: f32::NAN,
            freq: -9_000.0,
            freq_ziel: f32::INFINITY,
            dauer: -1.0,
            angriff: 1e9,
            klang: 4.0,
            wanken: f32::NEG_INFINITY,
            wanken_hz: -7.0,
            stimmton: 4.0,
            stimmung: None,
        };
        let heil = mull.genormt();
        assert_eq!(heil.ton, 1.0, "NAN-Ton wird voller Ton");
        assert_eq!(heil.freq, 1.0);
        assert_eq!(
            heil.freq_ziel, 1.0,
            "INFINITY-Ziel faellt auf die Startfrequenz"
        );
        assert_eq!(heil.dauer, 0.01);
        assert_eq!(heil.angriff, SEK_KAPPE);
        assert_eq!(heil.klang, 1.0);
        assert_eq!(heil.wanken, 0.0);
        assert_eq!(heil.wanken_hz, 0.0);
        let wellen = mull.backen(3, 44_100);
        assert!(!wellen.is_empty());
        assert!(wellen
            .iter()
            .all(|v| v.is_finite() && (-1.0..=1.0).contains(v)));
        // Hausmass backt nie stumm: auch der harteste Muell hebt die Hand.
        assert!(
            wellen.iter().fold(0.0f32, |m, v| m.max(v.abs())) > 0.1,
            "der Daempfer hat die Eigenecke ganz geschlossen"
        );
        // Ohne Satzrate backt die loweste erlaubte — nie ein Absturz.
        assert!(!rezept("klick").unwrap().backen(0, 0).is_empty());
    }

    #[test]
    fn der_daempfer_dunkelt_ab() {
        // Derselbe Rausch-Same, einmal hell, einmal dumpf: der Dämpfer
        // muss die Sprünge spürbar glätten — Zahl, nicht Gefühl.
        let hell = Rezept::baue(Welle::Rechteck, [0.0, 1.0, 1.0, 0.2, 0.0, 0.0, 0.0, 0.0]);
        let dumpf = Rezept::baue(Welle::Rechteck, [0.0, 1.0, 1.0, 0.2, 0.0, 0.95, 0.0, 0.0]);
        let kantig = |w: &Vec<f32>| -> f64 {
            w.windows(2)
                .map(|p| (p[1] - p[0]).abs() as f64)
                .sum::<f64>()
                / w.len() as f64
        };
        let k_hell = kantig(&hell.backen(5, 44_100));
        let k_dumpf = kantig(&dumpf.backen(5, 44_100));
        assert!(
            k_dumpf < k_hell * 0.5,
            "der Dämpfer dunkelt nicht ab: {k_dumpf} gegen {k_hell}"
        );
    }

    // ── Kiste 6: neue Künste ───────────────────────────────────────

    #[test]
    fn die_kuenste_kennen_ihre_umkehrzahlen() {
        let wellen = vec![0.1, -0.2, 0.3, -0.4];
        assert_eq!(ruckwaerts(wellen.clone()), vec![-0.4, 0.3, -0.2, 0.1]);
        // neutral laesst jede Kunst die Rahmen, wie sie waren
        assert_eq!(saettige(wellen.clone(), 0.0), wellen);
        assert_eq!(tiefpass(wellen.clone(), 0.0, 48_000), wellen);
        assert_eq!(echo(wellen.clone(), 0.0, 0.5, 48_000), wellen);
        // Muell ist neutral, nie lauter
        assert_eq!(saettige(wellen.clone(), f32::NAN), wellen);
        assert_eq!(echo(wellen.clone(), f32::NAN, f32::NAN, 48_000), wellen);
    }

    #[test]
    fn der_tiefpass_dunkelt_und_der_hochpass_laesst_durch() {
        // Ein Zacken: hell, wenn der Pass zu ist, dumpf, wenn er macht
        let hell: Vec<f32> = (0..64)
            .map(|i| if i % 2 == 0 { 0.8 } else { -0.8 })
            .collect();
        let dunkel = tiefpass(hell.clone(), 800.0, 48_000);
        assert!(
            dunkel.windows(2).all(|f| (f[1] - f[0]).abs() < 0.5),
            "sprunglos"
        );
        // Hochpass: der Gleichanteil bleibt nicht stehen
        let gleich = vec![0.5; 64];
        let hell_out = hochpass(gleich.clone(), 2_000.0, 48_000);
        assert!(
            hell_out[40].abs() < 0.05,
            "Gleichanteil bleibt: {:?}",
            hell_out[40]
        );
        assert_eq!(hochpass(gleich.clone(), 0.0, 48_000), gleich);
    }

    #[test]
    fn das_echo_wirft_wieder_und_verstummt() {
        let puls = vec![0.8; 8];
        let nass = echo(puls.clone(), 0.001, 0.5, 48_000);
        assert!(nass.len() > puls.len(), "der Schwanz fehlt");
        // zweiter Wurf: halb so laut wie der erste
        let zweiter = nass[48];
        assert!(zweiter > 0.1 && zweiter < 0.5, "Wurf: {zweiter}");
        // Der Schwanz verklingt — die letzte Rahme ist hoerbar klein
        assert!(nass[nass.len() - 1].abs() < 0.01);
        // Determinismus: gleicher Ruf, gleiche Bitfolge
        assert_eq!(nass, echo(puls, 0.001, 0.5, 48_000));
    }

    // ── Kiste 7: die Stimmung ──────────────────────────────────────

    #[test]
    fn die_stimmung_rastet_die_freien_frequenzen() {
        // 432 Hz rastet bei vollem Stimmton auf Kammerton A (440 Hz):
        // der Weg ist exakt der einer frei gestimmten 440.
        // 437 Hz ist der naechste Fall: mit vollem Stimmton klingt es
        // wie die rein gerufene 440, ohne Stimmton bleibt es 437.
        let frei = Rezept::baue(
            Welle::Saegezahn,
            [1.0, 437.0, 437.0, 0.25, 0.0, 0.0, 0.0, 0.0],
        );
        let rein = Rezept::baue(
            Welle::Saegezahn,
            [1.0, 440.0, 440.0, 0.25, 0.0, 0.0, 0.0, 0.0],
        );
        assert_eq!(
            frei.to_owned().gestimmt(1.0, None).backen(7, 48_000),
            rein.backen(7, 48_000),
            "437 rastet auf 440"
        );
        // Halber Stimmton: ein Rast, das hoerbar naeher liegt, aber
        // nicht am Ziel steht.
        assert_ne!(
            frei.to_owned().gestimmt(0.5, None).backen(7, 48_000),
            rein.backen(7, 48_000)
        );
        // Stimmton 0 laesst jedes Rezept bitgleich zurueck — die alte
        // Bahn bleibt, wie sie gerufen war.
        let urwuermig = Rezept::baue(Welle::Dreieck, [1.0, 437.0, 511.0, 0.2, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(
            urwuermig.to_owned().gestimmt(0.0, None).backen(3, 48_000),
            urwuermig.backen(3, 48_000)
        );
    }

    #[test]
    fn die_skala_hoelt_zwischen_den_stufen_aus() {
        // Dur laesst die halben Tone nicht zu: 461 Hz (nahe B, aber
        // einen Halbton unter A) rastet in der Dur-Tafel auf A.
        let dur = crate::noten::skala("dur").unwrap();
        let r = Rezept::baue(
            Welle::Saegezahn,
            [1.0, 466.0, 466.0, 0.25, 0.0, 0.0, 0.0, 0.0],
        )
        .gestimmt(1.0, Some(dur));
        let klang = r.backen(11, 48_000);
        // 466 Hz ist ein Bb — in Dur kein Stufen-Ton, also rastet es
        // auf den naechsten Dur-Ton (A = 440), nicht auf B.
        let gerade = Rezept::baue(
            Welle::Saegezahn,
            [1.0, 440.0, 440.0, 0.25, 0.0, 0.0, 0.0, 0.0],
        )
        .backen(11, 48_000);
        assert_eq!(klang, gerade, "Dur nimmt die Saehne");
        // Muell ist neutral: NaN-Stimmton rastet nicht, leere Tafel
        // ist chromatisch.
        let muell = Rezept::default().gestimmt(f32::NAN, Some(&[]));
        assert_eq!(muell.stimmton, 0.0);
        assert!(muell.stimmung.is_none());
    }
}
