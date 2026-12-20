//! Optionen-Menü (M21-5) — das Spiel liest genau das Einstellungs-
//! Dokument, das auch der Editor editiert.
//!
//! Das Dokument ist die Engine-Datei im Haus-Format: JSON mit einem
//! `felder`-Abschnitt (Schlüssel → Wert) und — falls vorhanden — einem
//! reservierten `provider`-Abschnitt. Der Editor schreibt sie pretty und
//! mit sortierten Schlüsseln; dieses Modul schreibt dasselbe Format, ohne
//! serde (die Naht-Schicht hält null Fremd-Kodierer aus, also steht hier
//! ein eigener kleiner JSON-Leser/Schreiber nach Haus-Art: streng beim
//! Lesen, kanonisch beim Schreiben).
//!
//! Die Doktrin der **erhaltenen Reste**: Was das Menü nicht kennt, gehört
//! ihm nicht. Unbekannte Felder und der Provider-Block wandern als Baum
//! durch jede Speicherung — das Menü biegt nur seine eigenen Schlüssel
//! zurecht, und die auch nur, wo sie schon dastanden oder abweichen.
//!
//! Laufzeit-Form einer Spiel-Schleife:
//!
//! ```text
//! boot = laden(standard_pfad().as_deref())   // fehlende/kaputte Datei: leer + Flagge
//! let mut opts = boot.doc.options();         // typed, mit Defaults
//! ...Menü editiert opts...
//! boot.doc.set_options(&opts);               // nur eigene Schlüssel, Rest heil
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::actions::ActionMap;

// ---------------------------------------------------------------------------
// Kleines JSON (Teilmenge des Haus-Formats): streng lesen, kanonisch schreiben
// ---------------------------------------------------------------------------

/// Ein Wert, wie ihn das Einstellungs-Dokument kennt.
#[derive(Debug, Clone, PartialEq)]
pub enum JValue {
    Null,
    Bool(bool),
    Ganzzahl(i64),
    Gleitkomma(f64),
    Text(String),
    Liste(Vec<JValue>),
    Objekt(BTreeMap<String, JValue>),
}

