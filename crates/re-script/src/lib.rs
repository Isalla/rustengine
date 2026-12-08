//! re-script — die eingebettete Lua-Skriptebene (ADR-0008).
//!
//! Ein Skript ist *Inhalt, der die Engine benutzt* — kein Plugin, das
//! sie erweitert. Deshalb bekommt die VM genau eine Tür: das globale
//! `editor`-Table mit `editor.call(werkzeug, tabelle)` (JSON hinein,
//! JSON hinaus, direkt durch die Capability-Registry), `editor.log`
//! und `editor.tools()`. Nichts weiter zu rufen heißt: doppelte
//! Adressierbarkeit, Undo-Sicherheit und Audit gelten für Skripte
//! von selbst.
//!
//! Vertrauen, aber Endscharfe: Der Autor ist der Benutzer (wie bei
//! Szenendateien) — doch jeder Lauf endet: Die VM öffnet nur den
//! abgeschnittenen Standard-Satz (Tabelle, Zeichen, Mathe, UTF-8 —
//! kein `os`, kein `io`, kein `require` für C-Module), `print` ist
//! auf das Protokoll umgebogen, und ein Hütchen nach festem
//! Instrukitionsbudget tötet jede Endlosschleife. Alles bleibt
//! kopflos testbar: Der Gast (Editor, später Runtime) implementiert
//! die kleine [`Wirt`] trait; die VM kennt ihn nicht.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use mlua::{
    debug::Debug, Error as LuaError, HookTriggers, Lua, LuaString, StdLib, Value as Lu, VmState,
};
use re_agent::capability::Json;
use serde_json::{json, Map};

/// Größtes Skript, das die VM annimmt (64 KB) — Console und Agentin
/// tippen keine Romane.
pub const MAX_CODE: usize = 64 * 1024;
/// Standard-Budget in Lua-Instruktionen je Lauf.
pub const DEFAULT_BUDGET: u64 = 2_000_000;
/// Untergrenze des Budgets — auch ein Blinzeln braucht Rechenzeit.
pub const MIN_BUDGET: u64 = 1_000;
/// Obergrenze des Budgets — Schutz vor Endlosschleifen mit viel Geduld.
pub const MAX_BUDGET: u64 = 100_000_000;
/// Wie viele Instruktionen zwischen zwei Hütchen vergehen.
const HAKEN_INTERVAL: u32 = 10_000;
/// Kappe der Protokollzeilen je Lauf.
const MAX_PROTOKOLL: usize = 400;
/// Recursion tiefe der Wandlung (Tabellen dürfen einander nicht
/// endlos umarmen).
const MAX_TIEFE: u32 = 32;

/// Der Gast: der Editor reicht Registry, Protokoll und Werkzeugliste
/// durch diese drei Handgriffe. Mehr sieht die VM nicht.
pub trait Wirt {
    /// Ein Registry-Werkzeug rufen — derselbe Weg wie für Maus und
    /// Agentin.
    fn anfrage(&self, werkzeug: &str, argumente: Json) -> Result<Json, String>;
    /// Eine Protokollzeile des Skripts entgegennehmen.
    fn protokolliere(&self, text: &str);
    /// Die Namen aller registrierten Werkzeuge (sortiert).
    fn werkzeuge(&self) -> Vec<String>;
}

/// Der Bericht eines Laufs, JSON-fertig: Rückgabewert desChunks,
/// mitgelaufene Protokollzeilen und verbrauchte Instruktionen
/// (gerundet auf das Häkintervall).
pub fn bericht(rueckgabe: Json, protokoll: Vec<String>, schritte: u64) -> Json {
    json!({
        "rueckgabe": rueckgabe,
        "protokoll": protokoll,
        "schritte": schritte,
    })
}

// ── Wandlung Lua <-> JSON ──────────────────────────────────────────────

