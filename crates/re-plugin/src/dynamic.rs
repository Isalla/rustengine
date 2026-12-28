//! Stufe 2 der Naht (ADR-0007, Entscheidung 3): natives dynamisches
//! Laden hinter dem Feature `dynamic`.
//!
//! Erst-Einbieter-Werkzeug, ausdrücklich nicht die Dritte-Sande-Sandkiste
//! (die gehört zu Wasm und ist offen): eine `.so`/`.dll`, die mit
//! demselben Compiler und demselben `re-plugin` gebaut wurde. Der
//! Übergang ist per Konstruktion unsicher — deshalb drei Wachen:
//!
//! 1. **Reine Integer-Handshake zuerst.** Das einzige Symbol, das vor
//!    jeglichem Rust-Typ überquert, ist `re_plugin_api_version() -> u32`.
//!    Major-Fehler: Abweisung, die Bibliothek wird nie angerührt.
//! 2. **Stufe 2 stempelt der Gastgeber.** Der Loader wickelt die
//!    Capability-Tür in `ForcedTier` um — egal, welches Tier ein
//!    Plugin von sich behauptet, Anmeldungen laufen als
//!    [`Tier::Dynamic`] durch die Präfix-Regel. Reservierte Räume
//!    (`editor.*`, `world.*`) sind damit auch über die `.so` dicht.
//! 3. **Halb geladene Bibliotheken bleiben wohnen.** Schlägt die
//!    Anmeldung fehl, können bereits eingetragene Verschlüsse auf Code
//!    in der Bibliothek zeigen. Ein `dlclose` wäre ein hängender
//!    Zeiger — der Loader leakt die Bibliothek lieber (wenige KB) als
//!    dass je eine Tool-Zelle ins Nichts zeigt.
//!
//! Das Eintritts-Duo einer dynamischen Bibliothek (der Helfer
//! [`eintrag`] nimmt die Arbeit ab):
//!
//! ```ignore
//! #[no_mangle]
//! pub extern "C" fn re_plugin_api_version() -> u32 { re_plugin::PLUGIN_API_VERSION }
//!
//! #[no_mangle]
//! pub unsafe extern "C" fn re_plugin_register_v1(
//!     host: &mut re_plugin::PluginHost<'_>,
//! ) -> *const std::ffi::c_char {
//!     re_plugin::dynamic::eintrag(|h| MeinPlugin.register(h), host)
//! }
//! ```

use std::ffi::{c_char, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use libloading::{Library, Symbol};

use crate::{CapabilityDock, PluginDescriptor, PluginError, PluginHost, Tier, PLUGIN_API_VERSION};

/// Symbol mit der API-Version der gebauten Naht (reine Integer-Handshake).
pub const SYMBOL_API_VERSION: &[u8] = b"re_plugin_api_version\0";
/// Symbol mit der Anmelde-Funktion des Plugins.
pub const SYMBOL_REGISTER: &[u8] = b"re_plugin_register_v1\0";

/// Typ des Versions-Handshakes.
pub type ApiVersionFn = unsafe extern "C" fn() -> u32;
/// Typ der Anmelde-Funktion: bekommt nur den [`PluginHost`], liefert
/// `null` bei Erfolg oder eine Text-Nachricht (Fehlergrund).
pub type RegisterFn = unsafe extern "C" fn(&mut PluginHost<'_>) -> *const c_char;

/// Name des Versions-Symbols als Klartext (für Fehlermeldungen).
const NAME_API: &str = "re_plugin_api_version";
/// Name des Anmelde-Symbols als Klartext.
const NAME_REGISTER: &str = "re_plugin_register_v1";

/// Test-Docks: nehmen Anmeldungen entgegen und zählen sie.
#[cfg(test)]
mod test_support {
    use crate::{CapabilityDock, PanelDock, PanelSpec, PluginDescriptor, PluginError};
    use std::sync::Arc;

    pub struct ZählendesDock {
        pub anmeldungen: usize,
    }
    impl ZählendesDock {
        pub fn new() -> Self {
            Self { anmeldungen: 0 }
        }
    }
    impl CapabilityDock for ZählendesDock {
        fn register(
            &mut self,
            _desc: &PluginDescriptor,
            _tier: crate::Tier,
            _spec: re_agent::ToolSpec,
            _runner: Arc<
                dyn Fn(re_agent::capability::Json) -> Result<re_agent::capability::Json, String>
                    + Send
                    + Sync,
            >,
        ) -> Result<(), PluginError> {
            self.anmeldungen += 1;
            Ok(())
        }
    }

    pub struct SammelnderDock {
        pub specs: Vec<PanelSpec>,
    }
    impl SammelnderDock {
        pub fn new() -> Self {
            Self { specs: Vec::new() }
        }
    }
    impl PanelDock for SammelnderDock {
        fn add_panel(
            &mut self,
            _desc: &PluginDescriptor,
            spec: PanelSpec,
        ) -> Result<(), PluginError> {
            self.specs.push(spec);
            Ok(())
        }
    }
}

/// Eine geladene Bibliothek, die lebt, solange ihre Werkzeuge leben.
/// Solange dieses Hemd lebt, bleibt die `.so` im Adressraum — ihre
/// Verschlüsse zeigen auf ihren eigenen Code. Ein Entladen (dlclose)
/// ist bewusst nicht vorgesehen: Erst-Einbieter-Hot-Iteration
/// passiert durch Editor-Neustart, nicht durch Operieren am Code-Fundament.
pub struct GeladenesPlugin {
    /// Nur am Leben, damit die Bibliothek nicht entladen wird —
    /// ihre Werkzeuge zeigen auf ihren Code.
    _lib: Library,
    /// Die Datei, aus der sie kam (für `plugin.list`).
    pub datei: PathBuf,
}

impl std::fmt::Debug for GeladenesPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeladenesPlugin")
            .field("datei", &self.datei)
            .finish()
    }
}

