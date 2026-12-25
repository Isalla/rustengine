//! Sequencer (M11 Breite, Box N): Spuren fuer Kamera, Eigenschaft,
//! Animation und Effekt — von Hand oder aus einer Text-Rezeptur
//! editierbar, als Stufe-1-Plugin ueber die Naht (ADR-0007).
//!
//! Doppelte Adressierbarkeit: Was das Sequenzer-Panel knopft, ist als
//! `seq.*`-Werkzeug adressierbar — Panel, Konsole und Agentin nutzen
//! denselben Weg durch die Registry. Strukturelle Editen (Spur/Key
//! setzen, entfernen, Rezeptur) laufen durch den Historien-Stapel und
//! sind undo-sicher; `seq.apply` ist Wiedergabe (ein Seek) und ruft
//! bewusst keinen Historien-Eintrag auf — Editieren und Abspielen
//! sind verschiedene Taten.
//!
//! Auswertung ist CPU-Kern-Arithmetik (Paritaets-Doktrin): linear
//! interpolierte Zahlen, Stufenschalter fuer Effekt-Spuren. Audio-
//! Spuren warten ehrlich auf einen Audio-Meilenstein.
//!
//! Sperr-Disziplin wie in [`crate::level`]: die Dokument-Sperre wird
//! immer losgelassen, ehe Welt-, Anim-, Vfx- oder Ziel-Sperre genommen
//! werden — die Reihenfolge bildet keinen Zyklus.

use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_core::transform::Transform;
use re_ecs::World;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::anim::SharedAnimDoc;
use crate::audio::{SharedAudioDoc, SharedAudioEngine};
use crate::outliner::SharedWorld;
use crate::undo::{Command, CommandStack, SharedCommandStack};
use crate::vfx::SharedVfxDoc;
use crate::{EditorState, SharedEditorState};

/// Spur-Arten des Sequenzers. Eigenschafts-Spuren benoetigen eine
/// Ziel-Entity (sie schieben deren Transform-Translation).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    /// Kamerafahrt: `position` \\[x,y,z\\], `yaw`, `pitch` (linear).
    Camera,
    /// Eigenschaft: `translation` \\[x,y,z\\] einer Entity (linear).
    Property,
    /// Animations-Koppler: `zeit` (linear) — sucht das Anim-Doc.
    Anim,
    /// Effekt-Schalter: `an` (Stufe) — startet/stoppt die Vorschau.
    Fx,
    /// Audio-Schalter: `event` + `an` (Stufe) — wirft ein
    /// Audio-Ereignis an oder stoppt es in der Editor-Wiedergabe.
    Audio,
    /// Signal-Key: `signal` + optionale `daten` (nur Takt) — ueberquert
    /// der Playhead ihn, legt die Wiedergabe ein benanntes Signal in
    /// die Signal-Kasse; Gameplay holt es ueber `signal.poll` ab.
    /// Scrub und Skip lesen keine Signale nach.
    Signal,
}

impl TrackKind {
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "camera" => Ok(Self::Camera),
            "property" => Ok(Self::Property),
            "anim" => Ok(Self::Anim),
            "fx" => Ok(Self::Fx),
            "audio" => Ok(Self::Audio),
            "signal" => Ok(Self::Signal),
            other => Err(format!(
                "unbekannte Spur-Art '{other}' (camera|property|anim|fx|audio|signal)"
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Property => "property",
            Self::Anim => "anim",
            Self::Fx => "fx",
            Self::Audio => "audio",
            Self::Signal => "signal",
        }
    }

    /// Effekt-, Audio- und Signal-Spuren schalten, alles andere
    /// interpoliert linear.
    fn stufe(self) -> bool {
        matches!(self, Self::Fx | Self::Audio | Self::Signal)
    }
}

/// Ein Keyframe: Zeitstempel + Wert als JSON (Form je nach Spur-Art).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub t: f64,
    pub wert: Value,
}

/// Eine Spur mit sortierten Keys und (bei Eigenschaft) Ziel-Entity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub name: String,
    pub kind: TrackKind,
    pub entity: Option<u32>,
    pub keys: Vec<Key>,
    /// Kamera-Spuren: weiche Fahrt (Catmull-Rom durch die Keys) statt
    /// gerader Linienzüge. `#[serde(default)]` — alte Dokumente auf
    /// dem Blech bleiben hart, wie sie geschrieben wurden.
    #[serde(default)]
    pub weicher: bool,
}

impl Track {
    /// Key einfuegen oder am gleichen Zeitstempel (1e-6) ersetzen;
    /// die Sortierung nach `t` bleibt erhalten.
    fn set_key(&mut self, t: f64, wert: Value) {
        match self.keys.iter_mut().find(|k| (k.t - t).abs() <= 1e-6) {
            Some(k) => k.wert = wert,
            None => {
                self.keys.push(Key { t, wert });
                self.keys.sort_by(|a, b| a.t.total_cmp(&b.t));
            }
        }
    }

    fn remove_key(&mut self, t: f64) -> bool {
        if let Some(i) = self.keys.iter().position(|k| (k.t - t).abs() <= 1e-6) {
            self.keys.remove(i);
            true
        } else {
            false
        }
    }
}

/// Das Sequenzer-Dokument: rein datenhaltig, klonbar fuer Undo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SeqDoc {
    pub tracks: Vec<Track>,
}

impl SeqDoc {
    fn track(&self, name: &str) -> Result<&Track, String> {
        self.tracks
            .iter()
            .find(|t| t.name == name)
            .ok_or_else(|| format!("Spur '{name}' existiert nicht"))
    }

    fn track_mut(&mut self, name: &str) -> Result<&mut Track, String> {
        self.tracks
            .iter_mut()
            .find(|t| t.name == name)
            .ok_or_else(|| format!("Spur '{name}' existiert nicht"))
    }

    /// Spaetestes Key-Zeit ueber alle Spuren (0 ohne Keys).
    pub fn dauer(&self) -> f64 {
        self.tracks
            .iter()
            .flat_map(|t| t.keys.iter().map(|k| k.t))
            .fold(0.0_f64, f64::max)
    }

    fn summary(&self) -> Value {
        json!({
            "spuren": self.tracks.iter().map(|t| json!({
                "name": t.name,
                "art": t.kind.as_str(),
                "entity": t.entity,
                "keys": t.keys.len(),
                "zeiten": t.keys.iter().map(|k| k.t).collect::<Vec<_>>(),
                "weich": matches!(t.kind, TrackKind::Camera) && t.weicher,
            })).collect::<Vec<_>>(),
            "dauer": self.dauer(),
        })
    }

    /// Wert einer Spur zur Zeit t: linear zwischen den Nachbar-Keys,
    /// ausserhalb der Key-Zeit geklemmt; Effekt-Spuren als Stufe.
    pub fn sample(&self, name: &str, t: f64) -> Result<Value, String> {
        let track = self.track(name)?;
        let (ein, aus) = match (track.keys.first(), track.keys.last()) {
            (Some(a), Some(b)) => (a, b),
            _ => return Err(format!("Spur '{}' hat keine Keys", track.name)),
        };
        if t <= ein.t {
            return Ok(ein.wert.clone());
        }
        if t >= aus.t {
            return Ok(aus.wert.clone());
        }
        // Fenster [a, b] mit a.t <= t < b.t finden.
        let idx = track
            .keys
            .windows(2)
            .position(|w| w[0].t <= t && t < w[1].t)
            .expect("t liegt laut Randpruefung zwischen zwei Keys");
        let a = &track.keys[idx];
        let b = &track.keys[idx + 1];
        if track.kind.stufe() {
            return Ok(a.wert.clone());
        }
        let span = b.t - a.t;
        let f = if span <= 0.0 { 0.0 } else { (t - a.t) / span };
        if matches!(track.kind, TrackKind::Camera) {
            return sample_kamera(track, idx, t);
        }
        lerp_value(&a.wert, &b.wert, f)
            .ok_or_else(|| format!("Spur '{}': Werte sind nicht mischbar", track.name))
    }

    /// Text-Rezeptur (absichtlich klein, die Agentin schreibt sie):
    ///
    /// ```text
    /// # Kommentar
    /// spur kamera camera
    /// spur kurve camera weich
    /// spur tor property entity=3
    /// key kamera 0.0 pos 1 2 3 yaw 0.25 pitch -0.1
    /// key kamera 2.0 pos 4 2 3 yaw 0.75 pitch -0.2
    /// key kurve 1.0 pos 0 2 0 blick 5 1 5 fov 0.9
    /// key tor 1.0 pos 0 2 0
    /// key clip 0.5 zeit 1.25
    /// key funkel 1.0 an
    /// spur aktion signal
    /// key aktion 1.5 sende tor_auf
    /// ```
    pub fn from_text(text: &str) -> Result<Self, String> {
        let mut doc = Self::default();
        for (nr, roh) in text.lines().enumerate() {
            let zeile = roh.trim();
            if zeile.is_empty() || zeile.starts_with('#') {
                continue;
            }
            let zeile_nr = nr + 1;
            let f: Vec<&str> = zeile.split_whitespace().collect();
            match f.first().copied() {
                Some("spur") => {
                    if f.len() < 3 {
                        return Err(format!("Zeile {zeile_nr}: 'spur <name> <art>' verlangt"));
                    }
                    let kind =
                        TrackKind::parse(f[2]).map_err(|e| format!("Zeile {zeile_nr}: {e}"))?;
                    let mut entity = None;
                    let mut weicher = false;
                    for ta in &f[3..] {
                        if let Some(rest) = ta.strip_prefix("entity=") {
                            entity =
                                Some(rest.parse::<u32>().map_err(|_| {
                                    format!("Zeile {zeile_nr}: entity-Zahl erwartet")
                                })?);
                        } else if *ta == "weich" {
                            // Signature-Kiste: weiche Kameraspur
                            // (Catmull-Rom durch die Keys) statt gerade.
                            weicher = true;
                        } else {
                            return Err(format!("Zeile {zeile_nr}: unbekanntes Attribut '{ta}'"));
                        }
                    }
                    if kind == TrackKind::Property && entity.is_none() {
                        return Err(format!(
                            "Zeile {zeile_nr}: Eigenschafts-Spur braucht 'entity=<id>'"
                        ));
                    }
                    if doc.tracks.iter().any(|t| t.name == f[1]) {
                        return Err(format!("Zeile {zeile_nr}: Spur '{}' doppelt", f[1]));
                    }
                    doc.tracks.push(Track {
                        name: f[1].into(),
                        kind,
                        entity,
                        keys: Vec::new(),
                        weicher,
                    });
                }
                Some("key") => {
                    if f.len() < 4 {
                        return Err(format!("Zeile {zeile_nr}: 'key <spur> <t> …' verlangt"));
                    }
                    let track = doc
                        .tracks
                        .iter()
                        .position(|t| t.name == f[1])
                        .ok_or_else(|| format!("Zeile {zeile_nr}: Spur '{}' fehlt", f[1]))?;
                    let t = f[2]
                        .parse::<f64>()
                        .map_err(|_| format!("Zeile {zeile_nr}: Zeitzahl erwartet"))?;
                    let wert = key_value(doc.tracks[track].kind, &f[3..])
                        .map_err(|e| format!("Zeile {zeile_nr}: {e}"))?;
                    doc.tracks[track].set_key(t, wert);
                }
                Some(other) => return Err(format!("Zeile {zeile_nr}: unbekanntes Wort '{other}'")),
                None => unreachable!("leere Zeile wurde uebersprungen"),
            }
        }
        Ok(doc)
    }
}

/// Key-Wert aus Rezeptur-Teilen bauen (Form je Spur-Art).
fn key_value(kind: TrackKind, teile: &[&str]) -> Result<Value, String> {
    fn zahl(s: &str) -> Result<f64, String> {
        s.parse::<f64>()
            .map_err(|_| format!("Zahl erwartet, fand '{s}'"))
    }
    match kind {
        TrackKind::Camera => {
            let (mut pos, mut yaw, mut pitch) = ([0.0; 3], 0.0_f64, 0.0_f64);
            let (mut fov, mut blick): (Option<f64>, Option<[f64; 3]>) = (None, None);
            let mut i = 0;
            while i < teile.len() {
                match teile[i] {
                    "pos" => {
                        if i + 3 >= teile.len() {
                            return Err("'pos' braucht drei Zahlen".into());
                        }
                        for achse in 0..3 {
                            pos[achse] = zahl(teile[i + 1 + achse])?;
                        }
                        i += 4;
                    }
                    "yaw" => {
                        yaw = zahl(teile.get(i + 1).ok_or("'yaw' braucht eine Zahl")?)?;
                        i += 2;
                    }
                    "pitch" => {
                        pitch = zahl(teile.get(i + 1).ok_or("'pitch' braucht eine Zahl")?)?;
                        i += 2;
                    }
                    "fov" => {
                        fov = Some(zahl(teile.get(i + 1).ok_or("'fov' braucht eine Zahl")?)?);
                        i += 2;
                    }
                    "blick" => {
                        if i + 3 >= teile.len() {
                            return Err("'blick' braucht drei Zahlen".into());
                        }
                        blick = Some([
                            zahl(teile[i + 1])?,
                            zahl(teile[i + 2])?,
                            zahl(teile[i + 3])?,
                        ]);
                        i += 4;
                    }
                    other => return Err(format!("unbekanntes Feld '{other}'")),
                }
            }
            let mut aus = serde_json::Map::new();
            aus.insert("position".into(), json!(pos));
            aus.insert("yaw".into(), json!(yaw));
            aus.insert("pitch".into(), json!(pitch));
            // Haltewerte (Signature-Kiste): Blickpunkt und Öffnungs-
            // winkel — gesetzt oder gar nicht, nie geblendet.
            if let Some(v) = fov {
                aus.insert("fov".into(), json!(v));
            }
            if let Some(v) = blick {
                aus.insert("blick".into(), json!(v));
            }
            Ok(Value::Object(aus))
        }
        TrackKind::Property => {
            if teile.first() != Some(&"pos") || teile.len() < 4 {
                return Err("'pos x y z' verlangt".into());
            }
            Ok(json!({ "translation": [zahl(teile[1])?, zahl(teile[2])?, zahl(teile[3])?] }))
        }
        TrackKind::Anim => {
            if teile.first() != Some(&"zeit") || teile.len() < 2 {
                return Err("'zeit <t>' verlangt".into());
            }
            Ok(json!({ "zeit": zahl(teile[1])? }))
        }
        TrackKind::Fx => match teile.first().copied() {
            Some("an") => Ok(json!({ "an": true })),
            Some("aus") => Ok(json!({ "an": false })),
            _ => Err("'an' oder 'aus' verlangt".into()),
        },
        TrackKind::Audio => {
            if teile.first() != Some(&"ereignis") || teile.len() < 3 {
                return Err("'ereignis <name> an|aus' verlangt".into());
            }
            let an = match teile[2] {
                "an" => true,
                "aus" => false,
                other => return Err(format!("'an' oder 'aus' erwartet, fand '{other}'")),
            };
            Ok(json!({ "event": teile[1], "an": an }))
        }
        TrackKind::Signal => {
            // Die Textform nennt nur den Signal-Namen; einen Daten-
            // Anhang setzt `seq.key.set` mit 'wert.daten' aufs Wort.
            if teile.first() != Some(&"sende") || teile.len() != 2 {
                return Err("'sende <name>' verlangt".into());
            }
            Ok(json!({ "signal": teile[1] }))
        }
    }
}

/// Zahlen-treues Mischen zweier Werte (gleiche Struktur verlangt).
fn lerp_value(a: &Value, b: &Value, f: f64) -> Option<Value> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64()?, y.as_f64()?);
            Some(json!(x + (y - x) * f))
        }
        (Value::Array(xs), Value::Array(ys)) if xs.len() == ys.len() => {
            let gemischt: Option<Vec<Value>> = xs
                .iter()
                .zip(ys)
                .map(|(x, y)| lerp_value(x, y, f))
                .collect();
            Some(Value::Array(gemischt?))
        }
        (Value::Object(xs), Value::Object(ys)) => {
            let mut out = serde_json::Map::new();
            for (k, xv) in xs {
                let yv = ys.get(k)?;
                out.insert(k.clone(), lerp_value(xv, yv, f)?);
            }
            Some(Value::Object(out))
        }
        _ => None,
    }
}

/// Winkel-Mischung auf dem kürzesten Bogen (Rad): die Differenz wird
/// in (-π, π] gewickelt. Zwei Keys bei ±π drehen durch den Rücken
/// nicht um die halbe Welt.
fn winkel_kurz(a: f64, b: f64, f: f64) -> f64 {
    let d = {
        let d = (b - a) % (2.0 * std::f64::consts::PI);
        if d > std::f64::consts::PI {
            d - 2.0 * std::f64::consts::PI
        } else if d < -std::f64::consts::PI {
            d + 2.0 * std::f64::consts::PI
        } else {
            d
        }
    };
    a + d * f
}

/// Gleichmäßige Catmull-Rom-Stufe durch vier Punkte (t in [0,1]).
fn krull(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

/// Wert eines Kamera-Keys: Position (drei endliche Zahlen) und
/// Gier/Nick; `None` bei untauglichem Key.
fn kamera_pose(wert: &Value) -> Option<([f64; 3], f64, f64)> {
    let p = wert.get("position")?.as_array()?;
    if p.len() != 3 {
        return None;
    }
    let mut ort = [0.0f64; 3];
    for (slot, x) in ort.iter_mut().zip(p) {
        *slot = x.as_f64()?;
    }
    if ort.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let yaw = wert.get("yaw").and_then(Value::as_f64).unwrap_or(0.0);
    let pitch = wert.get("pitch").and_then(Value::as_f64).unwrap_or(0.0);
    Some((ort, yaw, pitch))
}

/// Kamera-Sonderweg durch `sample`: Position hart geradlinig oder
/// weich per Catmull-Rom (Key `weicher`), Gier auf dem kürzesten
/// Bogen, Nick linear; `fov` und `blick` sind Haltewerte — sie
/// springen mit dem zeitlich nächstliegenden Key (Bei gleichem
/// Abstand gewinnt der frühere). Ohne gültige Position ist der
/// Span ehrlich unmi­schbar — dieselbe Meldung wie der Misch-Kern.
fn sample_kamera(track: &Track, idx: usize, t: f64) -> Result<Value, String> {
    let unvertraglich = || format!("Spur '{}': Werte sind nicht mischbar", track.name);
    let keys = &track.keys;
    let (a, b) = (&keys[idx], &keys[idx + 1]);
    let (pa, ya, ra) = kamera_pose(&a.wert).ok_or_else(unvertraglich)?;
    let (pb, yb, rb) = kamera_pose(&b.wert).ok_or_else(unvertraglich)?;
    let span = b.t - a.t;
    let f = if span <= 0.0 { 0.0 } else { (t - a.t) / span };
    let ort = if track.weicher {
        // Die Rand-Keys werden am Anfang/Ende wiederholt — die Kurve
        // trifft den letzten Key tangential, ohne ihn zu überlaufen.
        let (p0, p3) = (
            keys.get(idx.wrapping_sub(1))
                .and_then(|k| kamera_pose(&k.wert))
                .unwrap_or((pa, ya, ra)),
            keys.get(idx + 2)
                .and_then(|k| kamera_pose(&k.wert))
                .unwrap_or((pb, yb, rb)),
        );
        let f = f.clamp(0.0, 1.0);
        [
            krull(p0.0[0], pa[0], pb[0], p3.0[0], f),
            krull(p0.0[1], pa[1], pb[1], p3.0[1], f),
            krull(p0.0[2], pa[2], pb[2], p3.0[2], f),
        ]
    } else {
        // Linear: bitgleich zum alten Misch-Kern (x + (y - x) * f).
        [
            pa[0] + (pb[0] - pa[0]) * f,
            pa[1] + (pb[1] - pa[1]) * f,
            pa[2] + (pb[2] - pa[2]) * f,
        ]
    };
    // Haltewerte: nächstliegender Key, bei Gleichstand der frühere.
    let halt = |feld: &str| -> Option<Value> {
        let (quelle, andere) = if (a.t - t).abs() <= (b.t - t).abs() {
            (&a.wert, &b.wert)
        } else {
            (&b.wert, &a.wert)
        };
        quelle
            .get(feld)
            .cloned()
            .or_else(|| andere.get(feld).cloned())
    };
    let mut aus = serde_json::Map::new();
    aus.insert("position".into(), json!(ort));
    aus.insert("yaw".into(), json!(winkel_kurz(ya, yb, f)));
    aus.insert("pitch".into(), json!(ra + (rb - ra) * f));
    if let Some(v) = halt("fov") {
        aus.insert("fov".into(), v);
    }
    if let Some(v) = halt("blick") {
        aus.insert("blick".into(), v);
    }
    Ok(Value::Object(aus))
}

/// Shared-Handle fuer Panel, Werkzeuge und Wiedergabe.
pub type SharedSeqDoc = Arc<Mutex<SeqDoc>>;

// ── M15-1: Sequenzen als Projekt-Assets ──────────────────────────────

/// Der Bibliothekszustand: WELCHE Sequenz im Editor liegt. Eine
/// Zelle — Tueren und Panel lesen und schreiben genau sie
/// (Paritaets-Doktrin, ADR-0007).
#[derive(Debug, Default)]
pub struct SeqBibliothek {
    /// Name der aktiven Sequenz; None = ein unbenannter Stand.
    pub aktiv: Option<String>,
}

/// Die Bibliothekszelle (Arc — Tueren und Panel teilen sie).
pub type SharedSeqBibliothek = Arc<Mutex<SeqBibliothek>>;

/// Der Bibliotheksordner im Workspace.
pub const BIBLIOTHEKS_ORDNER: &str = "sequenzen";

/// Namensschranke: dateiname-tauglich, kein Pfad-Tricksen.
fn sequenz_name_pruefen(name: &str) -> Result<(), String> {
    if name.is_empty() || name.chars().count() > 64 {
        return Err("Sequenz-Name leer oder laenger als 64 Zeichen".into());
    }
    if name.chars().any(|c| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) || name.contains("..")
    {
        return Err(format!("Sequenz-Name '{name}' ist kein sicherer Dateiname"));
    }
    Ok(())
}

/// Pflicht-Textfeld ('name', 'neu') — getrimmt, nicht leer.
fn sequenz_arg(args: &Value, feld: &str) -> Result<String, String> {
    args.get(feld)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Parameter '{feld}' fehlt"))
}

/// Der Dateipfad einer Sequenz — durch die Workspace-Schranke.
fn sequenz_pfad(
    ws: &crate::workspace::Workspace,
    name: &str,
) -> Result<std::path::PathBuf, String> {
    ws.resolve(&format!("{BIBLIOTHEKS_ORDNER}/{name}.seq.json"))
}

/// Die aktive Sequenz benennen (oder die Benennung loeschen).
fn sequenz_aktiv_setzen(bib: &SharedSeqBibliothek, name: Option<String>) -> Result<(), String> {
    let mut z = bib
        .lock()
        .map_err(|_| "Bibliotheks-Sperre vergiftet".to_string())?;
    z.aktiv = name;
    Ok(())
}

/// Atomar schreiben: tmp + rename, Elternordner werden angelegt.
fn sequenz_schreiben(
    ws: &crate::workspace::Workspace,
    name: &str,
    doc: &SeqDoc,
) -> Result<(), String> {
    let pfad = sequenz_pfad(ws, name)?;
    let text = serde_json::to_string_pretty(doc).map_err(|e| format!("serialisieren: {e}"))?;
    if let Some(dir) = pfad.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Ordner {}: {e}", dir.display()))?;
    }
    let tmp = pfad.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("schreiben {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &pfad).map_err(|e| format!("umbenennen -> {}: {e}", pfad.display()))?;
    Ok(())
}

fn lock_doc(d: &SharedSeqDoc) -> Result<MutexGuard<'_, SeqDoc>, String> {
    d.lock()
        .map_err(|_| "Sequenzer-Sperre vergiftet".to_string())
}