impl JValue {
    pub fn as_bool(&self) -> Option<bool> {
        if let Self::Bool(b) = self {
            Some(*b)
        } else {
            None
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        if let Self::Ganzzahl(i) = self {
            Some(*i)
        } else {
            None
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Ganzzahl(i) => Some(*i as f64),
            Self::Gleitkomma(f) => Some(*f),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        if let Self::Text(s) = self {
            Some(s)
        } else {
            None
        }
    }
}

/// Schlüssel-Schranke wie im Editor-Blatt: nicht leer, keine Steuerzeichen,
/// höchstens 64 Zeichen — dieselbe Grenze für alle Schreibwege.
pub fn schluessel_pruefen(k: &str) -> Result<(), String> {
    if k.is_empty() {
        return Err("Schlüssel ist leer".into());
    }
    if k.chars().count() > 64 {
        return Err("Schlüssel zu lang (max 64)".into());
    }
    if k.chars().any(|c| c.is_control()) {
        return Err("Schlüssel enthält Steuerzeichen".into());
    }
    Ok(())
}

/// JSON-Wert lesen — streng: kein Schweif, kein Hängekomma, kein
/// rohes Steuerzeichen im Text.
/// Strenger JSON-Leser (auch für die Übersetzungs-Tabellen, M21-8).
pub(crate) fn json_lesen(text: &str) -> Result<JValue, String> {
    let mut p = Parser {
        s: text.as_bytes(),
        i: 0,
    };
    p.weiss();
    let wert = p.wert()?;
    p.weiss();
    if p.i != p.s.len() {
        return Err(format!("Schweifbyte bei {}", p.i));
    }
    Ok(wert)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn weiss(&mut self) {
        while matches!(self.s.get(self.i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn wort(&mut self, w: &[u8]) -> Result<(), String> {
        if self.s[self.i..].starts_with(w) {
            self.i += w.len();
            Ok(())
        } else {
            Err(format!("Syntax bei {}", self.i))
        }
    }
    fn wert(&mut self) -> Result<JValue, String> {
        match self.peek() {
            Some(b'{') => self.objekt(),
            Some(b'[') => self.liste(),
            Some(b'"') => Ok(JValue::Text(self.text()?)),
            Some(b't') => {
                self.wort(b"true")?;
                Ok(JValue::Bool(true))
            }
            Some(b'f') => {
                self.wort(b"false")?;
                Ok(JValue::Bool(false))
            }
            Some(b'n') => {
                self.wort(b"null")?;
                Ok(JValue::Null)
            }
            Some(c) if c == b'-' || c.is_ascii_digit() => self.zahl(),
            _ => Err(format!("Wert erwartet bei {}", self.i)),
        }
    }
    fn objekt(&mut self) -> Result<JValue, String> {
        self.wort(b"{")?;
        let mut felder = BTreeMap::new();
        self.weiss();
        if self.peek() == Some(b'}') {
            self.i += 1;
            return Ok(JValue::Objekt(felder));
        }
        loop {
            self.weiss();
            let schluessel = self.text()?;
            self.weiss();
            self.wort(b":")?;
            self.weiss();
            let wert = self.wert()?;
            felder.insert(schluessel, wert);
            self.weiss();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(JValue::Objekt(felder));
                }
                _ => return Err(format!(", oder }} erwartet bei {}", self.i)),
            }
        }
    }
    fn liste(&mut self) -> Result<JValue, String> {
        self.wort(b"[")?;
        let mut glieder = Vec::new();
        self.weiss();
        if self.peek() == Some(b']') {
            self.i += 1;
            return Ok(JValue::Liste(glieder));
        }
        loop {
            self.weiss();
            glieder.push(self.wert()?);
            self.weiss();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(JValue::Liste(glieder));
                }
                _ => return Err(format!("] oder , erwartet bei {}", self.i)),
            }
        }
    }
    fn text(&mut self) -> Result<String, String> {
        self.wort(b"\"")?;
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else {
                return Err("Text bricht ab".into());
            };
            self.i += 1;
            match c {
                b'"' => return Ok(out),
                b'\\' => {
                    let Some(e) = self.peek() else {
                        return Err("Flucht bricht ab".into());
                    };
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let eins = self.hex4()?;
                            let wert = if (0xD800..0xDC00).contains(&eins) {
                                // Hochsurrogat: tiefer folgt — sonst Ersatz.
                                if self.s[self.i..].starts_with(b"\\u") {
                                    self.i += 2;
                                    let zwei = self.hex4()?;
                                    if (0xDC00..0xE000).contains(&zwei) {
                                        char::from_u32(
                                            0x1_0000
                                                + ((eins as u32 - 0xD800) << 10)
                                                + (zwei as u32 - 0xDC00),
                                        )
                                        .unwrap_or('\u{FFFD}')
                                    } else {
                                        '\u{FFFD}'
                                    }
                                } else {
                                    '\u{FFFD}'
                                }
                            } else {
                                char::from_u32(eins as u32).unwrap_or('\u{FFFD}')
                            };
                            out.push(wert);
                        }
                        _ => return Err(format!("Flucht bei {} unbekannt", self.i)),
                    }
                }
                c if c < 0x20 => return Err("Steuerzeichen im Text".into()),
                _ => {
                    // UTF-8-Rohstoff: Lauf bis Zitat/Flucht/Steuerzeichen.
                    let anfang = self.i - 1;
                    while self
                        .peek()
                        .is_some_and(|b| !matches!(b, b'"' | b'\\') && b >= 0x20)
                    {
                        self.i += 1;
                    }
                    let scheibe = &self.s[anfang..self.i];
                    out.push_str(
                        std::str::from_utf8(scheibe)
                            .map_err(|_| "Text ist kein UTF-8".to_string())?,
                    );
                }
            }
        }
    }
    fn hex4(&mut self) -> Result<u16, String> {
        if self.i + 4 > self.s.len() {
            return Err("\\u bricht ab".into());
        }
        let w = std::str::from_utf8(&self.s[self.i..self.i + 4])
            .map_err(|_| "\\u ist kein UTF-8".to_string())?;
        let wert = u16::from_str_radix(w, 16).map_err(|_| format!("\\u kein hex: {w}"))?;
        self.i += 4;
        Ok(wert)
    }
    fn zahl(&mut self) -> Result<JValue, String> {
        let anfang = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            self.i += 1;
        }
        let mut gleit = false;
        if self.peek() == Some(b'.') {
            gleit = true;
            self.i += 1;
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.i += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            gleit = true;
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.i += 1;
            }
        }
        let w =
            std::str::from_utf8(&self.s[anfang..self.i]).map_err(|_| "Zahl-UTF-8".to_string())?;
        if w.is_empty() || w == "-" {
            return Err("leere Zahl".into());
        }
        if gleit {
            w.parse::<f64>()
                .map(JValue::Gleitkomma)
                .map_err(|e| e.to_string())
        } else {
            match w.parse::<i64>() {
                Ok(i) => Ok(JValue::Ganzzahl(i)),
                Err(_) => w
                    .parse::<f64>()
                    .map(JValue::Gleitkomma)
                    .map_err(|e| e.to_string()),
            }
        }
    }
}

