//! M27 Kiste 2 — der Dünnfilm: Kriechstrom statt Welle.
//!
//! Manche Flüssigkeiten verweigern die Welle. Innere Reibung wandelt
//! jede Welligkeit in Wärme — vom Schwung bleibt nichts als Kriechen.
//! Dieser Löser kennt deshalb gar kein Schwingen: Er schiebt pro
//! Naht und Schritt nur einen Bruchteil des Höhenunterschieds um,
//! und zwar stets bergab. Der Anteil wächst mit der dritten Potenz
//! der Schichtdicke (in Einheiten des Dickemaßstabs) und fällt mit
//! der Zähigkeit — Farbe läuft langsam und gleichmäßig, Honig
//! spürbar langsamer, Wasser verläuft sich sofort.
//!
//! Das Versprechen dieses Kastens ist der monotone Zerfall: keine
//! Kuppe wird je höher als die höchste vorher, die Rauhigkeit fällt
//! Schritt für Schritt, und zwei Läufe melden bitgleich dieselbe
//! Welt. Alles daran ist Hausarithmetik: `+ - * /`, `abs`, `min` —
//! kein Transzendentes, kein Lösungsschritt, der nach Luft schwingt.
//!
//! Ehrlich: der Film liegt hier auf dem Boden; Tropfen, die eine
//! Wand herablaufen, sind Kiste 3, und eine Tür in die Szene hat der
//! Löser noch nicht.

use crate::substanz;

/// Der Kriechwert: die gemeinsame Skala aller Flüsse. Ein Hausmaß,
/// keine Messgröße — er bringt einen Film von einem Maßstab Dicke
/// bei einer Maßstab Zähigkeit in einem Sekundenschritt auf
/// zweiundzwanzig Prozent Gefälle pro Naht. Die Welt, die dieser
/// Löser baut, ist die Welt dieser Zahl.
pub const KRIECH: f32 = 0.22;

/// Das Dickemaß in Metern (1 mm): Die Kubik der Dicke wird auf
/// diesen Maßstab bezogen — in reinen SI-Metern wäre die dritte
/// Potenz numerisch tot.
pub const DICKE_MASSTAB: f32 = 1.0e-3;

/// Die Kappe eines Paares: nie mehr als ein Viertel des
/// Höhenunterschieds wandert pro Schritt über eine Naht. Darin
/// steckt das ganze Versprechen — wer höchstens ein Viertel umpumpt,
/// kann nicht überschießen und nicht schwingen.
pub const NAHT_KAPPE: f32 = 0.25;

/// Die Hauchgrenze: unter ihr gilt Grund als trocken — ein Hausmaß
/// in Metern (ein Tausendstel Millimeter).
pub const HAUCH_GRENZE: f32 = 1.0e-6;

/// Ein Feld Schichtdicke auf ebenem Grund: `kanten × kanten` Zellen
/// von `masche` Metern, eine Zähigkeit (Pa·s) über dem ganzen Feld,
/// eine Uhr. Der Grund ist eben und trocken; wer gießt, füllt eine
/// Zelle auf.
#[derive(Clone, Debug)]
pub struct Film {
    kanten: usize,
    masche: f32,
    zaehe: f32,
    hoehe: Vec<f32>,
    zeit: f32,
}

impl Film {
    /// Ein trockenes Feld aus ebener Kantenlänge, Maschenweite und
    /// endlicher positiver Zähigkeit (Pa·s). Muell sagt ab.
    pub fn neu(kanten: usize, masche: f32, zaehe: f32) -> Result<Self, String> {
        if kanten < 3 {
            return Err("duennfilm: die Kantenzahl braucht mindestens 3".into());
        }
        if !masche.is_finite() || masche <= 0.0 {
            return Err("duennfilm: die Masche braucht endliche Meter > 0".into());
        }
        if !zaehe.is_finite() || zaehe <= 0.0 {
            return Err("duennfilm: die Zaehigkeit braucht endliche Pa s > 0".into());
        }
        Ok(Self {
            kanten,
            masche,
            zaehe,
            hoehe: vec![0.0; kanten * kanten],
            zeit: 0.0,
        })
    }

