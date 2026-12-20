//! Foto-Modus und Schuss-Planung (M21-6) — reine Naht, keine Pixel.
//!
//! Die Maschine entscheidet **wann** fotografiert wird und **wie das
//! Bild heißt**; die Pixel holt der Renderer, der sie besitzt (auf dem
//! Desktop reicht die App dem wgpu-Backend einen `shoot_png`-Auftrag,
//! offline schreibt das Spiel selbst durch `re-io`).
//!
//! Foto-Modus heißt: das Bild ist frei von Menü-Kram (`hud_sichtbar`
//! wird falsch) und die Welt darf stehen (`freeze` — das Spiel verdrahtet
//! es mit [`Pace::set_paused`](crate::Pace::set_paused), damit der
//! Einzeltritt aus Kiste 4 weiter funktioniert).
//!
//! Wie überall in M21 gilt: **die Engine sieht niemals die Uhr.** Die
//! Namen zählen hoch (`shot-0001`, `shot-0002`, …) — ein Zeitstempel,
//! den das Spiel will, kommt von außen in [`Photo::meldet`].

/// Ein angenommener Schuss-Auftrag: der geplante Name (ohne Endung).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    /// `shot-0001` … — escape-frei wie Spielstand-Plätze.
    pub name: String,
    /// Die Nummer dahinter (1-basiert, zählt monoton).
    pub nummer: u64,
}

impl Shot {
    /// Dateiname mit Endung.
    pub fn datei(&self) -> String {
        format!("{}.png", self.name)
    }
}

/// Der Foto-Modus einer Spiele-App.
#[derive(Debug, Clone)]
pub struct Photo {
    aktiv: bool,
    einfrieren: bool,
    ein_schuss: bool,
    wartend: bool,
    zaehler: u64,
    bericht: Option<(String, bool)>,
}

impl Default for Photo {
    fn default() -> Self {
        Self::new()
    }
}

impl Photo {
    /// Aus, Einfrieren an, Dauer-Modus.
    pub fn new() -> Self {
        Self {
            aktiv: false,
            einfrieren: true,
            ein_schuss: false,
            wartend: false,
            zaehler: 0,
            bericht: None,
        }
    }

    pub fn is_active(&self) -> bool {
        self.aktiv
    }

    /// Foto-Modus an/aus. Beim Ausschalten stirbt ein offener Auftrag.
    pub fn set_active(&mut self, aktiv: bool) {
        self.aktiv = aktiv;
        if !aktiv {
            self.wartend = false;
        }
    }

    /// Für die Taste: zurückkommt der neue Zustand.
    pub fn toggle(&mut self) -> bool {
        let neu = !self.aktiv;
        self.set_active(neu);
        neu
    }

    /// Das Menü/HUD darf malen (Modus aus) — oder eben nicht.
    pub fn hud_sichtbar(&self) -> bool {
        !self.aktiv
    }

    /// Welt anhalten, solange der Modus lebt? Der Faden ist an
    /// (Default); abschaltbar für Live-Foto-Modi.
    pub fn set_freeze(&mut self, an: bool) {
        self.einfrieren = an;
    }

    /// Was dem [`Pace`](crate::Pace) als `set_paused` gereicht wird.
    pub fn freeze(&self) -> bool {
        self.aktiv && self.einfrieren
    }

    /// Ein Schuss und der Modus geht von selbst aus (Knips-Automatik).
    pub fn set_one_shot(&mut self, an: bool) {
        self.ein_schuss = an;
    }

    /// Der Auslöser ist gedrückt — ein Auftrag wird vorgemerkt.
    /// Außerhalb des Foto-Modus geht das ebenfalls (die Taste F12
    /// knipst immer); aufeinanderfolgende Rufe vor der Abholung
    /// sammeln nicht: es bleibt ein Auftrag.
    pub fn press(&mut self) {
        self.wartend = true;
    }

