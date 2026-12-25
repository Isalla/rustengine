//! M28 Kiste 8 — die Partitur: angepasste Musik, deren Stimmung dem
//! Spiel folgt.
//!
//! Die Tour hat seit Kiste 7 ein Blatt und seit Kiste 1 Signale — was
//! ihr fehlt, ist ein Ohr: Musik, die nicht nur läuft, sondern
//! *antwortet*. Diese Stufe legt eine Partitur über den Live-Mischer:
//!
//! * eine Partitur ist eine Liste von **Schichten** — jede Schicht ist
//!   ein Loop-Ereignis des Audio-Dokuments mit Ziel-Verstärkung, einem
//!   Signal-Namen und einer Blende (Crossfade in Sekunden);
//! * `partitur.start` wirft die Anfangsschicht an (Sanft-Anfang
//!   wählbar, damit die erste Rampe nicht fehlt);
//! * `partitur.signal` ist der Umschlag: bringt Gameplay ein Signal,
//!   das eine Schicht bindet, blendet die aktuelle Stimme weich hinab
//!   und die neue weich herauf — die Rampen malt der Mischer, Bit für
//!   Bit auf jeder Maschine;
//! * `partitur.stand` meldet ehrlich, welche Schicht gerade klingt und
//!   wie viele Stimmen leben;
//! * `partitur.blatt` exportiert die Partitur ins Projekt-Blatt
//!   (`partitur.schichten`) — mit `project.save` wandert sie als Teil
//!   der `.wbproj` in den Workspace, eine fremde Welt lädt sie.
//!
//! Determinismus-Doktrin: alle Zahlen des Berichts kommen aus dem
//! Dokument, dem Mischer-Takt und den Argumenten — gleiche Partitur,
//! gleiche Signalfolge, bitgleicher Stand. Die Partitur ändert nie die
//! Historie; Wiedergabe ist, wie bei `audio.play`, zustandslos gegen
//! das Dokument.

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::audio::{lock_engine, AudioDoc, SharedAudioDoc, SharedAudioEngine, SoundEvent};
use crate::project::SharedProjectDoc;

/// Blatt-Schlüssel der Partitur (`project.cfg.*`).
pub const SCHLUESSEL_PARTITUR: &str = "partitur.schichten";

/// Eine Schicht der Partitur: Loop-Ereignis, Ziel-Verstärkung, das
/// Signal, das sie ruft, und ihre Blende in Sekunden.
#[derive(Clone, Debug, PartialEq)]
struct Schicht {
    name: String,
    ereignis: String,
    gewinn: f32,
    signal: String,
    blende: f32,
}

impl Schicht {
    fn aus_value(v: &Value) -> Result<Self, String> {
        let name = v
            .get("name")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .ok_or("Schicht ohne 'name'")?
            .to_string();
        let ereignis = v
            .get("ereignis")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("Schicht '{name}' ohne 'ereignis'"))?
            .to_string();
        let gewinn = v
            .get("gewinn")
            .and_then(|x| x.as_f64())
            .unwrap_or(1.0)
            .clamp(0.0, 2.0) as f32;
        let signal = v
            .get("signal")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let blende = v
            .get("blende")
            .and_then(|x| x.as_f64())
            .unwrap_or(1.0)
            .clamp(0.0, 30.0) as f32;
        Ok(Self {
            name,
            ereignis,
            gewinn,
            signal,
            blende,
        })
    }

    fn als_value(&self) -> Value {
        json!({
            "name": self.name,
            "ereignis": self.ereignis,
            "gewinn": self.gewinn,
            "signal": self.signal,
            "blende": self.blende,
        })
    }
}

/// Die lebende Partitur: Schichten, Anfang, aktuelle Schicht und ihr
/// Mischer-Griff. `schichten` leer = keine Partitur gesetzt.
#[derive(Clone, Debug, Default)]
struct Satz {
    schichten: Vec<Schicht>,
    anfang: String,
    /// Name der zuletzt gerufenen Schicht ("" = keine).
    aktuell: String,
    /// Mischer-Griff der aktuellen Stimme (u32::MAX = keine).
    griff: u32,
}