fn lu_nach_json(wert: Lu, tiefe: u32) -> Result<Json, LuaError> {
    if tiefe > MAX_TIEFE {
        return Err(LuaError::runtime(
            "Verschachtelung uebersteigt die Tiefenkappe",
        ));
    }
    Ok(match wert {
        Lu::Nil => Json::Null,
        Lu::Boolean(b) => json!(b),
        Lu::Integer(i) => json!(i),
        Lu::Number(n) => json!(n),
        Lu::String(s) => json!(s.to_string_lossy()),
        Lu::Table(t) => {
            // Ueber rohe Paare (Meta-Tabelle bleibt außen vor).
            let eintraege: Vec<(Lu, Lu)> = t.clone().pairs::<Lu, Lu>().collect::<Result<_, _>>()?;
            let liste =
                !eintraege.is_empty() && eintraege.iter().all(|(k, _)| matches!(k, Lu::Integer(_)));
            if liste {
                let mut felder: Vec<(i64, Json)> = Vec::with_capacity(eintraege.len());
                for (k, v) in eintraege {
                    if let Lu::Integer(i) = k {
                        felder.push((i, lu_nach_json(v, tiefe + 1)?));
                    }
                }
                felder.sort_by_key(|(i, _)| *i);
                let anzahl = felder.len();
                let luecken = felder.first().map(|(i, _)| *i != 1).unwrap_or(false)
                    || felder
                        .last()
                        .map(|(i, _)| *i as usize != anzahl)
                        .unwrap_or(false);
                if luecken {
                    return Err(LuaError::runtime(
                        "Schluesseltabelle (mit Luecke) ist kein JSON-Feld",
                    ));
                }
                Json::Array(felder.into_iter().map(|(_, v)| v).collect())
            } else {
                let mut karten = Map::new();
                for (k, v) in eintraege {
                    let schluessel = match k {
                        Lu::String(s) => s.to_string_lossy(),
                        Lu::Integer(i) => i.to_string(),
                        Lu::Number(n) => n.to_string(),
                        Lu::Boolean(b) => b.to_string(),
                        _ => {
                            return Err(LuaError::runtime(
                                "Schluessel einer Tabelle muss Text oder Zahl sein",
                            ))
                        }
                    };
                    karten.insert(schluessel, lu_nach_json(v, tiefe + 1)?);
                }
                Json::Object(karten)
            }
        }
        other => {
            let _ = &other;
            return Err(LuaError::runtime(
                "Nur einfache Werte (nil, Zahl, Text, Tabelle) ueberqueren die Naht",
            ));
        }
    })
}

fn json_nach_lu(lua: &Lua, wert: &Json) -> Result<Lu, LuaError> {
    Ok(match wert {
        Json::Null => Lu::Nil,
        Json::Bool(b) => Lu::Boolean(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Lu::Integer(i),
            None => Lu::Number(n.as_f64().unwrap_or(0.0)),
        },
        Json::String(s) => Lu::String(lua.create_string(s.as_str())?),
        Json::Array(liste) => {
            let t = lua.create_table()?;
            for (i, v) in liste.iter().enumerate() {
                let v = json_nach_lu(lua, v)?;
                if !v.is_nil() {
                    t.set(i + 1, v)?;
                }
            }
            Lu::Table(t)
        }
        Json::Object(karten) => {
            let t = lua.create_table()?;
            for (k, v) in karten {
                let v = json_nach_lu(lua, v)?;
                if !v.is_nil() {
                    t.set(k.as_str(), v)?;
                }
            }
            Lu::Table(t)
        }
    })
}

// ── Der Lauf ───────────────────────────────────────────────────────────

