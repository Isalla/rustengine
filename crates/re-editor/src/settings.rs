//! Box AH (M11): die zentralen Einstellungen. Genau ein Fenster
//! stellt alles an der Engine, genau ein Fenster alles am Projekt —
//! und beide schreiben durch dieselben Türen wie Maus, Konsole, MCP
//! und Agentin (ADR-0001, ADR-0007).
//!
//! Zwei Speicher, klar getrennt:
//!
//! * **Engine-Blatt** — flache Schlüssel/Wert-Felder, die über das
//!   Projekt gelten. Sie liegen in einer Datei: `RE_ENGINE_SETTINGS`
//!   schlägt den Pfad, sonst `$XDG_CONFIG_HOME` bzw.
//!   `$HOME/.config/rustengine/engine.json` (Laufzeit-Umgebung, keine
//!   einkompilierten Rechnerpfade). Ohne beides bleibt die persistence
//!   ehrlich ausgeschaltet und der Bericht sagt „keine“.
//! * **Projekt-Blatt** — dasselbe Format, aber im Projekt selbst:
//!   `re_core::Project::einstellungen` wandert mit `project.save` und
//!   dem Dirty-Flag. Kein Projekt, keine Projekt-Einstellung.
//!
//! Die Provider-Einstellung (Box AG) bleibt die eine Zelle im
//! Kontext — dieses Blatt ist ihr Speicher: die Datei hält einen
//! reservierten `provider`-Abschnitt, den nur `agent.config` schreibt,
//! und der beim Start in genau diese Zelle bootet.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use re_agent::ProviderConfig;
use serde_json::Value;

/// Der reservierte Schlüssel: der Provider hat seine eigene Zelle und
/// seine eigene Tür — über `engine.cfg` ist er nicht schreibbar.
pub const SCHLUESSEL_PROVIDER: &str = "provider";

/// Längengrenze für Schlüssel: einstellbar, protokollierbar, kein
/// Speicherfass.
const SCHLUESSEL_MAX: usize = 64;

/// Ein Blatt: flache Schlüssel, JSON-Werte. BTreeMap = sortierte
/// Liste, identische Ausgabe auf jeder Maschine.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsDoc {
    pub felder: BTreeMap<String, Value>,
}

impl SettingsDoc {
    /// Schlüssel prüfen: nicht leer, keine Steuerzeichen, begrenzte
    /// Länge. Die eine Schranke für alle Schreibwege.
    pub fn schlüssel_prüfen(k: &str) -> Result<(), String> {
        if k.is_empty() {
            return Err("Schlüssel ist leer".into());
        }
        if k.chars().count() > SCHLUESSEL_MAX {
            return Err(format!("Schlüssel zu lang (max {SCHLUESSEL_MAX})"));
        }
        if k.chars().any(|c| c.is_control()) {
            return Err("Schlüssel enthält Steuerzeichen".into());
        }
        Ok(())
    }

    pub fn get(&self, k: &str) -> Option<&Value> {
        self.felder.get(k)
    }

    pub fn set(&mut self, k: &str, v: Value) {
        self.felder.insert(k.to_string(), v);
    }

    pub fn unset(&mut self, k: &str) -> bool {
        self.felder.remove(k).is_some()
    }

    /// Die Liste als JSON: Felder sortiert, Schlüssel mit Wert.
    pub fn bericht(&self) -> Value {
        let mut map = serde_json::Map::new();
        for (k, v) in &self.felder {
            map.insert(k.clone(), v.clone());
        }
        Value::Object(map)
    }
}

/// Die Engine-Datei: `RE_ENGINE_SETTINGS`, sonst XDG/HOME, sonst None —
/// persistence ehrlich aus.
pub fn engine_datei_pfad() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RE_ENGINE_SETTINGS") {
        // Leere = ausdruecklich aus: ueberhaupt keine persistence.
        if p.is_empty() {
            return None;
        }
        return Some(PathBuf::from(p));
    }
    #[cfg(test)]
    {
        // Unit-Tests fassen die echten Nutzereinstellungen nie an:
        // ohne RE_ENGINE_SETTINGS bleibt persistence schlicht aus.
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

/// Was aus der Engine-Datei beim Start ankommt: das generische Blatt
/// und der Provider-Abschnitt (getrennt — der Provider bootet in
/// seine eine Zelle, nicht ins Blatt).
#[derive(Clone, Debug, Default)]
pub struct EngineBoot {
    pub doc: SettingsDoc,
    pub provider: Option<ProviderConfig>,
    /// Der Pfad, aus dem geladen wurde — oder „keine“, wenn die
    /// Umgebung keinen hergibt.
    pub datei: Option<PathBuf>,
}

/// Datei-Form: { "felder": {…}, "provider": {…} } — beides optional,
/// fehlende Teile booten leer.
fn datei_text(doc: &SettingsDoc, provider: Option<&ProviderConfig>) -> String {
    let mut root = serde_json::Map::new();
    root.insert("felder".into(), doc.bericht());
    if let Some(p) = provider {
        if let Ok(v) = serde_json::to_value(p) {
            root.insert(SCHLUESSEL_PROVIDER.into(), v);
        }
    }
    serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default()
}

/// Laden: fehlende Datei ist kein Fehler (leerer Boot), kaputte Datei
/// auch nicht — sie wird mit Warnung ignoriert, die Engine startet
/// lieber ohne als mit halben Einstellungen.
pub fn engine_laden(pfad: Option<&Path>) -> EngineBoot {
    let Some(pfad) = pfad else {
        return EngineBoot::default();
    };
    let Ok(text) = std::fs::read_to_string(pfad) else {
        return EngineBoot {
            datei: Some(pfad.to_path_buf()),
            ..Default::default()
        };
    };
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        tracing::warn!(datei = %pfad.display(), "engine.json kaputt — Boot ignoriert sie");
        return EngineBoot {
            datei: Some(pfad.to_path_buf()),
            ..Default::default()
        };
    };
    let doc = root
        .get("felder")
        .and_then(Value::as_object)
        .map(|m| SettingsDoc {
            felder: m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        })
        .unwrap_or_default();
    let provider = root
        .get(SCHLUESSEL_PROVIDER)
        .cloned()
        .and_then(|v| serde_json::from_value::<ProviderConfig>(v).ok());
    EngineBoot {
        doc,
        provider,
        datei: Some(pfad.to_path_buf()),
    }
}