    /// Ein Feld aus einem Stoff der Substanz-Tafel — Löser und Tafel
    /// trinken aus derselben Quelle.
    pub fn aus_substanz(kanten: usize, masche: f32, substanz: &str) -> Result<Self, String> {
        let stoff = substanz::standard(substanz)
            .ok_or_else(|| format!("duennfilm: '{substanz}' steht nicht auf der Tafel"))?;
        Self::neu(kanten, masche, stoff.viskositaet)
    }

    /// Die Kantenzahl des Feldes.
    pub fn kanten(&self) -> usize {
        self.kanten
    }

    /// Die Maschenweite in Metern.
    pub fn masche(&self) -> f32 {
        self.masche
    }

    /// Die Zähigkeit des Feldes in Pa·s.
    pub fn zaehe(&self) -> f32 {
        self.zaehe
    }

    /// Die verstrichene Zeit in Sekunden.
    pub fn zeit(&self) -> f32 {
        self.zeit
    }

    /// Die Dicke einer Zelle in Metern.
    pub fn hoehe(&self, zelle: usize) -> f32 {
        self.hoehe[zelle]
    }

    /// Die ganzen Dicken — dieselbe Reihenfolge in jedem Lauf.
    pub fn dicken(&self) -> &[f32] {
        &self.hoehe
    }

    /// Ein Guss: `menge` Kubikmeter in eine Zelle. Muell und Zellen
    /// außerhalb des Feldes sagen ab.
    pub fn giessen(&mut self, zelle: usize, menge: f32) -> Result<(), String> {
        if zelle >= self.hoehe.len() {
            return Err("duennfilm: die Zelle liegt ausserhalb des Feldes".into());
        }
        if !menge.is_finite() || menge <= 0.0 {
            return Err("duennfilm: der Guss braucht endliche Kubikmeter > 0".into());
        }
        let flaeche = self.masche * self.masche;
        self.hoehe[zelle] += menge / flaeche;
        Ok(())
    }

    /// Eine Zelle leer schaepfen: ihr ganzer Stand geht fort, die
    /// Zelle bleibt staubtrocken zurueck. Meldet die Kubikmeter, die
    /// sie fuehrte. Eine leere oder falsche Zelle weist die Tür ab
    /// und laesst das Feld unangetastet.
    pub fn leeren(&mut self, zelle: usize) -> Result<f32, String> {
        if zelle >= self.hoehe.len() {
            return Err("duennfilm: die Zelle liegt ausserhalb des Feldes".into());
        }
        let masse = self.hoehe[zelle] * self.masche * self.masche;
        if masse <= 0.0 {
            return Err("duennfilm: die Zelle fuehrt kein Wasser".into());
        }
        self.hoehe[zelle] = 0.0;
        Ok(masse)
    }

    /// Die Gesamtmenge im Feld in Kubikmetern — dieselbe
    /// Summenreihenfolge in jedem Lauf. Der Kriechstrom ist eine
    /// Umverteilung: er verliert nichts.
    pub fn menge(&self) -> f32 {
        let mut summe = 0.0f32;
        for h in &self.hoehe {
            summe += *h;
        }
        summe * self.masche * self.masche
    }

    /// Die Rauhigkeit: die Summe aller Höhenunterschiede über die
    /// inneren Nähte. Sie ist das Maß, das dieser Löser nur fallen
    /// kann — ihr Sinken ist das Beweis-Versprechen.
    pub fn rauhigkeit(&self) -> f32 {
        let mut summe = 0.0f32;
        for z in 0..self.kanten {
            for x in 0..self.kanten {
                let i = z * self.kanten + x;
                if x + 1 < self.kanten {
                    summe += (self.hoehe[i] - self.hoehe[i + 1]).abs();
                }
                if z + 1 < self.kanten {
                    summe += (self.hoehe[i] - self.hoehe[i + self.kanten]).abs();
                }
            }
        }
        summe
    }

    /// Wie viel Grund benetzt ist: Zellen über der Hauchgrenze, in
    /// Quadratmetern. Der Film misst seine Breite, nicht seine Spitze.
    pub fn benetzt(&self) -> f32 {
        let mut anzahl = 0usize;
        for h in &self.hoehe {
            if *h > HAUCH_GRENZE {
                anzahl += 1;
            }
        }
        anzahl as f32 * self.masche * self.masche
    }