/// Ein Skript ausführen. Fehler sind ehrlich und kurz: Kappe
/// ueberschritten, Syntaxfehler, Laufzeitfehler, Budgettod — jeder
/// nennt dem Leser den naechsten Schritt.
pub fn ausfuehren(
    wirt: Arc<dyn Wirt + Send + Sync>,
    code: &str,
    budget: u64,
) -> Result<Json, String> {
    if code.is_empty() {
        return Err("Leeres Skript — es gibt nichts zu tun".to_string());
    }
    if code.len() > MAX_CODE {
        return Err(format!(
            "Skript {} Byte uebersteigt die Kappe von {} KB",
            code.len(),
            MAX_CODE / 1024
        ));
    }
    let budget = budget.clamp(MIN_BUDGET, MAX_BUDGET);

    let lua = Lua::new_with(
        StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8,
        mlua::LuaOptions::new(),
    )
    .map_err(|e| format!("VM-Aufruf: {e}"))?;

    let schritte = Arc::new(AtomicU64::new(0));
    let protokoll: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    // Das Haekchen: alle HAKEN_INTERVAL Instruktionen waechst der
    // Zaehler; ueber dem Budget wirft der Haken und der Lauf endet.
    let haken = {
        let zaehler = schritte.clone();
        move |_lua: &Lua, _info: &Debug| -> Result<VmState, LuaError> {
            let alt = zaehler.fetch_add(HAKEN_INTERVAL as u64, Ordering::Relaxed);
            if alt >= budget {
                return Err(LuaError::runtime("Schrittbudget ueberschritten"));
            }
            Ok(VmState::Continue)
        }
    };
    lua.set_hook(
        HookTriggers::new().every_nth_instruction(HAKEN_INTERVAL),
        haken,
    )
    .map_err(|e| format!("Hook: {e}"))?;

    // editor.call — die eine Tuer durch die Registry.
    let w = wirt.clone();
    let call = lua
        .create_function(move |lua, (werkzeug, argumente): (String, Option<Lu>)| {
            let json = match argumente {
                None => Json::Null,
                Some(v) => {
                    if v.is_nil() {
                        Json::Null
                    } else {
                        lu_nach_json(v, 0)?
                    }
                }
            };
            let antwort = w.anfrage(&werkzeug, json).map_err(LuaError::external)?;
            json_nach_lu(lua, &antwort)
        })
        .map_err(|e| e.to_string())?;

    // editor.log — Protokollzeile in den Bericht und an den Wirt.
    let prot = protokoll.clone();
    let w2 = wirt.clone();
    let log = lua
        .create_function(move |_lua, text: LuaString| {
            let text: String = text.to_string_lossy();
            w2.protokolliere(&text);
            let mut vec = prot
                .lock()
                .map_err(|_| LuaError::runtime("Protokollsperre vergiftet"))?;
            if vec.len() < MAX_PROTOKOLL {
                vec.push(text);
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;

    // editor.tools — die Werkzeugtafel als Liste (read-only).
    let w3 = wirt.clone();
    let tools = lua
        .create_function(move |lua, ()| {
            let namen = w3.werkzeuge();
            let t = lua.create_table()?;
            for (i, n) in namen.iter().enumerate() {
                t.set(i + 1, n.as_str())?;
            }
            Ok(t)
        })
        .map_err(|e| e.to_string())?;

    let editor = lua.create_table().map_err(|e| e.to_string())?;
    editor.set("call", call).map_err(|e| e.to_string())?;
    editor.set("log", log).map_err(|e| e.to_string())?;
    editor.set("tools", tools).map_err(|e| e.to_string())?;
    lua.globals()
        .set("editor", editor)
        .map_err(|e| e.to_string())?;

    // print umbiegen: in dasselbe Protokoll, nicht ins Nichts.
    lua.load(
        r##"
        local schreibe = editor.log
        print = function(...)
            local n = select("#", ...)
            local teile = {}
            for i = 1, n do teile[i] = tostring(select(i, ...)) end
            schreibe(table.concat(teile, "\t"))
        end
        "##,
    )
    .set_name("=print")
    .exec()
    .map_err(|e| format!("print-Umleitung: {e}"))?;

    let rueckgabe = match lua.load(code).set_name("=skript").eval::<Lu>() {
        Ok(wert) => lu_nach_json(wert, 0).map_err(|e| lauf_fehler(&e))?,
        Err(e) => return Err(lauf_fehler(&e)),
    };

    let verbrauch = schritte.load(Ordering::Relaxed);
    let protokoll = protokoll.lock().map(|v| v.clone()).unwrap_or_default();
    Ok(bericht(rueckgabe, protokoll, verbrauch))
}

/// Lua-Fehler in einen kurzen, handelbaren Text wenden.
fn lauf_fehler(e: &LuaError) -> String {
    let text = e.to_string();
    if text.contains("Schrittbudget ueberschritten") {
        return "Schrittbudget ueberschritten — das Skript wurde beendet (Endlosschleife? budget erhoehen oder Schleifen begrenzen)".to_string();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// Kopfloser Gast: merkt sich Anfragen, antwortet aus einer Tafel.
    struct Probe {
        antworten: HashMap<String, Json>,
        protokoll: Mutex<Vec<String>>,
    }

    impl Probe {
        fn neu() -> Arc<Self> {
            let mut antworten = HashMap::new();
            antworten.insert("echo".into(), json!({ "antwort": "wiegeboten" }));
            Arc::new(Self {
                antworten,
                protokoll: Mutex::new(Vec::new()),
            })
        }
    }

    impl Wirt for Probe {
        fn anfrage(&self, werkzeug: &str, argumente: Json) -> Result<Json, String> {
            match self.antworten.get(werkzeug) {
                Some(v) => {
                    let mut antwort = v.as_object().unwrap().clone();
                    antwort.insert("eingang".into(), argumente);
                    Ok(Json::Object(antwort))
                }
                None => Err(format!("Werkzeug '{werkzeug}' existiert nicht")),
            }
        }
        fn protokolliere(&self, text: &str) {
            self.protokoll.lock().unwrap().push(text.to_string());
        }
        fn werkzeuge(&self) -> Vec<String> {
            self.antworten.keys().cloned().collect()
        }
    }

    fn laufe(wirt: Arc<dyn Wirt + Send + Sync>, code: &str, budget: u64) -> Result<Json, String> {
        ausfuehren(wirt, code, budget)
    }

    #[test]
    fn anruf_und_rueckgabe_fliegen_ueber_die_naht() {
        let probe = Probe::neu();
        let bericht = laufe(
            probe.clone(),
            "local r = editor.call('echo', { zahl = 7, text = 'hallo' })
             local summe = 0
             for i = 1, 20000 do summe = summe + i end
             return { empfangen = r.eingang.zahl, wort = r.eingang.text, fertig = true }",
            DEFAULT_BUDGET,
        )
        .unwrap();
        assert_eq!(bericht["rueckgabe"]["empfangen"], json!(7));
        assert_eq!(bericht["rueckgabe"]["wort"], json!("hallo"));
        assert_eq!(bericht["rueckgabe"]["fertig"], json!(true));
        assert!(
            bericht["schritte"].as_u64().unwrap() >= 10_000,
            "die Schleife muss Haekchen ziehen: {:?}",
            bericht["schritte"]
        );
    }

    #[test]
    fn endlosschleife_stirbt_am_budget() {
        let probe = Probe::neu();
        let start = std::time::Instant::now();
        let fehler = laufe(probe.clone(), "while true do end", 200_000).unwrap_err();
        assert!(fehler.contains("Schrittbudget"), "{fehler}");
        assert!(
            start.elapsed().as_secs() < 30,
            "Der Haekchen muss zuegig toeten"
        );
    }

    #[test]
    fn os_io_und_require_sind_nicht_errechbar() {
        let probe = Probe::neu();
        let bericht = laufe(
            probe,
            "return { os = type(os), io = type(io), require = type(require), schrift = type(string), mathe = type(math) }",
            DEFAULT_BUDGET,
        )
        .unwrap();
        let r = &bericht["rueckgabe"];
        assert_eq!(r["os"], json!("nil"));
        assert_eq!(r["io"], json!("nil"));
        assert_eq!(r["require"], json!("nil"));
        assert_eq!(r["schrift"], json!("table"));
        assert_eq!(r["mathe"], json!("table"));
    }

    #[test]
    fn print_und_log_fuellen_das_protokoll() {
        let probe = Probe::neu();
        let bericht = laufe(
            probe.clone(),
            "print('ins', 'Feeld') editor.log('gezielt')",
            DEFAULT_BUDGET,
        )
        .unwrap();
        let protokoll = bericht["protokoll"].as_array().unwrap();
        assert!(protokoll.contains(&json!("ins\tFeeld")), "{protokoll:?}");
        assert!(protokoll.contains(&json!("gezielt")));
        let gelauscht = probe.protokoll.lock().unwrap();
        assert!(
            gelauscht.contains(&"gezielt".to_string()),
            "Der Wirt hoert mit"
        );
    }

    #[test]
    fn wandlungen_halten_zahlen_und_strukturen() {
        let probe = Probe::neu();
        let bericht = laufe(
            probe,
            "local r = editor.call('echo', { liste = { 1, 2, 'drei' }, ok = true, bruch = 1.5 })
             return { weitergabe = r.eingang, zahl_als_integer = 5 }",
            DEFAULT_BUDGET,
        )
        .unwrap();
        let weiter = &bericht["rueckgabe"]["weitergabe"];
        assert_eq!(weiter["liste"], json!([1, 2, "drei"]));
        assert_eq!(weiter["ok"], json!(true));
        assert_eq!(weiter["bruch"], json!(1.5));
        assert_eq!(bericht["rueckgabe"]["zahl_als_integer"], json!(5));
    }

    #[test]
    fn werkzeugfehler_ist_per_pcall_fangbar() {
        let probe = Probe::neu();
        let bericht = laufe(
            probe.clone(),
            "local ok, fehler = pcall(editor.call, 'nixda', {})
             return { fehlgeschlagen = not ok, text = tostring(fehler) }",
            DEFAULT_BUDGET,
        )
        .unwrap();
        assert_eq!(bericht["rueckgabe"]["fehlgeschlagen"], json!(true));
        assert!(bericht["rueckgabe"]["text"]
            .as_str()
            .unwrap()
            .contains("existiert nicht"));
        // Ungefangen: der Lauf selbst sagt ehrlich ab.
        let fehler = laufe(probe, "editor.call('nixda')", DEFAULT_BUDGET).unwrap_err();
        assert!(fehler.contains("existiert nicht"), "{fehler}");
    }

    #[test]
    fn werkzeugliste_zeigt_die_tafel() {
        let probe = Probe::neu();
        let bericht = laufe(
            probe,
            "local n = editor.tools() return { anzahl = #n, erster = n[1] }",
            DEFAULT_BUDGET,
        )
        .unwrap();
        assert_eq!(bericht["rueckgabe"]["anzahl"], json!(1));
        assert_eq!(bericht["rueckgabe"]["erster"], json!("echo"));
    }

    #[test]
    fn kappen_und_syntax_sagen_ehrlich_ab() {
        let probe = Probe::neu();
        assert!(laufe(probe.clone(), "", DEFAULT_BUDGET)
            .unwrap_err()
            .contains("Leeres"));
        let dick = format!("local x = \"{}\" return x", "y".repeat(70 * 1024));
        assert!(laufe(probe.clone(), &dick, DEFAULT_BUDGET)
            .unwrap_err()
            .contains("Kappe"));
        let fehler = laufe(probe, "local = 4", DEFAULT_BUDGET).unwrap_err();
        assert!(fehler.contains("skript"), "{fehler}");
    }
}