    /// Steht ein Auftrag bereit (für Button-Optik)?
    pub fn pending(&self) -> bool {
        self.wartend
    }

    /// Auftrag abholen und benennen. Ohne vorgemerkten Auslöser: `None`.
    pub fn take_request(&mut self) -> Option<Shot> {
        if !self.wartend {
            return None;
        }
        self.wartend = false;
        self.zaehler += 1;
        Some(Shot {
            name: format!("shot-{:04}", self.zaehler),
            nummer: self.zaehler,
        })
    }

    /// Rückmeldung des Renderers: hat die Datei? Bei Erfolg und
    /// Knips-Automatik geht der Modus aus.
    pub fn meldet(&mut self, shot: &Shot, ok: bool) {
        self.bericht = Some((shot.name.clone(), ok));
        if ok && self.ein_schuss {
            self.set_active(false);
        }
    }

    /// Letztes Ergebnis `(Name, glückt)` — für die HUD-Einblendung.
    pub fn letzter(&self) -> Option<(&str, bool)> {
        self.bericht.as_ref().map(|(n, o)| (n.as_str(), *o))
    }

    /// Bisher vergebene Nummern (fürs Speichern & Fortsetzen).
    pub fn zaehler(&self) -> u64 {
        self.zaehler
    }

    /// Zähler von außen setzen (aus dem Spielstand heben).
    pub fn set_zaehler(&mut self, n: u64) {
        self.zaehler = n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ausloeser_zaehlt_escapefreie_namen() {
        let mut p = Photo::new();
        assert_eq!(p.take_request(), None, "ohne Druck nichts zu holen");
        p.press();
        p.press();
        let eins = p.take_request().expect("ein Auftrag bleibt einer");
        assert_eq!(eins.name, "shot-0001");
        assert_eq!(eins.datei(), "shot-0001.png");
        assert_eq!(p.take_request(), None);
        p.press();
        assert_eq!(p.take_request().unwrap().name, "shot-0002");
    }

    #[test]
    fn foto_modus_verbirgt_hud_und_einfriert() {
        let mut p = Photo::new();
        assert!(p.hud_sichtbar() && !p.freeze());
        assert!(p.toggle(), "Modus an");
        assert!(!p.hud_sichtbar(), "Menü-Kram ist weg");
        assert!(p.freeze(), "Welt steht per Default");
        p.set_freeze(false);
        assert!(!p.freeze(), "Live-Foto-Modus darf atmen");
        p.set_freeze(true);
        assert!(!p.toggle() && !p.freeze(), "aus = alles beim alten");
    }

    #[test]
    fn modus_aus_vergisst_offenen_auftrag() {
        let mut p = Photo::new();
        p.toggle();
        p.press();
        p.set_active(false);
        assert!(!p.pending(), "kein Geist-Auftrag aus dem Menü-Wechsel");
    }

    #[test]
    fn rueckmeldung_fuehrt_regie() {
        let mut p = Photo::new();
        p.set_one_shot(true);
        p.toggle();
        let s = {
            p.press();
            p.take_request().unwrap()
        };
        p.meldet(&s, false);
        assert_eq!(
            p.letzter(),
            Some(("shot-0001", false)),
            "Fehlschuss bleibt sichtbar"
        );
        assert!(p.is_active(), "bei Fehl geht der Modus nicht aus");
        p.press();
        let zwei = p.take_request().unwrap();
        p.meldet(&zwei, true);
        assert_eq!(p.letzter(), Some(("shot-0002", true)));
        assert!(!p.is_active(), "Knips-Automatik: ein Schuss, dann raus");
    }

    #[test]
    fn zaehler_hebt_und_setzt() {
        let mut p = Photo::new();
        p.press();
        p.take_request();
        assert_eq!(p.zaehler(), 1);
        let mut q = Photo::new();
        q.set_zaehler(41);
        q.press();
        assert_eq!(
            q.take_request().unwrap().name,
            "shot-0042",
            "Spielstand führt Regie"
        );
    }
}