    /// Die höchste Kuppe im Feld.
    pub fn kuppe(&self) -> f32 {
        let mut hoechste = 0.0f32;
        for h in &self.hoehe {
            if *h > hoechste {
                hoechste = *h;
            }
        }
        hoechste
    }

    /// Der Nahtanteil: wie viel vom Gefälle dieser Naht in diesem
    /// Schritt wandert — die Kubik der mittleren Dicke (auf den
    /// Dickemaßstab bezogen) durch die Zähigkeit, unter die Kappe
    /// des Versprechens gezwungen.
    fn anteil(&self, mitte: f32, dt: f32) -> f32 {
        let d = mitte / DICKE_MASSTAB;
        let wunsch = KRIECH * d * d * d * dt / self.zaehe;
        wunsch.min(NAHT_KAPPE)
    }

    /// Ein Kriech-Schritt: jede Naht pumpt ihren Anteil vom Gefälle,
    /// stets bergab. Die neuen Dicken werden aus den alten
    /// gesammelt (feste Jacobi-Runden wie im Haus), damit die
    /// Reihenfolge keine zweite Wahrheit backt. Die Menge bleibt
    /// erhalten, keine Höhe wird je negativ, keine Kuppe wächst.
    pub fn schritt(&mut self, dt: f32) -> Result<(), String> {
        if !dt.is_finite() || dt <= 0.0 {
            return Err("duennfilm: der Schritt braucht endliche Sekunden > 0".into());
        }
        let n = self.kanten;
        let alt = self.hoehe.clone();
        let mut neu = alt.clone();
        for z in 0..n {
            for x in 0..n {
                let i = z * n + x;
                for (jx, jz) in [(x + 1, z), (x, z + 1)] {
                    if jx >= n || jz >= n {
                        continue;
                    }
                    let j = jz * n + jx;
                    let gefaelle = alt[i] - alt[j];
                    if gefaelle == 0.0 {
                        continue;
                    }
                    let mitte = (alt[i] + alt[j]) * 0.5;
                    let fluss = self.anteil(mitte, dt) * gefaelle;
                    neu[i] -= fluss;
                    neu[j] += fluss;
                }
            }
        }
        self.hoehe = neu;
        self.zeit += dt;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ein Guss von zehn Kubikzentimetern in die Mitte eines
    /// trockenen Feldes — ein Millimeter Dicke, damit die Kubik der
    /// Schicht auf dem Maßstab liegt.
    fn gegossen(substanz: &str) -> Film {
        let mut film = Film::aus_substanz(16, 0.1, substanz).expect("Feld");
        let mitte = film.kanten() * film.kanten() / 2;
        film.giessen(mitte, 1.0e-5).expect("giessen");
        film
    }

    #[test]
    fn der_film_erhaelt_seine_menge() {
        let mut film = gegossen("farbe");
        let anfang = film.menge();
        assert!(anfang > 0.9e-5 && anfang < 1.1e-5, "Guss: {anfang}");
        for _ in 0..200 {
            film.schritt(1.0).expect("schritt");
        }
        let nachher = film.menge();
        assert!(
            (nachher - anfang).abs() < 1.0e-9,
            "der Kriechstrom verliert nichts: {anfang} -> {nachher}"
        );
    }

    #[test]
    fn der_zerfall_ist_monoton_ohne_ueberschiessen() {
        let mut film = gegossen("farbe");
        let hoechste = film.kuppe();
        let start = film.rauhigkeit();
        assert!(start > 0.0, "ein frischer Guss ist rauh");
        let mut vorher = start;
        for lauf in 1..=300 {
            film.schritt(1.0).expect("schritt");
            let rauhigkeit = film.rauhigkeit();
            assert!(
                rauhigkeit <= vorher,
                "die Rauhigkeit darf nicht steigen: {vorher} -> {rauhigkeit}"
            );
            assert!(
                film.kuppe() <= hoechste,
                "keine Kuppe waechst ueber die hoechste vorher"
            );
            if lauf % 20 == 0 {
                assert!(
                    rauhigkeit < start,
                    "nach {lauf} Schritten muss der Zerfall fortschreiten"
                );
            }
            vorher = rauhigkeit;
        }
        // Ausgebreitet hat er sich dabei auch: aus einer begossenen
        // Zelle (0,01 m²) sind viele geworden.
        assert!(film.benetzt() > 0.05, "der Film muss sich ausbreiten");
    }

    #[test]
    fn wasser_rinnt_schnell_honig_kriecht_langsam() {
        let schritte = 80;
        let ausgebreitet = |substanz: &str| {
            let mut film = gegossen(substanz);
            for _ in 0..schritte {
                film.schritt(1.0).expect("schritt");
            }
            film.benetzt()
        };
        let wasser = ausgebreitet("wasser");
        let farbe = ausgebreitet("farbe");
        let honig = ausgebreitet("honig");
        assert!(
            wasser > farbe && farbe > honig,
            "die Zaehigkeit ordnet die Welt: wasser {wasser}, farbe {farbe}, honig {honig}"
        );
        assert!(wasser > 0.25, "Wasser verlaeuft sich sofort: {wasser}");
        assert!(
            honig < 0.05,
            "Honig bleibt fast wo er gegossen ward: {honig}"
        );
    }

    #[test]
    fn muell_sagt_ab_und_laesst_den_film_heil() {
        let mut film = gegossen("oel");
        let vorher = film.dicken().to_vec();
        assert!(film.schritt(0.0).is_err());
        assert!(film.schritt(f32::NAN).is_err());
        assert!(film.giessen(9999, 1.0).is_err());
        assert!(film.giessen(10, -1.0).is_err());
        assert!(Film::neu(2, 0.1, 1.0).is_err());
        assert!(Film::neu(8, 0.1, 0.0).is_err());
        assert!(Film::aus_substanz(8, 0.1, "Quecksilber").is_err());
        assert_eq!(film.dicken().to_vec(), vorher, "jede Absage ließ ihn heil");
    }

    #[test]
    fn das_leeren_gibt_die_menge_und_laesst_den_rest_stehn() {
        let mut film = gegossen("oel");
        for _ in 0..30 {
            film.schritt(1.0).expect("schritt");
        }
        let vorher = film.menge();
        let vor_dem_leeren = film.dicken().to_vec();
        // Die Mitte fuehrt noch Wasser — sie wird geleert.
        let mitte = film.kanten() * film.kanten() / 2;
        let masse = film.leeren(mitte).expect("leeren");
        assert!(masse > 0.0, "die gegossene Zelle fuehrt etwas: {masse}");
        assert_eq!(film.hoehe(mitte), 0.0, "geleert ist geleert");
        assert!(
            (film.menge() - (vorher - masse)).abs() < 1.0e-9,
            "das Leeren verliert nichts: {vorher} - {masse}"
        );
        // Muell und Trockenes weisen die Tür ab, das Feld bleibt heil.
        let nach_dem_leeren = film.dicken().to_vec();
        assert!(film.leeren(9999).is_err());
        assert!(
            film.leeren(mitte).is_err(),
            "wer trocken ist, gibt nichts her"
        );
        assert_eq!(
            film.dicken().to_vec(),
            nach_dem_leeren,
            "die Absagen ließen ihn heil"
        );
        // Und nur die Mitte ward geleert, jede andere Reihe steht still.
        for (i, (alt, neu)) in vor_dem_leeren.iter().zip(&nach_dem_leeren).enumerate() {
            if i != mitte {
                assert_eq!(*alt, *neu, "Reihe {i} wurde angefasst, nicht die Mitte");
            }
        }
    }

    #[test]
    fn zwillinge_melden_dieselbe_wahrheit() {
        let lauf = || {
            let mut film = gegossen("oel");
            film.giessen(3 * 16 + 5, 2.5e-6).expect("zweitguss");
            for _ in 0..300 {
                film.schritt(0.5).expect("schritt");
            }
            film.dicken()
                .iter()
                .map(|h| h.to_bits())
                .collect::<Vec<u32>>()
        };
        assert_eq!(lauf(), lauf(), "der Film meldete zwei Wahrheiten");
    }
}
