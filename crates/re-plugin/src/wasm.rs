//! Stufe 3 der Naht (ADR-0007, Entscheidung 3): die Sandkiste für Dritte
//! hinter dem Feature `wasm`.
//!
//! Anders als dienative Stufe 2 (`.so` = voller Adressraum, nur für
//! Erste Anbieter) läuft hier der Fremd-Code in einer Wasm-Maschine:
//! **kein Dateisystem, kein Netz, keine Zeit, kein Zufall** — die
//! einzige Brücke nach außen ist eine einzige Host-Funktion
//! (`env.host_log`, die der Gastgeber mitliest). Alles Weitere ist
//! Zahlenspiel in einem linearen Speicher mit Kappen.
//!
//! Der Gast-Vertrag (bewusst winzig, in 20 Zeilen WAT erfüllbar):
//!
//! * Der Modul exportiert `memory` (linear), `re_alloc(len) -> ptr`
//!   (Allokator des Gastes, 8-byte-justiert) und
//!   `re_run(name_ptr, name_len, arg_ptr, arg_len) -> i64`.
//! * Das i64-Ergebnis ist `(ptr << 32 | len)` gepackt — Zeiger auf
//!   UTF-8-Bytes im Gastespeicher; `0` heißt „Abweisung".
//! * Der Anruf `re_run("__info__", "")` MUSS eine JSON-Selbstauskunft
//!   liefern: `{"name": "...", "version": "...", "funktionen": ["..."]}`
//!   — `name` folgt denselben Kleiderhaken-Regeln wie
//!   [`crate::PluginDescriptor`]
//!   und wird über [`crate::check_api`] geprüft.
//! * Argumente und Funktionsnamen schreibt der Gastgeber über
//!   `re_alloc` in den Gastespeicher; der Gast darf zurückschreiben
//!   oder die Zeiger weiterreichen (echo).
//!
//! Die Grenzen, die der Gastgeber erzwingt (der Gast kann sie nicht
//! abschalten):
//!
//! * **Kopfteil:** Moduldateien ≤ [`MAX_MODUL_BYTES`].
//! * **Gedächtnis:** lineare Speicher wachsen höchstens bis
//!   [`MAX_GAESTES_BYTES`] (Lader-Ressourcenwächter, `memory.grow`
//!   darüber schlägt redlich fehl).
//! * **Zeit:** jeder Anruf verbrennt höchstens [`STANDARD_BUDGET`]
//!   Treibstoff-Einheiten — Endlosschleifen enden als Fehler, nicht
//!   als Standbild.
//! * **Menge:** Argument ≤ [`MAX_ARGUMENT_BYTES`], Ergebnis ≤
//!   [`MAX_ERGEBNIS_BYTES`], Protokoll je Anruf ≤ [`MAX_PROTOKOLL_BYTES`].
//!
//! Ein geladenes Modul meldet **keine** eigenen Registry-Türen an —
//! es ist ein rechner, keine Stimme (die Sandkiste hat kein Dock).
//! Die Türen `plugin.wasm.*` im Editor sind die einzige Stimme, und
//! die gehört dem Gastgeber.

use std::path::Path;
use std::sync::Mutex;

use wasmtime::{
    AsContext, AsContextMut, Caller, Config, Engine, Extern, Instance, Linker, Memory, Module,
    ResourceLimiter, Store, TypedFunc,
};

/// Obergrenze für eine Moduldatei (Wasm-Text oder -Bytes).
pub const MAX_MODUL_BYTES: usize = 32 * 1024 * 1024;
/// Obergrenze für den linearen Speicher eines geladenen Moduls.
pub const MAX_GAESTES_BYTES: usize = 64 * 1024 * 1024;
/// Obergrenze für ein Argument (JSON-Text) je Anruf.
pub const MAX_ARGUMENT_BYTES: usize = 1024 * 1024;
/// Obergrenze für ein Ergebnis (JSON-Text) je Anruf.
pub const MAX_ERGEBNIS_BYTES: usize = 4 * 1024 * 1024;
/// Obergrenze für das mitgelesene Protokoll je Anruf.
pub const MAX_PROTOKOLL_BYTES: usize = 64 * 1024;
/// Treibstoff-Budget je Anruf (Elementaroperationen der Maschine).
pub const STANDARD_BUDGET: u64 = 100_000_000;
/// Eigenes Kleinbudget für den Selbstauskunfts-Anruf beim Laden.
const INFO_BUDGET: u64 = 20_000_000;
/// Höchstzahl der gemeldeten Funktionen eines Moduls.
const MAX_FUNKTIONEN: usize = 256;
/// Obergrenze für Tabellen-Wuchs (Elemente) — der Gast braucht keine
/// Riesentafeln, und auch sie kosten des Gastgebers Adressraum.
const MAX_TAFELLEN: usize = 64 * 1024;