/// Die Stufe-2-Wache: welches Tier ein Plugin meldet, ist ihm freigestellt —
/// durchgereicht wird immer als [`Tier::Dynamic`]. Kein Plugin darf
/// sich selbst auf Stufe 1 hochstufen.
struct ForcedTier<'a> {
    inner: &'a mut dyn CapabilityDock,
}

impl CapabilityDock for ForcedTier<'_> {
    fn register(
        &mut self,
        desc: &PluginDescriptor,
        _tier: Tier,
        spec: re_agent::ToolSpec,
        runner: Arc<
            dyn Fn(re_agent::capability::Json) -> Result<re_agent::capability::Json, String>
                + Send
                + Sync,
        >,
    ) -> Result<(), PluginError> {
        // Der Gastgeber setzt die Stufe — nicht das Plugin.
        self.inner.register(desc, Tier::Dynamic, spec, runner)
    }
}

/// Eine `.so`/`.dll` laden und am Gastgeber anmelden. **Sicherheit:**
/// wie bei jedem dlopen — nur Bibliotheken laden, deren Herkunft man
/// kennt, und nur solche, die mit demselben `re-plugin` und demselben
/// Compiler gebaut wurden. Der Weg: Handshake (reine Integer), dann
/// Anmeldung durch die Stufe-2-Wache; Fehlschläge lecken die
/// Bibliothek (Modul-Doku, Wache 3).
///
/// Die Panels-Tür reicht der Loader unverändert durch — der
/// Gastgeber-Dock prüft dort die Regel der doppelten Adressierbarkeit.
///
/// # Safety
///
/// Das Laden artfremder Binärdateien ist speicherunsicher per Design
/// (ADR-0007: "inherently unsafe; hence opt-in").
pub unsafe fn laden(
    datei: impl AsRef<Path>,
    host: &mut PluginHost<'_>,
) -> Result<GeladenesPlugin, PluginError> {
    let datei = datei.as_ref();
    let vorzeichen = datei.display().to_string();
    let lib = Library::new(datei).map_err(|e| PluginError::Dynamic {
        file: vorzeichen.clone(),
        reason: e.to_string(),
    })?;

    let ergebnis: Result<(), PluginError> = (|| {
        // Wache 1: reine Integer-Handshake, ehe Rust-Typen überqueren.
        let version: Symbol<ApiVersionFn> =
            lib.get(SYMBOL_API_VERSION)
                .map_err(|_| PluginError::Dynamic {
                    file: vorzeichen.clone(),
                    reason: format!(
                    "Symbol '{NAME_API}' fehlt — baute die Bibliothek gegen ein älteres re-plugin?"
                ),
                })?;
        let verlangt = unsafe { version() };
        if verlangt != PLUGIN_API_VERSION {
            return Err(PluginError::ApiMismatch {
                id: vorzeichen.clone(),
                min_api: verlangt,
                host_api: PLUGIN_API_VERSION,
            });
        }
        // Anmeldung — durch die Stufe-2-Wache (Wache 2).
        let registrieren: Symbol<RegisterFn> =
            lib.get(SYMBOL_REGISTER).map_err(|_| PluginError::Dynamic {
                file: vorzeichen.clone(),
                reason: format!(
                    "Symbol '{NAME_REGISTER}' fehlt — keine Anmelde-Funktion in der Bibliothek"
                ),
            })?;
        let PluginHost {
            capabilities,
            panels,
        } = host;
        // `host` ist ein Leih-Zeiger auf den Wirt-Host: die Felder
        // nachleihen, nicht umziehen.
        let mut bewachte_caps = ForcedTier {
            inner: &mut **capabilities,
        };
        let mut umgestempelt = PluginHost {
            capabilities: &mut bewachte_caps,
            panels: &mut **panels,
        };
        let nachricht = unsafe { registrieren(&mut umgestempelt) };
        if !nachricht.is_null() {
            // Sofort kopieren — die Nachricht gehört der Bibliothek.
            let text = unsafe { CStr::from_ptr(nachricht) }
                .to_string_lossy()
                .into_owned();
            return Err(PluginError::Dynamic {
                file: vorzeichen.clone(),
                reason: text,
            });
        }
        Ok(())
    })();

    match ergebnis {
        Ok(()) => Ok(GeladenesPlugin {
            _lib: lib,
            datei: datei.to_path_buf(),
        }),
        Err(e) => {
            // Wache 3: halbe Anmeldungen zeigen in diese Bibliothek —
            // sie bleibt resident, ein dlclose wäre der hängende Zeiger.
            std::mem::forget(lib);
            Err(e)
        }
    }
}

