//! M28 Kiste 2 — die Welt: ein Same, ein Hafen, auf jeder Maschine
//! derselbe.
//!
//! Die Demo-Tour braucht ihren Hafen als *bewiesene* Welt: ein
//! M12-Terrain-Same, eine Landschaftsbemalung und M14-Wasser —
//! dieselben Kerne, die Panel und Türen schon fahren, hier zu einem
//! Ort gefügt. Der Kern ist reine CPU-Hausarithmetik (f64, nur
//! `+ - * /`, `sqrt`): gleicher Same, bitgleicher Hafen — und der
//! eingebaute Teil (Kesselaushebung und Kai-Deck) wohnt auf *jedem*
//! Same bitgleich; nur das Land darumherum würfelt der Same.
//!
//! ## Die drei Wahrheiten
//!
//! * **Grund** — [`Hafen::boden`] nimmt das echte M11/M12-Value-
//!   Rauschen ([`crate::terrain::rauschen`], vier Okaven, Amplitude
//!   3 m um 2,5 m Fuß) und schneidet dann den Hafenkessel aus: eine
//!   Wurfschüssel `3,5 · (1 - (r/R)²)` um den Feldmittelpunkt, Rand-
//!   radius R = 8,5 Maschen. Wo der Grund unter die Wasserlinie
//!   (1,0 m) sinkt, steht Wasser; das Ufer wellt darum mit dem Same.
//! * **Kai** — der Ring R < r ≤ R + 1,5 wird *gebaut*: der Deck
//!   steht plan auf 1,5 m, eine halbe Metrier über der Wasserlinie.
//!   Das ist der Same-unabhängige Teil des Hafens; die Tore unten
//!   nageln ihn fest.
//! * **Wasser** — [`wasser`] legt eine [`crate::flachwasser::FlachKarte`]
//!   über das Becken (Tiefe = max(0, Wasserlinie - Grund); Land bleibt
//!   Tiefe 0 und blockiert jeden Fluss), und führt sie mit dem echten
//!   M14-Löser: Ruhe bleibt bitgenau null, ein Quellpuls wallt, und
//!   auf allen Land-Zellen steht die Oberfläche den ganzen Lauf über
//!   exakt still — der Löser kennt Land nur als Mauer.
//!
//! ## Die Bemalung
//!
//! [`bemalung`] klassifiziert je Zelle nach der *ersten* treffernden
//! Regel (Liste entscheidet, keine Schätzung): Kai im Ring, Grund
//! unterm Wasser, Fels bei Neigung über der Schwelle, Strand im
//! schmalen Band über der Wasserlinie, sonst Wiese. Dieselbe Bemalung
//! auf jeder Maschine, weil dieselbe Arithmetik.

use crate::flachwasser::FlachKarte;
use crate::terrain::rauschen;

/// Die Wasserlinie des Hafens in Metern.
pub const WASSERLINIE: f64 = 1.0;
/// Der feste Fuß des Landes unter dem Rauschen (m).
pub const FUSS: f64 = 2.5;
/// Die Rauschamplitude des Landes (m; Gesamtspanne ±1,5).
pub const AUSSCHLAG: f64 = 3.0;
/// Der Kesselradius in Maschen.
pub const KESSEL_R: f64 = 8.5;
/// Die tiefste Aushebung des Kessels in Metern.
pub const KESSEL_TIEFE: f64 = 3.5;
/// Der Kai-Deck über der Wasserlinie (m).
pub const KAI_UEBER: f64 = 0.5;
/// Die Ringbreite des Kais in Maschen.
pub const KAI_BREITE: f64 = 1.5;
/// Neigung (m/m), ab der die Bemalung Fels ruft.
pub const FELS_NEIGUNG: f64 = 0.22;
/// Die Strandbandbreite über der Wasserlinie (m).
pub const STRAND_BAND: f64 = 0.45;

/// Der Hafenplan: ein Same auf einem Zweierpotenz-Raster.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hafen {
    /// Der M12-Terrain-Same — er würfelt nur das Land, nicht den Hafen.
    pub samen: u64,
    /// Rasterkantenlänge (Zweierpotenz 8..=64, wie im Flachwasser).
    pub kanten: usize,
    /// Maschenweite in Metern (1..=50).
    pub masche: f64,
}

