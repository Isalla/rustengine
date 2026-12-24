//! M27 Kiste 4 — die ehrliche Zwei-Regime-Grenze.
//!
//! Der See macht Wellen (M14s Flachwasser-Löser, [`FlachKarte`]), die
//! Schicht nicht ([`Film`] aus `re_physics::duennfilm`). Ein Eimer in
//! den See ist ein Aufschlag mit Welle — die Tür heißt `schlag` und
//! gräbt eine Mulde, die der Löser in rollende Wellen führt. Ein
//! Eimer auf den Boden ist ein Film mit Rand — die Tür heißt `giessen`
//! und kriecht, ohne je zu schwingen. Was die beiden Löser nie tun:
//! sich einen gemeinsamen Wellen-Fundus teilen. Wo sie sich treffen —
//! Farbe, die in die Lache läuft — tauschen sie über zwei ehrliche
//! Türen, die nur Masse kennen:
//!
//! * die **Quell-Tür** ([`FlachKarte::giessen`]): Wasser, still in
//!   eine nasse Zelle gegossen — kein Puls, keine Geschwindigkeit,
//!   keine Form; nur der Stand steigt.
//! * die **Senken-Tür** ([`FlachKarte::zapfen`]): Wasser, still
//!   abgepumpt — der Stand sinkt, das Bett wird nie durchstossen.
//!
//! Der [`Ufer`] hält beide Löser auf demselben Grundriss (Kanten und
//! Masche aus einer Hand) und führt den Tausch aus: erst klopft die
//! Tür beim Empfänger, nur wenn sie öffnet, gibt der Sender her —
//! jede Absage lässt beide Welten unangetastet.
//!
//! Determinismus wie im ganzen Haus: feste Reihenfolgen, keine
//! Transzendenten über das Erlaubte hinaus, zwei Läufe melden
//! bitgleich dieselbe Grenze.

use re_physics::Film;

use crate::flachwasser::FlachKarte;

/// Die Grenze aus See und Schicht: unten das Wellen-Regiment mit
/// seinem Bett, oben der Dünnfilm auf demselben Grundriss.
#[derive(Clone, Debug)]
pub struct Ufer {
    see: FlachKarte,
    boden: Film,
}

impl Ufer {
    /// Ein Ufer aus einer Hand: der See steht im Bett (Spülrinne wie
    /// bei M14), der Film trocknet darüber aus einem Stoff der
    /// Substanz-Tafel. Beide Löser teilen Kanten und Masche — eine
    /// Zelle, zwei Regime. Muell sagt ab.
    pub fn neu(
        kanten: usize,
        masche: f64,
        tiefe_see: f64,
        anlauf: f64,
        substanz: &str,
    ) -> Result<Self, String> {
        let see = FlachKarte::setze(kanten, masche, tiefe_see, anlauf)?;
        let boden = Film::aus_substanz(kanten, masche as f32, substanz)?;
        Ok(Self { see, boden })
    }

    /// Der See — das Wellen-Regiment.
    pub fn see(&self) -> &FlachKarte {
        &self.see
    }

    /// Der Film — das Schicht-Regiment.
    pub fn boden(&self) -> &Film {
        &self.boden
    }

    /// Der See, veränderbar (für die Türen von M14: `schlag`,
    /// `quelle`, `schritt`).
    pub fn see_mut(&mut self) -> &mut FlachKarte {
        &mut self.see
    }

    /// Der Film, veränderbar (für die Gieß- und Kriechtüren von
    /// M27: `giessen`, `schritt`).
    pub fn boden_mut(&mut self) -> &mut Film {
        &mut self.boden
    }

    /// Die Zahl der Reihen beider Löser — sie stehen auf demselben
    /// Grundriss.
    pub fn zellen(&self) -> usize {
        self.see.kanten * self.see.kanten
    }

    /// Steht diese Zelle unter Wasser (der See führt dort Ruhtiefe)?
    /// Nur dort können Quell- und Senken-Tür klopfen.
    pub fn nass(&self, zelle: usize) -> bool {
        zelle < self.zellen() && self.see.tiefe[zelle] > 0.0
    }

    /// Der Füllstand des Sees als gemeldete Kubikmeter: die Summe der
    /// Auslenkungen mal Zellfläche — dieselbe Reihenfolge in jedem
    /// Lauf. Über die Tür allein ist er die Buchhaltung des Wassers.
    pub fn see_menge(&self) -> f64 {
        let mut summe = 0.0f64;
        for e in &self.see.eta {
            summe += *e;
        }
        summe * self.see.masche * self.see.masche
    }