/// Die Plugin-Seite des Eintritts: führt `anmelden` aus und wendet das
/// Nachrichten-Format der Anmelde-Funktion an (null = Erfolg, sonst
/// ein geleakter CString-Text — der Loader kopiert ihn sofort; die
/// Bibliothek bleibt bei Fehlschlag ohnehin resident).
pub fn eintrag<F>(anmelden: F, host: &mut PluginHost<'_>) -> *const c_char
where
    F: FnOnce(&mut PluginHost<'_>) -> Result<(), PluginError>,
{
    match anmelden(host) {
        Ok(()) => std::ptr::null(),
        Err(e) => {
            let text = e.to_string().replace('\0', " ");
            CString::new(text)
                .unwrap_or_else(|_| CString::new("Plugin-Fehler ohne Text").expect("stattext"))
                .into_raw() as *const c_char
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ehrliche Fehlerpfade ohne Kunst-Bibliothek: eine echte
    /// Systembibliothek hat unsere Symbole nicht — der Loader muss
    /// sauber ablehnen, ohne zu laden (kein dlclose-Risiko: hier wurde
    /// nichts angemeldet, die Bibliothek wird regulär fallen gelassen).
    #[test]
    fn bibliothek_ohne_symbole_wird_ehrlich_abgewiesen() {
        // Eine Systembibliothek, die es auf jedem Läufer gibt.
        #[cfg(target_os = "windows")]
        let system = "kernel32.dll";
        #[cfg(target_os = "macos")]
        let system = "libSystem.B.dylib";
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let system = "libc.so.6";
        let mut reg = super::test_support::ZählendesDock::new();
        let mut panels = super::test_support::SammelnderDock::new();
        let mut host = PluginHost {
            capabilities: &mut reg as &mut dyn CapabilityDock,
            panels: &mut panels as &mut dyn crate::PanelDock,
        };
        let fehler = unsafe { laden(system, &mut host) }
            .expect_err("die Systembibliothek ist kein re-plugin");
        let text = fehler.to_string();
        assert!(text.contains(NAME_API), "{text}");
        assert!(!text.contains('\0'), "NUL-Texte in Meldungen");
    }

    /// Fehlende Datei: klare Meldung, kein Panic.
    #[test]
    fn fehlende_datei_nennt_die_datei() {
        let mut reg = super::test_support::ZählendesDock::new();
        let mut panels = super::test_support::SammelnderDock::new();
        let mut host = PluginHost {
            capabilities: &mut reg as &mut dyn CapabilityDock,
            panels: &mut panels as &mut dyn crate::PanelDock,
        };
        let fehler = unsafe { laden("gibt-es-nicht.so", &mut host) }
            .expect_err("fehlende Datei schlägt fehl");
        assert!(fehler.to_string().contains("gibt-es-nicht.so"), "{fehler}");
    }

    /// Die Wache 2 lässt kein höheres Tier durch: was als Static
    /// angemeldet werden will, landet als Dynamic beim echten Dock.
    #[test]
    fn stufe_wird_vom_gastgeber_gestempelt() {
        use crate::Tier;
        struct MerkDock(Vec<Tier>);
        impl CapabilityDock for MerkDock {
            fn register(
                &mut self,
                _desc: &PluginDescriptor,
                tier: Tier,
                _spec: re_agent::ToolSpec,
                _runner: Arc<
                    dyn Fn(re_agent::capability::Json) -> Result<re_agent::capability::Json, String>
                        + Send
                        + Sync,
                >,
            ) -> Result<(), PluginError> {
                self.0.push(tier);
                Ok(())
            }
        }
        let desc = PluginDescriptor {
            id: "test".into(),
            major: 1,
            min_api: PLUGIN_API_VERSION,
            tool_prefix: "test.".into(),
            summary: "t".into(),
        };
        let mut merk = MerkDock(Vec::new());
        let mut bewacht = ForcedTier { inner: &mut merk };
        let spec = re_agent::ToolSpec::simple("test.eins", "t");
        bewacht
            .register(
                &desc,
                Tier::Static,
                spec,
                Arc::new(|_| Ok(serde_json::json!({}))),
            )
            .expect("Durchreichen");
        assert_eq!(merk.0, vec![Tier::Dynamic], "nur Stufe 2 kommt durch");
    }
}
