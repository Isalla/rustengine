//! Wortschatz des a11y-Baums (M17-B4): [`AccessNode`] und [`AccessRole`]
//! sind die neutrale Sprache zwischen App und Treiber.
//!
//! Die App (Editor, Demo) beschreibt pro Frame ihre sichtbaren Türen als
//! flache Knotenliste; der Desktop-Treiber übersetzt sie in den
//! AccessKit-Baum (unter Linux der AT-SPI-Bus, den Orca liest — und
//! später Ross' a11y-Bus, Spec §21). Die Typen kennen weder winit noch
//! AccessKit, damit Headless-App-Code sie bauen und testen kann, ohne
//! das `window`-Feature.

/// Rollensatz der Knoten — die Menge, die der Editor heute braucht
/// (Knöpfe, Kästen, Felder, Regler, Reiter, Gruppen, Labels). Neue
/// Rollen kommen erst mit dem Widget, das sie braucht.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessRole {
    /// Unstrukturierte Fläche / Gruppenrahmen.
    Group,
    /// Reiner Text ohne Interaktion.
    Label,
    /// Auslösbare Aktion.
    Button,
    /// Zweizustands-Schalter.
    CheckBox,
    /// Auswahl aus einer Gruppe.
    RadioButton,
    /// Editierbares Textfeld.
    TextInput,
    /// Wertregler mit Skala.
    Slider,
    /// Sprungmarke in einer Sammlung (Tabstreifen, Liste).
    Tab,
    /// Eintrag in einer Liste/Baum (Outliner-Zeile).
    ListItem,
    /// Scrollblattleiste — Rahmen um scrollbaren Inhalt.
    ScrollArea,
}

/// Was das Lesegeraet (oder ein anderer Zugriffiger) von einer Tuer
/// will — die Kurzfassung der AccessKit-Aktionen (M17-B4 Tritt 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessAction {
    /// Wie ein Klick: ausloesen, umschalten, aktivieren.
    Activate,
    /// Nur den Fokus auf die Tuer stellen.
    Focus,
}

/// Ein Knoten des Frames: Rolle, sprechender Name, optionaler Wert,
/// Bildschirmrechteck in logischen Pixeln (x0, y0, x1, y1) und das
/// Fokus-Siegel. `id` ist der Widget-Id-String der UI — der Treiber
/// macht daraus stabile AccessKit-Knoten-Nummern.
#[derive(Clone, Debug, PartialEq)]
pub struct AccessNode {
    /// Stabile Kennung aus der UI (z. B. `"panel.datei.speichern"`).
    pub id: String,
    pub role: AccessRole,
    /// So heißt die Tür am Lesegerät (Knopftext, Beschriftung).
    pub name: String,
    /// Zustand als Zahl (Slider-Stand, Fortschritt) — `None` ohne Wert.
    pub value: Option<f64>,
    /// Textinhalt (Editierfeld) — `None` ohne Text.
    pub text: Option<String>,
    /// Ausgefüllt/aktiv-Zustand. Der Treiber deutet ihn nach Rolle:
    /// Kästen/Radios als geprüft, Tabs/Listenzeilen als ausgewählt,
    /// Knöpfe (Sektionsköpfe) als gedrückt.
    pub checked: Option<bool>,
    /// Rechteck in logischen Pixeln, relativ zum Fenster.
    pub rect: [f64; 4],
    /// Traegt dieser Knoten gerade den Tastaturfokus?
    pub focused: bool,
}

impl AccessNode {
    /// Kompakter Baumeister für die App-Seite.
    pub fn new(id: &str, role: AccessRole, name: &str, rect: [f64; 4]) -> Self {
        Self {
            id: id.to_string(),
            role,
            name: name.to_string(),
            value: None,
            text: None,
            checked: None,
            rect,
            focused: false,
        }
    }

    pub fn value(mut self, v: f64) -> Self {
        self.value = Some(v);
        self
    }

    pub fn text(mut self, t: &str) -> Self {
        self.text = Some(t.to_string());
        self
    }

    pub fn checked(mut self, c: bool) -> Self {
        self.checked = Some(c);
        self
    }

    pub fn focused(mut self, f: bool) -> Self {
        self.focused = f;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::{AccessNode, AccessRole};

    #[test]
    fn baumeister_setzt_optionen_kettenweis() {
        let n = AccessNode::new("kn", AccessRole::Button, "Öffnen", [0.0, 0.0, 10.0, 4.0])
            .focused(true);
        assert_eq!(n.id, "kn");
        assert_eq!(n.role, AccessRole::Button);
        assert_eq!(n.name, "Öffnen");
        assert_eq!(n.value, None);
        assert_eq!(n.checked, None);
        assert!(n.focused);
        let s = AccessNode::new("rg", AccessRole::Slider, "Zahl", [1.0, 2.0, 9.0, 6.0])
            .value(0.75)
            .checked(false);
        assert_eq!(s.value, Some(0.75));
        assert_eq!(s.checked, Some(false));
        assert!(!s.focused);
        let f =
            AccessNode::new("tf", AccessRole::TextInput, "", [0.0, 0.0, 1.0, 1.0]).text("hallo");
        assert_eq!(f.text.as_deref(), Some("hallo"));
    }
}
