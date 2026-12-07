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
}

impl CapabilityRegistry {
    pub fn new() -> Self {
        Self::default()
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
}