/// Die Selbstauskunft, die `re_run("__info__", …)` liefern muss.
#[derive(Debug, Clone)]
pub struct WasmInfo {
    /// Kleiderhaken-Name des Moduls (Regeln wie [`crate::PluginDescriptor`]).
    pub name: String,
    /// Ankündigungsversion des Gastes (nur Text, die Naht prüft sie nicht).
    pub version: String,
    /// Die Funktionen, die der Gast unter `re_run` anruft.
    pub funktionen: Vec<String>,
    /// Dateiname der Quelle (für Meldungen; kein Pfad).
    pub quelle: String,
}

/// JSON-Meldung für Türen und Audit.
pub fn info_meldung(info: &WasmInfo) -> serde_json::Value {
    serde_json::json!({
        "name": info.name,
        "version": info.version,
        "funktionen": info.funktionen,
        "quelle": info.quelle,
    })
}

#[derive(serde::Deserialize)]
struct InfoRoh {
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    funktionen: Vec<String>,
}

/// Was ein Anruf zurückbringt: Ergebnis-Text, das mitgelesene
/// Protokoll und den verbrauchten Treibstoff.
#[derive(Debug)]
pub struct Auskunft {
    /// UTF-8-Ergebnis des Gastes (Türen deuten es als JSON um).
    pub ergebnis: String,
    /// Was der Gast über `env.host_log` meldete (zusammengelesen).
    pub protokoll: String,
    /// `true`, wenn das Protokoll an der Kappe endet.
    pub protokoll_abgeschnitten: bool,
    /// Verbrannte Treibstoff-Einheiten dieses Anrufs.
    pub verbraucht: u64,
}

/// Innenleben des Gast-Ladegraums (an die Host-Brücke weitergereicht).
#[derive(Default)]
struct Zustand {
    kappe: Speicherkappe,
    protokoll: Vec<u8>,
    protokoll_abgeschnitten: bool,
}

impl Zustand {
    fn loggen(&mut self, bytes: &[u8]) {
        let frei = MAX_PROTOKOLL_BYTES.saturating_sub(self.protokoll.len());
        if frei == 0 {
            if !bytes.is_empty() {
                self.protokoll_abgeschnitten = true;
            }
            return;
        }
        if bytes.len() > frei {
            self.protokoll.extend_from_slice(&bytes[..frei]);
            self.protokoll_abgeschnitten = true;
        } else {
            self.protokoll.extend_from_slice(bytes);
        }
    }
}

/// Ressourcenwächter: lässt lineare Speicher nur bis zur Kappe wachsen
/// (Wasmtime-51-API: `memory_growing`/`table_growing` geben `Ok(bool)`).
/// Das Zurückweisen ist kein Trap — `memory.grow` liefert dann `-1`,
/// und der Gast muss redlich damit umgehen (unser Prüfling meldet 0).
#[derive(Clone)]
struct Speicherkappe {
    max_bytes: usize,
}

impl Default for Speicherkappe {
    fn default() -> Self {
        Self {
            max_bytes: MAX_GAESTES_BYTES,
        }
    }
}

impl ResourceLimiter for Speicherkappe {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(desired <= self.max_bytes)
    }

    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(desired <= MAX_TAFELLEN)
    }
}

/// Der Kafig: Store + Instanz + Speichergriff gehören zusammen —
/// nur unter einem Schloss angefasst, damit zwei Türen nie in
/// denselben linearen Speicher greifen.
struct Kaefig {
    speicher: Store<Zustand>,
    instanz: Instance,
    gedechtnis: Memory,
}

/// Ein geladenes, sandkastiertes Modul. Lebt, bis der Gastgeber es
/// verwirft (`plugin.wasm.unload`) — es hält nichts am Adressraum fest.
pub struct GeladenesWasm {
    info: WasmInfo,
    kaefig: Mutex<Kaefig>,
}

/// Druckbare Selbstauskunft — der Kafig selbst (Store, Instanz) ist
/// nicht druckbar und bleibt bewusst fort.
impl std::fmt::Debug for GeladenesWasm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeladenesWasm")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