impl Satz {
    fn schicht(&self, name: &str) -> Option<&Schicht> {
        self.schichten.iter().find(|s| s.name == name)
    }

    fn zu_signal(&self, signal: &str) -> Option<&Schicht> {
        self.schichten
            .iter()
            .find(|s| !s.signal.is_empty() && s.signal == signal)
    }
}

type SharedPartitur = Arc<Mutex<Satz>>;

fn lock_satz(zelle: &SharedPartitur) -> Result<MutexGuard<'_, Satz>, String> {
    zelle
        .lock()
        .map_err(|_| "Partitur-Sperre vergiftet".to_string())
}

fn lock_doc(doc: &SharedAudioDoc) -> Result<MutexGuard<'_, AudioDoc>, String> {
    doc.lock().map_err(|_| "Audio-Sperre vergiftet".to_string())
}

fn lock_projekt(
    doc: &SharedProjectDoc,
) -> Result<MutexGuard<'_, crate::project::ProjectDoc>, String> {
    doc.lock()
        .map_err(|_| "Projekt-Sperre vergiftet".to_string())
}

/// Ereignis-Kopie als Partitur-Loop: Schleife an, Ziel-Verstärkung der
/// Schicht drauf — die Länge bleibt (der Loop webt sie neu).
fn loop_kopie(doc: &AudioDoc, schicht: &Schicht) -> Result<SoundEvent, String> {
    let e = doc
        .events
        .iter()
        .find(|e| e.name == schicht.ereignis)
        .ok_or_else(|| {
            format!(
                "Schicht '{}' braucht das Ereignis '{}' — erst audio.event.add",
                schicht.name, schicht.ereignis
            )
        })?
        .clone();
    if e.dauer.partial_cmp(&0.0).is_none_or(|o| o.is_le()) {
        return Err(format!(
            "Ereignis '{}' hat keine Länge — als Partitur-Loop unspielbar",
            e.name
        ));
    }
    Ok(SoundEvent {
        looping: true,
        gain: schicht.gewinn,
        ..e
    })
}

/// `partitur.setze`: die Partitur aufstellen (ersetzt jede vorige und
/// stellt sie stumm — klingen tut erst `partitur.start`).
fn setze(zelle: &SharedPartitur, args: &Value) -> Result<Value, String> {
    let liste = args
        .get("schichten")
        .and_then(|v| v.as_array())
        .ok_or("'schichten' erwartet eine Liste von Schichten")?;
    if liste.is_empty() {
        return Err("eine Partitur ohne Schichten ist Stille — nimm mindestens eine".to_string());
    }
    let mut schichten: Vec<Schicht> = Vec::with_capacity(liste.len());
    for v in liste {
        let s = Schicht::aus_value(v)?;
        if schichten.iter().any(|a| a.name == s.name) {
            return Err(format!("Schicht '{}' ist schon gesetzt", s.name));
        }
        schichten.push(s);
    }
    let anfang = match args.get("anfang").and_then(|v| v.as_str()) {
        Some(a) => {
            if !schichten.iter().any(|s| s.name == a) {
                return Err(format!("Anfangsschicht '{}' ist nicht gesetzt", a));
            }
            a.to_string()
        }
        None => schichten[0].name.clone(),
    };
    let melden = schichten.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
    let rufe = schichten.iter().filter(|s| !s.signal.is_empty()).count();
    *lock_satz(zelle)? = Satz {
        schichten,
        anfang: anfang.clone(),
        aktuell: String::new(),
        griff: u32::MAX,
    };
    Ok(json!({ "schichten": melden, "anfang": anfang, "signale": rufe }))
}