/// Der Belag einer Zelle — die Landschaftsbemalung; die erste
/// treffernde Regel gewinnt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Belag {
    /// Unter der Wasserlinie: Hafenbecken-Grund.
    Grund,
    /// Der gebaute Kai-Ring.
    Kai,
    /// Flaches Uferband über der Wasserlinie.
    Strand,
    /// Neigung über [`FELS_NEIGUNG`].
    Fels,
    /// Der stille Rest.
    Wiese,
}

impl Belag {
    /// Der Byte-Code für Stempel und Serialisierung.
    pub fn code(self) -> u8 {
        match self {
            Belag::Grund => 0,
            Belag::Kai => 1,
            Belag::Strand => 2,
            Belag::Fels => 3,
            Belag::Wiese => 4,
        }
    }
}

impl Hafen {
    /// Prüft den Plan: Zweierpotenz 8..=64 wie im Flachwasser, Masche
    /// 1..=50 m.
    pub fn pruefe(&self) -> Result<(), String> {
        let k = self.kanten;
        if !(8..=64).contains(&k) || k & k.saturating_sub(1) != 0 {
            return Err(format!("Hafen: Kantenlaenge {k} nicht Zweierpotenz 8..=64"));
        }
        if !(self.masche.is_finite() && (1.0..=50.0).contains(&self.masche)) {
            return Err("Hafen: Masche muss zwischen 1 und 50 Metern liegen".into());
        }
        Ok(())
    }

    /// Der Abstand einer Zelle vom Feldmittelpunkt, in Maschen.
    pub fn abstand(&self, x: usize, z: usize) -> f64 {
        let m = (self.kanten - 1) as f64 / 2.0;
        let dx = x as f64 - m;
        let dz = z as f64 - m;
        (dx * dx + dz * dz).sqrt()
    }

    /// Ist die Zelle im gebauten Kai-Ring?
    pub fn ist_kai(&self, x: usize, z: usize) -> bool {
        let r = self.abstand(x, z);
        r > KESSEL_R && r <= KESSEL_R + KAI_BREITE
    }

    /// Die Kesselaushebung einer Zelle in Metern (same-unabhängig):
    /// Wurfschüssel `KESSEL_TIEFE · (1 - (r/R)²)`, außerhalb null.
    pub fn aushebung(&self, x: usize, z: usize) -> f64 {
        let r = self.abstand(x, z) / KESSEL_R;
        if r < 1.0 {
            KESSEL_TIEFE * (1.0 - r * r)
        } else {
            0.0
        }
    }

    /// Der Grund einer Zelle in Metern über Feldnull: Rauschland,
    /// Kessel ausgeschält, und wo der Kai steht, der planierte Deck
    /// (plant genau und same-unabhängig).
    pub fn boden(&self, x: usize, z: usize) -> f64 {
        if self.ist_kai(x, z) {
            return WASSERLINIE + KAI_UEBER;
        }
        let n = self.kanten as f32;
        let rausch = rauschen(self.samen, 4, (x as f32 + 0.5) / n, (z as f32 + 0.5) / n) as f64;
        FUSS + AUSSCHLAG * rausch - self.aushebung(x, z)
    }

    /// Das Grundfeld, Zeile für Zeile (z zuerst, x am schnellsten).
    pub fn grund_feld(&self) -> Vec<f64> {
        let mut feld = Vec::with_capacity(self.kanten * self.kanten);
        for z in 0..self.kanten {
            for x in 0..self.kanten {
                feld.push(self.boden(x, z));
            }
        }
        feld
    }
}

/// Die Neigung einer Zelle: der größte Höhenunterschied zu ihren vier
/// Nachbarn, geteilt durch die Masche (fehlende Randnachbarn zählen
/// nicht mit).
pub fn neigung(grund: &[f64], kanten: usize, masche: f64, x: usize, z: usize) -> f64 {
    let i = z * kanten + x;
    let mut max_d = 0.0f64;
    for (dx, dz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
        let nx = x as i64 + dx;
        let nz = z as i64 + dz;
        if nx < 0 || nz < 0 || nx >= kanten as i64 || nz >= kanten as i64 {
            continue;
        }
        let j = nz as usize * kanten + nx as usize;
        let d = (grund[i] - grund[j]).abs();
        if d > max_d {
            max_d = d;
        }
    }
    max_d / masche
}