impl GeladenesWasm {
    /// Die geprüfte Selbstauskunft.
    pub fn info(&self) -> &WasmInfo {
        &self.info
    }

    /// Ein Gast-Funktionsaufruf: schreibt `name` und `argument` in den
    /// Gastespeicher, ruft `re_run` und liest das Ergebnis zurück.
    /// Der Fehlerweg ist immer eine handlungsfähige Meldung.
    pub fn ruf(&self, funktion: &str, argument: &[u8]) -> Result<Auskunft, String> {
        if argument.len() > MAX_ARGUMENT_BYTES {
            return Err(format!(
                "Argument zu groß ({} Bytes, Kappe {})",
                argument.len(),
                MAX_ARGUMENT_BYTES
            ));
        }
        if !self.info.funktionen.iter().any(|f| f == funktion) {
            return Err(format!(
                "Modul '{}' meldet keine Funktion '{funktion}' — plugin.wasm.list zeigt, was es kann",
                self.info.name
            ));
        }
        let mut kaefig = self
            .kaefig
            .lock()
            .map_err(|_| "Sandkasten-Zelle defekt".to_string())?;
        ruf_im_kaefig(&mut kaefig, funktion, argument)
            .map_err(|e| format!("Modul '{}', Funktion '{funktion}': {e}", self.info.name))
    }
}

fn ruf_im_kaefig(kaefig: &mut Kaefig, funktion: &str, argument: &[u8]) -> Result<Auskunft, String> {
    let Kaefig {
        speicher,
        instanz,
        gedechtnis,
    } = kaefig;
    speicher.data_mut().protokoll.clear();
    speicher.data_mut().protokoll_abgeschnitten = false;
    speicher
        .set_fuel(STANDARD_BUDGET)
        .map_err(|e| format!("Budget-setting fehlgeschlagen: {e}"))?;

    let alloc = instanz
        .get_typed_func::<i32, i32>(&mut *speicher, "re_alloc")
        .map_err(|e| format!("re_alloc nicht greifbar: {e}"))?;
    let run = instanz
        .get_typed_func::<(i32, i32, i32, i32), i64>(&mut *speicher, "re_run")
        .map_err(|e| format!("re_run nicht greifbar: {e}"))?;

    // Namens- und Argumentbytes gehören in den Gastespeicher — der
    // Allokator gehört dem Gast; wir fassen nur durch ihn an.
    let name = funktion.as_bytes();
    let np = weise_zu(&mut *speicher, &alloc, gedechtnis, name)?;
    let ap = weise_zu(&mut *speicher, &alloc, gedechtnis, argument)?;
    let gepackt = run
        .call(
            &mut *speicher,
            (np, name.len() as i32, ap, argument.len() as i32),
        )
        .map_err(beschreibe)?;
    let ergebnis = lies_gepaecktes_ergebnis(&mut *speicher, gedechtnis, gepackt)?;
    let verbraucht = STANDARD_BUDGET - speicher.get_fuel().unwrap_or(STANDARD_BUDGET);
    let z = speicher.data();
    Ok(Auskunft {
        ergebnis,
        protokoll: String::from_utf8_lossy(&z.protokoll).into_owned(),
        protokoll_abgeschnitten: z.protokoll_abgeschnitten,
        verbraucht,
    })
}

/// Bytes über den Gast-Allokator in den Gastespeicher schreiben.
fn weise_zu(
    speicher: &mut Store<Zustand>,
    alloc: &TypedFunc<i32, i32>,
    gedechtnis: &Memory,
    bytes: &[u8],
) -> Result<i32, String> {
    let laenge: i32 = bytes
        .len()
        .try_into()
        .map_err(|_| "Länge übersteigt i32 (interne Grenze)".to_string())?;
    let ptr = alloc
        .call(&mut *speicher, laenge.max(1))
        .map_err(beschreibe)?;
    if ptr <= 0 {
        return Err("Gast-Allokator verweigert (re_alloc gab 0)".to_string());
    }
    if bytes.is_empty() {
        return Ok(ptr);
    }
    gedechtnis
        .write(speicher.as_context_mut(), ptr as usize, bytes)
        .map_err(|e| format!("Schreiben in den Gastespeicher misslang: {e}"))?;
    Ok(ptr)
}

