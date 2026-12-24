//! M27 Kiste 3 — Tropfen an der Wand: Kriechen, Bahnen, Häute.
//!
//! Ein Dünnfilm auf dem Boden darf sich verteilen; an der Wand zieht
//! die Schwerkraft. Dieser Löser schiebt pro Schritt nur abwärts —
//! die Geschwindigkeit wächst mit der Kubik der Dicke und fällt mit
//! der Zähigkeit, genau wie im Dünnfilm. Was eine Reihe benetzt,
//! lässt eine Bahn zurück: ein Zehntel der höchsten Dicke, die diese
//! Reihe je trug, haftet ihr für immer an — skaliert mit dem
//! Anhaften aus der Substanz-Tafel. Farbe malt so eine sichtbare
//! Bahn, Wasser rinnt fast spurlos. Und wer eine Trocknungszeit
//! hat, den überkommt mit der Ruhe eine Haut: was trocken ist,
//! fließt nicht mehr und hält, was man anfasst — frischer Nachschub
//! weicht die Haut wieder auf.
//!
//! Alles daran ist Hausarithmetik: `+ - * /`, `min`, `max`,
//! Vergleiche. Die Kappe pro Schritt (die Hälfte des Zellinhalts)
//! hält den Frontsatz ehrlich: keine Stufe springt über mehr als
//! eine Zelle, und zwei Läufe melden bitgleich dieselbe Welt.
//!
//! Ehrlich: die Wand ist hier eine einspurige Kolonne — Ecken im
//! Grundriss, Spritzer und das Abfärben an M16-Materialien folgen,
//! sobald der Löser eine Tür in die Szene hat.

use crate::duennfilm::{Film, DICKE_MASSTAB, KRIECH};

/// Die Kappe des Abflusses: höchstens die Hälfte des fliessenden
/// Inhalts wandert pro Schritt eine Stufe tiefer. Darin steckt der
/// Frontsatz — die Front rückt nie über eine Zelle pro Schritt.
pub const ABFLUSS_KAPPE: f32 = 0.5;

/// Der Bahnfaktor: wie viel von der höchsten Dicke, die eine Reihe
/// je trug, ihr dauerhaft als Bahn anhaftet — eins zu eins Skala
/// des Anhaftens. Ein Zehntel ist ein Hausmaß.
pub const BAHN_FAKTOR: f32 = 0.1;

/// Eine vertikale Kolonne Schichtdicke: `zellen` Reihen von oben
/// (0) nach unten, je `masche` Meter hoch, ein Stoff über die ganze
/// Wand. Unten ist die Ecke: dort sammelt sich, was ausläuft.
#[derive(Clone, Debug)]
pub struct Wand {
    zellen: usize,
    masche: f32,
    zaehe: f32,
    anhaften: f32,
    trocknet: Option<f32>,
    hoehe: Vec<f32>,
    bahn: Vec<f32>,
    alter: Vec<f32>,
    zeit: f32,
}

impl Wand {
    /// Eine trockene Wand aus Reihen, Höhe, endlicher positiver
    /// Zähigkeit und Anhaften (0..1). Muell sagt ab.
    pub fn neu(zellen: usize, masche: f32, zaehe: f32, anhaften: f32) -> Result<Self, String> {
        if zellen < 2 {
            return Err("wand: die Kolonne braucht mindestens 2 Reihen".into());
        }
        if !masche.is_finite() || masche <= 0.0 {
            return Err("wand: die Reihenhohe braucht endliche Meter > 0".into());
        }
        if !zaehe.is_finite() || zaehe <= 0.0 {
            return Err("wand: die Zaehigkeit braucht endliche Pa s > 0".into());
        }
        if !(0.0..=1.0).contains(&anhaften) {
            return Err("wand: 'anhaften' braucht einen Wert in 0..=1".into());
        }
        Ok(Self {
            zellen,
            masche,
            zaehe,
            anhaften,
            trocknet: None,
            hoehe: vec![0.0; zellen],
            bahn: vec![0.0; zellen],
            alter: vec![0.0; zellen],
            zeit: 0.0,
        })
    }

