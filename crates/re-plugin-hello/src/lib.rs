//! Das erste dynamische Plugin (ADR-0007, Stufe 2): es wird **nicht**
//! eingewarpt, sondern als `.so`/`.dll` zur Laufzeit geladen
//! (`re-editor --plugin pfad/zu/libre_plugin_hello.so` oder die Tür
//! `plugin.load`).
//!
//! Es zeigt das volle Pflichtprogramm einer dynamischen Bibliothek:
//!
//! * den Versions-Handshake (`re_plugin_api_version`) — reine Integer,
//!   noch ehe Rust-Typen die Grenze überqueren;
//! * die Anmeldung (`re_plugin_register_v1`) durch den Helfer
//!   `re_plugin::dynamic::eintrag`;
//! * ein eigenes Werkzeug unter eigenem Präfix — der Gastgeber stempelt
//!   jede Anmeldung auf Stufe 2, reservierte Räume (`editor.*`) wären
//!   abgewiesen.
//!
//! Bewusst winzig: ein einziges, rückwirkungsfreies Werkzeug. Es ist
//! der Beweis, nicht das Produkt.

use re_agent::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, Tier, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

/// Der Träger: hält den Deskriptor (der Gastgeber liest ihn vor der
/// Anmeldung).
pub struct HelloPlugin {
    desc: PluginDescriptor,
}

impl HelloPlugin {
    pub fn neu() -> Self {
        Self {
            desc: PluginDescriptor {
                id: "re-hello".into(),
                major: 1,
                min_api: PLUGIN_API_VERSION,
                tool_prefix: "hello.".into(),
                summary: "Beispiel-Plugin für Stufe 2: hello.punch".into(),
            },
        }
    }
}

impl EnginePlugin for HelloPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    /// Ehrlich: das hier ist Stufe 2. Der Loader stempelt ohnehin um —
    /// die Angabe ist Selbstauskunft, kein Freibrief.
    fn tier(&self) -> Tier {
        Tier::Dynamic
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let mut seam = Seam::new(host.capabilities, self.desc.clone());
        // register_try, nicht register: eine abgewiesene Anmeldung
        // (Duplikat bei doppeltem Laden) muss den Ladeversuch
        // scheitern lassen — kein Plugin darf "geladen" melden, ohne
        // etwas angemeldet zu haben.
        seam.register_try(
            ToolSpec::simple("hello.punch", "gibt einen Faustschlag zurück (Beweistest)"),
            |args: Value| {
                let grund = args.get("grund").and_then(|v| v.as_str()).unwrap_or("Spaß");
                Ok(json!({ "faust": "gepuncht", "grund": grund }))
            },
        )
    }
}

/// Handshake 1: welche Naht-Version baute diese Bibliothek?
#[no_mangle]
pub extern "C" fn re_plugin_api_version() -> u32 {
    PLUGIN_API_VERSION
}

/// Handshake 2: Anmeldung am Gastgeber. Der Helfer `eintrag` wendet
/// das Nachrichten-Format an (null = Erfolg).
///
/// # Safety
///
/// Wird nur vom Loader (`re_plugin::dynamic::laden`) mit einem
/// gültigen, gelebten `PluginHost` aufgerufen.
#[no_mangle]
pub unsafe extern "C" fn re_plugin_register_v1(
    host: &mut PluginHost<'_>,
) -> *const std::ffi::c_char {
    re_plugin::dynamic::eintrag(|h| HelloPlugin::neu().register(h), host)
}