/// Das gepackte i64-Ergebnis (ptr<<32|len) aus dem Gastespeicher lesen.
fn lies_gepaecktes_ergebnis(
    speicher: &mut Store<Zustand>,
    gedechtnis: &Memory,
    gepackt: i64,
) -> Result<String, String> {
    if gepackt == 0 {
        return Err("Gast meldete kein Ergebnis (0)".to_string());
    }
    if gepackt < 0 {
        return Err("Gast meldete ein unsinniges Ergebnis (Vorzeichen-bit)".to_string());
    }
    let ptr = (gepackt >> 32) as usize;
    let len = (gepackt & 0xFFFF_FFFF) as usize;
    if len > MAX_ERGEBNIS_BYTES {
        return Err(format!(
            "Ergebnis zu groß ({len} Bytes, Kappe {MAX_ERGEBNIS_BYTES})"
        ));
    }
    let groesse = gedechtnis.data_size(speicher.as_context());
    if ptr.checked_add(len).is_none_or(|ende| ende > groesse) {
        return Err(format!(
            "Ergebnis-Zeiger ({ptr}, {len}) liegt außerhalb des Gastespeichers ({groesse} Bytes)"
        ));
    }
    let mut puffer = vec![0u8; len];
    gedechtnis
        .read(speicher.as_context(), ptr, &mut puffer)
        .map_err(|e| format!("Ergebnis-Lesen fehlgeschlagen: {e}"))?;
    String::from_utf8(puffer).map_err(|_| "Ergebnis ist kein UTF-8".to_string())
}

/// Trap-Meldung in handlungsfähiges Deutsch gießen. Die
/// Ursache-Kette (`{e:#}`) zählt mit — der Treibstoff-Hinrich steckt
/// bei Wasmtime dort, nicht in der ersten Zeile.
fn beschreibe(e: wasmtime::Error) -> String {
    let text = format!("{e:#}");
    let klein = text.to_lowercase();
    if klein.contains("fuel") || klein.contains("budget") {
        format!(
            "Treibstoff-Budget verbrannt ({STANDARD_BUDGET} Einheiten) — der Gast lief in eine \
             Endlosschleife oder arbeitet zu schwer; die Sandkiste hat ihn redlich abgebrochen"
        )
    } else {
        text
    }
}

/// Der Laufzeit-Kern: ein Engine-Handlauf für alle geladenen Module
/// (klont billig). Wird nur mit Feature `wasm` gebaut.
#[derive(Clone)]
pub struct WasmKern {
    engine: Engine,
}

impl WasmKern {
    /// Die Maschine aufsetzen (Cranelift, Treibstoff, kein WASI).
    pub fn neu() -> Result<Self, String> {
        let mut config = Config::new();
        config.consume_fuel(true);
        // Bewusst alles andere AUS: kein Wasm-Threads, SIMD ist okay
        // (reine Zahlenspiel-Arithmetik), aber keine Vorschau-Türen.
        let engine =
            Engine::new(&config).map_err(|e| format!("Wasm-Maschine startet nicht: {e}"))?;
        Ok(Self { engine })
    }

    /// Modul von der Platte laden (Größenwächter vor dem ersten Byte).
    pub fn laden_datei(&self, pfad: &Path) -> Result<GeladenesWasm, String> {
        let quelle = pfad
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("?")
            .to_string();
        let datei = std::fs::metadata(pfad).map_err(|e| format!("Modul nicht lesbar: {e}"))?;
        if datei.len() > MAX_MODUL_BYTES as u64 {
            return Err(format!(
                "Moduldatei zu groß ({} Bytes, Kappe {MAX_MODUL_BYTES})",
                datei.len()
            ));
        }
        let bytes = std::fs::read(pfad).map_err(|e| format!("Modul nicht lesbar: {e}"))?;
        self.laden(&bytes, &quelle)
    }

