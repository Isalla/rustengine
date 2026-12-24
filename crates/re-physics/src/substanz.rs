//! M27 Kiste 1 — die Substanz-Tafel als Quelle.
//!
//! Manche Flüssigkeiten verweigern die Welle: Farbe bewegt sich
//! gleichmäßig, langsam, leise, und zähes Öl häuft sich, statt sich
//! dünn zu machen. Diese Tafel ist die eine Quelle dafür — fünf
//! Stoffe mit je Viskosität, Dichte, Oberflächenspannung, Anhaften,
//! Trocknungszeit und Farbe. Maus, Agentin und Shader trinken aus
//! derselben Zelle: gelesen und gesetzt wird über dieselbe Tafel,
//! damit es nicht zwei Wahrheiten über Honig gibt.
//!
//! Die Zahlen sind ehrliche Näherungswerte aus dem Alltag (Pa·s,
//! kg/m³, N/m), keine Messdaten — die Tafel darf korrigiert werden,
//! und zwar durch ihre eigene Setz-Tür. Alle Rechenwege sind
//! Hausarithmetik: Vergleiche und Bereiche, kein Transzendentes.

/// Die sechs Felder eines Stoffes. `trocknet` ist die Zeit bis zur
/// Haut in Sekunden; `None` heißt: trocknet nie (Wasser, Öl, Honig).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Substanz {
    /// Zähe in Pa·s — Wasser 0,001, Honig spürbar darüber.
    pub viskositaet: f32,
    /// Dichte in kg/m³.
    pub dichte: f32,
    /// Oberflächenspannung in N/m.
    pub oberflaeche: f32,
    /// Anhaften an fremdem Grund (0..1): wie viel bleibt, wenn der
    /// Stoff weiterzieht.
    pub anhaften: f32,
    /// Sekunden bis zur trockenen Haut; `None` = trocknet nie.
    pub trocknet: Option<f32>,
    /// Farbe als RGB (je 0..1) — dieselbe Kappe wie im Material.
    pub farbe: [f32; 3],
}

impl Substanz {
    /// Prüft jedes Feld gegen seinen ehrlichen Bereich. Muell
    /// (NaN, unendlich, außerhalb) sagt mit dem Feldnamen ab.
    pub fn pruefen(&self) -> Result<(), String> {
        if !self.viskositaet.is_finite() || self.viskositaet < 0.0 {
            return Err("substanz: 'viskositaet' braucht endliche Pa·s >= 0".into());
        }
        if !self.dichte.is_finite() || self.dichte <= 0.0 {
            return Err("substanz: 'dichte' braucht endliche kg/m³ > 0".into());
        }
        if !self.oberflaeche.is_finite() || self.oberflaeche < 0.0 {
            return Err("substanz: 'oberflaeche' braucht endliche N/m >= 0".into());
        }
        if !(0.0..=1.0).contains(&self.anhaften) {
            return Err("substanz: 'anhaften' braucht einen Wert in 0..=1".into());
        }
        if let Some(t) = self.trocknet {
            if !t.is_finite() || t < 0.0 {
                return Err("substanz: 'trocknet' braucht endliche Sekunden >= 0".into());
            }
        }
        for (i, k) in self.farbe.iter().enumerate() {
            if !(0.0..=1.0).contains(k) {
                return Err(format!("substanz: farbe[{i}] braucht einen Wert in 0..=1"));
            }
        }
        Ok(())
    }
}

/// Die Namen der Quelle, in Sett-Reihenfolge.
pub fn namen() -> [&'static str; 5] {
    ["wasser", "oel", "farbe", "honig", "schlamm"]
}