/// Die Landschaftsbemalung über einem Grundfeld — die erste
/// treffernde Regel entscheidet, in dieser Liste und nirgends sonst.
pub fn bemalung(hafen: &Hafen, grund: &[f64]) -> Vec<Belag> {
    let n = hafen.kanten;
    let mut feld = Vec::with_capacity(n * n);
    for z in 0..n {
        for x in 0..n {
            let belag = if hafen.ist_kai(x, z) {
                Belag::Kai
            } else if grund[z * n + x] < WASSERLINIE {
                Belag::Grund
            } else if neigung(grund, n, hafen.masche, x, z) >= FELS_NEIGUNG {
                Belag::Fels
            } else if grund[z * n + x] < WASSERLINIE + STRAND_BAND {
                Belag::Strand
            } else {
                Belag::Wiese
            };
            feld.push(belag);
        }
    }
    feld
}

/// Das Wasserbecken über dem Grundfeld: der Hafen füllt sich bis zur
/// Wasserlinie (Land bleibt Tiefe 0), und die M14-Karte führt
/// `schritte` Takte — mit optionalem Quellpuls `(x, z, amp)` vor dem
/// ersten Takt. Der Zeitschritt stammt aus einer See-Tiefe über der
/// echten Beckentiefe und bleibt damit stets unter der CFL-Grenze
/// des Hafens — lieber eine Spur kleiner als je zu grob.
pub fn wasser(
    hafen: &Hafen,
    grund: &[f64],
    schritte: u64,
    quelle: Option<(usize, usize, f64)>,
) -> Result<FlachKarte, String> {
    hafen.pruefe()?;
    let n = hafen.kanten;
    let tiefste = grund
        .iter()
        .fold(0.0f64, |acc, g| acc.max((WASSERLINIE - g).max(0.0)));
    if tiefste <= 0.0 {
        return Err("Hafen: kein Wasser im Becken".into());
    }
    let mut karte = FlachKarte::setze(n, hafen.masche, tiefste * 2.0, 0.0)?;
    for (t, g) in karte.tiefe.iter_mut().zip(grund) {
        *t = (WASSERLINIE - g).max(0.0);
    }
    if let Some((qx, qz, amp)) = quelle {
        karte.quelle(qx, qz, amp)?;
    }
    for _ in 0..schritte {
        karte.schritt()?;
    }
    Ok(karte)
}

/// Der FNV-1a-Stempel über ein f64-Feld — die Bits der Werte, in
/// Zeilenordnung, ohne jede Rundungs-Lotterie.
pub fn stempel_feld(feld: &[f64]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for v in feld {
        for b in v.to_bits().to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
    }
    h
}