/// Speichern: atomar über tmp + rename, Elternordner werden angelegt.
/// Fehler gehen als Text zurück — die Tür meldet ehrlich, was sie
/// nicht konnte.
pub fn engine_speichern(
    pfad: Option<&Path>,
    doc: &SettingsDoc,
    provider: Option<&ProviderConfig>,
) -> Result<(), String> {
    let Some(pfad) = pfad else {
        return Err("keine Einstellungs-Datei: RE_ENGINE_SETTINGS oder HOME/XDG setzen".into());
    };
    if let Some(dir) = pfad.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Ordner {}: {e}", dir.display()))?;
        }
    }
    let tmp = pfad.with_extension("json.tmp");
    std::fs::write(&tmp, datei_text(doc, provider))
        .map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, pfad).map_err(|e| format!("rename -> {}: {e}", pfad.display()))?;
    Ok(())
}

/// Der Zustand der beiden zentralen Fenster — eine Zelle, Türen und
/// Fenster lesen und schreiben genau sie.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FensterFlagge {
    pub engine: bool,
    pub projekt: bool,
}

/// Die Engine-Blatt-Zelle (Arc — Tueren und Fenster teilen sie).
pub type SharedEngineDoc = std::sync::Arc<std::sync::Mutex<SettingsDoc>>;

/// Die Fenster-Flaggen-Zelle (Arc — Tueren und Fenster teilen sie).
pub type SharedFenster = std::sync::Arc<std::sync::Mutex<FensterFlagge>>;

#[cfg(test)]
mod tests {
    use super::*;
    use re_agent::ProviderKind;

    #[test]
    fn blatt_setzt_loescht_und_listet_sortiert() {
        let mut d = SettingsDoc::default();
        d.set("beta", serde_json::json!(2));
        d.set("alpha", serde_json::json!("eins"));
        assert_eq!(d.get("alpha"), Some(&serde_json::json!("eins")));
        assert!(d.unset("beta"));
        assert!(!d.unset("beta"));
        let liste: Vec<String> = d.felder.keys().cloned().collect();
        assert_eq!(liste, vec!["alpha".to_string()]);
    }

    #[test]
    fn schluessel_schranke_ist_einheitlich() {
        assert!(SettingsDoc::schlüssel_prüfen("ui.autosave").is_ok());
        assert!(SettingsDoc::schlüssel_prüfen("").is_err());
        assert!(SettingsDoc::schlüssel_prüfen("a\nb").is_err());
        assert!(SettingsDoc::schlüssel_prüfen(&"x".repeat(65)).is_err());
    }

    #[test]
    fn datei_roundtrip_haelt_blatt_und_provider() {
        let dir = std::env::temp_dir().join(format!("re-box-ah-{}", std::process::id()));
        let pfad = dir.join("engine.json");
        let _ = std::fs::remove_dir_all(&dir);
        let mut d = SettingsDoc::default();
        d.set("audio.standard", serde_json::json!(0.8));
        let provider = ProviderConfig {
            kind: ProviderKind::Ollama,
            base_url: "http://127.0.0.1:11434".into(),
            model: "klein".into(),
            api_key_env: None,
        };
        engine_speichern(Some(pfad.as_path()), &d, Some(&provider)).expect("speichern");
        let boot = engine_laden(Some(pfad.as_path()));
        assert_eq!(boot.doc, d);
        assert_eq!(boot.provider.as_ref(), Some(&provider));
        assert_eq!(boot.datei.as_deref(), Some(pfad.as_path()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fehlende_und_kaputte_datei_booten_leer_statt_zu_crashen() {
        let fehlt = std::env::temp_dir().join("re-box-ah-fehlt/engine.json");
        let boot = engine_laden(Some(fehlt.as_path()));
        assert!(boot.doc.felder.is_empty() && boot.provider.is_none());
        // „keine“ Datei (None) bootet ebenfalls leer.
        assert!(engine_laden(None).doc.felder.is_empty());
        // Kaputte Datei: warnen, leer booten, Pfad trotzdem melden.
        let dir = std::env::temp_dir().join(format!("re-box-ah-kaputt-{}", std::process::id()));
        let pfad = dir.join("engine.json");
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(&pfad, "{ nicht json").unwrap();
        let boot = engine_laden(Some(pfad.as_path()));
        assert!(boot.doc.felder.is_empty());
        assert_eq!(boot.datei.as_deref(), Some(pfad.as_path()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn speichern_ohne_pfad_sagt_ehrlich_nein() {
        let d = SettingsDoc::default();
        let e = engine_speichern(None, &d, None).expect_err("muss scheitern");
        assert!(e.contains("RE_ENGINE_SETTINGS"), "{e}");
    }
}