fn lock_world(w: &SharedWorld) -> Result<MutexGuard<'_, World>, String> {
    w.lock().map_err(|_| "ECS-Sperre vergiftet".to_string())
}

fn lock_stack(
    k: &SharedCommandStack<EditorState>,
) -> Result<MutexGuard<'_, CommandStack<EditorState>>, String> {
    k.lock()
        .map_err(|_| "Historien-Sperre vergiftet".to_string())
}

/// Zahl aus einem JSON-Wert-Pfad ziehen.
fn pfad_f64(v: &Value, pfad: &[&str]) -> Option<f64> {
    let mut cur = v;
    for p in pfad {
        cur = cur.get(*p)?;
    }
    cur.as_f64()
}

// ── Undo-Befehle ───────────────────────────────────────────────────────
// Strukturelle Editen snapshots das (kleine) Dokument — ehrlich und
// robust; Wiedergabe (seq.apply) erscheint hier bewusst nie.

/// Dokument von `vorher` auf `nachher` setzen (und zurueck).
pub struct SeqEditCommand {
    doc: SharedSeqDoc,
    vorher: Box<SeqDoc>,
    nachher: Box<SeqDoc>,
    beschreibung: String,
}

impl Command<EditorState> for SeqEditCommand {
    fn apply(&mut self, _t: &mut EditorState) -> Result<(), String> {
        *lock_doc(&self.doc)? = (*self.nachher).clone();
        Ok(())
    }
    fn undo(&mut self, _t: &mut EditorState) -> Result<(), String> {
        *lock_doc(&self.doc)? = (*self.vorher).clone();
        Ok(())
    }
    fn description(&self) -> &str {
        &self.beschreibung
    }
}

// ── Plugin und Werkzeuge ───────────────────────────────────────────────

/// Die selbstauskunftende Naht fuer dieses Plugin (ADR-0007).
pub fn seq_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-seq".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "seq.".into(),
        summary: "Sequencer: Spuren (Kamera, Eigenschaft, Anim, FX), \
                  CPU-Auswertung, Text-Rezeptur, Laufzeit-Player"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `seq.*`-Werkzeuge und das
/// Sequenzer-Panel ueber die Naht.
pub struct SeqPlugin {
    desc: PluginDescriptor,
    doc: SharedSeqDoc,
    world: SharedWorld,
    anim: SharedAnimDoc,
    vfx: SharedVfxDoc,
    audio_doc: SharedAudioDoc,
    audio_engine: SharedAudioEngine,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
    /// M15-1: Workspace (Dateiabahn) und die eine Bibliothekszelle;
    /// M15-3: dazu die eine Spieler-Zelle.
    workspace: Arc<crate::workspace::Workspace>,
    bibliothek: SharedSeqBibliothek,
    spieler: SharedCutscenePlayer,
    /// M15-6: derselbe Assistenten-Transport wie die Audio-KI —
    /// eine Provider-Zelle, kein zweiter Weg zum Modell.
    provider: crate::context::SharedAgentCfg,
    /// M15-Signal: die eine Kasse fuer ueberquerte Signal-Keys.
    signal_kasse: SharedSignalKasse,
}

impl SeqPlugin {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        doc: SharedSeqDoc,
        world: SharedWorld,
        anim: SharedAnimDoc,
        vfx: SharedVfxDoc,
        audio_doc: SharedAudioDoc,
        audio_engine: SharedAudioEngine,
        state: SharedEditorState,
        stack: SharedCommandStack<EditorState>,
        workspace: Arc<crate::workspace::Workspace>,
        bibliothek: SharedSeqBibliothek,
        spieler: SharedCutscenePlayer,
        provider: crate::context::SharedAgentCfg,
        signal_kasse: SharedSignalKasse,
    ) -> Self {
        Self {
            desc: seq_descriptor(),
            doc,
            world,
            anim,
            vfx,
            audio_doc,
            audio_engine,
            state,
            stack,
            workspace,
            bibliothek,
            spieler,
            provider,
            signal_kasse,
        }
    }
}

impl EnginePlugin for SeqPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_seq_tools(
            &mut seam,
            self.doc.clone(),
            self.world.clone(),
            self.anim.clone(),
            self.vfx.clone(),
            self.audio_doc.clone(),
            self.audio_engine.clone(),
            self.state.clone(),
            self.stack.clone(),
            self.workspace.clone(),
            self.bibliothek.clone(),
            self.spieler.clone(),
            self.provider.clone(),
            self.signal_kasse.clone(),
        );
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "seq".into(),
                title: "Sequencer".into(),
                capabilities: vec!["seq.get".into(), "seq.demo".into(), "seq.apply".into()],
                default_visible: true,
            },
        )
    }
}

/// Befehl ausfuehren und in die Historie eintragen.
fn execute(
    stack: &SharedCommandStack<EditorState>,
    state: &SharedEditorState,
    cmd: impl Command<EditorState> + 'static,
) -> Result<(), String> {
    let mut k = lock_stack(stack)?;
    let mut st = crate::lock(state)?;
    k.execute(Box::new(cmd), &mut st)
}

/// Strukturelles Edit: Vorher-Stand klonen, Aenderung auf dem
/// Nachbau anwenden, beide Stände als Historien-Befehl ausfuehren.
/// Die Dokument-Sperre ist langst frei, ehe Stapel und Ziel taken.
fn edit(
    doc: &SharedSeqDoc,
    state: &SharedEditorState,
    stack: &SharedCommandStack<EditorState>,
    beschreibung: &str,
    was: impl FnOnce(&mut SeqDoc) -> Result<Value, String>,
) -> Result<Value, String> {
    let vorher = lock_doc(doc)?.clone();
    let mut nachher = vorher.clone();
    let ergebnis = was(&mut nachher)?;
    execute(
        stack,
        state,
        SeqEditCommand {
            doc: doc.clone(),
            vorher: Box::new(vorher),
            nachher: Box::new(nachher),
            beschreibung: beschreibung.into(),
        },
    )?;
    Ok(ergebnis)
}

/// Demo-Rezeptur fuer Panel-Knopf und Tests.
const DEMO_REZEPT: &str = "\
spur fahrt camera
spur clip anim
spur klang audio
key fahrt 0.0 pos -4 2 6 yaw 0.6 pitch -0.15
key fahrt 2.0 pos 0 2 4 yaw 0.0 pitch -0.2
key fahrt 4.0 pos 4 2 6 yaw -0.6 pitch -0.15
key clip 0.0 zeit 0.0
key clip 4.0 zeit 2.0
key klang 0.0 ereignis tick aus
key klang 1.0 ereignis tick an
";