/// Der FNV-1a-Stempel über eine Belagfolge.
pub fn stempel_belag(feld: &[Belag]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in feld {
        h ^= b.code() as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hafen(samen: u64) -> Hafen {
        Hafen {
            samen,
            kanten: 32,
            masche: 2.0,
        }
    }

    #[test]
    fn gleicher_same_baut_bitgleich() {
        let a = hafen(7);
        let b = hafen(7);
        let ga = a.grund_feld();
        let gb = b.grund_feld();
        assert_eq!(
            ga.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            gb.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            "derselbe Same, bitgleicher Grund"
        );
        assert_eq!(stempel_feld(&ga), stempel_feld(&gb));
        assert_eq!(
            stempel_belag(&bemalung(&a, &ga)),
            stempel_belag(&bemalung(&b, &gb))
        );
    }

    #[test]
    fn der_hafen_wohnt_auf_jedem_same_gleich() {
        // Zwei Same: das Land würfelt verschieden, der eingebaute
        // Hafen nicht — Kesselprofil und Kai-Deck sind treu.
        let a = hafen(7);
        let b = hafen(1234);
        assert_ne!(stempel_feld(&a.grund_feld()), stempel_feld(&b.grund_feld()));
        for z in 0..32 {
            for x in 0..32 {
                assert_eq!(
                    a.aushebung(x, z).to_bits(),
                    b.aushebung(x, z).to_bits(),
                    "Kesselaushebung ({x},{z}) darf nicht würfeln"
                );
                assert_eq!(a.ist_kai(x, z), b.ist_kai(x, z));
                if a.ist_kai(x, z) {
                    assert_eq!(a.boden(x, z), WASSERLINIE + KAI_UEBER, "planer Kai-Deck");
                    assert_eq!(b.boden(x, z), a.boden(x, z), "derselbe Deck auf jedem Same");
                }
            }
        }
    }

    #[test]
    fn stille_bucht_ruht_bitgenau() {
        let h = hafen(7);
        let grund = h.grund_feld();
        let karte = wasser(&h, &grund, 60, None).unwrap();
        assert!(
            karte.eta.iter().all(|e| *e == 0.0),
            "Ruhe bleibt Ruhe — kein Schwingen aus dem Nichts"
        );
        assert!(karte.zeit > 0.0, "die Uhr lief trotzdem");
    }

    #[test]
    fn die_welle_reitet_und_land_bleibt_trocken() {
        let h = hafen(7);
        let grund = h.grund_feld();
        let m = (h.kanten - 1) / 2;
        let karte = wasser(&h, &grund, 40, Some((m, m, 0.8))).unwrap();
        assert!(
            karte.eta.iter().any(|e| *e != 0.0),
            "der Quellpuls muss wallen"
        );
        // Land (Tiefe 0) kennt nur Mauer: auf jeder trockenen Zelle
        // steht die Oberfläche den ganzen Lauf über exakt still.
        for (i, g) in grund.iter().enumerate() {
            if g >= &WASSERLINIE {
                assert_eq!(karte.eta[i], 0.0, "Zelle {i} ist Land und bleibt trocken");
            }
        }
        // Und der Lauf ist von Lauf zu Lauf bitgleich.
        let nochmal = wasser(&h, &grund, 40, Some((m, m, 0.8))).unwrap();
        assert_eq!(stempel_feld(&karte.eta), stempel_feld(&nochmal.eta));
    }

    #[test]
    fn bemalung_erste_regel_gewinnt() {
        let h = hafen(7);
        let grund = h.grund_feld();
        let lack = bemalung(&h, &grund);
        let n = h.kanten;
        let mut an = [0u32; 5];
        for (i, b) in lack.iter().enumerate() {
            an[b.code() as usize] += 1;
            let x = i % n;
            let z = i / n;
            match b {
                Belag::Kai => assert!(h.ist_kai(x, z), "Kai nur im Ring"),
                Belag::Grund => assert!(grund[i] < WASSERLINIE, "Grund nur unterm Wasser"),
                Belag::Strand => {
                    assert!(grund[i] >= WASSERLINIE && grund[i] < WASSERLINIE + STRAND_BAND);
                    assert!(neigung(&grund, n, h.masche, x, z) < FELS_NEIGUNG);
                }
                Belag::Fels => {
                    assert!(neigung(&grund, n, h.masche, x, z) >= FELS_NEIGUNG);
                }
                Belag::Wiese => assert!(grund[i] >= WASSERLINIE),
            }
        }
        assert!(an[Belag::Kai.code() as usize] > 0, "der Kai steht");
        assert!(
            an[Belag::Grund.code() as usize] > 0,
            "das Becken füllt sich"
        );
        assert!(an[Belag::Wiese.code() as usize] > 0, "das Land bleibt grün");
    }

    #[test]
    fn zwei_maschinen_zeichnen_bitgleiche_bytes() {
        // Was eine zweite Maschine abliest: Grund-Bits, Belag-Codes,
        // Wellen-Bits — hier zweimal von Hand aufgebaut, bytegleich.
        let buch = |samen: u64| -> Vec<u8> {
            let h = hafen(samen);
            let grund = h.grund_feld();
            let lack = bemalung(&h, &grund);
            let m = (h.kanten - 1) / 2;
            let karte = wasser(&h, &grund, 40, Some((m, m, 0.5))).unwrap();
            let mut bytes = Vec::new();
            for v in grund.iter().chain(karte.eta.iter()) {
                bytes.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            for b in lack {
                bytes.push(b.code());
            }
            bytes
        };
        assert_eq!(buch(42), buch(42), "derselbe Bauplan, bytegleich");
        assert_ne!(buch(42), buch(43), "anderer Same, anderes Land");
    }

    #[test]
    fn grenzen_wehren_ab_statt_zu_rat() {
        let schief = Hafen {
            samen: 1,
            kanten: 30,
            masche: 2.0,
        };
        assert!(schief.pruefe().is_err(), "30 ist keine Zweierpotenz");
        let grob = Hafen {
            samen: 1,
            kanten: 32,
            masche: 0.5,
        };
        assert!(grob.pruefe().is_err(), "halbe Masche ist keine Hafenmasche");
        // Trockenes Feld: kein Wasser, keine Ausrede.
        let h = hafen(7);
        let trocken = vec![5.0; 32 * 32];
        assert_eq!(
            wasser(&h, &trocken, 1, None).unwrap_err(),
            "Hafen: kein Wasser im Becken"
        );
        // Quelle außerhalb des Blatts: der Löser wehrt, nicht der Hafen.
        let grund = h.grund_feld();
        assert!(wasser(&h, &grund, 1, Some((99, 0, 0.5))).is_err());
    }
}