    /// Eine Wand aus einem Stoff der Substanz-Tafel — Zähigkeit,
    /// Anhaften und Trocknungszeit kommen aus einer Quelle.
    pub fn aus_substanz(zellen: usize, masche: f32, substanz: &str) -> Result<Self, String> {
        let stoff = crate::substanz::standard(substanz)
            .ok_or_else(|| format!("wand: '{substanz}' steht nicht auf der Tafel"))?;
        let mut wand = Self::neu(zellen, masche, stoff.viskositaet, stoff.anhaften)?;
        wand.trocknet = stoff.trocknet;
        Ok(wand)
    }

    /// Die Zahl der Reihen.
    pub fn zellen(&self) -> usize {
        self.zellen
    }

    /// Die verstrichene Zeit in Sekunden.
    pub fn zeit(&self) -> f32 {
        self.zeit
    }

    /// Die Dicke einer Reihe in Metern.
    pub fn hoehe(&self, reihe: usize) -> f32 {
        self.hoehe[reihe]
    }

    /// Die Bahn einer Reihe: was ihr dauerhaft anhaftet — der Boden,
    /// unter den ihr Gehalt nie mehr sinkt.
    pub fn bahn(&self, reihe: usize) -> f32 {
        self.bahn[reihe]
    }

    /// Die ganzen Dicken — dieselbe Reihenfolge in jedem Lauf.
    pub fn dicken(&self) -> &[f32] {
        &self.hoehe
    }

    /// Hat diese Reihe schon eine Haut? Trocken ist, was länger als
    /// die Trocknungszeit ruht; wer nie trocknet, bleibt ewig feucht.
    pub fn hat_haut(&self, reihe: usize) -> bool {
        match self.trocknet {
            Some(t) => self.alter[reihe] >= t,
            None => false,
        }
    }

    /// Ein Tropfen: `menge` Kubikmeter oben an die Wand. Muell sagt
    /// ab.
    pub fn tropfen(&mut self, menge: f32) -> Result<(), String> {
        if !menge.is_finite() || menge <= 0.0 {
            return Err("wand: der Tropfen braucht endliche Kubikmeter > 0".into());
        }
        let flaeche = self.masche * self.masche;
        self.hoehe[0] += menge / flaeche;
        self.alter[0] = 0.0;
        Ok(())
    }

    /// Der Abflussanteil einer Reihe: Kubik der fliessenden Dicke
    /// (auf den Dickemaßstab bezogen) durch die Zähigkeit, unter die
    /// Kappe gezwungen.
    fn anteil(&self, fliessend: f32, dt: f32) -> f32 {
        let d = fliessend / DICKE_MASSTAB;
        let wunsch = KRIECH * d * d * d * dt / self.zaehe;
        wunsch.min(ABFLUSS_KAPPE)
    }

    /// Ein Kriech-Schritt: jede feuchte Reihe schiebt die Hälfte
    /// ihres fliessenden Gehalts (des Gehalts über der Bahn) eine
    /// Stufe tiefer. Die Bahn jeder Reihe wächst auf den zehnten
    /// Teil der höchsten Dicke, die sie je trug, mal dem Anhaften —
    /// unter sie sinkt der Gehalt nie. Frischer Zuwachs weicht die
    /// Haut der Empfängerreihe auf; Ruhe lässt alle Alter steigen.
    /// Die unterste Reihe ist die Ecke: dort sammelt sich, was
    /// ankommt.
    pub fn schritt(&mut self, dt: f32) -> Result<(), String> {
        if !dt.is_finite() || dt <= 0.0 {
            return Err("wand: der Schritt braucht endliche Sekunden > 0".into());
        }
        let alt = self.hoehe.clone();
        let mut neu = alt.clone();
        let mut frisch = vec![false; self.zellen];
        // Von unten nach oben gelesen, damit jede Stufe ihren Satz
        // aus dem alten Stand nimmt — feste Reihenfolge, keine
        // zweite Wahrheit.
        for i in (0..self.zellen - 1).rev() {
            if self.hat_haut(i) {
                continue;
            }
            let fliessend = alt[i] - self.bahn[i];
            if fliessend <= 0.0 {
                continue;
            }
            let ab = fliessend * self.anteil(fliessend, dt);
            if ab == 0.0 {
                continue;
            }
            neu[i] -= ab;
            neu[i + 1] += ab;
            frisch[i + 1] = true;
        }
        for i in 0..self.zellen {
            if frisch[i] {
                self.alter[i] = 0.0;
            } else {
                self.alter[i] += dt;
            }
            // Die Bahn merkt sich den höchsten Stand, den sie je sah.
            let klecks = neu[i] * self.anhaften * BAHN_FAKTOR;
            if klecks > self.bahn[i] {
                self.bahn[i] = klecks;
            }
        }
        self.hoehe = neu;
        self.zeit += dt;
        Ok(())
    }