/// Kern von start und signal: die Ziel-Schicht weich anwerfen, die
/// vorige weich entlassen. `sanft` steuert nur die Start-Rampe der
/// neuen Stimme — die Absprung-Rampe gilt immer.
fn blueten(
    zelle: &SharedPartitur,
    doc: &SharedAudioDoc,
    engine: &SharedAudioEngine,
    ziel: &str,
    sanft: bool,
) -> Result<Value, String> {
    let mut satz = lock_satz(zelle)?;
    let schicht = satz
        .schicht(ziel)
        .ok_or_else(|| format!("Schicht '{ziel}' kennt diese Partitur nicht"))?
        .clone();
    let dokument = lock_doc(doc)?;
    let kopie = loop_kopie(&dokument, &schicht)?;
    drop(dokument);
    let alt_griff = satz.griff;
    let alt_name = satz.aktuell.clone();
    if alt_griff != u32::MAX && alt_name == schicht.name {
        // Die gewünschte Schicht ist schon gerufen — ein Nichtstuer,
        // ehrlich gemeldet (der Mischer-Loop mag schon weiterlaufen).
        return Ok(json!({
            "schicht": schicht.name,
            "schon_da": true,
            "blendete_aus": Value::Null,
        }));
    }
    let blende = schicht.blende.max(0.0);
    let mut eng = lock_engine(engine)?;
    if alt_griff != u32::MAX {
        // Die alte Schicht weicht weich — harte Blende (0) trennt hart.
        eng.stimmen_blende(alt_griff, blende);
    }
    let ramp = if sanft { blende } else { 0.0 };
    let griff = eng.spielen_mit_blende(&kopie, ramp);
    drop(eng);
    satz.aktuell = schicht.name.clone();
    satz.griff = griff;
    Ok(json!({
        "schicht": schicht.name,
        "ereignis": schicht.ereignis,
        "gewinn": schicht.gewinn,
        "blende": schicht.blende,
        "blendete_aus": if alt_name.is_empty() { Value::Null } else { json!(alt_name) },
        "sanft": sanft,
    }))
}

/// `partitur.start`: die Anfangsschicht (oder eine genannte) anwerfen.
fn start(
    zelle: &SharedPartitur,
    doc: &SharedAudioDoc,
    engine: &SharedAudioEngine,
    args: &Value,
) -> Result<Value, String> {
    let ziel = {
        let satz = lock_satz(zelle)?;
        if satz.schichten.is_empty() {
            return Err("keine Partitur gesetzt — erst partitur.setze".to_string());
        }
        match args.get("schicht").and_then(|v| v.as_str()) {
            Some(z) => z.to_string(),
            None => satz.anfang.clone(),
        }
    };
    let sanft = args.get("sanft").and_then(|v| v.as_bool()).unwrap_or(true);
    blueten(zelle, doc, engine, &ziel, sanft)
}

/// `partitur.signal`: das Gameplay-Signal umschlagen — die gebundene
/// Schicht blendet herauf, die vorige hinab.
fn signal(
    zelle: &SharedPartitur,
    doc: &SharedAudioDoc,
    engine: &SharedAudioEngine,
    args: &Value,
) -> Result<Value, String> {
    let name = args
        .get("signal")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("'signal' fehlt — welches Signal soll umschlagen?")?;
    let ziel = {
        let satz = lock_satz(zelle)?;
        if satz.schichten.is_empty() {
            return Err("keine Partitur gesetzt — erst partitur.setze".to_string());
        }
        satz.zu_signal(name)
            .map(|s| s.name.clone())
            .ok_or_else(|| format!("keine Schicht bindet das Signal '{name}'"))?
    };
    let mut bericht = blueten(zelle, doc, engine, &ziel, true)?;
    if let Some(obj) = bericht.as_object_mut() {
        obj.insert("signal".to_string(), json!(name));
    }
    Ok(bericht)
}