/// Der Standard-Stoff eines Namens — ASCII, Groß-/Kleinschreibung
/// egal. Unbekannte Namen haben keinen Standard.
pub fn standard(name: &str) -> Option<Substanz> {
    let n = name.to_ascii_lowercase();
    let stoff = match n.as_str() {
        "wasser" => Substanz {
            viskositaet: 0.001,
            dichte: 1000.0,
            oberflaeche: 0.072,
            anhaften: 0.05,
            trocknet: None,
            farbe: [0.35, 0.55, 0.80],
        },
        "oel" => Substanz {
            viskositaet: 0.5,
            dichte: 900.0,
            oberflaeche: 0.032,
            anhaften: 0.30,
            trocknet: None,
            farbe: [0.60, 0.50, 0.20],
        },
        "farbe" => Substanz {
            viskositaet: 1.5,
            dichte: 1200.0,
            oberflaeche: 0.050,
            anhaften: 0.80,
            trocknet: Some(120.0),
            farbe: [0.80, 0.20, 0.15],
        },
        "honig" => Substanz {
            viskositaet: 8.0,
            dichte: 1420.0,
            oberflaeche: 0.060,
            anhaften: 0.60,
            trocknet: None,
            farbe: [0.85, 0.55, 0.10],
        },
        "schlamm" => Substanz {
            viskositaet: 5.0,
            dichte: 1800.0,
            oberflaeche: 0.050,
            anhaften: 0.70,
            trocknet: Some(600.0),
            farbe: [0.40, 0.30, 0.20],
        },
        _ => return None,
    };
    Some(stoff)
}

/// Die lebende Tafel: die fünf Standard-Stoffe, Feld für Feld
/// korrigierbar — aber nie außer Dienst: jeder Satz braucht einen
/// Stoff, jedes Feld einen ehrlichen Wert.
#[derive(Clone, Debug)]
pub struct Tafel {
    zeilen: Vec<(String, Substanz)>,
}

/// Die acht Setz-Felder.
pub const FELDER: [&str; 8] = [
    "viskositaet",
    "dichte",
    "oberflaeche",
    "anhaften",
    "trocknet",
    "farbe_rot",
    "farbe_gruen",
    "farbe_blau",
];

impl Tafel {
    /// Die Quelle: jede Zeile ihr Standard.
    pub fn quelle() -> Self {
        Self {
            zeilen: namen()
                .iter()
                .map(|n| (n.to_string(), standard(n).expect("die Quelle kennt sich")))
                .collect(),
        }
    }

    /// Der Stand eines Stoffes — Name egal geschrieben.
    pub fn wert(&self, name: &str) -> Option<Substanz> {
        let n = name.to_ascii_lowercase();
        self.zeilen.iter().find(|(z, _)| *z == n).map(|(_, s)| *s)
    }

    /// Alle Zeilen, in Sett-Reihenfolge.
    pub fn zeilen(&self) -> &[(String, Substanz)] {
        &self.zeilen
    }

    /// Ein Feld eines Stoffes setzen; meldet den neuen Stoff. Ein
    /// negatives `trocknet` sagt dem Stoff das Trocknen ganz ab.
    /// Muell, unbekannte Stoffe und unbekannte Felder sagen ab — und
    /// lassen die Tafel unangetastet.
    pub fn setzen(&mut self, name: &str, feld: &str, wert: f32) -> Result<Substanz, String> {
        if !FELDER.contains(&feld) {
            return Err(format!(
                "substanz: unbekanntes Feld '{feld}' — die Tafel kennt {}",
                FELDER.join(", ")
            ));
        }
        let n = name.to_ascii_lowercase();
        let zeile = self
            .zeilen
            .iter_mut()
            .find(|(z, _)| *z == n)
            .ok_or_else(|| format!("substanz: '{name}' steht nicht auf der Tafel"))?;
        let vorher = zeile.1;
        match feld {
            "viskositaet" => zeile.1.viskositaet = wert,
            "dichte" => zeile.1.dichte = wert,
            "oberflaeche" => zeile.1.oberflaeche = wert,
            "anhaften" => zeile.1.anhaften = wert,
            "trocknet" => {
                zeile.1.trocknet = if wert < 0.0 && wert.is_finite() {
                    None
                } else {
                    Some(wert)
                }
            }
            "farbe_rot" => zeile.1.farbe[0] = wert,
            "farbe_gruen" => zeile.1.farbe[1] = wert,
            _ => zeile.1.farbe[2] = wert,
        }
        if let Err(e) = zeile.1.pruefen() {
            zeile.1 = vorher;
            return Err(e);
        }
        Ok(zeile.1)
    }