/// Die Regie-Anweisung ans Modell (M15-6): sie beschreibt exakt die
/// Rezeptur-Grammatik, die `SeqDoc::from_text` durchsetzt — was der
/// Parser nicht frisst, kommt als Fehler zurueck, nie als halbe Folge.
const REGIE_SYSTEM: &str = "\
Du bist der Schnitt-Assistent eines spielinternen Sequenzers. Antworte nur \
mit EINEM JSON-Objekt ohne jeden weiteren Text:
{\"titel\":\"...\",\"einstellungen\":[{\"zeit\":0.0,\"bild\":\"...\"}],\"rezept\":\"...\"}
Felder: 'titel' kurz; 'einstellungen' zwei bis sechs Shot-Notizen (Zeit in \
Sekunden, Bildbeschreibung in Deutsch); 'rezept' die Text-Rezeptur als ein \
String, Zeilen durch Zeilenumbrüche getrennt, in exakt dieser Grammatik:
  spur <name> camera [weich]        Kameraspur ('weich': Curve durch Keys)
  spur <name> anim                   Animations-Koppler
  spur <name> fx                     Effekt-Schalter
  spur <name> audio                  Audio-Schalter
  spur <name> signal                 Signal-Spur (Gameplay-Aktionen)
  key <name> <t> pos x y z [yaw a] [pitch b] [fov w] [blick x y z]   (camera; Winkel in Radiant; 'blick' zielt auf einen Punkt, 'fov' setzt den Öffnungswinkel)
  key <name> <t> zeit <t2>           (anim)
  key <name> <t> an|aus              (fx)
  key <name> <t> ereignis <n> an|aus (audio)
  key <name> <t> sende <n>           (signal; n = Signalname, z.B. tor_auf)
Regeln: ein bis drei Spuren, mindestens eine camera-Spur; höchstens zwölf \
Keys; Zeiten aufsteigend zwischen 0 und 20 Sekunden; sanfte Fahrten \
(Positionsänderungen unter 15 Einheiten, Drehungen unter 1 Radiant pro \
Schnitt). Property-Spuren ('spur <name> property entity=<id>') nur, wenn \
die Aufgabe eine Entity nennt. Nennt die Aufgabe Aktionen (ein Tor öffnen, \
eine Einheit erscheinen lassen, einen Dialog anbieten), setze sie als \
signal-Spur mit 'sende <name>'-Keys — der Name ist klein und \
unterstrichen.\
";

/// Haengt die Sequenzer-Werkzeuge an die Naht.
#[allow(clippy::too_many_arguments)]
pub fn register_seq_tools(
    seam: &mut Seam,
    doc: SharedSeqDoc,
    world: SharedWorld,
    anim: SharedAnimDoc,
    vfx: SharedVfxDoc,
    audio_doc: SharedAudioDoc,
    audio_engine: SharedAudioEngine,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
    workspace: Arc<crate::workspace::Workspace>,
    bibliothek: SharedSeqBibliothek,
    spieler: SharedCutscenePlayer,
    provider: crate::context::SharedAgentCfg,
    signal_kasse: SharedSignalKasse,
) {
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple("seq.get", "Spuren, Key-Zahlen und Dauer"),
            move |_| Ok(lock_doc(&d)?.summary()),
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "seq.track.add",
                "Spur anlegen: 'spur' (Name), 'art' (camera|property|anim|fx|audio|signal), 'entity' (bei property), 'weich' (bool, bei camera: Fahrt als Catmull-Rom-Kurve durch die Keys statt gerader Linienzuge)",
                json!({ "typ": "object", "felder": {
                    "spur": { "typ": "string" },
                    "art": { "typ": "string" },
                    "entity": { "typ": "integer" },
                    "weich": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("spur")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'spur' fehlt")?
                    .to_string();
                let art = args
                    .get("art")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'art' fehlt")?;
                let kind = TrackKind::parse(art)?;
                let entity = args.get("entity").and_then(|v| v.as_u64()).map(|v| v as u32);
                let weicher = args
                    .get("weich")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                    && matches!(kind, TrackKind::Camera);
                if kind == TrackKind::Property && entity.is_none() {
                    return Err("Eigenschafts-Spur braucht 'entity'".into());
                }
                let spur = name.clone();
                edit(&d, &st, &k, &format!("Spur '{name}' anlegen"), move |doc| {
                    if doc.tracks.iter().any(|t| t.name == spur) {
                        return Err(format!("Spur '{spur}' existiert schon"));
                    }
                    doc.tracks.push(Track {
                        name: spur.clone(),
                        kind,
                        entity,
                        keys: Vec::new(),
                        weicher,
                    });
                    Ok(json!({ "spur": spur, "spuren": doc.tracks.len() }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "seq.track.remove",
                "Spur mitsamt Keys entfernen",
                json!({ "typ": "object", "felder": { "spur": { "typ": "string" } } }),
            ),
            move |args| {
                let name = args
                    .get("spur")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'spur' fehlt")?
                    .to_string();
                edit(&d, &st, &k, &format!("Spur '{name}' entfernen"), |doc| {
                    let i = doc
                        .tracks
                        .iter()
                        .position(|t| t.name == name)
                        .ok_or_else(|| format!("Spur '{name}' existiert nicht"))?;
                    doc.tracks.remove(i);
                    Ok(json!({ "entfernt": name }))
                })
            },
        );
    }
    {
        let (d, st, k, ad) = (doc.clone(), state.clone(), stack.clone(), audio_doc.clone());
        seam.register(
            ToolSpec::new(
                "seq.key.set",
                "Key setzen oder ersetzen: 'spur', 't', 'wert' (Form je Spur-Art); statt 't' darf 'schlag' (Schlagzahl aufs Takt-Dokument) kommen, 'rastern' (true) hobelt die Zeit auf die Rasterstufe",
                json!({ "typ": "object", "felder": {
                    "spur": { "typ": "string" },
                    "t": { "typ": "number" },
                    "schlag": { "typ": "number" },
                    "rastern": { "typ": "boolean" },
                    "wert": {}
                } }),
            ),
            move |args| {
                let spur = args
                    .get("spur")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'spur' fehlt")?
                    .to_string();
                // Zwei Wege auf die Zeitachse: Sekunden ('t') oder
                // Schlagzahlen ('schlag') aufs Takt-Dokument. Der
                // schlag ueberstimmt das t; ohne beides keine Zeit.
                let tempo = {
                    let adoc = ad
                        .lock()
                        .map_err(|_| "Audio-Sperre vergiftet".to_string())?;
                    adoc.tempo
                };
                let gezaehlt = match args.get("schlag").and_then(|v| v.as_f64()) {
                    Some(schlag) if schlag.is_finite() => {
                        re_audio::noten::schlag_zu_zeit(schlag as f32, tempo.bpm) as f64
                    }
                    _ => args
                        .get("t")
                        .and_then(|v| v.as_f64())
                        .filter(|v| v.is_finite() && *v >= 0.0)
                        .ok_or("'t' (oder 'schlag') muss eine Zahl >= 0 sein")?,
                };
                // Hobeln auf die Rasterstufe, wenn das Raster verlangt wird.
                let t = if args
                    .get("rastern")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                {
                    re_audio::noten::zeit_auf_stufe(gezaehlt as f32, tempo.bpm, tempo.stufen)
                        as f64
                } else {
                    gezaehlt
                };
                let wert = args
                    .get("wert")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .ok_or("Parameter 'wert' fehlt")?;
                let art = { lock_doc(&d)?.track(&spur)?.kind };
                pruefe_form(art, &wert)?;
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Key {t} auf Spur '{spur}'"),
                    move |doc| {
                        doc.track_mut(&spur)?.set_key(t, wert.clone());
                        Ok(json!({ "spur": spur, "t": t }))
                    },
                )
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "seq.key.remove",
                "Key am Zeitstempel entfernen",
                json!({ "typ": "object", "felder": {
                    "spur": { "typ": "string" }, "t": { "typ": "number" }
                } }),
            ),
            move |args| {
                let spur = args
                    .get("spur")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'spur' fehlt")?
                    .to_string();
                let t = args
                    .get("t")
                    .and_then(|v| v.as_f64())
                    .ok_or("Parameter 't' fehlt")?;
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Key {t} von Spur '{spur}'"),
                    move |doc| {
                        if !doc.track_mut(&spur)?.remove_key(t) {
                            return Err(format!("Kein Key bei t={t} auf Spur '{spur}'"));
                        }
                        Ok(json!({ "spur": spur, "entfernt_bei": t }))
                    },
                )
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::new(
                "seq.sample",
                "Interpolierten Wert einer Spur zur Zeit 't' lesen",
                json!({ "typ": "object", "felder": {
                    "spur": { "typ": "string" }, "t": { "typ": "number" }
                } }),
            ),
            move |args| {
                let spur = args
                    .get("spur")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'spur' fehlt")?;
                let t = args
                    .get("t")
                    .and_then(|v| v.as_f64())
                    .ok_or("Parameter 't' fehlt")?;
                let wert = lock_doc(&d)?.sample(spur, t)?;
                Ok(json!({ "spur": spur, "t": t, "wert": wert }))
            },
        );
    }
    {
        let (d, w, a, v, st, ad, ae, ks) = (
            doc.clone(),
            world.clone(),
            anim.clone(),
            vfx.clone(),
            state.clone(),
            audio_doc.clone(),
            audio_engine.clone(),
            signal_kasse.clone(),
        );
        seam.register(
            ToolSpec::new(
                "seq.apply",
                "Folge zur Zeit 't' anwenden: Kamera, Anim-Koppler, Eigenschaften, Effekt- und Audio-Schalter (Wiedergabe, kein Historien-Eintrag); Signal-Keys feuern hier nicht — Scrub ist Niveau, Signale sind Kanten (nur cutscene.tick fuellt die Kasse)",
                json!({ "typ": "object", "felder": { "t": { "typ": "number" } } }),
            ),
            move |args| {
                let t = args
                    .get("t")
                    .and_then(|v| v.as_f64())
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .ok_or("'t' muss eine Zahl >= 0 sein")?;
                folge_anwenden(&d, &w, &a, &v, &st, &ad, &ae, &ks, t, &[])
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "seq.from_text",
                "Dokument aus einer Text-Rezeptur ersetzen ('spur …'/'key …'-Zeilen, # Kommentare)",
                json!({ "typ": "object", "felder": { "text": { "typ": "string" } } }),
            ),
            move |args| {
                let text = args
                    .get("text")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'text' fehlt")?;
                let neuer = SeqDoc::from_text(text)?;
                let summary = neuer.summary();
                edit(&d, &st, &k, "Rezeptur uebernehmen", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                Ok(summary)
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple(
                "seq.demo",
                "Beispiel-Kamerafahrt als Rezeptur einsetzen (Demo-Knopf)",
            ),
            move |_| {
                let neuer = SeqDoc::from_text(DEMO_REZEPT)?;
                let summary = neuer.summary();
                edit(&d, &st, &k, "Demo-Sequenz einsetzen", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                Ok(summary)
            },
        );
    }

    // ── M15-6: Text → Cutscene — der Assistent führt Regie ──────────
    {
        let (d, st, k, p) = (doc.clone(), state.clone(), stack.clone(), provider.clone());
        seam.register(
            ToolSpec::new(
                "seq.ai.direct",
                "Aus einem Satz wird eine Folge: der Assistent schreibt Storyboard und Rezeptur, diese Tür prüft und setzt sie als aktives Dokument (undo-sicher wie seq.from_text); optional 'vorgabe' als Zusatz-Anweisung",
                json!({ "typ": "object", "felder": {
                    "text": { "typ": "string" },
                    "vorgabe": { "typ": "string" }
                } }),
            ),
            move |args| {
                let text = args
                    .get("text")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'text' fehlt")?
                    .trim();
                if text.is_empty() {
                    return Err("'text' ist leer — ein Satz fehlt".into());
                }
                let user = match args.get("vorgabe").and_then(|v| v.as_str()) {
                    Some(z) if !z.trim().is_empty() => format!("{text}\nZusatz: {}", z.trim()),
                    _ => text.to_string(),
                };
                let antwort = crate::audio::ki_sprechen(&p, REGIE_SYSTEM, &user)?;
                let objekt = antwort
                    .as_object()
                    .ok_or("die Modell-Antwort ist kein JSON-Objekt")?;
                let rezept = objekt
                    .get("rezept")
                    .and_then(|v| v.as_str())
                    .ok_or("Antwort-Feld 'rezept' fehlt")?;
                if rezept.len() > 32_000 {
                    return Err("die Rezeptur ist zu lang (ueber 32 KB)".into());
                }
                // Erst prüfen, dann anfassen: eine halbe Folge gibt es
                // nicht — der Parser entscheidet, ob etwas eingesetzt wird.
                let neuer = SeqDoc::from_text(rezept)?;
                if neuer.tracks.is_empty() {
                    return Err("der Vorschlag traegt keine Spuren".into());
                }
                let mut bericht = neuer.summary();
                bericht["titel"] = objekt
                    .get("titel")
                    .cloned()
                    .unwrap_or(json!("Assistenten-Folge"));
                bericht["einstellungen"] = objekt
                    .get("einstellungen")
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                bericht["quelle"] = json!("assistent");
                edit(&d, &st, &k, "Assistenten-Folge einsetzen", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                Ok(bericht)
            },
        );
    }

    // ── M15-1: die Bibliotheks-Tueren — Maus und Agentin, ein Weg ───
    {
        let (ws, bib) = (workspace.clone(), bibliothek.clone());
        seam.register(
            ToolSpec::simple(
                "seq.lib.list",
                "Die Sequenz-Bibliothek melden: alle sequenzen/*.seq.json mit Spur- und Dauernoten (kaputte Dateien ehrlich als Fehler), dazu die aktive Sequenz",
            ),
            move |_| {
                let ordner = ws.root().join(BIBLIOTHEKS_ORDNER);
                let mut eintraege = Vec::new();
                if let Ok(dir) = std::fs::read_dir(&ordner) {
                    let mut namen: Vec<String> = dir
                        .flatten()
                        .filter_map(|e| e.file_name().to_str().map(str::to_string))
                        .filter(|n| n.ends_with(".seq.json"))
                        .map(|n| n.trim_end_matches(".seq.json").to_string())
                        .collect();
                    namen.sort();
                    for name in namen {
                        let text =
                            std::fs::read_to_string(ordner.join(format!("{name}.seq.json")))
                                .unwrap_or_default();
                        match serde_json::from_str::<SeqDoc>(&text) {
                            Ok(doc) => eintraege.push(json!({
                                "name": name,
                                "spuren": doc.tracks.len(),
                                "dauer": doc.dauer(),
                            })),
                            Err(e) => {
                                eintraege.push(json!({ "name": name, "fehler": e.to_string() }))
                            }
                        }
                    }
                }
                let aktiv = bib
                    .lock()
                    .map_err(|_| "Bibliotheks-Sperre vergiftet".to_string())?
                    .aktiv
                    .clone();
                Ok(json!({ "sequenzen": eintraege, "aktiv": aktiv }))
            },
        );
    }
    {
        let (ws, bib, d, st, k) = (
            workspace.clone(),
            bibliothek.clone(),
            doc.clone(),
            state.clone(),
            stack.clone(),
        );
        seam.register(
            ToolSpec::new(
                "seq.lib.new",
                "Eine leere Sequenz anlegen und als aktive einsetzen: 'name' — der Editor-Stand wird ersetzt (undo-sicher); die Datei schreibt erst seq.lib.save",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = sequenz_arg(&args, "name")?;
                sequenz_name_pruefen(&name)?;
                if sequenz_pfad(&ws, &name)?.exists() {
                    return Err(format!("Sequenz '{name}' existiert schon"));
                }
                let meldung = edit(
                    &d,
                    &st,
                    &k,
                    &format!("Sequenz '{name}' angelegt"),
                    move |doc| {
                        *doc = SeqDoc::default();
                        Ok(json!({ "name": name, "spuren": 0 }))
                    },
                )?;
                sequenz_aktiv_setzen(&bib, Some(meldung["name"].as_str().unwrap_or_default().into()))?;
                Ok(meldung)
            },
        );
    }
    {
        let (ws, bib, d, st, k) = (
            workspace.clone(),
            bibliothek.clone(),
            doc.clone(),
            state.clone(),
            stack.clone(),
        );
        seam.register(
            ToolSpec::new(
                "seq.lib.open",
                "Eine Sequenz aus der Bibliothek in den Editor holen (undo-sicher): 'name' — kaputte Dateien scheitern ehrlich, ohne den Stand anzufassen",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = sequenz_arg(&args, "name")?;
                sequenz_name_pruefen(&name)?;
                let neuer: SeqDoc = sequenz_einlesen(&ws, &name)?;
                let meldung = edit(
                    &d,
                    &st,
                    &k,
                    &format!("Sequenz '{name}' geoeffnet"),
                    move |doc| {
                        *doc = neuer.clone();
                        Ok(json!({
                            "name": name,
                            "spuren": doc.tracks.len(),
                            "dauer": doc.dauer(),
                        }))
                    },
                )?;
                sequenz_aktiv_setzen(&bib, Some(meldung["name"].as_str().unwrap_or_default().into()))?;
                Ok(meldung)
            },
        );
    }
    {
        let (ws, bib, d) = (workspace.clone(), bibliothek.clone(), doc.clone());
        seam.register(
            ToolSpec::new(
                "seq.lib.save",
                "Die aktive Sequenz als sequenzen/<name>.seq.json in den Workspace schreiben (atomar): 'name' — Standard ist die aktive Sequenz",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = match args.get("name").and_then(|v| v.as_str()) {
                    Some(n) if !n.trim().is_empty() => n.trim().to_string(),
                    _ => bib
                        .lock()
                        .map_err(|_| "Bibliotheks-Sperre vergiftet".to_string())?
                        .aktiv
                        .clone()
                        .ok_or("keine aktive Sequenz — 'name' angeben")?,
                };
                sequenz_name_pruefen(&name)?;
                let stand = lock_doc(&d)?.clone();
                sequenz_schreiben(&ws, &name, &stand)?;
                sequenz_aktiv_setzen(&bib, Some(name.clone()))?;
                Ok(json!({
                    "ok": true,
                    "name": name,
                    "pfad": format!("{BIBLIOTHEKS_ORDNER}/{name}.seq.json"),
                }))
            },
        );
    }
    {
        let (ws, bib) = (workspace.clone(), bibliothek.clone());
        seam.register(
            ToolSpec::new(
                "seq.lib.rename",
                "Eine Sequenz umbenennen: 'name', 'neu' — folgt die aktive Sequenz mit, bleibt sie aktiv",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "neu": { "typ": "string" }
                } }),
            ),
            move |args| {
                let alt = sequenz_arg(&args, "name")?;
                let neu = sequenz_arg(&args, "neu")?;
                sequenz_name_pruefen(&alt)?;
                sequenz_name_pruefen(&neu)?;
                if alt == neu {
                    return Err("neuer Name wie alter Name".into());
                }
                let alt_pfad = sequenz_pfad(&ws, &alt)?;
                let neu_pfad = sequenz_pfad(&ws, &neu)?;
                if !alt_pfad.exists() {
                    return Err(format!("Sequenz '{alt}' existiert nicht"));
                }
                if neu_pfad.exists() {
                    return Err(format!("Sequenz '{neu}' existiert schon"));
                }
                std::fs::rename(&alt_pfad, &neu_pfad)
                    .map_err(|e| format!("umbenennen: {e}"))?;
                let mut z = bib
                    .lock()
                    .map_err(|_| "Bibliotheks-Sperre vergiftet".to_string())?;
                if z.aktiv.as_deref() == Some(alt.as_str()) {
                    z.aktiv = Some(neu.clone());
                }
                Ok(json!({ "name": neu, "war_aktiv": z.aktiv.as_deref() == Some(neu.as_str()) }))
            },
        );
    }
    {
        let ws = workspace.clone();
        seam.register(
            ToolSpec::new(
                "seq.lib.duplicate",
                "Eine Sequenz kopieren: 'name', 'neu' — die aktive Sequenz bleibt, wo sie war",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "neu": { "typ": "string" }
                } }),
            ),
            move |args| {
                let quel = sequenz_arg(&args, "name")?;
                let neu = sequenz_arg(&args, "neu")?;
                sequenz_name_pruefen(&quel)?;
                sequenz_name_pruefen(&neu)?;
                if quel == neu {
                    return Err("Ziel wie Quelle".into());
                }
                let quell_pfad = sequenz_pfad(&ws, &quel)?;
                let ziel_pfad = sequenz_pfad(&ws, &neu)?;
                if !quell_pfad.exists() {
                    return Err(format!("Sequenz '{quel}' existiert nicht"));
                }
                if ziel_pfad.exists() {
                    return Err(format!("Sequenz '{neu}' existiert schon"));
                }
                let text =
                    std::fs::read_to_string(&quell_pfad).map_err(|e| format!("lesen: {e}"))?;
                if let Some(dir) = ziel_pfad.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| format!("Ordner: {e}"))?;
                }
                std::fs::write(&ziel_pfad, text).map_err(|e| format!("schreiben: {e}"))?;
                Ok(json!({ "name": neu, "von": quel }))
            },
        );
    }
    {
        let (ws, bib) = (workspace.clone(), bibliothek.clone());
        seam.register(
            ToolSpec::new(
                "seq.lib.delete",
                "Eine Sequenz aus der Bibliothek loeschen: 'name' — das Editor-Dokument bleibt unveraendert liegen; war die Geloeschte aktiv, ist keine mehr aktiv",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = sequenz_arg(&args, "name")?;
                sequenz_name_pruefen(&name)?;
                let pfad = sequenz_pfad(&ws, &name)?;
                if !pfad.exists() {
                    return Err(format!("Sequenz '{name}' existiert nicht"));
                }
                std::fs::remove_file(&pfad).map_err(|e| format!("loeschen: {e}"))?;
                let mut z = bib
                    .lock()
                    .map_err(|_| "Bibliotheks-Sperre vergiftet".to_string())?;
                let war_aktiv = z.aktiv.as_deref() == Some(name.as_str());
                if war_aktiv {
                    z.aktiv = None;
                }
                Ok(json!({
                    "geloescht": name,
                    "war_aktiv": war_aktiv,
                    "editor_dokument": "unveraendert",
                }))
            },
        );
    }

    // ── M15-3: Laufzeit-Spieler — die eigene Uhr der Folge ──────────
    {
        let (ws, bib, d, st, k, sp) = (
            workspace.clone(),
            bibliothek.clone(),
            doc.clone(),
            state.clone(),
            stack.clone(),
            spieler.clone(),
        );
        let (w, a, v, ad, ae, ks) = (
            world.clone(),
            anim.clone(),
            vfx.clone(),
            audio_doc.clone(),
            audio_engine.clone(),
            signal_kasse.clone(),
        );
        seam.register(
            ToolSpec::new(
                "cutscene.play",
                "Eine Folge auf des Spielers eigener Uhr starten: 'sequenz' (Standard: der Editor-Stand), 'von' (Standard 0), 'schleife', 'bis' (Ende der Abspiel-Range, Standard Folgenende — mit 'schleife' schleift der Player die Range, nicht die ganze Folge), 'ui' (Flächen verbergen), 'blende' (Sekunden Kamera-Übernahme; bei Start bei Null immer, beim Sprung in die Folge nur mit 'schwebe': true). Gewirkt wird wie durch seq.apply — ein Kernel, kein Historien-Eintrag",
                json!({ "typ": "object", "felder": {
                    "sequenz": { "typ": "string" },
                    "von": { "typ": "number" },
                    "schleife": { "typ": "boolean" },
                    "bis": { "typ": "number" },
                    "ui": { "typ": "boolean" },
                    "blende": { "typ": "number" },
                    "schwebe": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                if let Some(name) = args
                    .get("sequenz")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let name = name.to_string();
                    sequenz_name_pruefen(&name)?;
                    let neuer = sequenz_einlesen(&ws, &name)?;
                    if neuer.dauer() <= 0.0 {
                        return Err(format!(
                            "sequenz '{name}' hat keine Keys — nichts abzuspielen"
                        ));
                    }
                    let geoeffnet = edit(
                        &d,
                        &st,
                        &k,
                        &format!("Sequenz '{name}' für Wiedergabe geöffnet"),
                        move |doc| {
                            *doc = neuer.clone();
                            Ok(json!({ "name": name }))
                        },
                    )?;
                    let gemerkt = geoeffnet["name"].as_str().unwrap_or_default().to_string();
                    sequenz_aktiv_setzen(&bib, Some(gemerkt))?;
                }
                let dauer = {
                    let doc = lock_doc(&d)?;
                    doc.dauer()
                };
                if dauer <= 0.0 {
                    return Err("die Folge hat keine Keys — nichts abzuspielen".into());
                }
                let von = match args.get("von") {
                    Some(v) => v
                        .as_f64()
                        .filter(|t| t.is_finite() && *t >= 0.0)
                        .ok_or("'von' muss eine Zahl >= 0 sein")?,
                    None => 0.0,
                };
                let von = von.min(dauer);
                let schleife = args
                    .get("schleife")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let ui = args.get("ui").and_then(|v| v.as_bool()).unwrap_or(false);
                let blende = args
                    .get("blende")
                    .and_then(|v| v.as_f64())
                    .filter(|b| b.is_finite() && *b >= 0.0)
                    .unwrap_or(BLENDE_DEFAULT)
                    .min(2.0);
                // Signatur-Kiste: Abspiel-Range ['von', 'bis'] — ohne
                // 'bis' bis zum Folgenende, wie immer.
                let bis = match args.get("bis") {
                    Some(v) => {
                        let b = v
                            .as_f64()
                            .filter(|b| b.is_finite() && *b > 0.0)
                            .ok_or("'bis' muss eine Zahl > 0 sein")?;
                        let b = b.min(dauer);
                        if b <= von {
                            return Err(format!(
                                "'bis' ({b}) muss hinter 'von' ({von}) liegen"
                            ));
                        }
                        Some(b)
                    }
                    None => None,
                };
                let schwebe = args.get("schwebe").and_then(|v| v.as_bool()).unwrap_or(false);
                let hat_kamera = {
                    let doc = lock_doc(&d)?;
                    doc.tracks.iter().any(|t| matches!(t.kind, TrackKind::Camera))
                };
                // Für die Blende gilt die Kamera vor der Übernahme als
                // Startpunkt — beim Start bei Null immer; ein Sprung in
                // die Folge ist Absicht und wird nur mit 'schwebe'
                // verkleistert (Blendenzone, Signature-Kiste).
                let vorher = if hat_kamera
                    && blende > 0.0
                    && (von == 0.0 || schwebe)
                {
                    let s = crate::lock(&st)?;
                    Some((s.camera.position.to_array(), s.camera.yaw, s.camera.pitch))
                } else {
                    None
                };
                {
                    let mut p = spieler_lock(&sp)?;
                    // M15-Signal: frische Wiedergabe, frische Kasse —
                    // Signale der letzten Fahrt sollen nicht in die
                    // naechste hinueberlaufen.
                    ks.lock().map_err(|_| "Signal-Kasse-Sperre vergiftet".to_string())?.clear();
                    p.laufend = true;
                    p.zeit = von;
                    p.dauer = dauer;
                    p.schleife = schleife;
                    p.schleife_von = von;
                    p.schleife_bis = bis;
                    p.ui_versteckt = ui;
                    p.kamera_pfad = hat_kamera;
                    p.blende = blende;
                    p.verstrichen = 0.0;
                    p.vorher_kamera = vorher;
                    p.meldung = None;
                }
                let wirkung = folge_anwenden(&d, &w, &a, &v, &st, &ad, &ae, &ks, von, &[])?;
                Ok(json!({
                    "laeuft": true,
                    "zeit": von,
                    "dauer": dauer,
                    "schleife": schleife,
                    "range": [von, bis.unwrap_or(dauer)],
                    "kamera_pfad": hat_kamera,
                    "ui_versteckt": ui,
                    "blende": if vorher.is_some() { blende } else { 0.0 },
                    "spuren": wirkung["spuren"].as_array().map(|s| s.len()).unwrap_or(0),
                }))
            },
        );
    }
    {
        let sp = spieler.clone();
        seam.register(
            ToolSpec::simple(
                "cutscene.stop",
                "Den Spieler sofort halten: die Kamera behält die zuletzt gespielte Stellung (kein Zurückschnappen), Tastatur, Maus und UI-Anspruch gibt er frei",
            ),
            move |_| {
                let mut p = spieler_lock(&sp)?;
                let war = p.laufend;
                p.laufend = false;
                p.vorher_kamera = None;
                if war {
                    p.meldung = Some("gestoppt".to_string());
                }
                Ok(json!({ "gestoppt": war, "zeit": p.zeit }))
            },
        );
    }
    {
        let (d, st, w, a, v, ad, ae, sp, ks) = (
            doc.clone(),
            state.clone(),
            world.clone(),
            anim.clone(),
            vfx.clone(),
            audio_doc.clone(),
            audio_engine.clone(),
            spieler.clone(),
            signal_kasse.clone(),
        );
        seam.register(
            ToolSpec::simple(
                "cutscene.skip",
                "Zur Endstellung der Folge springen und anhalten: letzte Pose wirkt, Effekt- und Audio-Schalter fallen wie im letzten Takt",
            ),
            move |_| {
                let dauer = {
                    let p = spieler_lock(&sp)?;
                    if !p.laufend {
                        return Err("der Player läuft nicht — überspringen gibt es nicht".into());
                    }
                    // Eine Range endigt an ihrem 'bis' — skip springt
                    // dahin, nicht ans nackte Folgenende.
                    p.schleife_bis.unwrap_or(p.dauer)
                };
                let wirkung = folge_anwenden(&d, &w, &a, &v, &st, &ad, &ae, &ks, dauer, &[])?;
                {
                    let mut p = spieler_lock(&sp)?;
                    p.laufend = false;
                    p.zeit = dauer;
                    p.vorher_kamera = None;
                    p.meldung = Some("übersprungen".to_string());
                }
                Ok(json!({
                    "uebersprungen": true,
                    "zeit": dauer,
                    "spuren": wirkung["spuren"].as_array().map(|s| s.len()).unwrap_or(0),
                }))
            },
        );
    }
    {
        let (d, st, w, a, v, ad, ae, sp, ks) = (
            doc.clone(),
            state.clone(),
            world.clone(),
            anim.clone(),
            vfx.clone(),
            audio_doc.clone(),
            audio_engine.clone(),
            spieler.clone(),
            signal_kasse.clone(),
        );
        seam.register(
            ToolSpec::new(
                "cutscene.tick",
                "Des Spielers Uhr um 'dt' Sekunden vorrücken und die Folge wirken lassen — jeder Effekt-, Audio- und Signal-Key, den der Playhead in diesem Takt überquert, feuert genau einmal (cues; Signal-Keys füllen die Signal-Kasse für signal.poll); ohne Wiedergabe ein sauberer Nichtstuer",
                json!({ "typ": "object", "felder": { "dt": { "typ": "number" } } }),
            ),
            move |args| {
                let dt = args
                    .get("dt")
                    .and_then(|v| v.as_f64())
                    .filter(|d| d.is_finite() && *d >= 0.0)
                    .ok_or("'dt' muss eine Zahl >= 0 sein")?
                    .min(30.0);
                let stand = {
                    let p = spieler_lock(&sp)?;
                    (
                        p.laufend,
                        p.zeit,
                        p.dauer,
                        p.schleife,
                        p.blende,
                        p.verstrichen,
                        p.vorher_kamera,
                        p.schleife_von,
                        p.schleife_bis,
                    )
                };
                if !stand.0 {
                    return Ok(json!({ "laeuft": false }));
                }
                // Abspiel-Range: ['von', 'bis'] — ohne Satz die ganze
                // Folge (Signature-Kiste: Schleifen-Bereiche).
                let anfang = stand.7;
                let ende = stand.8.unwrap_or(stand.2);
                let verstrichen = stand.5 + dt;
                let mut zeit = stand.1 + dt;
                let durchgelaufen = !stand.3 && zeit >= ende;
                let umlauf = stand.3 && zeit >= ende;
                if durchgelaufen {
                    zeit = ende;
                } else if umlauf {
                    zeit = anfang + (zeit - anfang) % (ende - anfang);
                }
                // M15-4: das Fenster, das dieser Takt ueberquert —
                // die Schleife feuert am Umlauf Schwanz und Kopf.
                let fenster: Vec<(f64, f64)> = if umlauf {
                    vec![(stand.1, ende), (anfang, zeit)]
                } else {
                    vec![(stand.1, zeit)]
                };
                let wirkung = folge_anwenden(&d, &w, &a, &v, &st, &ad, &ae, &ks, zeit, &fenster)?;
                // Kamera-Blende: zwischen der Kamera vor der Übernahme
                // und der gesampelten — nur in der Übernahmephase, danach
                // herrscht die Spur allein.
                if let Some((pos, yaw, pitch)) = stand.6 {
                    if stand.4 > 0.0 && verstrichen < stand.4 {
                        let anteil = (verstrichen / stand.4).clamp(0.0, 1.0) as f32;
                        let soll = {
                            let s = crate::lock(&st)?;
                            (s.camera.position, s.camera.yaw, s.camera.pitch)
                        };
                        let mut s = crate::lock(&st)?;
                        s.camera.position = glam::Vec3::new(
                            pos[0] + (soll.0.x - pos[0]) * anteil,
                            pos[1] + (soll.0.y - pos[1]) * anteil,
                            pos[2] + (soll.0.z - pos[2]) * anteil,
                        );
                        s.camera.yaw = yaw + (soll.1 - yaw) * anteil;
                        s.camera.pitch = pitch + (soll.2 - pitch) * anteil;
                        drop(s);
                    }
                }
                {
                    let mut p = spieler_lock(&sp)?;
                    p.zeit = zeit;
                    p.verstrichen = verstrichen;
                    if durchgelaufen {
                        p.laufend = false;
                        p.vorher_kamera = None;
                        p.meldung = Some("durchgelaufen".to_string());
                    }
                }
                let cues = wirkung["spuren"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter(|e| e["takt"].as_bool().unwrap_or(false))
                            .count()
                    })
                    .unwrap_or(0);
                Ok(json!({
                    "laeuft": !durchgelaufen,
                    "zeit": zeit,
                    "fertig": durchgelaufen,
                    "cues": cues,
                    "spuren": wirkung["spuren"].as_array().map(|s| s.len()).unwrap_or(0),
                }))
            },
        );
    }
    {
        let (bib, sp) = (bibliothek.clone(), spieler.clone());
        seam.register(
            ToolSpec::simple(
                "cutscene.status",
                "Den Spieler melden: Uhr, Dauer, Schleife, Kamera-Spur, UI- und Eingabe-Anspruch, aktive Folge und letzte Meldung",
            ),
            move |_| {
                let p = spieler_lock(&sp)?;
                let sequenz = bib
                    .lock()
                    .map_err(|_| "Bibliotheks-Sperre vergiftet".to_string())?
                    .aktiv
                    .clone();
                Ok(json!({
                    "laeuft": p.laufend,
                    "zeit": p.zeit,
                    "dauer": p.dauer,
                    "schleife": p.schleife,
                    "range": [p.schleife_von, p.schleife_bis.unwrap_or(p.dauer)],
                    "kamera_pfad": p.kamera_pfad,
                    "ui_versteckt": p.laufend && p.ui_versteckt,
                    "eingabe_gesperrt": p.laufend && p.kamera_pfad,
                    "sequenz": sequenz,
                    "meldung": p.meldung,
                }))
            },
        );
    }

    // ── M15-Signal: die Signal-Kasse — Gameplay holt ab ──────────────
    {
        let ks = signal_kasse.clone();
        seam.register(
            ToolSpec::simple(
                "signal.poll",
                "Signale aus der Kasse: alles, was ueberquerte Signal-Keys der Wiedergabe bisher eingetragen haben, melden UND die Kasse leeren — der Abholpunkt fuer Gameplay (Einheit spawnen, Dialog anbieten, Level-Ereignis zinden); jedes Signal genau einmal",
            ),
            move |_| {
                let mut kasse = ks
                    .lock()
                    .map_err(|_| "Signal-Kasse-Sperre vergiftet".to_string())?;
                let eintraege = std::mem::take(&mut *kasse);
                Ok(json!({ "anzahl": eintraege.len(), "signale": eintraege }))
            },
        );
    }
    {
        let ks = signal_kasse.clone();
        seam.register(
            ToolSpec::simple(
                "signal.peek",
                "Die Kasse zaehlen und melden, ohne sie zu leeren (berichtsloser Blick fuer Oberflaechen)",
            ),
            move |_| {
                let kasse = ks
                    .lock()
                    .map_err(|_| "Signal-Kasse-Sperre vergiftet".to_string())?;
                Ok(json!({ "anzahl": kasse.len(), "signale": *kasse }))
            },
        );
    }

    // ── M15-7: Frame-Backen — der deterministische Weg Bild für Bild ──
    {
        let d = doc.clone();
        let ws = workspace.clone();
        seam.register(
            ToolSpec::new(
                "seq.bake",
                "Die aktive Folge Bild für Bild in den Workspace backen ('aus' Ordner, optional 'fps', 'breite', 'hoehe', 'passes', 'kerne', 'film') — CPU-Referenzkern, deterministisch: gleicher Dokument, gleiche Frames auf jeder Maschine; 'kerne' verteilt die Bilder auf die Backfarm (1..64, default Maschinenkerne) — bytegleich zum Einzelpfad; 'film' (true oder Dateiname) schneidet außer den Bildern einen unkomprimierten AVI-Streifen aus denselben Rohbildern — bitgleich bei jedem Lauf; die camera-Spur treibt den Pfadtracer, bildlose Spuren meldet der Bericht ehrlich",
                json!({ "typ": "object", "felder": {
                    "aus": { "typ": "string" },
                    "fps": { "typ": "number" },
                    "breite": { "typ": "number" },
                    "hoehe": { "typ": "number" },
                    "passes": { "typ": "number" },
                    "kerne": { "typ": "number" },
                    "film": {}
                } }),
            ),
            move |args| {
                let cfg = crate::bake::BakeCfg::aus_args(&args)?;
                let kerne = crate::bake::farm_kerne(&args)?;
                let rel = args
                    .get("aus")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("baken/aktive")
                    .to_string();
                let pfad = ws.resolve(&rel)?;
                let film = match args.get("film") {
                    None | Some(Value::Null) => None,
                    Some(Value::Bool(true)) => Some("film.avi".to_string()),
                    Some(Value::Bool(false)) => None,
                    Some(v) => Some(
                        v.as_str()
                            .filter(|s| !s.trim().is_empty())
                            .ok_or("'film' braucht true oder einen Dateinamen")?
                            .to_string(),
                    ),
                };
                let doc = lock_doc(&d)?;
                crate::bake::frames_und_streifen(
                    &doc,
                    &cfg,
                    &pfad,
                    Some(kerne),
                    film.as_deref(),
                )
            },
        );
    }
}

/// Formpruefung eines von aussen gesetzten Werts (Spur-Art genuegend).
fn pruefe_form(art: TrackKind, wert: &Value) -> Result<(), String> {
    match art {
        TrackKind::Camera => {
            if arr3(wert, "position").is_none() {
                return Err("camera-Wert braucht 'position' [x,y,z]".into());
            }
            Ok(())
        }
        TrackKind::Property => {
            if arr3(wert, "translation").is_none() {
                return Err("property-Wert braucht 'translation' [x,y,z]".into());
            }
            Ok(())
        }
        TrackKind::Anim => {
            if pfad_f64(wert, &["zeit"]).is_none() {
                return Err("anim-Wert braucht 'zeit'".into());
            }
            Ok(())
        }
        TrackKind::Fx => {
            if wert.get("an").and_then(|v| v.as_bool()).is_none() {
                return Err("fx-Wert braucht 'an' (true/false)".into());
            }
            Ok(())
        }
        TrackKind::Audio => {
            if wert
                .get("event")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .is_empty()
            {
                return Err("audio-Wert braucht 'event' (Name)".into());
            }
            if wert.get("an").and_then(|v| v.as_bool()).is_none() {
                return Err("audio-Wert braucht 'an' (true/false)".into());
            }
            Ok(())
        }
        TrackKind::Signal => {
            if wert
                .get("signal")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .is_empty()
            {
                return Err("signal-Wert braucht 'signal' (Name)".into());
            }
            Ok(())
        }
    }
}

/// Drei-Zahlen-Feld lesen.
fn arr3(v: &Value, feld: &str) -> Option<[f32; 3]> {
    let a = v.get(feld)?.as_array()?;
    if a.len() != 3 {
        return None;
    }
    let mut out = [0.0f32; 3];
    for (slot, x) in out.iter_mut().zip(a) {
        *slot = x.as_f64()? as f32;
    }
    Some(out)
}

/// Bool-Wert eines Effekt-Keys lesen.
fn bool_wert(v: &Value) -> bool {
    v.get("an").and_then(|x| x.as_bool()).unwrap_or(false)
}

/// Vorgemerkte Wirkung aus dem Dokument (Sperre frei, ehe sie wirkt).
enum Plan {
    Camera(Value),
    Eigenschaft {
        entity: u32,
        wert: Value,
    },
    Anim(Value),
    Effekt(bool),
    Audio {
        event: String,
        an: bool,
    },
    Signal {
        spur: String,
        name: String,
        daten: Value,
    },
}

/// Gemeinsamer Kernel: das Dokument zur Zeit `t` anwenden — `seq.apply`
/// benutzt ihn beim Scrub, `cutscene.tick` bei der laufenden Folge.
/// Ein Code, nie ein zweiter Weg (Wiedergabe, kein Historien-Eintrag).
#[allow(clippy::too_many_arguments)] // die ganze Hand gemeinsamer Zellen
fn folge_anwenden(
    d: &SharedSeqDoc,
    w: &SharedWorld,
    a: &SharedAnimDoc,
    v: &SharedVfxDoc,
    st: &SharedEditorState,
    ad: &SharedAudioDoc,
    ae: &SharedAudioEngine,
    // M15-Signal: ueberquerte Signal-Keys legen ihre Nachricht in
    // die eine Kasse — Gameplay holt ueber signal.poll ab.
    ks: &SharedSignalKasse,
    t: f64,
    // M15-4: ueberquerte Zeitfenster des Player-Takts — leer heißt
    // Niveau (Scrub, Play-Rahmen, Skip), sonst feuert jeder
    // ueberquerte Effekt-, Audio- und Signal-Key genau einmal.
    fenster: &[(f64, f64)],
) -> Result<Value, String> {
    // Erst alles aus dem Dokument sampling-technisch holen
    // und die Dokument-Sperre freigeben, dann wirken.
    let takt = !fenster.is_empty();
    let plane: Vec<Plan> = {
        let doc = lock_doc(d)?;
        let mut p = Vec::new();
        for tr in &doc.tracks {
            match tr.kind {
                // M15-4: taktgekoppelte Ausloeser — der Takt reicht
                // die ueberquerten Fenster; jeder ueberquerte Effekt-,
                // Audio- oder Signal-Key feuert genau einmal. Scrub und
                // Skip (leeres Fenster) bleiben Niveau: sie zeigen
                // stand, sie spielen keine ereignisse nach — und
                // Signale sind Kanten, sie werden nie nachgelesen.
                TrackKind::Fx | TrackKind::Audio | TrackKind::Signal if takt => {
                    for (von, bis) in fenster {
                        for k in &tr.keys {
                            if k.t > *von && k.t <= *bis {
                                p.push(match tr.kind {
                                    TrackKind::Audio => Plan::Audio {
                                        event: k
                                            .wert
                                            .get("event")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or_default()
                                            .to_string(),
                                        an: bool_wert(&k.wert),
                                    },
                                    TrackKind::Signal => Plan::Signal {
                                        spur: tr.name.clone(),
                                        name: k
                                            .wert
                                            .get("signal")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or_default()
                                            .to_string(),
                                        daten: k.wert.get("daten").cloned().unwrap_or(Value::Null),
                                    },
                                    _ => Plan::Effekt(bool_wert(&k.wert)),
                                });
                            }
                        }
                    }
                }
                // M15-Signal: ohne Takt (Scrub, Play-Rahmen, Skip)
                // traegt eine Signal-Spur nichts bei — Kanten feuern
                // nur beim Ueberqueren.
                TrackKind::Signal => continue,
                _ => {
                    if matches!(tr.kind, TrackKind::Fx | TrackKind::Audio)
                        && tr.keys.first().is_some_and(|k| t < k.t)
                    {
                        // M15-4: Schalter halten — aber erst ab ihrem
                        // ersten Key. Eine Folge klingt nicht, bevor
                        // sie etwas gesagt hat.
                        continue;
                    }
                    let wert = doc.sample(&tr.name, t)?;
                    p.append(&mut match tr.kind {
                        TrackKind::Camera => vec![Plan::Camera(wert)],
                        TrackKind::Property => vec![Plan::Eigenschaft {
                            entity: tr.entity.ok_or("Eigenschafts-Spur ohne Ziel")?,
                            wert,
                        }],
                        TrackKind::Anim => vec![Plan::Anim(wert)],
                        TrackKind::Fx => vec![Plan::Effekt(bool_wert(&wert))],
                        TrackKind::Audio => vec![Plan::Audio {
                            event: wert
                                .get("event")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .to_string(),
                            an: bool_wert(&wert),
                        }],
                        // Signale sind Kanten — erreicht der Weg sie
                        // nie (oben weggefort); leere Wirkung ist die
                        // ehrliche Vollstaendigkeit.
                        TrackKind::Signal => Vec::new(),
                    });
                }
            }
        }
        p
    };
    let mut gewirkt = Vec::new();
    for p in plane {
        match p {
            Plan::Camera(wert) => {
                let pos = arr3(&wert, "position").ok_or("camera: 'position' fehlt")?;
                let yaw = pfad_f64(&wert, &["yaw"]).unwrap_or(0.0) as f32;
                let pitch = pfad_f64(&wert, &["pitch"]).unwrap_or(0.0) as f32;
                // Signature-Kiste: ein `blick`-Punkt überstimmt Gier/Nick
                // — die Kamera schaut den Zielpunkt an (dieselbe
                // Winkelrechnung wie EditorCamera::forward); `fov` setzt
                // den Öffnungswinkel, ohne Satz bleibt der alte Wert.
                let blick = arr3(&wert, "blick");
                let fov = pfad_f64(&wert, &["fov"]).map(|v| v as f32);
                let (gier, nick) = match blick {
                    Some(z) => {
                        let richtung = glam::Vec3::from_array(z) - glam::Vec3::from_array(pos);
                        if richtung.length_squared() < 1e-12 {
                            (yaw, pitch)
                        } else {
                            let r = richtung.normalize();
                            (r.x.atan2(r.z), r.y.asin().clamp(-1.5, 1.5))
                        }
                    }
                    None => (yaw, pitch),
                };
                let mut stg = crate::lock(st)?;
                stg.camera.position = glam::Vec3::from_array(pos);
                stg.camera.yaw = gier;
                stg.camera.pitch = nick;
                if let Some(w) = fov.filter(|w| w.is_finite() && *w > 0.02 && *w < 3.0) {
                    stg.camera.fov = Some(w);
                }
                drop(stg);
                gewirkt.push(json!({ "spur": "kamera", "position": pos }));
            }
            Plan::Eigenschaft { entity, wert } => {
                let ziel = arr3(&wert, "translation").ok_or("property: 'translation' fehlt")?;
                let mut w = lock_world(w)?;
                let e = w
                    .entities()
                    .into_iter()
                    .find(|e| e.index() == entity)
                    .ok_or_else(|| format!("Entity {entity} existiert nicht"))?;
                let alt = *w.get::<Transform>(e).ok_or("Transform fehlt")?;
                *w.get_mut::<Transform>(e).expect("vorher gelesen") = Transform {
                    translation: ziel,
                    ..alt
                };
                drop(w);
                gewirkt.push(json!({ "spur": "eigenschaft", "entity": entity }));
            }
            Plan::Anim(wert) => {
                let zeit = pfad_f64(&wert, &["zeit"]).ok_or("anim: 'zeit' fehlt")?;
                let mut a = a.lock().map_err(|_| "Anim-Sperre vergiftet".to_string())?;
                a.seek(zeit as f32);
                drop(a);
                gewirkt.push(json!({ "spur": "anim", "zeit": zeit }));
            }
            Plan::Effekt(an) => {
                // Effekt-Glanz ist Inhalt: scheitert die
                // Vorschau (z. B. Graph ohne Emitter), meldet
                // die Spur ihren Fehler — die Wiedergabe der
                // übrigen Spuren läuft ehrlich weiter.
                let mut v = v.lock().map_err(|_| "Vfx-Sperre vergiftet".to_string())?;
                let wirkung = if an {
                    match v.abspielen() {
                        Ok(platz) => {
                            json!({ "spur": "effekt", "an": true, "platz": platz, "takt": takt })
                        }
                        Err(e) => json!({ "spur": "effekt", "fehler": e, "takt": takt }),
                    }
                } else {
                    v.stoppen(None);
                    json!({ "spur": "effekt", "an": false, "takt": takt })
                };
                drop(v);
                gewirkt.push(wirkung);
            }
            Plan::Audio { event, an } => {
                // Audio-Keys sind Schalter: Die Definitions-
                // sperre des Audio-Dokuments ist frei, ehe
                // die Engine-Sperre nimmt. Fehlt das
                // Ereignis, meldet die Spur ihren Fehler —
                // die Wiedergabe der übrigen Spuren laeuft
                // ehrlich weiter.
                let wirkung = if an {
                    let ereignis = {
                        let adoc = ad
                            .lock()
                            .map_err(|_| "Audio-Sperre vergiftet".to_string())?;
                        match adoc.events.iter().find(|e| e.name == event) {
                            Some(e) => e.clone(),
                            None => {
                                gewirkt.push(json!({
                                    "spur": "audio",
                                    "fehler": format!("Ereignis '{event}' existiert nicht"),
                                    "takt": takt,
                                }));
                                continue;
                            }
                        }
                    };
                    let stimme = ae
                        .lock()
                        .map_err(|_| "Audio-Engine-Sperre vergiftet".to_string())?
                        .spielen(&ereignis);
                    json!({ "spur": "audio", "event": event, "an": true, "stimme": stimme, "takt": takt })
                } else {
                    let anzahl = ae
                        .lock()
                        .map_err(|_| "Audio-Engine-Sperre vergiftet".to_string())?
                        .stoppen(Some(&event));
                    json!({ "spur": "audio", "event": event, "an": false, "gestoppt": anzahl, "takt": takt })
                };
                gewirkt.push(wirkung);
            }
            Plan::Signal { spur, name, daten } => {
                // Die Nachricht kommt in die eine Kasse — wer sie
                // hort, entscheidet Gameplay (signal.poll). Ein
                // leerer Name ist ein kaputter Key: ehrlich melden,
                // die Wiedergabe der uebrigen Spuren laeuft weiter.
                if name.is_empty() {
                    gewirkt.push(json!({
                        "spur": "signal",
                        "fehler": format!("Signal-Key auf Spur '{spur}' traegt keinen Namen"),
                        "takt": takt,
                    }));
                    continue;
                }
                {
                    let mut kasse = ks
                        .lock()
                        .map_err(|_| "Signal-Kasse-Sperre vergiftet".to_string())?;
                    kasse.push(json!({
                        "spur": spur,
                        "signal": name,
                        "daten": daten,
                        "t": t,
                    }));
                }
                gewirkt.push(json!({ "spur": "signal", "name": name, "takt": takt }));
            }
        }
    }
    Ok(json!({ "t": t, "spuren": gewirkt }))
}

// ── M15-3: Laufzeit-Spieler ────────────────────────────────────────────

/// Standard-Sekunden für die Kamera-Übernahme, wenn `cutscene.play`
/// nicht selbst blendet.
pub const BLENDE_DEFAULT: f64 = 0.5;

/// Der Spieler: trägt das aktuelle Dokument auf eigener Uhr. Eine
/// Zelle — Türen, Application-Takt und Statusleser teilen genau sie
/// (Paritäts-Doktrin, ADR-0007).
#[derive(Debug, Default)]
pub struct CutscenePlayer {
    /// true, solange eine Folge läuft.
    pub laufend: bool,
    /// Folgen-Uhr in Sekunden.
    pub zeit: f64,
    /// Länge des spielenden Dokuments (bei Play abgelesen).
    pub dauer: f64,
    /// Am Ende von vorn weitermachen.
    pub schleife: bool,
    /// Der Spieler verbirgt die Editor-Flächen — der Anspruch gilt
    /// nur, solange er läuft; das Fenster liest ihn aus dem Status.
    pub ui_versteckt: bool,
    /// Das Dokument trägt eine Kamera-Spur — der Spieler übernimmt
    /// während der Wiedergabe Tastatur und Mausblick.
    pub kamera_pfad: bool,
    /// Blendezeit der Kamera-Übernahme: bei Start bei Null immer,
    /// beim Sprung in die Folge nur mit `schwebe` (Signature-Kiste) —
    /// ein Sprung ist sonst Absicht und wird nicht verkleistert.
    pub blende: f64,
    /// Schleifen-Bereichsanfang (Signature-Kiste): die Range schleift
    /// von hier, nicht von 0. 0.0 = ganzanfang.
    pub schleife_von: f64,
    /// Schleifen-Bereichsende (Signature-Kiste): `None` = Folgenende.
    pub schleife_bis: Option<f64>,
    /// Gespielte Sekunden seit Start — Wandlinie der Blende.
    pub verstrichen: f64,
    /// Kamera vor der Übernahme (Position, Yaw, Pitch) — Startpunkt
    /// der Blende.
    pub vorher_kamera: Option<([f32; 3], f32, f32)>,
    /// Die letzte Meldung, die der Spieler sich selbst gab
    /// („durchgelaufen“, „gestoppt“, „übersprungen“).
    pub meldung: Option<String>,
}

/// Die Spieler-Zelle (Arc — Türen und Application teilen sie).
pub type SharedCutscenePlayer = Arc<Mutex<CutscenePlayer>>;

/// M15-Signal: die Signal-Kasse — ueberquerte Signal-Keys legen hier
/// ein JSON `{spur, signal, daten, t}` ab, Gameplay holt es ueber
/// `signal.poll` ab. Eine Kasse, von Tueren, Spieler und Fenster
/// geteilt (Paritaets-Doktrin, ADR-0007).
pub type SharedSignalKasse = Arc<Mutex<Vec<Value>>>;

fn spieler_lock(
    sp: &SharedCutscenePlayer,
) -> Result<std::sync::MutexGuard<'_, CutscenePlayer>, String> {
    sp.lock().map_err(|_| "Player-Sperre vergiftet".to_string())
}