/// Kanonischer Schreib: pretty, zwei Leerzeichen, sortierte Schlüssel —
/// dieselbe Form, die der Editor schreibt. Nicht-endliche Gleitkommas
/// werden zu `null` (auch serde_json macht das so).
fn json_schreiben(wert: &JValue, tiefe: usize) -> String {
    fn einzug(t: usize) -> String {
        "  ".repeat(t)
    }
    match wert {
        JValue::Null => "null".into(),
        JValue::Bool(b) => b.to_string(),
        JValue::Ganzzahl(i) => i.to_string(),
        JValue::Gleitkomma(f) => {
            if f.is_finite() {
                f.to_string()
            } else {
                "null".into()
            }
        }
        JValue::Text(s) => {
            let mut out = String::with_capacity(s.len() + 2);
            out.push('"');
            for c in s.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if (c as u32) < 0x20 => {
                        out.push_str(&format!("\\u{:04x}", c as u32));
                    }
                    c => out.push(c),
                }
            }
            out.push('"');
            out
        }
        JValue::Liste(g) => {
            if g.is_empty() {
                return "[]".into();
            }
            let inner = einzug(tiefe + 1);
            let stuecke: Vec<String> = g
                .iter()
                .map(|x| format!("{inner}{}", json_schreiben(x, tiefe + 1)))
                .collect();
            format!("[\n{}\n{}]", stuecke.join(",\n"), einzug(tiefe))
        }
        JValue::Objekt(o) => {
            if o.is_empty() {
                return "{}".into();
            }
            let inner = einzug(tiefe + 1);
            let stuecke: Vec<String> = o
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{inner}{}: {}",
                        json_schreiben(&JValue::Text(k.clone()), 0),
                        json_schreiben(v, tiefe + 1)
                    )
                })
                .collect();
            format!("{{\n{}\n{}}}", stuecke.join(",\n"), einzug(tiefe))
        }
    }
}

/// Zahlen-Treffer über Typgrenzen hinweg (0 und 0.0 sind derselbe Wert).
fn gleich(a: &JValue, b: &JValue) -> bool {
    match (a, b) {
        (JValue::Ganzzahl(x), JValue::Gleitkomma(y))
        | (JValue::Gleitkomma(y), JValue::Ganzzahl(x)) => *x as f64 == *y,
        _ => a == b,
    }
}

// ---------------------------------------------------------------------------
// Das Dokument: Wurzel mit `felder` (und was sonst noch da ist)
// ---------------------------------------------------------------------------

/// Das Einstellungs-Dokument als ganzer Baum — fremdes Inventar
/// (z. B. der `provider`-Block) überlebt jede Runde unverändert.
#[derive(Debug, Clone, PartialEq)]
pub struct OptionsDoc {
    wurzel: JValue,
}

impl Default for OptionsDoc {
    fn default() -> Self {
        Self::leer()
    }
}

impl OptionsDoc {
    /// Leeres Dokument: nur ein leeres `felder`-Blatt.
    pub fn leer() -> Self {
        let mut wurzel = BTreeMap::new();
        wurzel.insert("felder".to_string(), JValue::Objekt(BTreeMap::new()));
        Self {
            wurzel: JValue::Objekt(wurzel),
        }
    }