    /// Modul-Bytes (Wasm-Binarform oder WAT-Text) validieren,
    /// instanziieren und über `__info__` vorfühlen.
    pub fn laden(&self, bytes: &[u8], quelle: &str) -> Result<GeladenesWasm, String> {
        if bytes.len() > MAX_MODUL_BYTES {
            return Err(format!(
                "Modul zu groß ({} Bytes, Kappe {MAX_MODUL_BYTES})",
                bytes.len()
            ));
        }
        let modul = Module::new(&self.engine, bytes)
            .map_err(|e| format!("Modul '{quelle}' ungültig: {e:#}"))?;
        let mut speicher = Store::new(&self.engine, Zustand::default());
        speicher.limiter(|z| &mut z.kappe);
        let mut linker: Linker<Zustand> = Linker::new(&self.engine);
        // Die einzige Brücke nach außen: ein Log, das der Gastgeber
        // mitliest. Kein Netz, keine Platte, keine Uhr — Absicht.
        linker
            .func_wrap("env", "host_log", host_log)
            .map_err(|e| format!("Die Log-Brücke lässt sich nicht bauen: {e}"))?;
        let instanz = linker
            .instantiate(&mut speicher, &modul)
            .map_err(|e| format!("Modul '{quelle}' lässt sich nicht instanziieren: {e}"))?;
        let gedechtnis = match instanz.get_export(&mut speicher, "memory") {
            Some(Extern::Memory(m)) => m,
            _ => {
                return Err(format!(
                    "Modul '{quelle}' exportiert seinen linearen Speicher nicht als 'memory' — \
                     der Gast-Vertrag verlangt (memory (export \"memory\") …)"
                ))
            }
        };
        for pflicht in ["re_alloc", "re_run"] {
            let vorhanden = instanz
                .get_export(&mut speicher, pflicht)
                .is_some_and(|x| matches!(x, Extern::Func(_)));
            if !vorhanden {
                return Err(format!(
                    "Modul '{quelle}' exportiert {pflicht} nicht — ohne diese Funktion \
                     kann die Sandkiste ihm nichts anvertrauen"
                ));
            }
        }
        let mut kaefig = Kaefig {
            speicher,
            instanz,
            gedechtnis,
        };
        // Selbstauskunft vorfühlen — wer die nicht ehrlich liefert,
        // kommt nicht hinein.
        kaefig
            .speicher
            .set_fuel(INFO_BUDGET)
            .map_err(|e| format!("Budget-setting fehlgeschlagen: {e}"))?;
        let roh = {
            let alloc = kaefig
                .instanz
                .get_typed_func::<i32, i32>(&mut kaefig.speicher, "re_alloc")
                .map_err(|e| format!("re_alloc nicht greifbar: {e}"))?;
            let run = kaefig
                .instanz
                .get_typed_func::<(i32, i32, i32, i32), i64>(&mut kaefig.speicher, "re_run")
                .map_err(|e| format!("re_run nicht greifbar: {e}"))?;
            const NAME: &[u8] = b"__info__";
            let np = weise_zu(&mut kaefig.speicher, &alloc, &kaefig.gedechtnis, NAME)?;
            let ap = weise_zu(&mut kaefig.speicher, &alloc, &kaefig.gedechtnis, b"")?;
            let gepackt = run
                .call(&mut kaefig.speicher, (np, NAME.len() as i32, ap, 0))
                .map_err(beschreibe)?;
            let text = lies_gepaecktes_ergebnis(&mut kaefig.speicher, &kaefig.gedechtnis, gepackt)
                .map_err(|e| format!("Modul '{quelle}' verweigert die Selbstauskunft: {e}"))?;
            serde_json::from_str::<InfoRoh>(&text)
                .map_err(|e| format!("Modul '{quelle}' meldet unlesbare Selbstauskunft: {e}"))?
        };
        if roh.funktionen.len() > MAX_FUNKTIONEN {
            return Err(format!(
                "Modul '{quelle}' meldet {} Funktionen — Kappe {MAX_FUNKTIONEN}",
                roh.funktionen.len()
            ));
        }
        let desc = crate::PluginDescriptor {
            id: roh.name.clone(),
            major: 1,
            min_api: crate::PLUGIN_API_VERSION,
            tool_prefix: format!("{}.", roh.name),
            summary: format!("Wasm-Modul aus {quelle}"),
        };
        crate::check_api(&desc)
            .map_err(|e| format!("Modul '{quelle}' meldet einen unzulässigen Namen: {e}"))?;
        let info = WasmInfo {
            name: roh.name,
            version: roh.version,
            funktionen: roh.funktionen,
            quelle: quelle.to_string(),
        };
        tracing::info!(
            plugin = %info.name,
            quelle = %info.quelle,
            funktionen = info.funktionen.len(),
            "Wasm-Modul geladen (Sandkiste)"
        );
        Ok(GeladenesWasm {
            info,
            kaefig: Mutex::new(kaefig),
        })
    }
}