    /// Die Menge im Film in Kubikmetern.
    pub fn film_menge(&self) -> f32 {
        self.boden.menge()
    }

    /// Die Quell-Tür zum See: was in dieser Filmzelle steht, läuft in
    /// den See ab — als stille Masse, nicht als Welle. Erst öffnet die
    /// See-Tür (Land, Muell und Überlauf weisen ab, dann bleibt der
    /// Film voller), nur dann leert sich die Zelle. Meldet die
    /// Kubikmeter, die den Grundriss wechselten.
    pub fn abfliessen(&mut self, zelle: usize) -> Result<f64, String> {
        if zelle >= self.zellen() {
            return Err("ufer: die Zelle liegt ausserhalb des Grundrisses".into());
        }
        if self.boden.hoehe(zelle) <= 0.0 {
            return Err("ufer: die Zelle fuehrt keinen Grund — nichts fliesst ab".into());
        }
        let masche = self.see.masche;
        let menge = self.boden.hoehe(zelle) as f64 * masche * masche;
        let (gx, gz) = (zelle % self.see.kanten, zelle / self.see.kanten);
        self.see.giessen(gx, gz, menge)?;
        // Die See-Tür hat geöffnet — erst jetzt gibt der Film her.
        self.boden.leeren(zelle)?;
        Ok(menge)
    }

    /// Die Senken-Tür vom See zum Film: `menge` Kubikmeter werden aus
    /// der nassen Zelle geschöpft und über die Gießtür dem Film
    /// anvertraut. Erst prüft der Sender sein Recht (Grundriss,
    /// Muell), dann öffnet die See-Senke (Land und Über saugen weisen
    /// ab), nur dann gießt der Film. Jede Absage lässt beide heil.
    pub fn schaepfen(&mut self, zelle: usize, menge: f32) -> Result<(), String> {
        if zelle >= self.zellen() {
            return Err("ufer: die Zelle liegt ausserhalb des Grundrisses".into());
        }
        if !menge.is_finite() || menge <= 0.0 {
            return Err("ufer: das Schaepfen braucht endliche Kubikmeter > 0".into());
        }
        let (zx, zz) = (zelle % self.see.kanten, zelle / self.see.kanten);
        self.see.zapfen(zx, zz, menge as f64)?;
        self.boden.giessen(zelle, menge)
    }