    /// Kanonischer Text (das, was in der Datei landet).
    pub fn text(&self) -> String {
        json_schreiben(&self.wurzel, 0)
    }

    /// Strenger Leser: kein JSON ⇒ Fehler, JSON aber kein Objekt ⇒ Fehler.
    pub fn parse(text: &str) -> Result<Self, String> {
        let wert = json_lesen(text)?;
        if matches!(wert, JValue::Objekt(_)) {
            Ok(Self { wurzel: wert })
        } else {
            Err("Wurzel ist kein Objekt".into())
        }
    }

    fn blatt(&self) -> Option<&BTreeMap<String, JValue>> {
        if let JValue::Objekt(o) = &self.wurzel {
            if let Some(JValue::Objekt(f)) = o.get("felder") {
                return Some(f);
            }
        }
        None
    }

    fn blatt_mut(&mut self) -> &mut BTreeMap<String, JValue> {
        if !matches!(self.wurzel, JValue::Objekt(_)) {
            self.wurzel = JValue::Objekt(BTreeMap::new());
        }
        let JValue::Objekt(wurzel) = &mut self.wurzel else {
            unreachable!();
        };
        let blatt = wurzel
            .entry("felder".to_string())
            .or_insert_with(|| JValue::Objekt(BTreeMap::new()));
        if !matches!(blatt, JValue::Objekt(_)) {
            *blatt = JValue::Objekt(BTreeMap::new());
        }
        let JValue::Objekt(blatt) = blatt else {
            unreachable!();
        };
        blatt
    }

    /// Wert eines beliebigen Felds (für Spiele-eigene Schlüssel).
    pub fn wert(&self, schluessel: &str) -> Option<&JValue> {
        self.blatt()?.get(schluessel)
    }

    /// Wert auf der Wurzel (für fremdes Inventar wie den `provider`-Block).
    pub fn wurzel_wert(&self, schluessel: &str) -> Option<&JValue> {
        if let JValue::Objekt(o) = &self.wurzel {
            return o.get(schluessel);
        }
        None
    }

    /// Feld setzen — an der einen Schlüssel-Schranke, die für alle
    /// Schreibwege gilt.
    pub fn set_wert(&mut self, schluessel: &str, wert: JValue) -> Result<(), String> {
        schluessel_pruefen(schluessel)?;
        self.blatt_mut().insert(schluessel.into(), wert);
        Ok(())
    }

    /// Feld löschen; `true` = es war da.
    pub fn entferne(&mut self, schluessel: &str) -> bool {
        self.blatt_mut().remove(schluessel).is_some()
    }

    /// Die typed Ansicht: fehlende und unsinnige Werte werden zu Defaults
    /// (toleranter Boot wie beim Editor — die Welt dreht sich weiter).
    pub fn options(&self) -> Options {
        Options::lesen(self)
    }

    /// Die typed Ansicht zurückschreiben. Regel: ein Schlüssel wird
    /// geschrieben, wenn er schon im Blatt stand ODER wenn der Wert vom
    /// Default abweicht — ein Spiel, das das Menü nie öffnete, verschmutzt
    /// das gemeinsame Dokument nicht mit Default-Füllsel.
    pub fn set_options(&mut self, opts: &Options) {
        let default = Options::default();
        self.lege(
            "gfx.vsync",
            JValue::Bool(opts.gfx.vsync),
            JValue::Bool(default.gfx.vsync),
        );
        self.lege(
            "gfx.fullscreen",
            JValue::Bool(opts.gfx.fullscreen),
            JValue::Bool(default.gfx.fullscreen),
        );
        self.lege(
            "gfx.scale",
            JValue::Gleitkomma(opts.gfx.scale as f64),
            JValue::Gleitkomma(default.gfx.scale as f64),
        );
        self.lege(
            "gfx.max_fps",
            JValue::Ganzzahl(opts.gfx.max_fps as i64),
            JValue::Ganzzahl(default.gfx.max_fps as i64),
        );
        self.lege(
            "audio.master",
            JValue::Gleitkomma(opts.audio.master as f64),
            JValue::Gleitkomma(default.audio.master as f64),
        );
        self.lege(
            "audio.music",
            JValue::Gleitkomma(opts.audio.music as f64),
            JValue::Gleitkomma(default.audio.music as f64),
        );
        self.lege(
            "audio.sfx",
            JValue::Gleitkomma(opts.audio.sfx as f64),
            JValue::Gleitkomma(default.audio.sfx as f64),
        );
        self.lege(
            "ctrl.deadzone",
            JValue::Gleitkomma(opts.controls.deadzone as f64),
            JValue::Gleitkomma(default.controls.deadzone as f64),
        );
        self.lege(
            "ctrl.invert_y",
            JValue::Bool(opts.controls.invert_y),
            JValue::Bool(default.controls.invert_y),
        );
        self.lege(
            "ctrl.bindings",
            JValue::Text(opts.controls.bindings.to_text()),
            JValue::Text(default.controls.bindings.to_text()),
        );
    }