/// `partitur.stand`: ehrlicher Blick auf die klingende Partitur.
fn stand(zelle: &SharedPartitur, engine: &SharedAudioEngine) -> Result<Value, String> {
    let satz = lock_satz(zelle)?;
    let eng = lock_engine(engine)?;
    Ok(json!({
        "partitur": !satz.schichten.is_empty(),
        "schichten": satz.schichten.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
        "anfang": satz.anfang,
        "aktuell": if satz.aktuell.is_empty() { Value::Null } else { json!(satz.aktuell) },
        "klang": satz.griff != u32::MAX,
        "stimmen": eng.aktive(),
        "laufende": eng.aktive_namen(),
        "takt": eng.takt(),
    }))
}

/// `partitur.blatt`: die Partitur ins Projekt-Blatt — `project.save`
/// legt sie als Teil der `.wbproj` in den Workspace.
fn blatt(zelle: &SharedPartitur, projekt: &SharedProjectDoc) -> Result<Value, String> {
    let satz = lock_satz(zelle)?;
    if satz.schichten.is_empty() {
        return Err("keine Partitur gesetzt — erst partitur.setze".to_string());
    }
    let wert = json!({
        "schichten": satz.schichten.iter().map(|s| s.als_value()).collect::<Vec<_>>(),
        "anfang": satz.anfang,
    });
    let anzahl = satz.schichten.len();
    drop(satz);
    {
        let mut d = lock_projekt(projekt)?;
        let p = d
            .project
            .as_mut()
            .ok_or("kein Projekt geladen — erst project.new oder project.load")?;
        p.einstellungen
            .insert(SCHLUESSEL_PARTITUR.to_string(), wert);
        d.dirty = true;
    }
    Ok(json!({ "feld": SCHLUESSEL_PARTITUR, "schichten": anzahl }))
}

/// Der Deskriptor der Partitur-Stufe: alle Türen unter `partitur.`.
pub fn partitur_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-partitur".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "partitur.".into(),
        summary: "Adaptierte Musik für die Tour (M28 Kiste 8): partitur.setze stellt \
                  Schichten aus Loop-Ereignissen auf, partitur.signal blendet die \
                  Stimmung weich um, wie es das Spiel ruft, partitur.blatt exportiert \
                  die Partitur ins Projekt-Blatt — Rampen malt der Mischer, bitgleich"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `partitur.`-Türen.
pub struct PartiturPlugin {
    desc: PluginDescriptor,
    doc: SharedAudioDoc,
    engine: SharedAudioEngine,
    projekt: SharedProjectDoc,
    satz: SharedPartitur,
}

impl PartiturPlugin {
    pub fn new(doc: SharedAudioDoc, engine: SharedAudioEngine, projekt: SharedProjectDoc) -> Self {
        Self {
            desc: partitur_descriptor(),
            doc,
            engine,
            projekt,
            satz: Arc::new(Mutex::new(Satz::default())),
        }
    }
}