    /// Eine Runde an der Grenze: der See bekommt `wellen` eigene
    /// CFL-Schritte, dann kriecht der Film `dt` Sekunden — feste
    /// Reihenfolge, keine zweite Wahrheit. Zwischen den beiden liegt
    /// keine automatische Schwemme: getauscht wird nur, wer eine Tür
    /// durchschreitet.
    pub fn schritt(&mut self, dt: f32, wellen: u64) -> Result<(), String> {
        for _ in 0..wellen {
            self.see.schritt()?;
        }
        self.boden.schritt(dt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flachwasser::STEIN_DICHTE;

    /// Ein Ufer wie die Beweis-Szene: 16 Zellen Kante, Masche 2 m,
    /// 8 m See, sanfter Anlauf — Zeile 0 ist Land, der Rest Wasser.
    fn ufer(substanz: &str) -> Ufer {
        Ufer::neu(16, 2.0, 8.0, 24.0, substanz).expect("Ufer")
    }

    fn tiefste_zelle(u: &Ufer) -> usize {
        u.zellen() - 1
    }

    fn oberste_land_zelle(u: &Ufer) -> usize {
        // Zeile 0 traegt Ruhtiefe 0 — Land.
        assert!(!u.nass(0), "Zeile 0 muss Land sein");
        0
    }

    #[test]
    fn ein_eimer_zwei_regime() {
        // Dieselbe verdraengte Menge: 2 Liter. Im See wird sie zum
        // Aufschlag (M14s 5c), auf dem Boden zum Film mit Rand.
        const V: f64 = 2.0e-3;
        let mut u = ufer("wasser");
        let z = tiefste_zelle(&u);
        let (sx, sz) = (z % 16, z / 16);
        u.see_mut()
            .schlag(sx, sz, V * STEIN_DICHTE, 3.0)
            .expect("aufschlag");
        let mut f = Film::aus_substanz(16, 2.0, "wasser").expect("Feld");
        f.giessen(z, V as f32).expect("giessen");
        let hoechste = f.kuppe();
        for _ in 0..120 {
            u.see_mut().schritt().expect("schritt");
            f.schritt(0.5).expect("kriechen");
        }
        // Der See wellt: Vorzeichenwechsel weit draussen — Rollen.
        assert!(
            u.see().eta.iter().any(|e| *e < 0.0) && u.see().eta.iter().any(|e| *e > 0.0),
            "der See muss Rollen zeigen"
        );
        // Der Film nie: alles >= 0 (er kennt keine Mulde) und keine
        // Kuppe wuchs ueber die hoechste vorher — sein Rand bleibt
        // still, wo der See schwaelzt.
        for h in f.dicken() {
            assert!(*h >= 0.0, "der Film gräbt keine Mulde");
        }
        assert!(f.kuppe() <= hoechste, "des Films Kuppe darf nicht wachsen");
    }

    #[test]
    fn die_quell_tuer_erhaelt_die_menge_still() {
        let mut u = ufer("farbe");
        let z = tiefste_zelle(&u);
        let menge = 5.0e-3;
        u.boden_mut().giessen(z, menge).expect("giessen");
        // Ein kleiner Kriechlauf: die Farbe breitet sich, dann läuft
        // sie an der tiefsten Zelle in den See ab.
        for _ in 0..10 {
            u.schritt(0.5, 0).expect("kriechen");
        }
        let see_vorher = u.see_menge();
        let film_vorher = u.film_menge();
        let eta_vorher = u.see().eta.to_vec();
        let ubergeben = u.abfliessen(z).expect("abfliessen");
        assert!(ubergeben > 0.0, "die Zelle führte Grund: {ubergeben}");
        // Der Film verliert genau das, was er meldet, die Zelle steht
        // staubtrocken, der Rest des Feldes ruhrt sich nicht.
        assert_eq!(u.boden().hoehe(z), 0.0, "abgeflossen ist abgeflossen");
        assert!(
            (u.film_menge() - (film_vorher - ubergeben as f32)).abs() < 1.0e-9,
            "des Films Buche fehlt etwas"
        );
        // Der See nimmt exakt die Menge — und nur die eine Zelle steigt.
        assert!(
            (u.see_menge() - (see_vorher + ubergeben)).abs() < 1.0e-12,
            "die Quell-Tuer verliert nichts auf dem Weg"
        );
        for (i, (alt, neu)) in eta_vorher.iter().zip(&u.see().eta).enumerate() {
            if i != z {
                assert_eq!(*alt, *neu, "Zelle {i} wurde angefasst, nicht die Tür");
            }
        }
        // Und die Tür spritzt nicht: ohne jeden Schritt steht noch
        // keine Geschwindigkeit in den Facen — kein Puls, nur Masse.
        assert!(
            u.see().u.iter().all(|v| *v == 0.0),
            "Quell-Tuer macht keine Wellen"
        );
        assert!(
            u.see().v.iter().all(|v| *v == 0.0),
            "Quell-Tuer macht keine Wellen"
        );
    }

    #[test]
    fn die_senke_tuer_holt_wasser_zurueck() {
        let mut u = ufer("wasser");
        let z = tiefste_zelle(&u);
        let menge = 3.0e-3f32;
        let see_vorher = u.see_menge();
        u.schaepfen(z, menge).expect("schaepfen");
        assert!(
            (u.film_menge() - menge).abs() < 1.0e-9,
            "der Film muss das Geschöpfte führen"
        );
        assert!(
            (u.see_menge() - (see_vorher - menge as f64)).abs() < 1.0e-12,
            "die Senke verliert nichts auf dem Weg"
        );
        // Ueber saugen weist ab und lässt beide heil: wer mehr will,
        // als das Bett traegt, bekommt nichts.
        let eta_vorher = u.see().eta.to_vec();
        let film_vorher = u.film_menge();
        assert!(
            u.schaepfen(z, 100.0).is_err(),
            "das Bett darf nicht durchstossen werden"
        );
        assert_eq!(
            u.see().eta.to_vec(),
            eta_vorher,
            "die Absage ließ den See heil"
        );
        assert_eq!(u.film_menge(), film_vorher, "die Absage ließ den Film heil");
    }

    #[test]
    fn kein_gemeinsamer_fundus() {
        // Der See schwaelzt, der Film steht auf Land und weiß nichts
        // davon: ohne durchschrittene Tür sickert keine Welle hinüber.
        let mut u = ufer("wasser");
        let land = oberste_land_zelle(&u);
        u.boden_mut().giessen(land, 4.0e-3).expect("giessen");
        let gegossen = u.film_menge();
        let (sx, sz) = (8, 15);
        u.see_mut().schlag(sx, sz, 500.0, 5.0).expect("aufschlag");
        for _ in 0..200 {
            u.schritt(0.25, 2).expect("grenzschritt");
        }
        // Der See lebt: Rollen mit Vorzeichenwechsel.
        assert!(
            u.see().eta.iter().any(|e| *e < 0.0) && u.see().eta.iter().any(|e| *e > 0.0),
            "der Schlag muss Rollen werfen"
        );
        // Der Film führt bitgenau, was gegossen ward — kein Liter
        // wellt hinüber, der Kriechstrom verliert selbst nichts.
        assert!(
            (u.film_menge() - gegossen).abs() < 1.0e-9,
            "kein gemeinsamer Wellen-Fundus: {gegossen} -> {}",
            u.film_menge()
        );
    }

    #[test]
    fn muell_sagt_ab_und_laesst_beide_heil() {
        let mut u = ufer("wasser");
        let z = tiefste_zelle(&u);
        u.boden_mut().giessen(z, 1.0e-3).expect("giessen");
        let see_vorher = u.see().eta.to_vec();
        let facen_vorher = (u.see().u.to_vec(), u.see().v.to_vec());
        u.boden_mut().giessen(0, 1.0e-3).expect("Landguss");
        let film_vorher = u.boden().dicken().to_vec();
        assert!(u.abfliessen(9999).is_err());
        assert!(u.abfliessen(5).is_err(), "die trockene Zelle fuehrt nichts");
        assert!(u.schaepfen(9999, 1.0).is_err());
        assert!(u.schaepfen(z, 0.0).is_err());
        assert!(u.schaepfen(z, f32::NAN).is_err());
        assert!(u.schaepfen(0, 1.0).is_err(), "die Senke trifft Land");
        assert!(u.abfliessen(0).is_err(), "Land weist die Quelle ab");
        assert!(u.schritt(0.0, 1).is_err());
        assert!(u.schritt(f32::NAN, 1).is_err());
        assert!(Ufer::neu(7, 2.0, 8.0, 24.0, "wasser").is_err());
        assert!(Ufer::neu(16, 2.0, 8.0, 24.0, "Quecksilber").is_err());
        assert_eq!(
            u.see().eta.to_vec(),
            see_vorher,
            "jede Absage ließ den See heil"
        );
        assert_eq!(
            (u.see().u.to_vec(), u.see().v.to_vec()),
            facen_vorher,
            "jede Absage ließ die Facen heil"
        );
        assert_eq!(
            u.boden().dicken().to_vec(),
            film_vorher,
            "jede Absage ließ den Film heil"
        );
        // Und die erfolgreiche Runde ist erlaubt: See ohne Schritt,
        // Film in Kriechlaune.
        assert!(u.schritt(1.0, 0).is_ok());
    }

    #[test]
    fn zwillinge_melden_dieselbe_grenze() {
        let lauf = || {
            let mut u = ufer("farbe");
            let z = u.zellen() - 1;
            u.boden_mut().giessen(z, 4.0e-3).expect("giessen");
            u.boden_mut().giessen(0, 2.0e-3).expect("Landguss");
            u.see_mut().schlag(8, 15, 40.0, 2.0).expect("aufschlag");
            for lauf in 0..80 {
                u.schritt(0.5, 2).expect("grenzschritt");
                if lauf % 10 == 0 {
                    u.abfliessen(z).ok();
                }
            }
            u.schaepfen(15 * 16 + 4, 2.0e-3).ok();
            for _ in 0..40 {
                u.schritt(0.5, 2).expect("grenzschritt");
            }
            (
                u.see()
                    .eta
                    .iter()
                    .map(|e| e.to_bits())
                    .collect::<Vec<u64>>(),
                u.see().u.iter().map(|e| e.to_bits()).collect::<Vec<u64>>(),
                u.boden()
                    .dicken()
                    .iter()
                    .map(|h| h.to_bits())
                    .collect::<Vec<u32>>(),
                u.see().zeit.to_bits(),
                u.boden().zeit().to_bits(),
            )
        };
        assert_eq!(lauf(), lauf(), "die Grenze meldete zwei Wahrheiten");
    }
}