    fn lege(&mut self, schluessel: &str, wert: JValue, default: JValue) {
        let vorhanden = self.wert(schluessel).is_some();
        if vorhanden || !gleich(&wert, &default) {
            let _ = self.set_wert(schluessel, wert);
        }
    }
}

// ---------------------------------------------------------------------------
// Die typed Ansicht: Grafik / Ton / Steuerung
// ---------------------------------------------------------------------------

/// Grafik-Regler. `scale` ist die Auflösungs-Skala (0,25..=1,0),
/// `max_fps` = 0 heißt unbegrenzt.
#[derive(Debug, Clone, PartialEq)]
pub struct Gfx {
    pub vsync: bool,
    pub fullscreen: bool,
    pub scale: f32,
    pub max_fps: u32,
}

impl Default for Gfx {
    fn default() -> Self {
        Self {
            vsync: true,
            fullscreen: false,
            scale: 1.0,
            max_fps: 0,
        }
    }
}

/// Ton-Regler, alle normiert (0..=1) — der Default ist volle Lautstärke.
#[derive(Debug, Clone, PartialEq)]
pub struct Audio {
    pub master: f32,
    pub music: f32,
    pub sfx: f32,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            master: 1.0,
            music: 1.0,
            sfx: 1.0,
        }
    }
}

/// Steuerungs-Regler: die Belegungs-Naht (M21-1) wohnt als Text im
/// selben Blatt — das Optionen-Menü schreibt dieselben Dokumente wie
/// die Spielstände und der Editor.
#[derive(Debug, Clone)]
pub struct Controls {
    pub bindings: ActionMap,
    pub deadzone: f32,
    pub invert_y: bool,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            bindings: ActionMap::starter(),
            deadzone: 0.12,
            invert_y: false,
        }
    }
}

/// Die ganze typed Ansicht.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub gfx: Gfx,
    pub audio: Audio,
    pub controls: Controls,
}