    /// Die Tafel als Zahlenkette — derselbe Gang in jedem Lauf:
    /// Zeilen in Sett-Reihenfolge, je sechs Werte plus die Haut.
    pub fn kette(&self) -> Vec<f64> {
        let mut werte = Vec::new();
        for (_, s) in &self.zeilen {
            werte.extend_from_slice(&[
                s.viskositaet as f64,
                s.dichte as f64,
                s.oberflaeche as f64,
                s.anhaften as f64,
                s.trocknet.unwrap_or(-1.0) as f64,
                s.farbe[0] as f64,
                s.farbe[1] as f64,
                s.farbe[2] as f64,
            ]);
        }
        werte
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn die_quelle_kennt_fuenf_substanzen() {
        let tafel = Tafel::quelle();
        assert_eq!(tafel.zeilen().len(), 5);
        for (_, s) in tafel.zeilen() {
            s.pruefen().expect("die Quelle steht sauber da");
        }
        // Die Zähe ordnet die Welt: Wasser rinnt, Honig kriecht.
        let v = |n: &str| tafel.wert(n).unwrap().viskositaet;
        assert!(v("wasser") < v("oel"));
        assert!(v("oel") < v("farbe"));
        assert!(v("farbe") < v("schlamm"));
        assert!(v("schlamm") < v("honig"));
        // Wer eine Haut bekommt, nennt eine Zeit; Wasser nie.
        assert!(tafel.wert("wasser").unwrap().trocknet.is_none());
        assert!(tafel.wert("farbe").unwrap().trocknet.is_some());
        // Groß-/Kleinschreibung ist der Tafel egal.
        assert_eq!(tafel.wert("Farbe"), tafel.wert("farbe"));
    }

    #[test]
    fn das_setzen_traegt_das_feld_und_meldet_die_zeile() {
        let mut tafel = Tafel::quelle();
        let neu = tafel.setzen("farbe", "viskositaet", 3.0).expect("setzen");
        assert_eq!(neu.viskositaet, 3.0);
        assert_eq!(tafel.wert("farbe").unwrap().viskositaet, 3.0);
        // Ein negatives 'trocknet' sagt das Trocknen ganz ab.
        let stumm = tafel.setzen("farbe", "trocknet", -1.0).expect("abmelden");
        assert!(stumm.trocknet.is_none());
        // Die Kette folgt dem Stand — gebacken == gesampelt.
        assert_eq!(
            tafel.kette()[0..8][..],
            tafel.zeilen()[0].1.kette_zeile()[..],
            "die Kette muss mit der ersten Zeile sprechen"
        );
    }

    impl Substanz {
        /// Die eigene Zeile als Kette — derselbe Gang wie `Tafel::kette`.
        fn kette_zeile(&self) -> Vec<f64> {
            vec![
                self.viskositaet as f64,
                self.dichte as f64,
                self.oberflaeche as f64,
                self.anhaften as f64,
                self.trocknet.unwrap_or(-1.0) as f64,
                self.farbe[0] as f64,
                self.farbe[1] as f64,
                self.farbe[2] as f64,
            ]
        }
    }

    #[test]
    fn muell_feld_stoff_und_name_sagen_ab() {
        let mut tafel = Tafel::quelle();
        let vorher = tafel.kette();
        // Muell im Wert.
        assert!(tafel.setzen("wasser", "viskositaet", f32::NAN).is_err());
        assert!(tafel.setzen("wasser", "dichte", -5.0).is_err());
        assert!(tafel.setzen("oel", "anhaften", 1.5).is_err());
        assert!(tafel.setzen("honig", "farbe_blau", 2.0).is_err());
        // Unbekanntes Feld und unbekannter Name sagen ab.
        assert!(tafel.setzen("farbe", "zaehler", 1.0).is_err());
        assert!(tafel.setzen("Quecksilber", "dichte", 1.0).is_err());
        assert!(standard("Quecksilber").is_none());
        assert_eq!(tafel.kette(), vorher, "jede Absage ließ die Tafel heil");
    }
}