/// Die einzige Host-Brücke: Protokoll abholen und mitlesen.
fn host_log(mut caller: Caller<'_, Zustand>, ptr: i32, len: i32) {
    if ptr < 0 || len <= 0 {
        return;
    }
    let Some(Extern::Memory(gedechtnis)) = caller.get_export("memory") else {
        return;
    };
    let laenge = (len as usize).min(MAX_PROTOKOLL_BYTES);
    let mut puffer = vec![0u8; laenge];
    if gedechtnis
        .read(caller.as_context(), ptr as usize, &mut puffer)
        .is_ok()
    {
        let ende = match std::str::from_utf8(&puffer) {
            Ok(_) => puffer.len(),
            Err(um) => um.valid_up_to(),
        };
        caller.data_mut().loggen(&puffer[..ende]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Der Muster-Gast: Selbstauskunft, echo (Argument zurückreichen)
    /// und `guss` (feste Gruß-Botschaft). Zeigt, wie winzig der
    /// Vertrag ist — und dass er ohne einen einzigen Import erfüllt
    /// werden kann.
    const WAT_ECHO: &str = r#"
(module
  (memory (export "memory") 1)
  (global $frei (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{\"name\":\"echo-wasm\",\"version\":\"0.1\",\"funktionen\":[\"echo\",\"guss\"]}")
  (data (i32.const 3072) "{\"text\":\"Hallo Sandkiste!\"}")
  (func (export "re_alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $frei))
    (global.set $frei (i32.add (global.get $frei)
                     (i32.and (i32.add (local.get $n) (i32.const 16)) (i32.const -8))))
    (local.get $p))
  (func $packe (param $p i32) (param $l i32) (result i64)
    (i64.or (i64.shl (i64.extend_i32_u (local.get $p)) (i64.const 32))
            (i64.extend_i32_u (local.get $l))))
  (func (export "re_run") (param $np i32) (param $nl i32) (param $ap i32) (param $al i32) (result i64)
    (if (result i64)
      (i32.and (i32.eq (local.get $nl) (i32.const 8))
               (i64.eq (i64.load (local.get $np)) (i64.const 0x5f5f6f666e695f5f)))
      (then (call $packe (i32.const 1024) (i32.const 65)))
      (else
        (if (result i64)
          (i32.and (i32.eq (local.get $nl) (i32.const 4))
                   (i32.eq (i32.load (local.get $np)) (i32.const 0x6f686365)))
          (then (call $packe (local.get $ap) (local.get $al)))
          (else
            (if (result i64)
              (i32.and (i32.eq (local.get $nl) (i32.const 4))
                       (i32.eq (i32.load (local.get $np)) (i32.const 0x73737567)))
              (then (call $packe (i32.const 3072) (i32.const 27)))
              (else (i64.const 0)))))))))
"#;

    /// Gast mit Protokoll-Brücke: meldet über `env.host_log` und
    /// antwortet mit demselben Text.
    const WAT_PLAUDER: &str = r#"
(module
  (import "env" "host_log" (func $log (param i32 i32)))
  (memory (export "memory") 1)
  (global $frei (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{\"name\":\"plauder-wasm\",\"version\":\"0.1\",\"funktionen\":[\"sag\"]}")
  (data (i32.const 2048) "Plauderblitz.")
  (func (export "re_alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $frei))
    (global.set $frei (i32.add (global.get $frei)
                     (i32.and (i32.add (local.get $n) (i32.const 16)) (i32.const -8))))
    (local.get $p))
  (func $packe (param $p i32) (param $l i32) (result i64)
    (i64.or (i64.shl (i64.extend_i32_u (local.get $p)) (i64.const 32))
            (i64.extend_i32_u (local.get $l))))
  (func (export "re_run") (param $np i32) (param $nl i32) (param $ap i32) (param $al i32) (result i64)
    (if (result i64)
      (i32.and (i32.eq (local.get $nl) (i32.const 8))
               (i64.eq (i64.load (local.get $np)) (i64.const 0x5f5f6f666e695f5f)))
      (then (call $packe (i32.const 1024) (i32.const 60)))
      (else
        (if (result i64)
          (i32.and (i32.eq (local.get $nl) (i32.const 3))
                   (i32.and (i32.eq (i32.load8_u (local.get $np)) (i32.const 0x73))
                            (i32.eq (i32.load16_u offset=1 (local.get $np)) (i32.const 0x6761))))
          (then
            (call $log (i32.const 2048) (i32.const 13))
            (call $packe (i32.const 2048) (i32.const 13)))
          (else (i64.const 0)))))))
"#;

    /// Gast, dessen Arbeitsfunktion nie endet — der Treibstoff muss
    /// ihn nachlich stoppen.
    const WAT_ENDLOS: &str = r#"
(module
  (memory (export "memory") 1)
  (global $frei (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{\"name\":\"endlos-wasm\",\"version\":\"0.1\",\"funktionen\":[\"rasple\"]}")
  (func (export "re_alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $frei))
    (global.set $frei (i32.add (global.get $frei)
                     (i32.and (i32.add (local.get $n) (i32.const 16)) (i32.const -8))))
    (local.get $p))
  (func $packe (param $p i32) (param $l i32) (result i64)
    (i64.or (i64.shl (i64.extend_i32_u (local.get $p)) (i64.const 32))
            (i64.extend_i32_u (local.get $l))))
  (func (export "re_run") (param $np i32) (param $nl i32) (param $ap i32) (param $al i32) (result i64)
    (local $x i32)
    (if (result i64)
      (i32.and (i32.eq (local.get $nl) (i32.const 8))
               (i64.eq (i64.load (local.get $np)) (i64.const 0x5f5f6f666e695f5f)))
      (then (call $packe (i32.const 1024) (i32.const 62)))
      (else
        (loop $endlos
          (local.set $x (i32.add (local.get $x) (i32.const 1)))
          (br $endlos))
        (i64.const 0)))))
"#;

    /// Gast, der eine unbekannte Host-Funktion importieren will
    /// (Netz anbetteln) — die Instanziierung muss ehrlich beißen.
    const WAT_FRMD: &str = r#"
(module
  (import "env" "host_net" (func $net (param i32 i32)))
  (memory (export "memory") 1)
  (func (export "re_alloc") (param $n i32) (result i32) (i32.const 65536))
  (func (export "re_run") (param i32 i32 i32 i32) (result i64) (i64.const 0)))
"#;

    /// Gast ohne `re_alloc` — der Gastgeber kann ihm nichts anvertrauen.
    const WAT_OHNE_ALLOC: &str = r#"
(module
  (memory (export "memory") 1)
  (func (export "re_run") (param i32 i32 i32 i32) (result i64) (i64.const 0)))
"#;

    /// Gast, der den Speicher über die Kappe wachsen lassen will.
    const WAT_WUCHER: &str = r#"
(module
  (memory (export "memory") 1 8192)
  (global $frei (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{\"name\":\"wucher-wasm\",\"version\":\"0.1\",\"funktionen\":[\"wachse\"]}")
  (data (i32.const 2048) "gewachsen")
  (func (export "re_alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $frei))
    (global.set $frei (i32.add (global.get $frei)
                     (i32.and (i32.add (local.get $n) (i32.const 16)) (i32.const -8))))
    (local.get $p))
  (func $packe (param $p i32) (param $l i32) (result i64)
    (i64.or (i64.shl (i64.extend_i32_u (local.get $p)) (i64.const 32))
            (i64.extend_i32_u (local.get $l))))
  (func (export "re_run") (param $np i32) (param $nl i32) (param $ap i32) (param $al i32) (result i64)
    (if (result i64)
      (i32.and (i32.eq (local.get $nl) (i32.const 8))
               (i64.eq (i64.load (local.get $np)) (i64.const 0x5f5f6f666e695f5f)))
      (then (call $packe (i32.const 1024) (i32.const 62)))
      (else
        (if (result i64)
          (i32.and (i32.eq (local.get $nl) (i32.const 6))
                   (i32.and (i32.eq (i32.load (local.get $np)) (i32.const 0x68636177))
                            (i32.eq (i32.load16_u offset=4 (local.get $np)) (i32.const 0x6573))))
          (then
            (if (result i64)
              (i32.eq (memory.grow (i32.const 8000)) (i32.const -1))
              (then (i64.const 0))
              (else (call $packe (i32.const 2048) (i32.const 9)))))
          (else (i64.const 0)))))))
"#;

    /// Gast mit unzüchtigem Namen in der Selbstauskunft.
    const WAT_FREMDE_ID: &str = r#"
(module
  (memory (export "memory") 1)
  (data (i32.const 1024) "{\"name\":\"Boeser Name!\",\"version\":\"0.1\",\"funktionen\":[]}")
  (func (export "re_alloc") (param $n i32) (result i32) (i32.const 4096))
  (func (export "re_run") (param $np i32) (param $nl i32) (param $ap i32) (param $al i32) (result i64)
    (if (result i64)
      (i32.and (i32.eq (local.get $nl) (i32.const 8))
               (i64.eq (i64.load (local.get $np)) (i64.const 0x5f5f6f666e695f5f)))
      (then (i64.or (i64.shl (i64.extend_i32_u (i32.const 1024)) (i64.const 32))
                    (i64.extend_i32_u (i32.const 55))))
      (else (i64.const 0)))))
"#;

    fn kern() -> WasmKern {
        WasmKern::neu().expect("Wasm-Maschine")
    }

    #[test]
    fn echo_gast_laeuft_durch_den_kaefig() {
        let g = kern()
            .laden(WAT_ECHO.as_bytes(), "echo.wat")
            .expect("echo laden");
        assert_eq!(g.info().name, "echo-wasm");
        assert_eq!(g.info().version, "0.1");
        assert_eq!(g.info().funktionen, vec!["echo", "guss"]);
        // echo: Argumentbytezeilen kommen unveraendert zurueck.
        let ant = g
            .ruf("echo", br#"{"zutat":"Paritaet"}"#)
            .expect("echo-Anruf");
        assert_eq!(ant.ergebnis, r#"{"zutat":"Paritaet"}"#);
        assert!(ant.verbraucht > 0, "Treibstoff muss gezahlt werden");
        // fester Text aus der zweiten Funktion.
        let gruss = g.ruf("guss", b"").expect("guss-Anruf");
        assert_eq!(gruss.ergebnis, "{\"text\":\"Hallo Sandkiste!\"}");
    }

    #[test]
    fn unbekannte_funktion_wird_ehrlich_abgewiesen() {
        let g = kern()
            .laden(WAT_ECHO.as_bytes(), "echo.wat")
            .expect("echo laden");
        let fehler = g.ruf("nirgendwo", b"").expect_err("darf nicht durchgehen");
        assert!(fehler.contains("meldet keine Funktion"), "{fehler}");
        assert!(fehler.contains("plugin.wasm.list"), "{fehler}");
    }

    #[test]
    fn protokoll_laeuft_ueber_die_einzige_bruecke() {
        let g = kern()
            .laden(WAT_PLAUDER.as_bytes(), "plauder.wat")
            .expect("plauder laden");
        let ant = g.ruf("sag", b"").expect("sag-Anruf");
        assert_eq!(ant.ergebnis, "Plauderblitz.");
        assert_eq!(ant.protokoll, "Plauderblitz.");
        assert!(!ant.protokoll_abgeschnitten);
    }

    #[test]
    fn endlosschleife_verbrennt_das_budget() {
        let g = kern()
            .laden(WAT_ENDLOS.as_bytes(), "endlos.wat")
            .expect("endlos laden");
        let fehler = g.ruf("rasple", b"").expect_err("die Schleife muss stoppen");
        assert!(fehler.contains("Budget"), "{fehler}");
        assert!(fehler.contains("Endlosschleife"), "{fehler}");
        // Der Kaefig bleibt danach benutzbar — nur die Schleife starb.
        assert_eq!(g.info().name, "endlos-wasm");
    }

    #[test]
    fn fremder_import_bekommt_keine_tuer() {
        let fehler = kern()
            .laden(WAT_FRMD.as_bytes(), "fremd.wat")
            .expect_err("host_net existiert nicht");
        let text = fehler.to_lowercase();
        assert!(
            text.contains("host_net") || text.contains("instanziieren"),
            "{fehler}"
        );
    }

    #[test]
    fn ohne_re_alloc_ist_ende() {
        let fehler = kern()
            .laden(WAT_OHNE_ALLOC.as_bytes(), "karg.wat")
            .expect_err("ohne Allokator keine Anfassung");
        assert!(fehler.contains("re_alloc"), "{fehler}");
    }

    #[test]
    fn speicherwuchs_stoesst_an_die_kappe() {
        let g = kern()
            .laden(WAT_WUCHER.as_bytes(), "wucher.wat")
            .expect("wucher laden");
        // Der Wirts-Waechter verweigert den Wuchs; der Gast meldet
        // daraufhin 0 — die Sandkiste antwortet ehrlich, nicht still.
        let fehler = g
            .ruf("wachse", b"")
            .expect_err("16 MiB-Wuchs muss abgewiesen werden");
        assert!(fehler.contains("kein Ergebnis"), "{fehler}");
    }

    #[test]
    fn unzuendiger_name_fliegt_heraus() {
        let fehler = kern()
            .laden(WAT_FREMDE_ID.as_bytes(), "frech.wat")
            .expect_err("Name muss Kleiderhaken-Regeln folgen");
        assert!(fehler.contains("unzulässigen Namen"), "{fehler}");
    }
}