/// Eine Folge aus der Bibliothek einlesen (mit benannter Diagnose) —
/// `seq.lib.open` und `cutscene.play` gehen denselben Leseweg.
fn sequenz_einlesen(ws: &crate::workspace::Workspace, name: &str) -> Result<SeqDoc, String> {
    let pfad = sequenz_pfad(ws, name)?;
    let text =
        std::fs::read_to_string(&pfad).map_err(|e| format!("lesen {}: {e}", pfad.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("datei '{name}' ist keine Sequenz: {e}"))
}

/// M15-5: Intro-Boot-Ablauf — nennt das Projektblatt unter 'intro'
/// eine Folge, startet sie durch dieselbe Tuer, die auch die Agentin
/// benutzt (`cutscene.play`, mit UI-Anspruch); die Skip-Taste des
/// Fensters reicht sie durch `cutscene.skip` weiter. Ohne Feld, mit
/// leerem Wert oder unbekannter Folge meldet der Helfer ehrlich und
/// der Player bleibt still.
pub fn intro_start(ctx: &crate::EditorContext) -> Value {
    let name = match ctx.call("project.cfg.get", json!({ "schluessel": "intro" })) {
        Ok(v) => match v["wert"].as_str().map(str::trim) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => {
                return json!({ "gespielt": false, "grund": "kein Intro gesetzt" });
            }
        },
        Err(_) => {
            return json!({ "gespielt": false, "grund": "kein Intro-Feld" });
        }
    };
    match ctx.call("cutscene.play", json!({ "sequenz": name, "ui": true })) {
        Ok(v) => json!({
            "gespielt": true,
            "sequenz": name,
            "dauer": v["dauer"],
            "ui": v["ui_versteckt"],
        }),
        Err(e) => json!({ "gespielt": false, "sequenz": name, "grund": e }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outliner::Name;
    use crate::EditorContext;

    fn welt() -> (EditorContext, u32) {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let id = {
            let mut w = ctx.world.lock().unwrap();
            let e = w.spawn();
            w.insert(
                e,
                Transform {
                    translation: [0.0, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [1.0, 1.0, 1.0],
                },
            );
            w.insert(e, Name::new("Tor"));
            e.index()
        };
        (ctx, id)
    }

    fn rezept(entity: u32) -> String {
        format!(
            "spur fahrt camera\n\
             spur tor property entity={entity}\n\
             spur clip anim\n\
             spur funkel fx\n\
             key fahrt 0.0 pos -4 2 6 yaw 0.6 pitch 0\n\
             key fahrt 2.0 pos 4 2 6 yaw -0.6 pitch 0\n\
             key tor 0.0 pos 0 0 0\n\
             key tor 2.0 pos 0 3 0\n\
             key clip 0.0 zeit 0.25\n\
             key clip 2.0 zeit 0.75\n\
             key funkel 0.0 aus\n\
             key funkel 1.0 an\n"
        )
    }

    #[test]
    fn seq_werkzeuge_sind_alle_da_und_audit_gruen() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        for name in [
            "seq.get",
            "seq.track.add",
            "seq.track.remove",
            "seq.key.set",
            "seq.key.remove",
            "seq.sample",
            "seq.apply",
            "seq.from_text",
            "seq.demo",
            "seq.ai.direct",
            "seq.lib.list",
            "seq.lib.new",
            "seq.lib.open",
            "seq.lib.save",
            "seq.lib.rename",
            "seq.lib.duplicate",
            "seq.lib.delete",
            "cutscene.play",
            "cutscene.stop",
            "cutscene.skip",
            "cutscene.tick",
            "cutscene.status",
        ] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"].as_array().unwrap().contains(&json!("seq")));
    }

    #[test]
    fn rezept_baut_spuren_und_auswertung_sitzt() {
        let (ctx, id) = welt();
        let out = ctx
            .call("seq.from_text", json!({ "text": rezept(id) }))
            .unwrap();
        assert_eq!(out["spuren"].as_array().unwrap().len(), 4);
        assert_eq!(out["dauer"], json!(2.0));
        // Kamera mittig zwischen den Keys: linear.
        let s = ctx
            .call("seq.sample", json!({ "spur": "fahrt", "t": 1.0 }))
            .unwrap();
        assert_eq!(s["wert"]["position"], json!([0.0, 2.0, 6.0]));
        assert_eq!(s["wert"]["yaw"], json!(0.0));
        // Rand klemmt: vor dem ersten Key liegt der erste Wert.
        let s = ctx
            .call("seq.sample", json!({ "spur": "fahrt", "t": -5.0 }))
            .unwrap();
        assert_eq!(s["wert"]["position"], json!([-4.0, 2.0, 6.0]));
        // FX schaltet stufenweise: vor 1.0 aus, ab 1.0 an.
        let s = ctx
            .call("seq.sample", json!({ "spur": "funkel", "t": 0.5 }))
            .unwrap();
        assert_eq!(s["wert"]["an"], json!(false));
        let s = ctx
            .call("seq.sample", json!({ "spur": "funkel", "t": 1.5 }))
            .unwrap();
        assert_eq!(s["wert"]["an"], json!(true));
    }

    #[test]
    fn apply_wirkt_auf_kamera_eigenschaft_und_anim() {
        let (ctx, id) = welt();
        // Emitter vorab: die Effekt-Spur soll ehrlich abspielen koennen.
        ctx.call("vfx.node.add", json!({ "typ": "emit" })).unwrap();
        // Clip vorab (Demo, Dauer 1.0): ohne Clip klemmt seek auf 0 —
        // der Anim-Koppler soll seine Zeit wirklich treffen.
        ctx.call("anim.demo", json!({})).unwrap();
        ctx.call("seq.from_text", json!({ "text": rezept(id) }))
            .unwrap();
        let out = ctx.call("seq.apply", json!({ "t": 1.0 })).unwrap();
        assert_eq!(out["spuren"].as_array().unwrap().len(), 4);
        let cam = ctx.call("editor.camera.get", json!({})).unwrap();
        assert_eq!(cam["position"]["x"], json!(0.0));
        let tf = ctx
            .call(
                "ecs.entity.get",
                json!({ "entity": id, "component": "Transform" }),
            )
            .unwrap();
        assert_eq!(tf["wert"]["translation"], json!([0.0, 1.5, 0.0]));
        let anim = ctx.call("anim.get", json!({})).unwrap();
        assert!(
            (anim["time"].as_f64().unwrap() - 0.5).abs() < 1e-4,
            "{anim}"
        );
        let effekt = out["spuren"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["spur"] == json!("effekt"))
            .expect("effekt-Spur gemeldet");
        assert_eq!(effekt["an"], json!(true), "{effekt}");
        // Wiedergabe schreibt KEINEN Historien-Eintrag — nur die
        // Rezeptur-Edit-Zaehlt (eine).
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(1), "{hist}");
    }

    // ── M15-1: die Bibliothek ───────────────────────────────────────

    fn m15_welt(name: &str) -> EditorContext {
        let ordner = std::env::temp_dir().join(format!("re-m15-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }

    fn m15_namen(liste: &Value) -> Vec<String> {
        liste["sequenzen"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    #[test]
    fn sequenz_bibliothek_roundtrip_durch_die_tueren() {
        let ctx = m15_welt("rundgang");
        ctx.call("seq.demo", json!({})).unwrap();
        assert_eq!(
            ctx.call("seq.lib.save", json!({ "name": "intro" }))
                .unwrap()["ok"],
            json!(true)
        );
        assert!(ctx
            .workspace
            .resolve("sequenzen/intro.seq.json")
            .unwrap()
            .exists());
        assert_eq!(
            ctx.call("seq.lib.list", json!({})).unwrap()["aktiv"],
            json!("intro")
        );
        // Eine neue Sequenz ersetzt den Stand und schreibt noch keine
        // Datei — erst Sichern nimmt sie in die Bibliothek auf.
        ctx.call("seq.lib.new", json!({ "name": "outro" })).unwrap();
        assert_eq!(
            ctx.call("seq.get", json!({})).unwrap()["spuren"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            m15_namen(&ctx.call("seq.lib.list", json!({})).unwrap()),
            ["intro"]
        );
        ctx.call("seq.lib.save", json!({})).unwrap();
        ctx.call("seq.lib.open", json!({ "name": "intro" }))
            .unwrap();
        assert!(!ctx.call("seq.get", json!({})).unwrap()["spuren"]
            .as_array()
            .unwrap()
            .is_empty());
        // Umbenennen (aktive folgt) und duplizieren (bleibt, wo sie war).
        ctx.call(
            "seq.lib.rename",
            json!({ "name": "intro", "neu": "kapitel-1" }),
        )
        .unwrap();
        assert_eq!(
            ctx.call("seq.lib.list", json!({})).unwrap()["aktiv"],
            json!("kapitel-1")
        );
        ctx.call(
            "seq.lib.duplicate",
            json!({ "name": "kapitel-1", "neu": "kapitel-1-kopie" }),
        )
        .unwrap();
        assert_eq!(
            m15_namen(&ctx.call("seq.lib.list", json!({})).unwrap()),
            vec!["kapitel-1", "kapitel-1-kopie", "outro"]
        );
        // Loeschen der Aktiven: Datei weg, keine Aktiv-Flagge, Dokument bleibt.
        let meldung = ctx
            .call("seq.lib.delete", json!({ "name": "kapitel-1" }))
            .unwrap();
        assert_eq!(meldung["war_aktiv"], json!(true));
        assert_eq!(
            ctx.call("seq.lib.list", json!({})).unwrap()["aktiv"],
            Value::Null
        );
        assert!(!ctx
            .workspace
            .resolve("sequenzen/kapitel-1.seq.json")
            .unwrap()
            .exists());
        assert!(!ctx.call("seq.get", json!({})).unwrap()["spuren"]
            .as_array()
            .unwrap()
            .is_empty());
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn sequenz_namen_und_feindiagnose_ehrlich() {
        let ctx = m15_welt("schranken");
        assert!(ctx
            .call("seq.lib.save", json!({ "name": "mit/slash" }))
            .unwrap_err()
            .contains("Dateiname"));
        assert!(ctx
            .call("seq.lib.open", json!({ "name": "fehlt" }))
            .unwrap_err()
            .contains("lesen"));
        // Kaputte Datei: offener Fehler, das Dokument bleibt unangetastet.
        ctx.call("seq.demo", json!({})).unwrap();
        let vorher = ctx.call("seq.get", json!({})).unwrap();
        let pfad = ctx.workspace.resolve("sequenzen/kaputt.seq.json").unwrap();
        std::fs::create_dir_all(pfad.parent().unwrap()).unwrap();
        std::fs::write(&pfad, "{ keine sequenz").unwrap();
        let fehler = ctx
            .call("seq.lib.open", json!({ "name": "kaputt" }))
            .unwrap_err();
        assert!(fehler.contains("keine Sequenz"), "{fehler}");
        assert_eq!(
            ctx.call("seq.get", json!({})).unwrap()["spuren"],
            vorher["spuren"]
        );
        // Die Liste meldet die kaputte Datei ehrlich als Fehler.
        let liste = ctx.call("seq.lib.list", json!({})).unwrap();
        assert!(liste["sequenzen"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e.get("fehler").is_some()));
        // Ohne aktive Sequenz will save einen Namen — ehrlich.
        let ctx2 = m15_welt("namenlos");
        assert!(ctx2
            .call("seq.lib.save", json!({}))
            .unwrap_err()
            .contains("name"));
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
        let _ = std::fs::remove_dir_all(ctx2.workspace.root());
    }

    #[test]
    fn bibliothekszelle_teilt_maus_und_agentin() {
        let ctx = m15_welt("zelle");
        ctx.call("seq.lib.new", json!({ "name": "titel" })).unwrap();
        // Die Tuer hebt die Flagge — das Fenster (dieselbe Zelle) sieht sie.
        assert_eq!(
            ctx.seq_bibliothek.lock().unwrap().aktiv.as_deref().unwrap(),
            "titel"
        );
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    // ── M15-3: der Laufzeit-Spieler ──────────────────────────────────

    #[test]
    fn spieler_taktet_auf_eigener_uhr_und_endet_ehrlich() {
        let ctx = m15_welt("spieler");
        ctx.call("seq.demo", json!({})).unwrap();
        let dauer = ctx.call("seq.get", json!({})).unwrap()["dauer"]
            .as_f64()
            .unwrap();
        assert!(dauer > 0.0);
        // Play: der erste Rahmen wirkt, die Kamera-Spur erhebt den
        // Eingabe-Anspruch, das UI bleibt, weil keiner verlangt wurde.
        let start = ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        assert_eq!(start["laeuft"], json!(true));
        assert_eq!(start["zeit"], json!(0.0));
        let status = ctx.call("cutscene.status", json!({})).unwrap();
        assert_eq!(
            status["eingabe_gesperrt"],
            json!(true),
            "Kamera-Spur fängt die Eingabe"
        );
        assert_eq!(status["ui_versteckt"], json!(false));
        // Der Takt rueckt die eigene Uhr.
        let takt = ctx.call("cutscene.tick", json!({ "dt": 1.0 })).unwrap();
        assert_eq!(takt["laeuft"], json!(true));
        assert!((takt["zeit"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        // Stop: der Anspruch ist weg, die Uhr bleibt stehen.
        ctx.call("cutscene.stop", json!({})).unwrap();
        let status = ctx.call("cutscene.status", json!({})).unwrap();
        assert_eq!(status["laeuft"], json!(false));
        assert_eq!(status["eingabe_gesperrt"], json!(false));
        // Von aussen getaktet ist der stille Player ein Nichtstuer.
        let still = ctx.call("cutscene.tick", json!({ "dt": 1.0 })).unwrap();
        assert_eq!(still["laeuft"], json!(false));
        let unveraendert = ctx.call("cutscene.status", json!({})).unwrap();
        assert!((unveraendert["zeit"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        // Skip im Stillstand: ehrliche Abweisung.
        assert!(ctx
            .call("cutscene.skip", json!({}))
            .unwrap_err()
            .contains("läuft nicht"));
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn spieler_schleift_und_laeuft_aus() {
        let ctx = m15_welt("schleife");
        ctx.call("seq.demo", json!({})).unwrap();
        let dauer = ctx.call("seq.get", json!({})).unwrap()["dauer"]
            .as_f64()
            .unwrap();
        ctx.call("cutscene.play", json!({ "schleife": true, "blende": 0.0 }))
            .unwrap();
        let umlauf = ctx
            .call("cutscene.tick", json!({ "dt": dauer + 0.25 }))
            .unwrap();
        assert_eq!(umlauf["laeuft"], json!(true), "die Schleife spielt weiter");
        assert!(umlauf["zeit"].as_f64().unwrap() < dauer);
        ctx.call("cutscene.stop", json!({})).unwrap();
        // Ohne Schleife laeuft er aus — die Meldung sagt es.
        ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        let fertig = ctx
            .call("cutscene.tick", json!({ "dt": dauer + 0.5 }))
            .unwrap();
        assert_eq!(fertig["fertig"], json!(true));
        assert_eq!(fertig["laeuft"], json!(false));
        let status = ctx.call("cutscene.status", json!({})).unwrap();
        assert_eq!(status["meldung"], json!("durchgelaufen"));
        assert!((status["zeit"].as_f64().unwrap() - dauer).abs() < 1e-9);
        // Skip waehrend der Fahrt: Endstellung, dann Stille.
        ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        ctx.call("cutscene.tick", json!({ "dt": 0.25 })).unwrap();
        let sprung = ctx.call("cutscene.skip", json!({})).unwrap();
        assert_eq!(sprung["uebersprungen"], json!(true));
        assert!((sprung["zeit"].as_f64().unwrap() - dauer).abs() < 1e-9);
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn spieler_blendet_die_kamera_uebernahme() {
        let ctx = m15_welt("blende");
        ctx.call("seq.demo", json!({})).unwrap();
        let ursprung = glam::Vec3::ZERO;
        // Vergleich A: ohne Blende — die Spur schreibt unverkuerzt.
        {
            let mut s = ctx.state.lock().unwrap();
            s.camera.position = ursprung;
            s.camera.yaw = 0.0;
            s.camera.pitch = 0.0;
        }
        ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        ctx.call("cutscene.tick", json!({ "dt": 0.25 })).unwrap();
        let pur = ctx.state.lock().unwrap().camera.position;
        assert!(
            pur.distance(ursprung) > 0.5,
            "demo-Kamera ist nicht der Ursprung"
        );
        // Vergleich B: einsekundenblende — nach 0,25 s steht die Kamera
        // beim Viertel des Weges, nicht beim ganzen.
        ctx.call("cutscene.stop", json!({})).unwrap();
        {
            let mut s = ctx.state.lock().unwrap();
            s.camera.position = ursprung;
            s.camera.yaw = 0.0;
            s.camera.pitch = 0.0;
        }
        let start = ctx.call("cutscene.play", json!({ "blende": 1.0 })).unwrap();
        assert_eq!(start["kamera_pfad"], json!(true));
        ctx.call("cutscene.tick", json!({ "dt": 0.25 })).unwrap();
        let gemischt = ctx.state.lock().unwrap().camera.position;
        assert!(
            pur.distance(gemischt) > 0.1,
            "geblendet ist nicht die nackte Spur: {gemischt:?} vs {pur:?}"
        );
        assert!(
            gemischt.distance(ursprung) < pur.distance(ursprung),
            "die Blende hoelt die Kamera naeher am frieheren Stand"
        );
        // Nach der Blendezeit herrscht die Spur allein.
        ctx.call("cutscene.tick", json!({ "dt": 1.0 })).unwrap();
        ctx.call("cutscene.stop", json!({})).unwrap();
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn spieler_holt_folgen_aus_der_bibliothek_undo_sicher() {
        let ctx = m15_welt("buehne");
        ctx.call("seq.demo", json!({})).unwrap();
        ctx.call("seq.lib.save", json!({ "name": "ouvert" }))
            .unwrap();
        ctx.call("seq.lib.new", json!({ "name": "stumm" })).unwrap();
        // Leeres Dokument: der Spieler startet ehrlich nicht.
        assert!(ctx
            .call("cutscene.play", json!({}))
            .unwrap_err()
            .contains("keine Keys"));
        // Play mit Namen: das Dokument folgt undo-sicher, die
        // Bibliothek merkt sich die Aktive, der erste Rahmen wirkt.
        let start = ctx
            .call(
                "cutscene.play",
                json!({ "sequenz": "ouvert", "blende": 0.0 }),
            )
            .unwrap();
        assert_eq!(start["laeuft"], json!(true));
        assert!(start["spuren"].as_u64().unwrap() > 0);
        assert_eq!(
            ctx.call("seq.lib.list", json!({})).unwrap()["aktiv"],
            json!("ouvert")
        );
        assert!(
            ctx.call("cutscene.status", json!({})).unwrap()["sequenz"].as_str() == Some("ouvert")
        );
        ctx.call("cutscene.stop", json!({})).unwrap();
        ctx.call("editor.undo", json!({})).unwrap();
        assert!(ctx.call("seq.get", json!({})).unwrap()["spuren"]
            .as_array()
            .unwrap()
            .is_empty());
        // Unbekannte Folge: ehrlicher Lesefehler, der Player bleibt still.
        let fehler = ctx
            .call("cutscene.play", json!({ "sequenz": "gespenst" }))
            .unwrap_err();
        assert!(fehler.contains("lesen"), "{fehler}");
        assert_eq!(
            ctx.call("cutscene.status", json!({})).unwrap()["laeuft"],
            json!(false)
        );
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    // ── M15-4: taktgekoppelte Ausloeser ────────────────────────────────

    fn takt_welt(name: &str) -> EditorContext {
        let ctx = m15_welt(name);
        ctx.call(
            "audio.event.add",
            json!({ "name": "gong", "art": "sinus", "freq": 220.0, "dauer": 0.5, "gain": 0.4 }),
        )
        .unwrap();
        ctx.call(
            "audio.event.add",
            json!({ "name": "klingel", "art": "sinus", "freq": 880.0, "dauer": 0.5, "gain": 0.4 }),
        )
        .unwrap();
        ctx
    }

    fn audio_spur_mit_keys(ctx: &EditorContext, spur: &str, keys: &[(f64, &str, bool)]) {
        ctx.call("seq.track.add", json!({ "spur": spur, "art": "audio" }))
            .unwrap();
        for (t, event, an) in keys {
            ctx.call(
                "seq.key.set",
                json!({ "spur": spur, "t": t, "wert": { "event": event, "an": an } }),
            )
            .unwrap();
        }
    }

    #[test]
    fn keys_reiten_den_takt() {
        let ctx = takt_welt("ritt");
        // 128 bpm: 60/128 = 0,46875 s pro Schlag — exakt in binärer
        // Arithmetik, die Stufen (vier pro Schlag) sind es auch.
        ctx.call("audio.tempo.set", json!({ "bpm": 128.0 }))
            .unwrap();
        ctx.call("seq.track.add", json!({ "spur": "ritt", "art": "audio" }))
            .unwrap();
        // Reiten: Schlag 3 landet bei 3 * 0,46875 = 1,40625 Sekunden.
        let out = ctx
            .call(
                "seq.key.set",
                json!({ "spur": "ritt", "schlag": 3.0, "wert": { "event": "gong", "an": true } }),
            )
            .unwrap();
        assert!((out["t"].as_f64().unwrap() - 1.40625).abs() < 1.0e-6);
        // Der 'schlag' ueberstimmt ein mitgeschicktes 't'.
        let out = ctx
            .call(
                "seq.key.set",
                json!({ "spur": "ritt", "t": 99.0, "schlag": 2.0, "wert": { "event": "gong", "an": true } }),
            )
            .unwrap();
        assert!((out["t"].as_f64().unwrap() - 0.9375).abs() < 1.0e-6);
        // Hobeln: 0,6 s sucht die naechste Stufe (0,1171875 s) —
        // 5 Stufen sind 0,5859375 s.
        let out = ctx
            .call(
                "seq.key.set",
                json!({ "spur": "ritt", "t": 0.6, "rastern": true, "wert": { "event": "gong", "an": true } }),
            )
            .unwrap();
        assert!((out["t"].as_f64().unwrap() - 0.5859375).abs() < 1.0e-6);
        // Ohne Hobeln bleibt die Zeit, wie sie kam; ohne jede Angabe
        // meldet die Tuer.
        let out = ctx
            .call(
                "seq.key.set",
                json!({ "spur": "ritt", "t": 0.613, "wert": { "event": "gong", "an": true } }),
            )
            .unwrap();
        assert!((out["t"].as_f64().unwrap() - 0.613).abs() < 1.0e-9);
        assert!(ctx
            .call(
                "seq.key.set",
                json!({ "spur": "ritt", "wert": { "event": "gong", "an": true } })
            )
            .is_err());
    }

    #[test]
    fn takt_feuert_jeden_key_genau_einmal_beim_ueberqueren() {
        let ctx = takt_welt("ueberqueren");
        audio_spur_mit_keys(&ctx, "glocke", &[(1.0, "gong", true), (2.0, "gong", false)]);
        ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        // Vor 0,5 liegt kein Key — nichts feuert.
        let still = ctx.call("cutscene.tick", json!({ "dt": 0.5 })).unwrap();
        assert_eq!(still["cues"], json!(0));
        // Der Key bei 1,0 wird genau einmal ueberquert.
        let takt = ctx.call("cutscene.tick", json!({ "dt": 0.5 })).unwrap();
        assert_eq!(takt["cues"], json!(1));
        // Zehn Takte in der an-Region: die Stimme bleibt eine —
        // kein Maschinengewehr.
        for _ in 0..10 {
            let klang = ctx.call("cutscene.tick", json!({ "dt": 0.04 })).unwrap();
            assert_eq!(klang["cues"], json!(0));
        }
        assert_eq!(
            ctx.call("audio.get", json!({})).unwrap()["stimmen"],
            json!(1)
        );
        // Durchlaufen bis 2,0 (Ende): der Schaelt-off-Key feuert
        // beim Ueberqueren — der Takt endet ehrlich.
        let aus = ctx.call("cutscene.tick", json!({ "dt": 1.0 })).unwrap();
        assert_eq!(aus["cues"], json!(1));
        assert_eq!(aus["fertig"], json!(true));
        assert_eq!(
            ctx.call("audio.get", json!({})).unwrap()["stimmen"],
            json!(0)
        );
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn takt_holt_eventwechsel_ohne_ausschalten() {
        let ctx = takt_welt("wechsel");
        // Zwei Keys hintereinander, beide an: der zweite schaltet
        // nie aus — Niveau-Kanten wuerden ihn nie hoeren.
        audio_spur_mit_keys(
            &ctx,
            "melodie",
            &[(0.5, "gong", true), (1.0, "klingel", true)],
        );
        ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        assert_eq!(
            ctx.call("cutscene.tick", json!({ "dt": 0.5 })).unwrap()["cues"],
            json!(1)
        );
        assert_eq!(
            ctx.call("cutscene.tick", json!({ "dt": 0.5 })).unwrap()["cues"],
            json!(1)
        );
        assert_eq!(
            ctx.call("audio.get", json!({})).unwrap()["stimmen"],
            json!(2)
        );
        ctx.call("cutscene.stop", json!({})).unwrap();
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn takt_schleife_feuert_am_umlaut_schwanz_und_kopf() {
        let ctx = takt_welt("umlaut");
        audio_spur_mit_keys(&ctx, "ring", &[(0.3, "gong", true), (0.8, "gong", false)]);
        ctx.call("cutscene.play", json!({ "schleife": true, "blende": 0.0 }))
            .unwrap();
        // Ein Takt ueber die Dauer hinaus: der Playhead ueberquert
        // beim Umlauf den Schwanz (0; 0,8] und den Kopf (0; Rest].
        let umlauf = ctx.call("cutscene.tick", json!({ "dt": 0.9 })).unwrap();
        assert_eq!(umlauf["cues"], json!(2));
        assert_eq!(umlauf["laeuft"], json!(true), "die Schleife spielt weiter");
        ctx.call("cutscene.stop", json!({})).unwrap();
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn scrub_start_und_skip_sind_noch_niveau() {
        let ctx = takt_welt("keintakt");
        audio_spur_mit_keys(
            &ctx,
            "schalter",
            &[(1.0, "gong", true), (2.0, "gong", false)],
        );
        // Play-Start bei 1,5: die an-Region geht einmal an (Niveau),
        // aber es laeuft nichts nach — Start wie Takte sind cue-frei.
        let start = ctx
            .call("cutscene.play", json!({ "von": 1.5, "blende": 0.0 }))
            .unwrap();
        assert_eq!(start["spuren"].as_u64().unwrap(), 1);
        assert_eq!(
            ctx.call("audio.get", json!({})).unwrap()["stimmen"],
            json!(1)
        );
        for _ in 0..5 {
            let klang = ctx.call("cutscene.tick", json!({ "dt": 0.05 })).unwrap();
            assert_eq!(klang["cues"], json!(0));
        }
        assert_eq!(
            ctx.call("audio.get", json!({})).unwrap()["stimmen"],
            json!(1)
        );
        // Scrub: Niveau-Halbzeit, der Eintrag traegt 'takt': false.
        let an = ctx.call("seq.apply", json!({ "t": 1.5 })).unwrap();
        let eintrag = an["spuren"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["spur"] == "audio")
            .cloned()
            .unwrap();
        assert_eq!(eintrag["an"], json!(true));
        assert_eq!(eintrag["takt"], json!(false));
        // Skip: Endstellung, kein Cue-Sturm — hochstens ein Niveau-
        // eintrag je Spur.
        ctx.call("cutscene.stop", json!({})).unwrap();
        ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        let sprung = ctx.call("cutscene.skip", json!({})).unwrap();
        assert_eq!(sprung["uebersprungen"], json!(true));
        assert!(sprung["spuren"].as_u64().unwrap() <= 1);
        ctx.call("cutscene.stop", json!({})).unwrap();
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn intro_boot_flow_spielt_gesetzte_folge_und_sonst_stumm() {
        let ctx = m15_welt("boot");
        // Ohne Projekt: ehrlich still — der Player ruehrt sich nicht.
        let stumm = crate::seq::intro_start(&ctx);
        assert_eq!(stumm["gespielt"], json!(false));
        assert_eq!(
            ctx.call("cutscene.status", json!({})).unwrap()["laeuft"],
            json!(false)
        );
        // Projekt anlegen, Folge sichern, als Intro bestimmen.
        ctx.call("project.new", json!({ "name": "Bootwelt" }))
            .unwrap();
        ctx.call("seq.demo", json!({})).unwrap();
        ctx.call("seq.lib.save", json!({ "name": "titel" }))
            .unwrap();
        ctx.call(
            "project.cfg.set",
            json!({ "schluessel": "intro", "wert": "titel" }),
        )
        .unwrap();
        let an = crate::seq::intro_start(&ctx);
        assert_eq!(an["gespielt"], json!(true));
        assert_eq!(an["sequenz"], json!("titel"));
        let status = ctx.call("cutscene.status", json!({})).unwrap();
        assert_eq!(status["laeuft"], json!(true));
        assert_eq!(status["sequenz"], json!("titel"));
        assert_eq!(
            status["ui_versteckt"],
            json!(true),
            "das Intro raeumt die Flaeche"
        );
        // Skip gibt sauber frei: Endstellung wirkt, der Player schweigt.
        ctx.call("cutscene.skip", json!({})).unwrap();
        assert_eq!(
            ctx.call("cutscene.status", json!({})).unwrap()["laeuft"],
            json!(false)
        );
        // Unbekannte Intro-Folge: ehrlich nicht gespielt, still.
        ctx.call(
            "project.cfg.set",
            json!({ "schluessel": "intro", "wert": "gespenst" }),
        )
        .unwrap();
        let fehl = crate::seq::intro_start(&ctx);
        assert_eq!(fehl["gespielt"], json!(false));
        assert!(fehl["grund"].as_str().unwrap().contains("lesen"));
        assert_eq!(
            ctx.call("cutscene.status", json!({})).unwrap()["laeuft"],
            json!(false)
        );
        // Leerer Wert ist auch kein Intro.
        ctx.call(
            "project.cfg.set",
            json!({ "schluessel": "intro", "wert": "  " }),
        )
        .unwrap();
        assert_eq!(crate::seq::intro_start(&ctx)["gespielt"], json!(false));
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn editen_sind_undo_sicher() {
        let (ctx, id) = welt();
        ctx.call("seq.from_text", json!({ "text": rezept(id) }))
            .unwrap();
        // Key setzen ersetzt mittig, undo bringt den alten Wert zurueck.
        ctx.call(
            "seq.key.set",
            json!({ "spur": "fahrt", "t": 2.0, "wert": { "position": [9.0, 2.0, 6.0], "yaw": 0.0, "pitch": 0.0 } }),
        )
        .unwrap();
        let s = ctx
            .call("seq.sample", json!({ "spur": "fahrt", "t": 2.0 }))
            .unwrap();
        assert_eq!(s["wert"]["position"][0], json!(9.0));
        ctx.call("editor.undo", json!({})).unwrap();
        let s = ctx
            .call("seq.sample", json!({ "spur": "fahrt", "t": 2.0 }))
            .unwrap();
        assert_eq!(s["wert"]["position"][0], json!(4.0));
        // Spur entfernen und zurueck.
        ctx.call("seq.track.remove", json!({ "spur": "clip" }))
            .unwrap();
        assert!(ctx
            .call("seq.sample", json!({ "spur": "clip", "t": 0.0 }))
            .is_err());
        ctx.call("editor.undo", json!({})).unwrap();
        let s = ctx
            .call("seq.sample", json!({ "spur": "clip", "t": 0.0 }))
            .unwrap();
        assert_eq!(s["wert"]["zeit"], json!(0.25));
    }

    #[test]
    fn fehlerhafte_rezepturen_verwerfen_sauber() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        // Unbekanntes Wort, fehlende Spur, Eigenschaft ohne Entity.
        assert!(ctx
            .call("seq.from_text", json!({ "text": "blubb camera" }))
            .is_err());
        assert!(ctx
            .call(
                "seq.from_text",
                json!({ "text": "key fehlt 0.0 pos 1 2 3" })
            )
            .is_err());
        assert!(ctx
            .call("seq.from_text", json!({ "text": "spur tor property" }))
            .is_err());
        // Nichts davon hat das Dokument angefasst oder Historie gefuellt.
        let out = ctx.call("seq.get", json!({})).unwrap();
        assert_eq!(out["spuren"].as_array().unwrap().len(), 0);
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(0));
    }

    #[test]
    fn audio_spur_schaltet_die_lebende_engine() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        // Ereignis und Audio-Spur anlegen.
        ctx.call("audio.demo", json!({})).unwrap();
        ctx.call("seq.track.add", json!({ "spur": "klang", "art": "audio" }))
            .unwrap();
        ctx.call(
            "seq.key.set",
            json!({ "spur": "klang", "t": 0.5, "wert": { "event": "tick", "an": true } }),
        )
        .unwrap();
        ctx.call(
            "seq.key.set",
            json!({ "spur": "klang", "t": 1.5, "wert": { "event": "tick", "an": false } }),
        )
        .unwrap();
        // Vor t=0.5 keine Stimme; bei 0.6 startet der Takt eine Stimme.
        assert_eq!(
            ctx.call("audio.get", json!({})).unwrap()["stimmen"],
            json!(0)
        );
        ctx.call("seq.apply", json!({ "t": 0.6 })).unwrap();
        assert_eq!(
            ctx.call("audio.get", json!({})).unwrap()["stimmen"],
            json!(1)
        );
        // Spur aus bei t=1.6 stoppt die Stimme wieder.
        ctx.call("seq.apply", json!({ "t": 1.6 })).unwrap();
        assert_eq!(
            ctx.call("audio.get", json!({})).unwrap()["stimmen"],
            json!(0)
        );
        // Die Wiedergabe schrieb nie Historie — nur Demo-Edit, Spur und
        // zwei Keys zaehlen (seq.apply ist Wiedergabe, kein Edit).
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(4), "{hist}");
    }

    #[test]
    fn formpruefung_halt_falsche_werte_ab() {
        let (ctx, id) = welt();
        ctx.call("seq.track.add", json!({ "spur": "s", "art": "camera" }))
            .unwrap();
        // Kamera-Wert ohne position: Fehler, kein Historien-Eintrag.
        assert!(ctx
            .call(
                "seq.key.set",
                json!({ "spur": "s", "t": 1.0, "wert": { "yaw": 1.0 } })
            )
            .is_err());
        ctx.call("seq.key.set", json!({ "spur": "s", "t": 1.0, "wert": { "position": [1.0, 2.0, 3.0], "yaw": 0.0, "pitch": 0.0 } }))
            .unwrap();
        let s = ctx
            .call("seq.sample", json!({ "spur": "s", "t": 9.0 }))
            .unwrap();
        assert_eq!(s["wert"]["position"], json!([1.0, 2.0, 3.0]));
        let _ = id;
    }

    // ── M15-6: Text → Cutscene ─────────────────────────────────────────
    //
    // Dieselbe Transport-Zelle wie die Audio-KI (Box AG/AI): die Tests
    // stellen einen localhost-Mock ein und rufen genau die Tuer, die
    // auch das Panel klickt.

    /// Mini-Mock-Endpunkt: eine Verbindung pro Anfrage, OpenAI-Leib
    /// mit vorgegebenem Inhalt (dasselbe Muster wie in context.rs).
    fn regie_mock(inhalt: &'static str) -> u16 {
        use std::io::{Read, Write};
        let lauscher = std::net::TcpListener::bind("127.0.0.1:0").expect("Mock-Port");
        let port = lauscher.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for verbindung in lauscher.incoming() {
                let Ok(mut strom) = verbindung else {
                    continue;
                };
                let mut puffer: Vec<u8> = Vec::new();
                let mut byte = [0u8; 1];
                let mut kopf = String::new();
                loop {
                    match strom.read(&mut byte) {
                        Ok(0) => break,
                        Ok(_) => {
                            puffer.push(byte[0]);
                            if puffer.ends_with(b"\r\n\r\n") {
                                kopf = String::from_utf8_lossy(&puffer).to_lowercase();
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                if kopf.is_empty() {
                    continue;
                }
                let laenge = kopf
                    .lines()
                    .find_map(|l| {
                        l.trim()
                            .strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                let mut leib = vec![0u8; laenge];
                if laenge > 0 && strom.read_exact(&mut leib).is_err() {
                    continue;
                }
                let antwort = json!({ "choices": [{ "message": { "content": inhalt } }] });
                let text = antwort.to_string();
                let senden = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                    text.len(),
                    text
                );
                let _ = strom.write_all(senden.as_bytes());
                let _ = strom.flush();
            }
        });
        port
    }

    /// Kontext, dessen eine Provider-Zelle auf den Mock zeigt.
    fn regie_welt(inhalt: &'static str) -> EditorContext {
        let port = regie_mock(inhalt);
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        ctx.call(
            "agent.config",
            json!({
                "kind": "openai",
                "base_url": format!("http://127.0.0.1:{port}"),
                "model": "regie-test",
            }),
        )
        .expect("Provider gesetzt");
        ctx
    }

    #[test]
    fn regie_ohne_provider_scheitert_ehrlich_und_laesst_dokument_heil() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let vorher = ctx.call("seq.get", json!({})).unwrap();
        let fehler = ctx
            .call(
                "seq.ai.direct",
                json!({ "text": "Drohnenflug auf den Turm." }),
            )
            .unwrap_err();
        assert!(fehler.contains("kein Provider"), "{fehler}");
        assert_eq!(
            ctx.call("seq.get", json!({})).unwrap(),
            vorher,
            "ohne Provider darf nichts angefasst sein"
        );
    }

    #[test]
    fn regie_ohne_satz_stoert_das_modell_nicht() {
        // Kein Mock, kein Provider: die Tuer muss vor dem Transport
        // ablehnen — sonst haengte dieser Test am Verbindungsversuch.
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let fehler = ctx
            .call("seq.ai.direct", json!({ "text": "   " }))
            .unwrap_err();
        assert!(fehler.contains("Satz"), "{fehler}");
    }

    #[test]
    fn regie_aus_dem_mock_wird_folge_und_undo_holt_zurueck() {
        // Eingekleidert in Plauder-Text und Markdown-Zaun — genau das
        // liefert ein echtes Modell; der Extraktor muss den Kern finden.
        let ctx = regie_welt(concat!(
            "Selbstverstaendlich:\n```json\n",
            "{\"titel\":\"Anflug\",\"einstellungen\":[",
            "{\"zeit\":0.0,\"bild\":\"kalte Totale\"},",
            "{\"zeit\":2.0,\"bild\":\"Gesicht im Licht\"}],",
            "\"rezept\":\"spur blick camera\\n",
            "key blick 0.0 pos -6 3 8 yaw 0.7 pitch -0.1\\n",
            "key blick 2.0 pos 0 2 4 yaw 0.0 pitch -0.05\"}\n",
            "```"
        ));
        let vorher = ctx.call("seq.get", json!({})).unwrap();
        let bericht = ctx
            .call(
                "seq.ai.direct",
                json!({ "text": "Ein Drohnenflug naehert sich nachts einem Turm." }),
            )
            .expect("Regie-Vorschlag");
        assert_eq!(bericht["quelle"], json!("assistent"));
        assert_eq!(bericht["titel"], json!("Anflug"));
        assert_eq!(bericht["einstellungen"].as_array().unwrap().len(), 2);
        assert_eq!(bericht["spuren"].as_array().unwrap().len(), 1);
        assert_eq!(bericht["dauer"], json!(2.0));
        let zustand = ctx.call("seq.get", json!({})).unwrap();
        assert_eq!(zustand["spuren"][0]["name"], json!("blick"));
        assert_eq!(zustand["spuren"][0]["keys"], json!(2));
        assert_eq!(zustand["dauer"], json!(2.0));
        //undo nimmt den Vorschlag zurueck — der Weg ist normaler Historien-Edit.
        ctx.call("editor.undo", json!({})).expect("undo");
        assert_eq!(
            ctx.call("seq.get", json!({})).unwrap(),
            vorher,
            "undo muss das alte Dokument zuruecksetzen"
        );
    }

    #[test]
    fn der_auftakt_fuehrt_regie_und_kapitel_gehen_an() {
        // M28 Kiste 1: ein Satz wird Folge, und die ueberquerten
        // Signal-Keys geben die Kapitelwechsel an das Gameplay —
        // die ganze Kette laeuft durch die Tueren, kein Panel noetig.
        let ctx = regie_welt(concat!(
            "```json\n",
            "{\"titel\":\"Ein Tag im Hafen\",\"einstellungen\":[",
            "{\"zeit\":0.0,\"bild\":\"Kran im Morgenlicht\"},",
            "{\"zeit\":1.5,\"bild\":\"Kai erwacht\"}],",
            "\"rezept\":\"spur blick camera\\n",
            "key blick 0.0 pos -6 3 8 yaw 0.7 pitch -0.1\\n",
            "key blick 1.5 pos 0 2 4 yaw 0.0 pitch -0.05\\n",
            "spur kapitel signal\\n",
            "key kapitel 1.0 sende kapitel_kran\\n",
            "key kapitel 2.0 sende kapitel_kai\\n\"}\n",
            "```"
        ));
        let vorher = ctx.call("seq.get", json!({})).unwrap();
        let bericht = ctx
            .call(
                "seq.ai.direct",
                json!({ "text": "Ein Tag im Hafen: erst erwacht der Kran, dann der Kai." }),
            )
            .expect("der Auftakt fuehrt Regie");
        assert_eq!(bericht["quelle"], json!("assistent"));
        assert_eq!(bericht["titel"], json!("Ein Tag im Hafen"));
        assert_eq!(bericht["spuren"].as_array().unwrap().len(), 2);
        assert_eq!(bericht["dauer"], json!(2.0));
        // Die Wiedergabe reitet die Kapitelmarken: jeder Wechsel kommt
        // genau einmal in der Kasse an und wird dort abgeholt.
        ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        let schritt = ctx.call("cutscene.tick", json!({ "dt": 1.2 })).unwrap();
        assert_eq!(schritt["cues"], json!(1));
        let poll = ctx.call("signal.poll", json!({})).unwrap();
        assert_eq!(poll["anzahl"], json!(1));
        assert_eq!(poll["signale"][0]["signal"], json!("kapitel_kran"));
        assert_eq!(
            ctx.call("signal.poll", json!({})).unwrap()["anzahl"],
            json!(0),
            "die Kasse meldet jedes Kapitel nur einmal"
        );
        let schritt = ctx.call("cutscene.tick", json!({ "dt": 1.0 })).unwrap();
        assert_eq!(schritt["cues"], json!(1));
        let poll = ctx.call("signal.poll", json!({})).unwrap();
        assert_eq!(poll["signale"][0]["signal"], json!("kapitel_kai"));
        assert_eq!(
            ctx.call("signal.peek", json!({})).unwrap()["anzahl"],
            json!(0)
        );
        // Undo nimmt den ganzen Auftakt zurueck — die Kasse bleibt,
        // was sie holte, das Dokument wird heil.
        ctx.call("editor.undo", json!({})).expect("undo");
        assert_eq!(ctx.call("seq.get", json!({})).unwrap(), vorher);
    }

    #[test]
    fn die_leute_patrouillieren_und_horn_erweckt_die_wache() {
        // M28 Kiste 3: die Leute der Tour. Eine Wache schlaeft am Rand
        // eines Nav-Rasters mit Mauer und Gasse; ein Verhaltensgraph
        // wartet auf dem Blackboard. Ein Audio-Key der Eroeffnung
        // ertont in der lebenden Engine, Gameplay liest ihn und
        // zündet die Wecke — von da an patrouilliert die Wache um die
        // Mauer, und zwei Maschinen laufen bitgleich dieselbe Runde.
        fn choreografie() -> (Vec<u32>, Vec<String>) {
            let ctx = EditorContext::new(glam::Vec3::ZERO);
            let wache = {
                let mut w = ctx.world.lock().unwrap();
                let e = w.spawn();
                w.insert(
                    e,
                    Transform {
                        translation: [1.5, 0.0, 1.5],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        scale: [1.0, 1.0, 1.0],
                    },
                );
                e.index()
            };
            ctx.call("audio.demo", json!({})).unwrap();
            ctx.call("nav.new", json!({ "columns": 12, "rows": 12, "cell": 1.0 }))
                .unwrap();
            ctx.call("nav.block.rect", json!({ "min": [4, 0], "max": [6, 10] }))
                .unwrap();
            ctx.call(
                "behavior.state.add",
                json!({ "name": "Schlaf", "anfang": true }),
            )
            .unwrap();
            ctx.call("behavior.state.add", json!({ "name": "Patrouille" }))
                .unwrap();
            ctx.call(
                "behavior.transition.add",
                json!({ "von": "Schlaf", "nach": "Patrouille",
                        "variable": "geweckt", "op": "ge", "wert": 1.0 }),
            )
            .unwrap();
            ctx.call(
                "behavior.var.set",
                json!({ "name": "geweckt", "wert": 0.0 }),
            )
            .unwrap();
            // Das Ziel ist deklariert und steht anfangs auf des Waechters
            // eigenen Fussen — schlafend plant er einen Nichts-Pfad.
            ctx.call("behavior.var.set", json!({ "name": "ziel_x", "wert": 1.5 }))
                .unwrap();
            ctx.call("behavior.var.set", json!({ "name": "ziel_z", "wert": 1.5 }))
                .unwrap();
            ctx.call(
                "behavior.action.add",
                json!({ "zustand": "Patrouille", "aktion": "set",
                        "variable": "ziel_x", "wert": 10.5 }),
            )
            .unwrap();
            ctx.call(
                "behavior.action.add",
                json!({ "zustand": "Patrouille", "aktion": "set",
                        "variable": "ziel_z", "wert": 1.5 }),
            )
            .unwrap();
            ctx.call(
                "behavior.action.add",
                json!({ "zustand": "Patrouille", "aktion": "emit",
                        "token": "horn_hoert" }),
            )
            .unwrap();
            assert_eq!(
                ctx.call("behavior.validate", json!({})).unwrap()["ok"],
                json!(true)
            );
            // Die Simulation auf den Dokumentanfang stellen, dann den
            // Koerper heften: schlafend ruehrt sich die Wache nicht.
            ctx.call("behavior.reset", json!({})).unwrap();
            ctx.call(
                "behavior.bind",
                json!({ "entity": wache, "geschwindigkeit": 2.0 }),
            )
            .unwrap();
            let schlaf = ctx.call("behavior.tick", json!({ "dt": 0.5 })).unwrap();
            assert_eq!(schlaf["aktuell"], json!("Schlaf"), "{schlaf}");
            assert_eq!(schlaf["position"], json!([1.5, 1.5]), "{schlaf}");
            assert_eq!(schlaf["pfad_punkte"], json!(0), "{schlaf}");
            // Die Eroeffnung laeutet genau einen Audio-Key an.
            ctx.call(
                "seq.track.add",
                json!({ "spur": "hornspur", "art": "audio" }),
            )
            .unwrap();
            ctx.call(
                "seq.key.set",
                json!({ "spur": "hornspur", "t": 0.5,
                        "wert": { "event": "tick", "an": true } }),
            )
            .unwrap();
            ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
            let takt = ctx.call("cutscene.tick", json!({ "dt": 0.6 })).unwrap();
            assert_eq!(takt["cues"], json!(1), "{takt}");
            // Gameplay hoert die lebende Engine: das Horn-Ereignis klingt.
            let laufende = ctx.call("audio.get", json!({})).unwrap()["laufende"]
                .as_array()
                .unwrap()
                .clone();
            assert!(
                laufende.iter().any(|e| e.as_str() == Some("tick")),
                "der Anschlag ist zu hoeren: {laufende:?}"
            );
            // Die Wecke brennt aufs Blackboard — Gameplay entscheidet,
            // der Graph reagiert nur auf den Wert.
            ctx.behavior_sim
                .lock()
                .unwrap()
                .werte
                .insert("geweckt".to_string(), 1.0);
            let wach = ctx.call("behavior.tick", json!({ "dt": 0.5 })).unwrap();
            assert_eq!(wach["aktuell"], json!("Patrouille"), "{wach}");
            assert!(
                wach["pfad_punkte"].as_u64().unwrap() > 0,
                "der Pfad um die Mauer steht: {wach}"
            );
            let mut proben: Vec<[f32; 2]> = Vec::new();
            let mut erreichte = false;
            for _ in 0..400 {
                let t = ctx.call("behavior.tick", json!({ "dt": 0.5 })).unwrap();
                let pos = t["position"].as_array().unwrap().clone();
                let (x, z) = (pos[0].as_f64().unwrap(), pos[1].as_f64().unwrap());
                proben.push([x as f32, z as f32]);
                // Der A* kennt die Mauer nicht als Durchgang: keine
                // Probe darf auf einer blockierten Zelle stehen.
                let (cx, cz) = (x.floor() as i64, z.floor() as i64);
                assert!(
                    !(4..=6).contains(&cx) || !(0..=10).contains(&cz),
                    "Probe ({x},{z}) steht in der Mauer"
                );
                if x == 10.5 && z == 1.5 {
                    erreichte = true;
                    break;
                }
            }
            assert!(erreichte, "die Patrouille erreicht den Kai-Punkt");
            let spur = ctx.behavior_sim.lock().unwrap().spur.clone();
            let buch = proben
                .iter()
                .flat_map(|p| [p[0].to_bits(), p[1].to_bits()])
                .collect();
            (buch, spur)
        }
        let (buch_a, spur_a) = choreografie();
        let (buch_b, spur_b) = choreografie();
        assert_eq!(buch_a, buch_b, "zwei Maschinen, bitgleich dieselbe Runde");
        assert_eq!(spur_a, spur_b, "und bitgleich dieselbe Spur");
        assert!(
            spur_a.iter().any(|s| s == "Schlaf -> Patrouille"),
            "{spur_a:?}"
        );
        assert!(spur_a.iter().any(|s| s == "emit horn_hoert"), "{spur_a:?}");
    }

    #[test]
    fn der_look_wird_live_nacheditiert_und_die_kamera_laeuft() {
        // M28 Kiste 4: der Look. Die Kamera faehrt ihren Track, und
        // mitten im Shot wird durch die Panel-Tueren nacheditiert: der
        // Funkenregen bekommt eine hoehere Rate (Knoten umgeschrieben,
        // Vorschau neu angestellt), der Rumpf wird lackiert (ein
        // Zahlen-Knoten senkt die Rauhe, das Kompilat aendert sich),
        // und der Nebelstrahl dimmt dichter. Die Kamera laeuft dabei
        // unverdrossen weiter, Undo nimmt die Lackierung zurueck, und
        // zwei Maschinen notieren bitgleich dasselbe Logbuch.
        fn hash_str(s: &str) -> u64 {
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for b in s.as_bytes() {
                h ^= *b as u64;
                h = h.wrapping_mul(0x100_0000_01b3);
            }
            h
        }
        fn bits(v: f64) -> u64 {
            v.to_bits()
        }
        fn choreografie() -> Vec<u64> {
            let ctx = EditorContext::new(glam::Vec3::ZERO);
            let mut buch = Vec::new();
            // Der Kameraweg: zwei Keys, die Wiedergabe faehrt sie.
            ctx.call("seq.track.add", json!({ "spur": "fahrt", "art": "camera" }))
                .unwrap();
            ctx.call(
                "seq.key.set",
                json!({ "spur": "fahrt", "t": 0.0,
                        "wert": { "position": [0.0, 2.0, 8.0], "yaw": 0.0, "pitch": 0.0 } }),
            )
            .unwrap();
            ctx.call(
                "seq.key.set",
                json!({ "spur": "fahrt", "t": 2.0,
                        "wert": { "position": [8.0, 2.0, 4.0], "yaw": 0.0, "pitch": 0.0 } }),
            )
            .unwrap();
            // Funken: Emitter an Schwerkraft geknuepft, Vorschau laeuft.
            let brunnen = ctx
                .call("vfx.node.add", json!({ "typ": "emit", "rate": 20.0 }))
                .unwrap();
            let e = brunnen["id"].as_u64().unwrap() as u32;
            let g = ctx
                .call("vfx.node.add", json!({ "typ": "gravity" }))
                .unwrap()["id"]
                .as_u64()
                .unwrap() as u32;
            ctx.call("vfx.link", json!({ "from": e, "to": g })).unwrap();
            ctx.call("vfx.play", json!({})).unwrap();
            for _ in 0..30 {
                ctx.call("vfx.step", json!({ "dt": 1.0 / 60.0 })).unwrap();
            }
            let funken_vor = ctx.call("vfx.get", json!({})).unwrap()["teilchen"]
                .as_f64()
                .unwrap();
            buch.push(bits(funken_vor));
            // Der Shot laeuft: die Kamera setzt sich in Bewegung.
            ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
            let takt = ctx.call("cutscene.tick", json!({ "dt": 0.5 })).unwrap();
            assert_eq!(takt["laeuft"], json!(true), "{takt}");
            let kam1 = ctx.call("editor.camera.get", json!({})).unwrap();
            buch.push(bits(kam1["position"]["x"].as_f64().unwrap()));
            // Live nacheditiert: der Funkenregen bekommt mehr Saat.
            ctx.call(
                "vfx.node.set",
                json!({ "id": e, "typ": "emit", "rate": 200.0 }),
            )
            .unwrap();
            ctx.call("vfx.stop", json!({})).unwrap();
            ctx.call("vfx.play", json!({})).unwrap();
            for _ in 0..30 {
                ctx.call("vfx.step", json!({ "dt": 1.0 / 60.0 })).unwrap();
            }
            let funken_nach = ctx.call("vfx.get", json!({})).unwrap()["teilchen"]
                .as_f64()
                .unwrap();
            buch.push(bits(funken_nach));
            assert!(
                funken_nach > funken_vor,
                "die hoehere Rate muss mehr Funken saeen: {funken_vor} -> {funken_nach}"
            );
            // Die Kamera laeuft unterdessen weiter.
            ctx.call("cutscene.tick", json!({ "dt": 0.5 })).unwrap();
            let kam2 = ctx.call("editor.camera.get", json!({})).unwrap();
            buch.push(bits(kam2["position"]["x"].as_f64().unwrap()));
            assert!(
                kam2["position"]["x"].as_f64() > kam1["position"]["x"].as_f64(),
                "kein Edit darf die Kamera anhalten: {kam1} -> {kam2}"
            );
            // Der Rumpf wird lackiert: ein Zahlen-Knoten senkt die Rauhe,
            // und das Kompilat schreibt anderes WGSL.
            ctx.call("material.demo", json!({})).unwrap();
            let rauh_vor = ctx
                .call("material.eval", json!({ "kanal": "rauh" }))
                .unwrap()["wert"]
                .as_f64()
                .unwrap();
            let wgsl_vor = hash_str(&ctx.call("material.compile", json!({})).unwrap().to_string());
            ctx.call("material.node.set", json!({ "knoten": 2, "wert": 0.08 }))
                .unwrap();
            let rauh_nach = ctx
                .call("material.eval", json!({ "kanal": "rauh" }))
                .unwrap()["wert"]
                .as_f64()
                .unwrap();
            let wgsl_nach = hash_str(&ctx.call("material.compile", json!({})).unwrap().to_string());
            buch.push(bits(rauh_vor));
            buch.push(bits(rauh_nach));
            buch.push(wgsl_vor);
            buch.push(wgsl_nach);
            assert!(rauh_nach < rauh_vor, "die Lackierung muss glatter machen");
            assert_ne!(wgsl_vor, wgsl_nach, "das Kompilat folgt dem Graphen");
            ctx.call("cutscene.tick", json!({ "dt": 0.5 })).unwrap();
            let kam3 = ctx.call("editor.camera.get", json!({})).unwrap();
            buch.push(bits(kam3["position"]["x"].as_f64().unwrap()));
            assert!(
                kam3["position"]["x"].as_f64() > kam2["position"]["x"].as_f64(),
                "{kam3}"
            );
            // Der Nebel wird dichter gestellt: derselbe Strahl, streng
            // tiefere Transmittanz, der Stempel bitstabil.
            let licht = |dichte: f64| {
                ctx.call(
                    "nebel.strahl",
                    json!({ "auge": [0.0, 2.0, 8.0], "blick": [0.0, -0.05, -1.0],
                            "dichte": dichte, "raster_x": 8, "raster_y": 6, "raster_z": 8 }),
                )
                .unwrap()
            };
            let duenn = licht(0.05);
            let dicht = licht(1.5);
            buch.push(bits(duenn["transmittanz"].as_f64().unwrap()));
            buch.push(bits(dicht["transmittanz"].as_f64().unwrap()));
            assert!(
                dicht["transmittanz"].as_f64() < duenn["transmittanz"].as_f64(),
                "dichterer Nebel laesst weniger Licht durch"
            );
            assert_eq!(
                duenn["stempel"],
                licht(0.05)["stempel"],
                "derselbe Knopf, zweimal bitgleich"
            );
            // Der Shot endet auf dem letzten Key.
            let fertig = ctx.call("cutscene.tick", json!({ "dt": 0.6 })).unwrap();
            assert_eq!(fertig["fertig"], json!(true), "{fertig}");
            let kam4 = ctx.call("editor.camera.get", json!({})).unwrap();
            buch.push(bits(kam4["position"]["x"].as_f64().unwrap()));
            assert_eq!(kam4["position"]["x"], json!(8.0), "{kam4}");
            assert_eq!(kam4["position"]["z"], json!(4.0), "{kam4}");
            // Undo nimmt die Lackierung zurueck — der Wert steht wieder
            // auf dem alten Glanz.
            ctx.call("editor.undo", json!({})).expect("undo");
            let rauh_undo = ctx
                .call("material.eval", json!({ "kanal": "rauh" }))
                .unwrap()["wert"]
                .as_f64()
                .unwrap();
            assert_eq!(bits(rauh_undo), bits(rauh_vor), "Undo stellt den Glanz her");
            buch
        }
        let buch_a = choreografie();
        let buch_b = choreografie();
        assert_eq!(buch_a, buch_b, "zwei Maschinen, bitgleich dasselbe Logbuch");
    }

    #[test]
    fn die_uebergabe_springt_zum_ende_und_das_spiel_laeuft_weiter() {
        // M28 Kiste 5: die Uebergabe. Mitten im Spiel laeuft eine
        // Cutscene an — die Kamera-Spur sperrt die Eingabe, der
        // UI-Anspruch verbirgt die Flaeche. Die Welt tickt durch
        // dieselben Tueren weiter: der Profiler zaehlt Frames auch
        // hinter der Blende, die Wache geht ihre Runden, das
        // Uebergabe-Signal liegt in der Kasse. Dann drueckt die
        // Spielerin Esc: der Sprung setzt die Endstellung, nimmt die
        // Sperren — und Gameplay laeuft durch genau dieselben Tueren
        // weiter: neuer Wegpunkt, neue Kamerafahrt, der Profiler
        // meldet alle Frames. Zwei Maschinen notieren bitgleich
        // dasselbe Uebergabeprotokoll.
        fn uebergabe() -> Vec<u64> {
            let ctx = EditorContext::new(glam::Vec3::ZERO);
            let mut buch = Vec::new();
            let wache = {
                let mut w = ctx.world.lock().unwrap();
                let e = w.spawn();
                w.insert(
                    e,
                    Transform {
                        translation: [1.5, 0.0, 1.5],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        scale: [1.0, 1.0, 1.0],
                    },
                );
                e.index()
            };
            ctx.call("nav.new", json!({ "columns": 12, "rows": 12, "cell": 1.0 }))
                .unwrap();
            ctx.call(
                "behavior.state.add",
                json!({ "name": "Patrouille", "anfang": true }),
            )
            .unwrap();
            ctx.call("behavior.var.set", json!({ "name": "ziel_x", "wert": 1.5 }))
                .unwrap();
            ctx.call("behavior.var.set", json!({ "name": "ziel_z", "wert": 1.5 }))
                .unwrap();
            assert_eq!(
                ctx.call("behavior.validate", json!({})).unwrap()["ok"],
                json!(true)
            );
            ctx.call("behavior.reset", json!({})).unwrap();
            ctx.call(
                "behavior.bind",
                json!({ "entity": wache, "geschwindigkeit": 2.0 }),
            )
            .unwrap();
            // Das Spiel laeuft: zehn Frame notiert die Hauptschleife,
            // die Wache steht auf ihrem Punkt.
            for _ in 0..10 {
                ctx.call("prof.frame", json!({ "ms": 16.0 })).unwrap();
            }
            ctx.call("behavior.tick", json!({ "dt": 0.25 })).unwrap();
            buch.push(
                ctx.call("prof.get", json!({})).unwrap()["frames"]
                    .as_u64()
                    .unwrap(),
            );
            // Mitten im Spiel beginnt die Cutscene: Kamerafahrt mit
            // Uebergabe-Signal bei der halben Zeit.
            ctx.call("seq.track.add", json!({ "spur": "blick", "art": "camera" }))
                .unwrap();
            ctx.call(
                "seq.key.set",
                json!({ "spur": "blick", "t": 0.0,
                        "wert": { "position": [0.0, 2.0, 8.0], "yaw": 0.0, "pitch": 0.0 } }),
            )
            .unwrap();
            ctx.call(
                "seq.key.set",
                json!({ "spur": "blick", "t": 2.0,
                        "wert": { "position": [8.0, 2.0, 4.0], "yaw": 0.0, "pitch": 0.0 } }),
            )
            .unwrap();
            ctx.call("seq.track.add", json!({ "spur": "akt", "art": "signal" }))
                .unwrap();
            ctx.call(
                "seq.key.set",
                json!({ "spur": "akt", "t": 1.0, "wert": { "signal": "vorhang" } }),
            )
            .unwrap();
            ctx.call("cutscene.play", json!({ "ui": true, "blende": 0.0 }))
                .unwrap();
            let waechter = ctx.call("cutscene.status", json!({})).unwrap();
            assert_eq!(waechter["eingabe_gesperrt"], json!(true), "{waechter}");
            assert_eq!(waechter["ui_versteckt"], json!(true), "{waechter}");
            // Hinter der Blende laeuft die Welt durch dieselben Tueren:
            // Profiler notiert weiter, die Wache tickt ungestoert.
            for _ in 0..5 {
                ctx.call("prof.frame", json!({ "ms": 16.0 })).unwrap();
            }
            ctx.call("behavior.tick", json!({ "dt": 0.5 })).unwrap();
            let takt = ctx.call("cutscene.tick", json!({ "dt": 1.2 })).unwrap();
            assert_eq!(takt["cues"], json!(1), "{takt}");
            let hol = ctx.call("signal.poll", json!({})).unwrap();
            assert_eq!(hol["anzahl"], json!(1), "{hol}");
            assert_eq!(hol["signale"][0]["signal"], json!("vorhang"), "{hol}");
            buch.push(hol["anzahl"].as_u64().unwrap());
            buch.push(
                ctx.call("prof.get", json!({})).unwrap()["frames"]
                    .as_u64()
                    .unwrap(),
            );
            // Esc: der Sprung setzt die Endstellung und entlaesst die
            // Eingabe — die Uebergabe ist vollzogen.
            let sprung = ctx.call("cutscene.skip", json!({})).unwrap();
            assert_eq!(sprung["uebersprungen"], json!(true), "{sprung}");
            let ende = ctx.call("cutscene.status", json!({})).unwrap();
            assert_eq!(ende["laeuft"], json!(false), "{ende}");
            assert_eq!(ende["eingabe_gesperrt"], json!(false), "{ende}");
            assert_eq!(ende["ui_versteckt"], json!(false), "{ende}");
            assert_eq!(ende["meldung"], json!("übersprungen"), "{ende}");
            // Der Sprung feuert keine Kante nach — die Kasse bleibt leer.
            assert_eq!(
                ctx.call("signal.peek", json!({})).unwrap()["anzahl"],
                json!(0)
            );
            let kam_ende = ctx.call("editor.camera.get", json!({})).unwrap();
            buch.push(kam_ende["position"]["x"].as_f64().unwrap().to_bits());
            assert_eq!(kam_ende["position"]["x"], json!(8.0), "{kam_ende}");
            // Gameplay laeuft durch dieselben Tueren weiter: neuer
            // Wegpunkt auf dem Blackboard, die Wache marschiert, die
            // Kamerafaehre übernimmt wieder die Spieleingabe.
            {
                let mut sim = ctx.behavior_sim.lock().unwrap();
                sim.werte.insert("ziel_x".to_string(), 10.5);
                sim.werte.insert("ziel_z".to_string(), 1.5);
            }
            let mut x = 1.5;
            let mut z = 1.5;
            for _ in 0..100 {
                let t = ctx.call("behavior.tick", json!({ "dt": 0.5 })).unwrap();
                let pos = t["position"].as_array().unwrap();
                x = pos[0].as_f64().unwrap();
                z = pos[1].as_f64().unwrap();
                if x == 10.5 && z == 1.5 {
                    break;
                }
            }
            assert_eq!(
                (x, z),
                (10.5, 1.5),
                "die Wache geht nach der Uebergabe weiter"
            );
            buch.push(x.to_bits());
            buch.push(z.to_bits());
            ctx.call("editor.camera.set", json!({ "x": 4.0, "yaw": 0.5 }))
                .unwrap();
            let kam_spiel = ctx.call("editor.camera.get", json!({})).unwrap();
            assert_eq!(kam_spiel["position"]["x"], json!(4.0), "{kam_spiel}");
            buch.push(kam_spiel["position"]["x"].as_f64().unwrap().to_bits());
            for _ in 0..3 {
                ctx.call("prof.frame", json!({ "ms": 16.0 })).unwrap();
            }
            let profil = ctx.call("prof.get", json!({})).unwrap();
            assert_eq!(profil["frames"], json!(18), "{profil}");
            buch.push(profil["frames"].as_u64().unwrap());
            buch.push(profil["fps"].as_f64().unwrap().to_bits());
            buch
        }
        let buch_a = uebergabe();
        let buch_b = uebergabe();
        assert_eq!(
            buch_a, buch_b,
            "zwei Maschinen, bitgleich dasselbe Uebergabeprotokoll"
        );
    }

    #[test]
    fn regie_unlesbare_rezeptur_laesst_dokument_heil() {
        // 'pos 1 2' fehlt die dritte Zahl: der Parser nennt es, bevor
        // das Dokument angefasst wird — keine halben Folgen.
        let ctx = regie_welt(
            "{\"titel\":\"Murks\",\"rezept\":\"spur tanz camera\\nkey tanz 1.0 pos 1 2\\n\"}",
        );
        let vorher = ctx.call("seq.get", json!({})).unwrap();
        let fehler = ctx
            .call("seq.ai.direct", json!({ "text": "irgendwas" }))
            .unwrap_err();
        assert!(fehler.contains("pos"), "{fehler}");
        assert_eq!(ctx.call("seq.get", json!({})).unwrap(), vorher);
    }

    #[test]
    fn regie_plauder_antwort_ohne_json_ist_fehler() {
        let ctx = regie_welt("Ich wuerde eine langsame Fahrt vorschlagen, aber fertig.");
        let vorher = ctx.call("seq.get", json!({})).unwrap();
        let fehler = ctx
            .call("seq.ai.direct", json!({ "text": "fahrt" }))
            .unwrap_err();
        assert!(fehler.contains("JSON"), "{fehler}");
        assert_eq!(ctx.call("seq.get", json!({})).unwrap(), vorher);
    }

    // ── M15-Signal: Aktions- & Signal-Spur ─────────────────────────────

    fn signal_spur(ctx: &EditorContext, spur: &str, keys: &[(f64, &str)]) {
        ctx.call("seq.track.add", json!({ "spur": spur, "art": "signal" }))
            .unwrap();
        for (t, name) in keys {
            ctx.call(
                "seq.key.set",
                json!({ "spur": spur, "t": t, "wert": { "signal": name } }),
            )
            .unwrap();
        }
    }

    #[test]
    fn signal_keys_feuern_beim_ueberqueren_einmal_und_poll_holt_ab() {
        let ctx = m15_welt("signalkasse");
        signal_spur(&ctx, "aktion", &[(1.0, "tor_auf"), (2.0, "wache_ruft")]);
        ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        // Vor 0,5 liegt kein Key — die Kasse bleibt leer.
        let still = ctx.call("cutscene.tick", json!({ "dt": 0.5 })).unwrap();
        assert_eq!(still["cues"], json!(0));
        assert_eq!(
            ctx.call("signal.peek", json!({})).unwrap()["anzahl"],
            json!(0)
        );
        // Der Key bei 1,0 ueberquert — ein Signal, mit Spuren-Notiz.
        let takt = ctx.call("cutscene.tick", json!({ "dt": 0.5 })).unwrap();
        assert_eq!(takt["cues"], json!(1));
        for _ in 0..10 {
            let ruhe = ctx.call("cutscene.tick", json!({ "dt": 0.04 })).unwrap();
            assert_eq!(ruhe["cues"], json!(0), "kein Nachfeuern in der Ruhe");
        }
        let peek = ctx.call("signal.peek", json!({})).unwrap();
        assert_eq!(peek["anzahl"], json!(1));
        assert_eq!(peek["signale"][0]["signal"], json!("tor_auf"));
        assert_eq!(peek["signale"][0]["spur"], json!("aktion"));
        // peek verbraucht nicht, poll meldet und leert — genau einmal.
        assert_eq!(
            ctx.call("signal.peek", json!({})).unwrap()["anzahl"],
            json!(1)
        );
        let poll = ctx.call("signal.poll", json!({})).unwrap();
        assert_eq!(poll["anzahl"], json!(1));
        assert_eq!(
            ctx.call("signal.poll", json!({})).unwrap()["anzahl"],
            json!(0)
        );
        // Durchlaufen bis 2,0: der zweite Key feuert am Taktende.
        let aus = ctx.call("cutscene.tick", json!({ "dt": 1.04 })).unwrap();
        assert_eq!(aus["cues"], json!(1));
        assert_eq!(aus["fertig"], json!(true));
        assert_eq!(
            ctx.call("signal.poll", json!({})).unwrap()["signale"][0]["signal"],
            json!("wache_ruft")
        );
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn scrub_und_skip_lesen_keine_signale_nach() {
        let ctx = m15_welt("kanten");
        ctx.call("seq.demo", json!({})).unwrap();
        signal_spur(&ctx, "aktion", &[(1.0, "tor_auf"), (2.0, "wache_ruft")]);
        // Scrub bis 3,0: Niveau — kein einziges Signal.
        ctx.call("seq.apply", json!({ "t": 3.0 })).unwrap();
        assert_eq!(
            ctx.call("signal.peek", json!({})).unwrap()["anzahl"],
            json!(0),
            "Scrub spielt keine Kanten nach"
        );
        // Skip: bis ans Ende springen — ebenfalls keine Kante.
        ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        let skip = ctx.call("cutscene.skip", json!({})).unwrap();
        assert_eq!(skip["uebersprungen"], json!(true));
        assert_eq!(
            ctx.call("signal.peek", json!({})).unwrap()["anzahl"],
            json!(0),
            "Skip feuert keine Signale"
        );
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn play_start_leert_die_kasse() {
        let ctx = m15_welt("frisch");
        signal_spur(&ctx, "tuer", &[(0.5, "klopf")]);
        ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        ctx.call("cutscene.tick", json!({ "dt": 1.0 })).unwrap();
        assert_eq!(
            ctx.call("signal.peek", json!({})).unwrap()["anzahl"],
            json!(1)
        );
        // Ein zweiter Durchlauf beginnt mit leerer Kasse — nichts
        // laeuft aus der letzten Fahrt in die naechste.
        ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        assert_eq!(
            ctx.call("signal.peek", json!({})).unwrap()["anzahl"],
            json!(0),
            "frische Wiedergabe, frische Kasse"
        );
        ctx.call("cutscene.tick", json!({ "dt": 1.0 })).unwrap();
        assert_eq!(
            ctx.call("signal.poll", json!({})).unwrap()["anzahl"],
            json!(1)
        );
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn umlauf_feuert_signale_am_schwanz_und_am_kopf() {
        let ctx = m15_welt("umlauf-signal");
        signal_spur(&ctx, "puls", &[(0.05, "anfang"), (2.2, "ende")]);
        ctx.call("cutscene.play", json!({ "schleife": true, "blende": 0.0 }))
            .unwrap();
        assert_eq!(
            ctx.call("cutscene.tick", json!({ "dt": 0.1 })).unwrap()["cues"],
            json!(1),
            "anfang ueberquert"
        );
        // Ein Takt ueber die Dauer hinaus: der Playhead ueberquert
        // beim Umlauf den Schwanz (von; dauer] und den Kopf (0; Rest].
        let umlauf = ctx.call("cutscene.tick", json!({ "dt": 2.6 })).unwrap();
        assert_eq!(umlauf["cues"], json!(2), "ende am Schwanz, anfang am Kopf");
        assert_eq!(umlauf["laeuft"], json!(true), "die Schleife spielt weiter");
        assert_eq!(
            ctx.call("cutscene.tick", json!({ "dt": 0.1 })).unwrap()["cues"],
            json!(0),
            "kein Nachfeuern nach dem Umlauf"
        );
        let poll = ctx.call("signal.poll", json!({})).unwrap();
        let namen: Vec<&str> = poll["signale"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["signal"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(namen, vec!["anfang", "ende", "anfang"], "{poll}");
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn signal_rezeptur_und_formpruefung_sitzen() {
        let (ctx, _id) = welt();
        ctx.call(
            "seq.from_text",
            json!({ "text": "spur blick camera\nkey blick 0.0 pos 0 2 6\nspur aktion signal\nkey aktion 1.0 sende tor_auf\n" }),
        )
        .unwrap();
        let stand = ctx.call("seq.get", json!({})).unwrap();
        let art = stand["spuren"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == json!("aktion"))
            .expect("Signalspur");
        assert_eq!(art["art"], json!("signal"));
        assert_eq!(art["keys"], json!(1));
        // Ein Signal mit Daten-Anhang: der Wert kommt komplett an.
        ctx.call(
            "seq.key.set",
            json!({ "spur": "aktion", "t": 2.0, "wert": { "signal": "spawn", "daten": { "einheit": "wache" } } }),
        )
        .unwrap();
        // Falsche Key-Form in der Rezeptur: der Parser nennt 'sende'.
        let fehler = ctx
            .call(
                "seq.from_text",
                json!({ "text": "spur aktion signal\nkey aktion 1.0 rufe tor\n" }),
            )
            .unwrap_err();
        assert!(fehler.contains("sende"), "{fehler}");
        // Formerfassung von aussen: signal-Wert ohne Namen wird abgewehrt.
        let fehler = ctx
            .call(
                "seq.key.set",
                json!({ "spur": "aktion", "t": 3.0, "wert": { "daten": {} } }),
            )
            .unwrap_err();
        assert!(fehler.contains("signal-Wert"), "{fehler}");
    }

    #[test]
    fn daten_anhang_kommt_unchaert_in_der_kasse_an() {
        let ctx = m15_welt("daten");
        ctx.call(
            "seq.track.add",
            json!({ "spur": "aktion", "art": "signal" }),
        )
        .unwrap();
        ctx.call(
            "seq.key.set",
            json!({ "spur": "aktion", "t": 1.0, "wert": { "signal": "spawn", "daten": { "einheit": "wache", "anzahl": 3 } } }),
        )
        .unwrap();
        ctx.call("cutscene.play", json!({ "blende": 0.0 })).unwrap();
        ctx.call("cutscene.tick", json!({ "dt": 1.0 })).unwrap();
        let poll = ctx.call("signal.poll", json!({})).unwrap();
        assert_eq!(poll["signale"][0]["daten"]["einheit"], json!("wache"));
        assert_eq!(poll["signale"][0]["daten"]["anzahl"], json!(3));
        assert_eq!(poll["signale"][0]["t"], json!(1.0));
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    // ── Signature-Kiste: Kamera-Schicht (Curve, Blick, FOV, Range, Blende) ──

    #[test]
    fn die_weiche_kurve_faehrt_weich_und_haelt_die_keys() {
        let ctx = m15_welt("kurve");
        ctx.call(
            "seq.from_text",
            json!({ "text": "spur kurve camera weich\n\
                 key kurve 0.0 pos 0 0 0\n\
                 key kurve 1.0 pos 10 0 0\n\
                 key kurve 2.0 pos 10 10 0\n\
                 key kurve 3.0 pos 20 10 0" }),
        )
        .unwrap();
        let spur = ctx.call("seq.get", json!({})).unwrap()["spuren"][0].clone();
        assert_eq!(spur["weich"], json!(true), "die Rezeptur setzt die Kurve");
        let mitte = ctx
            .call("seq.sample", json!({ "spur": "kurve", "t": 1.5 }))
            .unwrap();
        let p = mitte["wert"]["position"].as_array().unwrap().clone();
        // Catmull-Rom in der Mitte des zweiten Segments: (10, 5) —
        // gleichmäßige Parameterung an symmetrischen Keys.
        assert!((p[0].as_f64().unwrap() - 10.0).abs() < 1e-9, "{p:?}");
        assert!((p[1].as_f64().unwrap() - 5.0).abs() < 1e-9, "{p:?}");
        // Die Keys selbst hält die Kurve auf die Nachkommastelle.
        let halt = ctx
            .call("seq.sample", json!({ "spur": "kurve", "t": 2.0 }))
            .unwrap();
        assert_eq!(
            halt["wert"]["position"],
            json!([10.0, 10.0, 0.0]),
            "die Kurve überläuft keine Key-Stellung"
        );
        // Der Eck-Test, der zeigt: weich != gerade. Bei vier Keys in
        // X-Richtung mit seitlichem Ausleger wellt die Curve über die
        // Gerade hinaus.
        ctx.call(
            "seq.from_text",
            json!({ "text": "spur boge camera weich\n\
                 spur grade camera\n\
                 key boge 0.0 pos 0 0 0\n\
                 key boge 1.0 pos 10 0 0\n\
                 key boge 2.0 pos 20 10 0\n\
                 key boge 3.0 pos 30 0 0\n\
                 key grade 0.0 pos 0 0 0\n\
                 key grade 1.0 pos 10 0 0\n\
                 key grade 2.0 pos 20 10 0\n\
                 key grade 3.0 pos 30 0 0" }),
        )
        .unwrap();
        let b = ctx
            .call("seq.sample", json!({ "spur": "boge", "t": 1.5 }))
            .unwrap();
        let g = ctx
            .call("seq.sample", json!({ "spur": "grade", "t": 1.5 }))
            .unwrap();
        let bp = b["wert"]["position"].as_array().unwrap().clone();
        let gp = g["wert"]["position"].as_array().unwrap().clone();
        // Gerade Mitte zwischen (10,0) und (20,10): (15,5).
        assert_eq!(gp, vec![json!(15.0), json!(5.0), json!(0.0)]);
        // Die Curve wellt darüber hinaus: y > 5.
        assert!(
            bp[1].as_f64().unwrap() > 5.0 + 0.5,
            "die Kurve wellt: {bp:?} vs {gp:?}"
        );
        // Ohne 'weich' bleibt die Gerade die Gerade — der alte Kern.
        ctx.call(
            "seq.from_text",
            json!({ "text": "spur hart camera\n\
                 key hart 0.0 pos 0 0 0 yaw 0.2\n\
                 key hart 2.0 pos 10 0 0 yaw 0.6" }),
        )
        .unwrap();
        let alt = ctx
            .call("seq.sample", json!({ "spur": "hart", "t": 0.5 }))
            .unwrap();
        assert_eq!(
            alt["wert"],
            json!({ "position": [2.5, 0.0, 0.0], "yaw": 0.3, "pitch": 0.0 }),
            "harte Kamera-Keys mischt der Abtaster zeichengleich wie der alte Kern"
        );
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn blick_fov_und_kuerzeste_drehung_dienen_der_kamera() {
        let ctx = m15_welt("blick");
        ctx.call(
            "seq.from_text",
            json!({ "text": "spur auge camera\n\
                 key auge 0.0 pos 0 0 0 blick 0 0 -10 fov 0.9\n\
                 key auge 2.0 pos 0 0 5 blick 5 0 0 fov 0.5" }),
        )
        .unwrap();
        // Die Haltung springt mit dem nächstliegenden Key — nie gemischt.
        let halb = ctx
            .call("seq.sample", json!({ "spur": "auge", "t": 1.0 }))
            .unwrap();
        assert_eq!(halb["wert"]["fov"], json!(0.9));
        assert_eq!(halb["wert"]["blick"], json!([0.0, 0.0, -10.0]));
        let spaet = ctx
            .call("seq.sample", json!({ "spur": "auge", "t": 1.5 }))
            .unwrap();
        assert_eq!(spaet["wert"]["fov"], json!(0.5), "näher am zweiten Key");
        // apply: der Blickpunkt überstimmt Gier/Nick, der FOV sitzt.
        ctx.call("seq.apply", json!({ "t": 0.0 })).unwrap();
        let s = ctx.state.lock().unwrap();
        let vor = s.camera.forward();
        assert!((vor.z + 1.0).abs() < 1e-5, "Blick nach -Z: {vor:?}");
        assert_eq!(s.camera.fov, Some(0.9));
        drop(s);
        // Kürzeste Drehung: von 3,0 nach -3,0 rad quer über π, nicht um die Welt.
        ctx.call(
            "seq.from_text",
            json!({ "text": "spur dreh camera\n\
                 key dreh 0.0 pos 0 0 0 yaw 3.0\n\
                 key dreh 2.0 pos 0 0 0 yaw -3.0" }),
        )
        .unwrap();
        let d = ctx
            .call("seq.sample", json!({ "spur": "dreh", "t": 1.0 }))
            .unwrap();
        let yaw = d["wert"]["yaw"].as_f64().unwrap();
        assert!(yaw > std::f64::consts::PI - 0.01, "{yaw}");
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn die_range_schleift_ihren_bereich_und_sagt_ehrlich_nein() {
        let ctx = m15_welt("range");
        ctx.call("seq.demo", json!({})).unwrap();
        let dauer = ctx.call("seq.get", json!({})).unwrap()["dauer"]
            .as_f64()
            .unwrap();
        assert!(ctx
            .call("cutscene.play", json!({ "von": 2.5, "bis": 1.0 }))
            .unwrap_err()
            .contains("bis"));
        ctx.call(
            "cutscene.play",
            json!({ "bis": 1.0, "blende": 0.0, "schleife": true }),
        )
        .unwrap();
        let status = ctx.call("cutscene.status", json!({})).unwrap();
        assert_eq!(status["range"], json!([0.0, 1.0]), "die Range steht");
        let umlauf = ctx.call("cutscene.tick", json!({ "dt": 1.25 })).unwrap();
        assert_eq!(umlauf["laeuft"], json!(true), "die Range schleift weiter");
        assert!(
            umlauf["zeit"].as_f64().unwrap() < 1.0,
            "der Umlauf bleibt in der Range"
        );
        ctx.call("cutscene.stop", json!({})).unwrap();
        // Ohne Schleife laeuft die Range aus — an ihrem eigenen Ende.
        ctx.call("cutscene.play", json!({ "bis": 1.0, "blende": 0.0 }))
            .unwrap();
        let fertig = ctx.call("cutscene.tick", json!({ "dt": dauer })).unwrap();
        assert_eq!(fertig["fertig"], json!(true));
        assert!((fertig["zeit"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        // Skip springt ans Range-Ende, nicht ans nackte Folgenende.
        ctx.call("cutscene.play", json!({ "bis": 1.0, "blende": 0.0 }))
            .unwrap();
        let sprung = ctx.call("cutscene.skip", json!({})).unwrap();
        assert!((sprung["zeit"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn die_blendenzone_hoelt_auch_beim_sprung_in_die_folge() {
        let ctx = m15_welt("schwebe");
        ctx.call("seq.demo", json!({})).unwrap();
        // Sprung ohne Schwebe: die Spur schreibt unverkürzt — altes Recht.
        {
            let mut s = ctx.state.lock().unwrap();
            s.camera.position = glam::Vec3::new(400.0, 0.0, 0.0);
        }
        ctx.call("cutscene.play", json!({ "von": 1.5, "blende": 0.0 }))
            .unwrap();
        let pur = ctx.state.lock().unwrap().camera.position;
        assert!(pur.distance(glam::Vec3::new(400.0, 0.0, 0.0)) > 100.0);
        ctx.call("cutscene.stop", json!({})).unwrap();
        // Sprung mit Schwebe: die Blende ist ein Zelt über dem Sprung.
        let anker = glam::Vec3::new(400.0, 0.0, 0.0);
        {
            let mut s = ctx.state.lock().unwrap();
            s.camera.position = anker;
        }
        let start = ctx
            .call(
                "cutscene.play",
                json!({ "von": 1.5, "blende": 1.0, "schwebe": true, "bis": 3.0 }),
            )
            .unwrap();
        assert_eq!(start["blende"], json!(1.0), "die Zone meldet sich");
        ctx.call("cutscene.tick", json!({ "dt": 0.25 })).unwrap();
        let gemischt = ctx.state.lock().unwrap().camera.position;
        assert!(
            gemischt.distance(pur).abs() > 0.1,
            "geblendet ist nicht die nackte Spur: {gemischt:?} vs {pur:?}"
        );
        assert!(gemischt.distance(anker) < pur.distance(anker));
        ctx.call("cutscene.tick", json!({ "dt": 1.0 })).unwrap();
        ctx.call("cutscene.stop", json!({})).unwrap();
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }
}