impl EnginePlugin for PartiturPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());

        {
            let z = self.satz.clone();
            seam.register(
                ToolSpec::new(
                    "partitur.setze",
                    "Die Partitur aufstellen (M28 Kiste 8): 'schichten' als Liste aus {name, ereignis (Loop-Ereignis des Audio-Dokuments), gewinn (0..=2), signal (Spiel-Signal, das ruft), blende (Crossfade-Sekunden 0..=30)}, optional 'anfang' (Schichtname, Vorgabe: die erste); ersetzt jede vorige Partitur und bleibt stumm — klingen tut erst partitur.start",
                    json!({ "typ": "object", "felder": {
                        "schichten": { "typ": "array" },
                        "anfang": { "typ": "string" }
                    } }),
                ),
                move |args| setze(&z, &args),
            );
        }
        {
            let (z, d, e) = (self.satz.clone(), self.doc.clone(), self.engine.clone());
            seam.register(
                ToolSpec::new(
                    "partitur.start",
                    "Eine Schicht der Partitur anwerfen (M28 Kiste 8): 'schicht' (Vorgabe: die Anfangsschicht), 'sanft' (bool, Vorgabe true — Start-Rampe über die Blende; false = hart an); die vorige Stimme blendet weich hinab",
                    json!({ "typ": "object", "felder": {
                        "schicht": { "typ": "string" },
                        "sanft": { "typ": "boolean" }
                    } }),
                ),
                move |args| start(&z, &d, &e, &args),
            );
        }
        {
            let (z, d, e) = (self.satz.clone(), self.doc.clone(), self.engine.clone());
            seam.register(
                ToolSpec::new(
                    "partitur.signal",
                    "Stimmung umschlagen (M28 Kiste 8): bringt Gameplay das Signal 'signal' (z. B. aus signal.poll), blendet die Schicht, die es bindet, weich herauf und die aktuelle weich hinab — die Rampen malt der Mischer; ein Signal ohne gebundene Schicht scheitert ehrlich",
                    json!({ "typ": "object", "felder": {
                        "signal": { "typ": "string" }
                    } }),
                ),
                move |args| signal(&z, &d, &e, &args),
            );
        }
        {
            let (z, e) = (self.satz.clone(), self.engine.clone());
            seam.register(
                ToolSpec::simple(
                    "partitur.stand",
                    "Ehrlicher Blick auf die Partitur (M28 Kiste 8): Schichten, Anfang, aktuelle Schicht, ob sie klingt, und die Stimmen des Live-Mischers",
                ),
                move |_| stand(&z, &e),
            );
        }
        {
            let (z, p) = (self.satz.clone(), self.projekt.clone());
            seam.register(
                ToolSpec::simple(
                    "partitur.blatt",
                    "Die Partitur ins Projekt-Blatt exportieren (M28 Kiste 8): Schichten und Anfang wandern als 'partitur.schichten' in die Einstellungen — project.save legt sie als Teil der .wbproj in den Workspace, eine fremde Welt kann sie laden",
                ),
                move |_| blatt(&z, &p),
            );
        }
        Ok(())
    }
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;
    use std::sync::Arc;

    fn welt(name: &str) -> (EditorContext, std::path::PathBuf) {
        let ordner =
            std::env::temp_dir().join(format!("re-partitur-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        let ctx = EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            Arc::new(crate::workspace::Workspace::new(&ordner)),
        );
        (ctx, ordner)
    }

    /// Zwei Loop-Ereignisse für die Schichten: Ruhe und Alarm.
    fn ereignisse(ctx: &EditorContext) {
        ctx.call(
            "audio.event.add",
            json!({"name": "ruhe", "art": "sinus", "freq": 110.0, "dauer": 4.0, "gain": 0.2}),
        )
        .unwrap();
        ctx.call(
            "audio.event.add",
            json!({"name": "alarm", "art": "saegezahn", "freq": 440.0, "dauer": 2.0, "gain": 0.3}),
        )
        .unwrap();
    }

    fn partitur(ctx: &EditorContext) -> Value {
        ctx.call(
            "partitur.setze",
            json!({"schichten": [
                {"name": "ruhe", "ereignis": "ruhe", "gewinn": 0.5, "signal": "kai"},
                {"name": "alarm", "ereignis": "alarm", "gewinn": 0.8, "signal": "sturm"}
            ], "anfang": "ruhe"}),
        )
        .unwrap()
    }

    /// Kleiner FNV-1a über Bytes — für den Fingerabdruck des Stands.
    fn fnv(band: &[u8]) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in band {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
        h
    }

    #[test]
    fn die_partitur_antwortet_auf_die_buehne() {
        let (ctx, ordner) = welt("buehne");
        ereignisse(&ctx);
        let gesetzt = partitur(&ctx);
        assert_eq!(gesetzt["schichten"].as_array().unwrap().len(), 2);
        // Start: die Anfangsschicht klingt, eine Stimme lebt.
        let an = ctx.call("partitur.start", json!({})).unwrap();
        assert_eq!(an["schicht"], json!("ruhe"));
        assert_eq!(an["blendete_aus"], Value::Null);
        let stand = ctx.call("partitur.stand", json!({})).unwrap();
        assert_eq!(stand["aktuell"], json!("ruhe"));
        assert_eq!(stand["klang"], json!(true));
        assert_eq!(stand["stimmen"], json!(1), "{stand}");
        // Ein Signal aus dem Spiel schlägt die Stimmung um: Alarm
        // herauf, Ruhe hinab — beide Rampen malt der Mischer.
        let um = ctx
            .call("partitur.signal", json!({"signal": "sturm"}))
            .unwrap();
        assert_eq!(um["schicht"], json!("alarm"));
        assert_eq!(um["blendete_aus"], json!("ruhe"));
        let stand = ctx.call("partitur.stand", json!({})).unwrap();
        assert_eq!(stand["aktuell"], json!("alarm"));
        // Derselbe Signalruf noch einmal: ein Nichtstuer, ehrlich
        // gemeldet — keine zweite Stimme derselben Schicht.
        let aber = ctx
            .call("partitur.signal", json!({"signal": "sturm"}))
            .unwrap();
        assert_eq!(aber["schon_da"], json!(true));
        let stand = ctx.call("partitur.stand", json!({})).unwrap();
        assert_eq!(stand["laufende"].as_array().unwrap().len(), 1, "{stand}");
        // Ein Takt lässt die entlassene Ruhe ausgehen, die Partitur
        // behält die Spur.
        ctx.call("audio.tick", json!({"sekunden": 2.0})).unwrap();
        let stand = ctx.call("partitur.stand", json!({})).unwrap();
        assert_eq!(stand["aktuell"], json!("alarm"));
        // Wiedergabe schrieb nie Historie — nur die zwei Ereignisse
        // (vor dem Setzen gezählt) tragen zur Historie bei.
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(2), "{hist}");
        let _ = std::fs::remove_dir_all(ordner);
    }

    #[test]
    fn die_partitur_wandert_mit_dem_projektblatt() {
        // Export in eine Welt, Import in einer anderen: die Partitur
        // kehrt schichtweise heim und klingt sogleich.
        let (erst, ordner_erst) = welt("heim-a");
        ereignisse(&erst);
        partitur(&erst);
        erst.call("project.new", json!({"name": "KlingendeTour"}))
            .unwrap();
        let export = erst.call("partitur.blatt", json!({})).unwrap();
        assert_eq!(export["schichten"], json!(2));
        erst.call("project.save", json!({"path": "klang.wbproj"}))
            .unwrap();
        let band = std::fs::read(ordner_erst.join("klang.wbproj")).unwrap();
        assert!(std::str::from_utf8(&band)
            .unwrap()
            .contains(SCHLUESSEL_PARTITUR));

        let (zweit, ordner_zweit) = welt("heim-b");
        std::fs::write(ordner_zweit.join("klang.wbproj"), &band).unwrap();
        // Die fremde Welt braucht dieselben Ereignisse (das Blatt trägt
        // das Audio-Dokument nicht) — dann genügt der Satz aus dem Blatt.
        ereignisse(&zweit);
        zweit
            .call("project.load", json!({"path": "klang.wbproj"}))
            .unwrap();
        let satz = zweit
            .call(
                "project.cfg.get",
                json!({"schluessel": SCHLUESSEL_PARTITUR}),
            )
            .expect("das Blatt trägt keine Partitur");
        // Nach dem Laden setzt die Agentin die Partitur aus dem Blatt
        // und wirft sie an — die Stimmung folgt wieder dem Signal.
        zweit.call("partitur.setze", satz["wert"].clone()).unwrap();
        let an = zweit.call("partitur.start", json!({})).unwrap();
        assert_eq!(an["schicht"], json!("ruhe"));
        let um = zweit
            .call("partitur.signal", json!({"signal": "sturm"}))
            .unwrap();
        assert_eq!(um["schicht"], json!("alarm"));
        let _ = std::fs::remove_dir_all(ordner_erst);
        let _ = std::fs::remove_dir_all(ordner_zweit);
    }

    #[test]
    fn zwei_partituren_klingen_bitgleich() {
        // Determinismus: derselbe Satz, dieselbe Signalfolge, zweimal
        // auf frischen Welten — der Stand meldet dieselbe Wahrheit.
        fn lauf(name: &str) -> Vec<u64> {
            let (ctx, ordner) = welt(name);
            ereignisse(&ctx);
            partitur(&ctx);
            ctx.call("partitur.start", json!({})).unwrap();
            ctx.call("partitur.signal", json!({"signal": "sturm"}))
                .unwrap();
            ctx.call("audio.tick", json!({"sekunden": 1.0})).unwrap();
            let stand = ctx.call("partitur.stand", json!({})).unwrap();
            let protokoll = vec![
                stand["takt"].as_u64().unwrap(),
                stand["stimmen"].as_u64().unwrap(),
                fnv(serde_json::to_string(&stand).unwrap().as_bytes()),
            ];
            let _ = std::fs::remove_dir_all(ordner);
            protokoll
        }
        assert_eq!(lauf("zwilling-a"), lauf("zwilling-b"));
    }

    #[test]
    fn die_partitur_scheitert_ohne_vorarbeit_ehrlich() {
        let (ctx, ordner) = welt("abweis");
        // Ohne Satz: Start und Signal scheitern bei der Vorarbeit.
        assert!(ctx
            .call("partitur.start", json!({}))
            .unwrap_err()
            .contains("partitur.setze"));
        assert!(ctx
            .call("partitur.signal", json!({"signal": "sturm"}))
            .unwrap_err()
            .contains("partitur.setze"));
        // Leere Partitur, doppelte Schicht, unbekannter Anfang: Absage.
        assert!(ctx
            .call("partitur.setze", json!({"schichten": []}))
            .unwrap_err()
            .contains("Stille"));
        assert!(ctx
            .call(
                "partitur.setze",
                json!({"schichten": [
                    {"name": "a", "ereignis": "ruhe"},
                    {"name": "a", "ereignis": "alarm"}
                ]})
            )
            .unwrap_err()
            .contains("schon gesetzt"));
        assert!(ctx
            .call(
                "partitur.setze",
                json!({"schichten": [{"name": "a", "ereignis": "ruhe"}], "anfang": "falsch"})
            )
            .unwrap_err()
            .contains("falsch"));
        // Fehlendes Ereignis: der Start sagt, welche Tür vorher fehlt.
        ereignisse(&ctx);
        ctx.call(
            "partitur.setze",
            json!({"schichten": [{"name": "x", "ereignis": "geheim"}]}),
        )
        .unwrap();
        assert!(ctx
            .call("partitur.start", json!({}))
            .unwrap_err()
            .contains("audio.event.add"));
        // Fremd Signal und kein Projekt: ehrliche Absagen.
        partitur(&ctx);
        assert!(ctx
            .call("partitur.signal", json!({"signal": "fremd"}))
            .unwrap_err()
            .contains("fremd"));
        assert!(ctx
            .call("partitur.blatt", json!({}))
            .unwrap_err()
            .contains("kein Projekt"));
        // Mit Projekt wandert der Satz ins Blatt.
        ctx.call("project.new", json!({"name": "KlingendeTour"}))
            .unwrap();
        let export = ctx.call("partitur.blatt", json!({})).unwrap();
        assert_eq!(export["schichten"], json!(2));
        let _ = std::fs::remove_dir_all(ordner);
    }
}