impl Options {
    fn lesen(doc: &OptionsDoc) -> Self {
        let bool_feld = |k: &str, d: bool| doc.wert(k).and_then(JValue::as_bool).unwrap_or(d);
        let gleit_feld = |k: &str, d: f32, lo: f32, hi: f32| {
            doc.wert(k)
                .and_then(JValue::as_f64)
                .map(|v| (v as f32).clamp(lo, hi))
                .unwrap_or(d)
        };
        let bindings = match doc.wert("ctrl.bindings").and_then(JValue::as_str) {
            Some(text) => ActionMap::from_text(text).unwrap_or_default(),
            None => ActionMap::starter(),
        };
        Self {
            gfx: Gfx {
                vsync: bool_feld("gfx.vsync", true),
                fullscreen: bool_feld("gfx.fullscreen", false),
                scale: gleit_feld("gfx.scale", 1.0, 0.25, 1.0),
                max_fps: doc
                    .wert("gfx.max_fps")
                    .and_then(JValue::as_i64)
                    .filter(|v| (0..=1000).contains(v))
                    .map(|v| v as u32)
                    .unwrap_or(0),
            },
            audio: Audio {
                master: gleit_feld("audio.master", 1.0, 0.0, 1.0),
                music: gleit_feld("audio.music", 1.0, 0.0, 1.0),
                sfx: gleit_feld("audio.sfx", 1.0, 0.0, 1.0),
            },
            controls: Controls {
                bindings,
                deadzone: gleit_feld("ctrl.deadzone", 0.12, 0.0, 0.9),
                invert_y: bool_feld("ctrl.invert_y", false),
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Datei-Tür: Haus-Pfad, toleranter Boot, atomares Schreiben
// ---------------------------------------------------------------------------

/// Was beim Start aus der Datei ankam.
#[derive(Debug, Clone)]
pub struct LadeBoot {
    pub doc: OptionsDoc,
    /// Der gelesene Pfad — `None` heißt: die Umgebung hergibt keinen,
    /// Persistenz bleibt ehrlich ausgeschaltet.
    pub datei: Option<PathBuf>,
    /// `true` = Datei war da, aber unlesbar (kaputtes JSON, fremde Wurzel).
    /// Der Boot startet trotzdem leer — der Editor macht das so.
    pub kaputt: bool,
}

/// Der Haus-Pfad, dieselbe Regel wie `engine_datei_pfad` des Editors:
/// `$RE_ENGINE_SETTINGS` schlägt `$XDG_CONFIG_HOME` bzw. `$HOME/.config`,
/// darunter `rustengine/engine.json`. Ohne alles: `None`.
pub fn standard_pfad() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RE_ENGINE_SETTINGS") {
        // Leere = ausdruecklich aus: ueberhaupt keine persistence.
        if p.is_empty() {
            return None;
        }
        return Some(PathBuf::from(p));
    }
    #[cfg(test)]
    {
        // Unit-Tests fassen die echten Nutzereinstellungen nie an.
        None
    }
    #[cfg(not(test))]
    {
        let basis = match std::env::var_os("XDG_CONFIG_HOME") {
            Some(x) if !x.is_empty() => PathBuf::from(x),
            _ => {
                let home = std::env::var_os("HOME")?;
                if home.is_empty() {
                    return None;
                }
                PathBuf::from(home).join(".config")
            }
        };
        Some(basis.join("rustengine").join("engine.json"))
    }
}

/// Laden: fehlende Datei ist kein Fehler (leerer Boot), kaputte auch nicht —
/// sie wird mit Flagge quittiert und ignoriert.
pub fn laden(pfad: Option<&Path>) -> LadeBoot {
    let Some(pfad) = pfad else {
        return LadeBoot {
            doc: OptionsDoc::leer(),
            datei: None,
            kaputt: false,
        };
    };
    match std::fs::read_to_string(pfad) {
        Err(_) => LadeBoot {
            doc: OptionsDoc::leer(),
            datei: Some(pfad.to_path_buf()),
            kaputt: false,
        },
        Ok(text) => match OptionsDoc::parse(&text) {
            Ok(doc) => LadeBoot {
                doc,
                datei: Some(pfad.to_path_buf()),
                kaputt: false,
            },
            Err(_) => LadeBoot {
                doc: OptionsDoc::leer(),
                datei: Some(pfad.to_path_buf()),
                kaputt: true,
            },
        },
    }
}

/// Speichern: atomar über tmp + rename, Elternordner werden angelegt.
pub fn speichern(pfad: &Path, doc: &OptionsDoc) -> std::io::Result<()> {
    if let Some(dir) = pfad.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    let tmp = pfad.with_extension("json.tmp");
    std::fs::write(&tmp, doc.text())?;
    std::fs::rename(&tmp, pfad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_liest_und_schreibt_kanonisch() {
        let text = r#"{ "b": [1, 2.5, true, null, "ta\u00df"], "a": {"x": -3}, "e": 1e-3 }"#;
        let doc = OptionsDoc::parse(text).expect("gueltig");
        let aus = doc.text();
        // sortierte Schluessel, pretty, Reread ergibt denselben Baum.
        assert!(aus.starts_with("{\n  \"a\""), "{aus}");
        assert_eq!(OptionsDoc::parse(&aus).unwrap(), doc);
        assert!(aus.contains("taß"), "Escapes loesen zu UTF-8");
        assert_eq!(doc.wurzel_wert("e").unwrap(), &JValue::Gleitkomma(0.001));
    }

    #[test]
    fn provider_block_des_editors_ueberlebt_unveraendert() {
        // So schreibt der Editor (serde_json pretty): verschachtelter
        // Provider, Unicode, Ganzzahlen — das Menü muss ihn heil durch-
        // und wieder ausschreiben.
        let editor_text = r#"{
  "felder": {
    "ui.autosave": 30
  },
  "provider": {
    "api_key_env": null,
    "base_url": "http://127.0.0.1:11434",
    "kind": "ollama",
    "model": "klëin ✓"
  }
}"#;
        let mut doc = OptionsDoc::parse(editor_text).expect("Editor-Datei lesbar");
        let opts = Options {
            audio: Audio {
                master: 0.5,
                ..Default::default()
            },
            ..Default::default()
        };
        doc.set_options(&opts);
        let text = doc.text();
        let wieder = OptionsDoc::parse(&text).unwrap();
        // Der provider-Block ist kein feld — er muss heil durchgewandert sein.
        assert!(wieder.wert("provider").is_none());
        let provider = wieder.wurzel_wert("provider");
        let Some(JValue::Objekt(prov)) = provider else {
            panic!("provider-Block muss heil bleiben")
        };
        assert_eq!(prov["model"], JValue::Text("klëin ✓".into()));
        assert_eq!(prov["api_key_env"], JValue::Null);
        assert!(wieder.wurzel_wert("felder").is_some());
        assert_eq!(wieder.options().audio.master, 0.5);
        assert_eq!(text, wieder.text(), "kanonisch = Fixpunkt");
    }

    #[test]
    fn json_leser_ist_streng() {
        assert!(json_lesen("{} x").is_err(), "Schweif");
        assert!(json_lesen("{\"a\":1,}").is_err(), "Haengekomma");
        assert!(json_lesen("{\"a\" 1}").is_err(), "fehlender Doppelpunkt");
        assert!(json_lesen("tru").is_err());
        assert!(json_lesen("\"ende").is_err(), "abgebrochener Text");
        assert!(OptionsDoc::parse("[1,2]").is_err(), "Wurzel kein Objekt");
    }

    #[test]
    fn fluchten_und_surrogate() {
        let v = json_lesen("\"a\\\"b\\\\c\\nd\\u0041\\uD83D\\uDE00e\"").unwrap();
        let JValue::Text(s) = v else {
            panic!("Text erwartet")
        };
        assert_eq!(s, "a\"b\\c\ndA\u{1F600}e");
        // Und zurueck durch den Schreiber — der Rundweg haelt.
        let text = json_schreiben(&JValue::Text(s.clone()), 0);
        assert_eq!(json_lesen(&text).unwrap(), JValue::Text(s));
    }

    #[test]
    fn defaults_ohne_jede_datei() {
        let opts = OptionsDoc::leer().options();
        assert!(opts.gfx.vsync && !opts.gfx.fullscreen);
        assert_eq!(opts.gfx.scale, 1.0);
        assert_eq!(opts.gfx.max_fps, 0);
        assert_eq!(opts.audio.master, 1.0);
        assert_eq!(opts.controls.deadzone, 0.12);
        assert!(!opts.controls.invert_y);
    }

    #[test]
    fn typed_klemmt_wilde_werte() {
        let mut doc = OptionsDoc::leer();
        doc.set_wert("audio.master", JValue::Gleitkomma(9.0))
            .unwrap();
        doc.set_wert("gfx.scale", JValue::Gleitkomma(-1.0)).unwrap();
        doc.set_wert("gfx.max_fps", JValue::Ganzzahl(99999))
            .unwrap();
        let opts = doc.options();
        assert_eq!(opts.audio.master, 1.0);
        assert_eq!(opts.gfx.scale, 0.25);
        assert_eq!(opts.gfx.max_fps, 0, "unbegrenzt statt Unsinn");
    }

    #[test]
    fn gesetztes_bleibt_stehen_unbekanntes_heilt() {
        let mut doc = OptionsDoc::parse(
            r#"{ "felder": {"audio.master": 0.4, "fremd.gizmo": "heilig"}, "provider": {"basis": 2} }"#,
        )
        .unwrap();
        let mut opts = doc.options();
        assert_eq!(opts.audio.master, 0.4);
        opts.audio.music = 0.5;
        doc.set_options(&opts);
        let text = doc.text();
        // fremde Felder und Provider-Block ueberleben jede Runde …
        assert!(text.contains("\"fremd.gizmo\": \"heilig\""));
        assert!(text.contains("\"provider\""));
        // … und das geaenderte Feld ist wieder da.
        let wieder = OptionsDoc::parse(&text).unwrap();
        assert_eq!(wieder.options().audio.music, 0.5);
        assert_eq!(wieder.options().audio.master, 0.4);
    }

    #[test]
    fn menue_verdreckt_das_blatt_nicht_ohne_bedarf() {
        // Nie geoeffnetes Menue ⇒ keine neuen keys; nur Abweichendes landet drin.
        let mut doc = OptionsDoc::leer();
        doc.set_options(&Options::default());
        assert_eq!(doc, OptionsDoc::leer(), "Default ohne Default-Fuellsel");
        doc.set_options(&Options {
            audio: Audio {
                sfx: 0.3,
                ..Default::default()
            },
            ..Default::default()
        });
        assert!(doc.text().contains("audio.sfx"));
        assert!(!doc.text().contains("audio.master"), "Default bleibt stumm");
    }

    #[test]
    fn belegung_wandert_als_text_mit() {
        let mut opts = Options::default();
        opts.controls.bindings.set(
            "jump",
            [crate::actions::Atom::Key(crate::input::Key::Space)],
        );
        let mut doc = OptionsDoc::leer();
        doc.set_options(&opts);
        let wieder = doc.options();
        assert_eq!(
            wieder.controls.bindings.to_text(),
            opts.controls.bindings.to_text()
        );
        assert!(wieder
            .controls
            .bindings
            .to_text()
            .contains("jump=key:Space"));
    }

    #[test]
    fn zwillingsspeichern_ist_bytegleich() {
        let wurzel = std::env::temp_dir().join(format!("re-options-{}", std::process::id()));
        std::fs::create_dir_all(&wurzel).unwrap();
        let pfad = wurzel.join("engine.json");
        let mut doc = OptionsDoc::leer();
        doc.set_wert("gfx.scale", JValue::Gleitkomma(0.75)).unwrap();
        speichern(&pfad, &doc).expect("speichern");
        let erster = std::fs::read(&pfad).unwrap();
        speichern(&pfad, &doc).expect("wiederspeichern");
        assert_eq!(std::fs::read(&pfad).unwrap(), erster, "Zwilling bytegleich");
        let boot = laden(Some(&pfad));
        assert!(!boot.kaputt);
        assert_eq!(boot.doc, doc);
        let _ = std::fs::remove_dir_all(&wurzel);
    }

    #[test]
    fn kaputte_datei_bootet_leer_mit_flagge() {
        let wurzel = std::env::temp_dir().join(format!("re-options-kaputt-{}", std::process::id()));
        std::fs::create_dir_all(&wurzel).unwrap();
        let pfad = wurzel.join("engine.json");
        std::fs::write(&pfad, "das ist kein json").unwrap();
        let boot = laden(Some(&pfad));
        assert!(boot.kaputt, "Flagge meldet den Schaden");
        assert_eq!(boot.doc, OptionsDoc::leer());
        let fehl = laden(Some(&wurzel.join("nirgends.json")));
        assert!(
            !fehl.kaputt && fehl.datei.is_some(),
            "fehlend ist kein Schaden"
        );
        let aus = laden(None);
        assert!(
            aus.datei.is_none() && !aus.kaputt,
            "keine Umgebung = ehrlich aus"
        );
        let _ = std::fs::remove_dir_all(&wurzel);
    }

    #[test]
    fn schluessel_grenze_wie_im_editor() {
        assert!(schluessel_pruefen("gfx.vsync").is_ok());
        assert!(schluessel_pruefen("").is_err());
        assert!(schluessel_pruefen("a\nb").is_err());
        assert!(schluessel_pruefen(&"x".repeat(65)).is_err());
        assert!(OptionsDoc::leer().set_wert("", JValue::Null).is_err());
    }
}