    /// Die Ecke leer räumen: gibt die unterste Reihe zurück und
    /// meldet sie trocken — die Bahn bleibt an ihr haften.
    pub fn ecke_leeren(&mut self) -> f32 {
        let unten = self.zellen - 1;
        let masse = self.hoehe[unten] - self.bahn[unten];
        self.hoehe[unten] = self.bahn[unten];
        self.alter[unten] = 0.0;
        masse.max(0.0)
    }

    /// Die Ecke in den Bodenfilm entlassen — dieselbe Übergabe wie
    /// bei M25: was die Wand verlässt, fehlt ihr nicht mehr.
    pub fn in_film(&mut self, boden: &mut Film, zelle: usize) -> Result<f32, String> {
        let masse = self.ecke_leeren();
        if masse > 0.0 {
            let flaeche = self.masche * self.masche;
            boden.giessen(zelle, masse * flaeche)?;
        }
        Ok(masse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wand(substanz: &str) -> Wand {
        Wand::aus_substanz(24, 0.1, substanz).expect("Wand")
    }

    #[test]
    fn der_tropfen_kriecht_abwaerts_und_haelt_seine_menge() {
        let mut w = wand("farbe");
        w.tropfen(1.0e-5).expect("tropfen");
        let anfang: f32 = w.dicken().iter().sum();
        for _ in 0..400 {
            w.schritt(1.0).expect("schritt");
        }
        let nachher: f32 = w.dicken().iter().sum();
        assert!(
            (nachher - anfang).abs() < 1.0e-9,
            "die Wand verliert nichts: {anfang} -> {nachher}"
        );
        // Die Front ist gewandert: Reihe 0 hat abgegeben, tiefer
        // steht mehr als oben. (Ehrlich: Farbe ueberquert 2,4 m Wand
        // in Spielfrist nicht — die Kubik der duenn werdenden Schicht
        // bremst sie aus; Oel und Wasser erreichen die Ecke.)
        assert!(
            w.hoehe(4) > 1.0e-5,
            "die Front muss vier Reihen tiefer stehen"
        );
        assert!(w.hoehe(0) < anfang * 0.5, "Reihe 0 muss abgegeben haben");
    }

    #[test]
    fn die_bahn_bleibt_stehen() {
        let mut farbe = wand("farbe");
        let mut wasser = wand("wasser");
        farbe.tropfen(1.0e-5).expect("tropfen");
        wasser.tropfen(1.0e-5).expect("tropfen");
        for _ in 0..80 {
            farbe.schritt(1.0).expect("schritt");
            wasser.schritt(1.0).expect("schritt");
        }
        // Farbe (Anhaften 0,8) malt eine Bahn, an der man die Route
        // ablesen kann; Wasser (0,05) rinnt fast spurlos.
        let bahn = |w: &Wand| -> usize { (0..w.zellen()).filter(|i| w.bahn(*i) > 1.0e-5).count() };
        assert!(
            bahn(&farbe) > bahn(&wasser) * 3,
            "die Zaehigkeit ordnet auch die Bahn: farbe {}, wasser {}",
            bahn(&farbe),
            bahn(&wasser)
        );
        // Und der Gehalt sinkt nie unter seine Bahn.
        for i in 0..farbe.zellen() {
            assert!(farbe.hoehe(i) >= farbe.bahn(i), "die Bahn ist der Boden");
        }
    }

    #[test]
    fn die_haut_hoert_auf_zu_fliessen() {
        let mut w = wand("farbe"); // trocknet nach 120 s
        w.tropfen(2.0e-5).expect("tropfen");
        // Erst mal läuft alles.
        for _ in 0..60 {
            w.schritt(1.0).expect("schritt");
        }
        assert!(!w.hat_haut(0), "nach 60 s ruht noch keine Haut auf Reihe 0");
        // Eine Reihe, die lange nichts Neues bekommt, trocknet.
        for _ in 60..400 {
            w.schritt(1.0).expect("schritt");
        }
        let hauten = (0..w.zellen()).filter(|i| w.hat_haut(*i)).count();
        assert!(hauten > 5, "die Ruhe muss Häute schreiben: {hauten}");
        // Und eine trockene Reihe hält still, was in ihr steht —
        // genommen wird die oberste: über ihr kommt nie Nachschub.
        assert!(w.hat_haut(0), "oben muss die Ruhe eine Haut schreiben");
        let gehalten = w.hoehe(0);
        assert!(gehalten > 0.0, "die Haut haelt, was sie anfasst");
        for _ in 0..50 {
            w.schritt(1.0).expect("schritt");
        }
        assert_eq!(w.hoehe(0), gehalten, "was trocken ist, fließt nicht mehr");
        // Frischer Nachschub weicht die Haut wieder auf: von oben
        // tropfen — Reihe 0 war trocken und fließt wieder.
        w.tropfen(2.0e-5).expect("nachgiessen");
        assert!(!w.hat_haut(0), "frischer Guss muss die Haut aufweichen");
    }

    #[test]
    fn die_ecke_sammelt_und_gibt_an_den_film() {
        let mut w = wand("oel");
        let mut boden = Film::aus_substanz(8, 0.1, "oel").expect("Feld");
        w.tropfen(4.0e-5).expect("tropfen");
        // Oel braucht gemessen 1618 s bis zur Ecke — wir lassen ihm
        // die doppelte Frist.
        for _ in 0..3000 {
            w.schritt(1.0).expect("schritt");
        }
        let masse = w.ecke_leeren();
        assert!(masse > 0.0, "in der Ecke muss etwas stehen");
        // Geleert ist geleert — nur die Bahn bleibt.
        assert_eq!(w.hoehe(23), w.bahn(23), "die Ecke behaelt nur ihre Bahn");
        // Die Uebergabe an den Bodenfilm erhaelt die Menge.
        let vorher = boden.menge();
        w.tropfen(4.0e-5).expect("zweiter tropfen");
        for _ in 0..3000 {
            w.schritt(1.0).expect("schritt");
        }
        let uebergeben = w.in_film(&mut boden, 35).expect("uebergabe");
        assert!(uebergeben > 0.0);
        assert!(
            (boden.menge() - (vorher + uebergeben * 0.01)).abs() < 1.0e-9,
            "die Uebergabe verliert nichts"
        );
    }

    #[test]
    fn muell_sagt_ab_und_laesst_die_wand_heil() {
        let mut w = wand("wasser");
        w.tropfen(1.0e-5).expect("tropfen");
        let vorher = w.dicken().to_vec();
        assert!(w.schritt(0.0).is_err());
        assert!(w.schritt(-1.0).is_err());
        assert!(w.schritt(f32::NAN).is_err());
        assert!(w.tropfen(0.0).is_err());
        assert!(w.tropfen(f32::NAN).is_err());
        assert!(Wand::neu(1, 0.1, 1.0, 0.5).is_err());
        assert!(Wand::neu(8, 0.1, 0.0, 0.5).is_err());
        assert!(Wand::neu(8, 0.1, 1.0, 1.5).is_err());
        assert!(Wand::aus_substanz(8, 0.1, "Quecksilber").is_err());
        assert_eq!(w.dicken().to_vec(), vorher, "jede Absage ließ sie heil");
    }

    #[test]
    fn zwillinge_melden_dieselbe_wahrheit() {
        let lauf = || {
            let mut w = wand("schlamm");
            w.tropfen(2.0e-5).expect("tropfen");
            w.tropfen(1.0e-5).expect("zweiter");
            for _ in 0..500 {
                w.schritt(0.5).expect("schritt");
            }
            (
                w.dicken().iter().map(|h| h.to_bits()).collect::<Vec<u32>>(),
                (0..w.zellen())
                    .map(|i| w.bahn(i).to_bits())
                    .collect::<Vec<u32>>(),
                w.zeit.to_bits(),
            )
        };
        assert_eq!(lauf(), lauf(), "die Wand meldete zwei Wahrheiten");
    }
}
