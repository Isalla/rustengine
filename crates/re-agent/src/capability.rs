//! Capability-Registry: die eine Wahrheit darüber, was die Engine kann.
//!
//! Editor-UI, Direkt-KI und MCP-Server speisen sich alle aus derselben
//! Liste — neue Engine-Funktionen sind damit automatisch auch KI-Werkzeuge.

use crate::telemetry::CallLedger;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// JSON-Wert (Parameter/Rückgaben der Werkzeuge).
pub type Json = Value;

/// Selbstbeschreibung eines Werkzeugs — kompatibel zu OpenAI tool-schema
/// und MCP `tools/list`, daher hier generisch gehalten.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON-Schema-Fragment: `{"typ": "object", "felder": {...}}` o. ä.
    /// M1 nutzt ein vereinfachtes Schema; M4 normalisiert es vollständig.
    pub params: Json,
}

impl ToolSpec {
    pub fn new(name: impl Into<String>, description: impl Into<String>, params: Json) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            params,
        }
    }

    /// Parameterloses Werkzeug.
    pub fn simple(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self::new(name, description, json!({ "typ": "object", "felder": {} }))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CapabilityError {
    #[error("unbekanntes Werkzeug: {0}")]
    Unknown(String),
    #[error("Werkzeug '{name}' fehlgeschlagen: {reason}")]
    Run { name: String, reason: String },
}

type Runner = Arc<dyn Fn(Json) -> Result<Json, String> + Send + Sync>;

/// Gastgeber-Filter (M16): nennt eine Tür den Grund, wird sie abgelehnt,
/// bevor sie läuft — siehe [`CapabilityRegistry::set_veto`].
type Veto = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Kasten für die Lauf-API der Naht (`re-plugin`): ein Gastgeber, der
/// die Registry nur über die Naht füttert, liefert den Runner bereits
/// verpackt an [`CapabilityRegistry::register_boxed`] an.
pub type BoxedRunner = Runner;

pub struct Capability {
    pub spec: ToolSpec,
    runner: Runner,
}

/// Registry aller Engine-Funktionen. `call` ist `&self`, damit der
/// Agent-Loop parallel zum Editor lesen kann; schreibende Capabilities
/// kapseln ihre innere Mutabilität selbst (Editor-Channel, Mutex, …).
///
/// Box AG: Die Werkzeugtafel sitzt hinter einer Arc-Zelle, der Klon
/// zeigt auf dieselbe Tafel. So kann eine Tür (z. B. `agent.run`) ihr
/// eigenes Registry-Exemplar mitschleifen und während ihres Laufs
/// durch dieselbe Tafel rufen — die Sperre ist nur beim Griff zur
/// Klemme gehalten, nie während des Laufens (Reentranz ohne Tod).
#[derive(Clone, Default)]
pub struct CapabilityRegistry {
    tools: Arc<Mutex<BTreeMap<String, Arc<Capability>>>>,
    /// Laufbuchhaltung (Box AF): jeder Aufruf durch diese Registry
    /// wird gezählt, gemessen und gegen den Deckel geprueft.
    usage: CallLedger,
    /// Gastgeber-Filter (M16): eine Antwort vor der Tuere — siehe
    /// [`set_veto`](Self::set_veto). Der Klon teilt denselben Filter.
    veto: Arc<Mutex<Option<Veto>>>,
}

impl CapabilityRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Gastgeber-Filter (M16): der Gastgeber legt sich vor seine Tafel —
    /// jede Tuere durch diese Registry (und jeden Klon derselben Tafel)
    /// geht zuerst durch den Filter. Meldet er einen Grund, wird die
    /// Tuere abgelehnt, bevor sie laeuft; der Schlag zahlt nicht, wie bei
    /// einem unbekannten Namen. So halten Fenster, Agentin und
    /// Waite-Gast dieselbe Absage — niemand laeuft an ihr vorbei.
    pub fn set_veto<F>(&mut self, f: F)
    where
        F: Fn(&str) -> Option<String> + Send + Sync + 'static,
    {
        *self.veto.lock().expect("Filter-Sperre vergiftet") = Some(Arc::new(f));
    }

    pub fn register<F>(&mut self, spec: ToolSpec, f: F)
    where
        F: Fn(Json) -> Result<Json, String> + Send + Sync + 'static,
    {
        self.register_boxed(spec, Arc::new(f));
    }

    /// Box-Variante von [`register`](Self::register) — für Gastgeber,
    /// die Werkzeug-Läufer über eine Naht (re-plugin) gereicht bekommen.
    pub fn register_boxed(&mut self, spec: ToolSpec, runner: BoxedRunner) {
        let name = spec.name.clone();
        tracing::debug!(tool = %name, "Capability registriert");
        self.tools
            .lock()
            .expect("Registry-Sperre vergiftet")
            .insert(name, Arc::new(Capability { spec, runner }));
    }

    pub fn remove(&mut self, name: &str) -> Option<ToolSpec> {
        self.tools
            .lock()
            .expect("Registry-Sperre vergiftet")
            .remove(name)
            .map(|c| c.spec.clone())
    }

    pub fn len(&self) -> usize {
        self.tools.lock().expect("Registry-Sperre vergiftet").len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        self.tools
            .lock()
            .expect("Registry-Sperre vergiftet")
            .values()
            .map(|c| c.spec.clone())
            .collect()
    }

    /// Alle Werkzeug-Namen, sortiert (Reports, Audit, Kommando-Palette).
    pub fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .tools
            .lock()
            .expect("Registry-Sperre vergiftet")
            .keys()
            .cloned()
            .collect();
        out.sort();
        out
    }

    pub fn has(&self, name: &str) -> bool {
        self.tools
            .lock()
            .expect("Registry-Sperre vergiftet")
            .contains_key(name)
    }

    /// Ein Werkzeug ausführen (Direktweg des Agent-Loops).
    pub fn call(&self, name: &str, args: Json) -> Result<Json, CapabilityError> {
        // Nur der Griff zur Klemme hoelt die Sperre — der Lauf selbst
        // laeuft frei, damit ein Werkzeug (agent.run!) durch dieselbe
        // Tafel zurueckrufen kann, ohne sich selbst zu verriegeln.
        let cap = self
            .tools
            .lock()
            .expect("Registry-Sperre vergiftet")
            .get(name)
            .cloned()
            .ok_or_else(|| CapabilityError::Unknown(name.to_string()))?;
        // M16 Gastgeber-Filter: die existiert, darf aber nicht laufen —
        // Absage mit Grund, vor der Stechuhr (ein Schlag, der nie lief,
        // zahlt nicht, wie beim unbekannten Namen).
        let absage = self
            .veto
            .lock()
            .expect("Filter-Sperre vergiftet")
            .as_ref()
            .and_then(|v| v(name));
        if let Some(reason) = absage {
            return Err(CapabilityError::Run {
                name: name.to_string(),
                reason,
            });
        }
        // Box AF: Stechuhr vor der Tuere. Ueberschreitet der Aufruf
        // den Deckel, laeuft er nie — die Ablehnung ist das Ergebnis.
        let slot = self
            .usage
            .begin("tool", name)
            .map_err(|reason| CapabilityError::Run {
                name: name.to_string(),
                reason,
            })?;
        let aus = (cap.runner)(args);
        slot.finish(aus.is_ok());
        aus.map_err(|reason| CapabilityError::Run {
            name: name.to_string(),
            reason,
        })
    }

    /// Der Laufzettel dieser Registry — Klon fuer Tueren und Tools,
    /// dieselbe Zelle dahinter.
    pub fn usage(&self) -> CallLedger {
        self.usage.clone()
    }

    /// Kompakte Werkzeugliste für den System-Prompt (Token-sparend).
    pub fn prompt_block(&self) -> String {
        let mut out = String::from("Verfügbare Werkzeuge:\n");
        for c in self
            .tools
            .lock()
            .expect("Registry-Sperre vergiftet")
            .values()
        {
            out.push_str(&format!("- {}: {}\n", c.spec.name, c.spec.description));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_registriert_und_ruft_au() {
        let mut reg = CapabilityRegistry::new();
        reg.register(
            ToolSpec::new("add", "zwei Zahlen addieren", json!({})),
            |args| {
                let a = args.get("a").and_then(|v| v.as_i64()).ok_or("a fehlt")?;
                let b = args.get("b").and_then(|v| v.as_i64()).ok_or("b fehlt")?;
                Ok(json!(a + b))
            },
        );
        assert_eq!(
            reg.call("add", json!({"a": 2, "b": 40})).unwrap(),
            json!(42)
        );
        assert!(matches!(
            reg.call("fehlt", json!({})),
            Err(CapabilityError::Unknown(_))
        ));
        assert!(reg.call("add", json!({})).is_err());
        assert!(reg.prompt_block().contains("add"));
    }

    #[test]
    fn gastgeber_filter_sagt_ab_bevor_die_tuer_laeuft() {
        let mut reg = CapabilityRegistry::new();
        let gelaufen = Arc::new(Mutex::new(0u32));
        for name in ["offen", "fremd"] {
            let zahl = gelaufen.clone();
            reg.register(ToolSpec::new(name, "zaehlt mit", json!({})), move |_| {
                *zahl.lock().unwrap() += 1;
                Ok(json!("ja"))
            });
        }
        // Ohne Filter laeuft alles.
        reg.call("fremd", json!({})).unwrap();
        assert_eq!(*gelaufen.lock().unwrap(), 1);
        // Mit Filter: 'fremd' sagt ab, bevor der Laeufer ran darf —
        // Grund im Fehler, Zahl unveraendert, 'offen' bleibt offen.
        reg.set_veto(|name| {
            (name == "fremd").then(|| "Ziel traegt 'fremd' nicht — Grund".to_string())
        });
        let e = reg.call("fremd", json!({})).unwrap_err();
        assert!(matches!(&e, CapabilityError::Run { name, .. } if name == "fremd"));
        assert!(e.to_string().contains("Grund"), "{e}");
        assert_eq!(*gelaufen.lock().unwrap(), 1, "die Absage-Tuer lief nie");
        reg.call("offen", json!({})).unwrap();
        assert_eq!(*gelaufen.lock().unwrap(), 2);
        // Unbekannt bleibt unbekannt — der Filter haengt hinter der Existenz.
        assert!(matches!(
            reg.call("nirgends", json!({})),
            Err(CapabilityError::Unknown(_))
        ));
        // Der Klon teilt denselben Filter: niemand laeuft an der Absage vorbei.
        let klon = reg.clone();
        assert!(klon
            .call("fremd", json!({}))
            .unwrap_err()
            .to_string()
            .contains("Grund"));
    }
}
