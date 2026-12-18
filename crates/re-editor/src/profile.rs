//! Profiler-Kern (M11 Breite, Box V): Frame-Zeiten und benannte
//! Abschnitte als rollnde Laufzeit-Telemetrie ueber die Naht
//! (ADR-0007).
//!
//! Doppelte Adressierbarkeit: Was das Profiler-Panel zeigt, kommt aus
//! demselben `prof.get` wie für die Agentin — Panel, Konsole und
//! Hauptschleife nutzen dieselben Türen. Der Profiler ist
//! reine Laufzeit-Telemetrie, kein Dokument: Er schreibt darum
//! **niemals** Historie, und `prof.reset` ist kein Undo-Schritt.
//!
//! Der Kern ist CPU-Referenz (Paritaets-Doktrin): feste Ringordnung,
//! f64-Akkumulation in Einfuegereihenfolge, `demo` erzeugt die Muster-
//! folge aus Ganzzahl-Rechnerei — gleiche Zahlen in Test, CI und
//! Release-Bau. Die GPU-Seite hat der Frame-Debugger-Rahmen
//! aufgenommen (M19 Kiste 4): `re_wgpu::passclock` stampelt die
//! Ketten-Stufen, `gpu_passbericht` speist sie als `gpu:<pass>`
//! durch dieselbe Abschnittstuer wie die CPU-Strecken.
//!
//! Sperr-Disziplin: Nur eine eigene Sperre, keine Reihenfolge zu
//! anderen Dokumenten — der Profiler haelt keine Verweise.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

/// Kapazitaet des Frame-Rings (~4 Sekunden bei 60 fps).
pub const RING_KAP: usize = 240;
/// Kapazitaet des Verlaufs fuer die Panel-Kurve.
pub const VERLAUF_KAP: usize = 120;

/// Statistik eines benannten Abschnitts.
#[derive(Clone, Debug, Default)]
pub struct Abschnitt {
    pub anzahl: u64,
    pub gesamt_ms: f64,
    pub max_ms: f32,
    pub letzte_ms: f32,
}

impl Abschnitt {
    fn notiere(&mut self, ms: f32) {
        self.anzahl += 1;
        self.gesamt_ms += f64::from(ms);
        if ms > self.max_ms {
            self.max_ms = ms;
        }
        self.letzte_ms = ms;
    }

    fn mittel(&self) -> f64 {
        if self.anzahl == 0 {
            0.0
        } else {
            self.gesamt_ms / self.anzahl as f64
        }
    }
}

/// Der rollende Profiler: Frame-Ring plus Abschnitte.
#[derive(Clone, Debug, Default)]
pub struct Profiler {
    ring: VecDeque<f32>,
    gesamt_ms: f64,
    abschnitte: BTreeMap<String, Abschnitt>,
}

impl Profiler {
    /// Einen Frame notieren; der Ring verdraengt das aelteste Sample.
    pub fn frame(&mut self, ms: f32) {
        if self.ring.len() == RING_KAP {
            if let Some(alt) = self.ring.pop_front() {
                self.gesamt_ms -= f64::from(alt);
            }
        }
        self.ring.push_back(ms);
        self.gesamt_ms += f64::from(ms);
    }

    /// Einen benannten Abschnitt notieren.
    pub fn abschnitt(&mut self, name: &str, ms: f32) {
        self.abschnitte
            .entry(name.to_string())
            .or_default()
            .notiere(ms);
    }

    /// Alles vergessen (kein Undo — reine Laufzeit-Telemetrie).
    pub fn vergess(&mut self) {
        self.ring.clear();
        self.gesamt_ms = 0.0;
        self.abschnitte.clear();
    }

    /// Zahl der Frames im Ring.
    pub fn anzahl(&self) -> usize {
        self.ring.len()
    }

    /// Mittelwert ueber dem Ring, f64 in Einfuegereihenfolge.
    pub fn mittel(&self) -> f64 {
        if self.ring.is_empty() {
            0.0
        } else {
            self.gesamt_ms / self.ring.len() as f64
        }
    }

    /// Min und Max im Ring (feste Iterationsordnung).
    pub fn rand(&self) -> (f32, f32) {
        let mut min = f32::INFINITY;
        let mut max = 0.0f32;
        for &ms in &self.ring {
            if ms < min {
                min = ms;
            }
            if ms > max {
                max = ms;
            }
        }
        if self.ring.is_empty() {
            (0.0, 0.0)
        } else {
            (min, max)
        }
    }

    /// Letzte `n` Frames in Zeitfolge (aeltestes zuerst).
    pub fn verlauf(&self, n: usize) -> Vec<f32> {
        let n = n.min(self.ring.len()).min(VERLAUF_KAP);
        self.ring.iter().rev().take(n).rev().copied().collect()
    }

    /// Abschnitte nach Namen (BTreeMap-Reihenfolge = stabil).
    pub fn abschnitte(&self) -> &BTreeMap<String, Abschnitt> {
        &self.abschnitte
    }

    /// Deterministische Musterfolge: 120 Frames Saegezahn aus
    /// Ganzzahl-Rechnerei, Abschnitte im festen Verhaeltnis.
    pub fn demo(&mut self) {
        self.vergess();
        for i in 0..120u32 {
            // Saegezahn -12..+11 ms um 16 ms Grund; ganze Zahlen halten
            // die Folge plattformstabil.
            let zack = (i % 24) as f32 - 11.5;
            let ms = 16.0 + zack * 0.5;
            self.frame(ms);
            self.abschnitt("panels", ms * 0.6);
            self.abschnitt("render", ms * 0.35);
        }
    }
}

/// Shared-Handle fuer Panel, Werkzeuge und Hauptschleife.
pub type SharedProfiler = Arc<Mutex<Profiler>>;

fn lock_prof(p: &SharedProfiler) -> Result<MutexGuard<'_, Profiler>, String> {
    p.lock()
        .map_err(|_| "Profiler-Sperre vergiftet".to_string())
}

/// Die selbstauskunftende Naht fuer dieses Plugin (ADR-0007).
pub fn profile_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-profiler-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "prof.".into(),
        summary: "Profiler: rollnde Frame-Zeiten und benannte Abschnitte \
                  als Laufzeit-Telemetrie"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `prof.*`-Werkzeuge und das
/// Profiler-Panel ueber die Naht.
pub struct ProfilerPlugin {
    desc: PluginDescriptor,
    prof: SharedProfiler,
}

impl ProfilerPlugin {
    pub fn new(prof: SharedProfiler) -> Self {
        Self {
            desc: profile_descriptor(),
            prof,
        }
    }
}

impl EnginePlugin for ProfilerPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_profile_tools(&mut seam, self.prof.clone());
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "prof".into(),
                title: "Profiler".into(),
                capabilities: vec!["prof.get".into(), "prof.demo".into()],
                default_visible: true,
            },
        )
    }
}

/// Praezise Zahl aus einer ms-Angabe: endlich, 0..=10 000.
fn ms_wert(args: &Value, feld: &str) -> Result<f32, String> {
    let ms = args
        .get(feld)
        .and_then(|v| v.as_f64())
        .ok_or_else(|| format!("Parameter '{feld}' fehlt"))? as f32;
    if !ms.is_finite() || ms < 0.0 || ms > 10_000.0 {
        return Err(format!("{feld} muss in [0, 10000] ms liegen"));
    }
    Ok(ms)
}

/// Name eines Abschnitts: nicht leer, max 40 Zeichen.
fn abschnitt_name(args: &Value) -> Result<String, String> {
    args.get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty() && s.chars().count() <= 40)
        .map(|s| s.to_string())
        .ok_or_else(|| "Parameter 'name' fehlt (1..=40 Zeichen)".to_string())
}

/// Haengt die Profiler-Werkzeuge an die Naht.
pub fn register_profile_tools(seam: &mut Seam, prof: SharedProfiler) {
    {
        let p = prof.clone();
        seam.register(
            ToolSpec::simple(
                "prof.get",
                "Frames, fps, Mittel/Min/Max, Verlauf und Abschnitte",
            ),
            move |_| {
                let pr = lock_prof(&p)?;
                let mittel = pr.mittel();
                let (min, max) = pr.rand();
                let abschnitte: Vec<Value> = pr
                    .abschnitte()
                    .iter()
                    .map(|(name, a)| {
                        json!({
                            "name": name,
                            "anzahl": a.anzahl,
                            "mittel_ms": a.mittel(),
                            "max_ms": a.max_ms,
                            "letzte_ms": a.letzte_ms,
                        })
                    })
                    .collect();
                Ok(json!({
                    "frames": pr.anzahl(),
                    "kapazitaet": RING_KAP,
                    "fps": if mittel > 0.0 { 1000.0 / mittel } else { 0.0 },
                    "mittel_ms": mittel,
                    "min_ms": min,
                    "max_ms": max,
                    "verlauf": pr.verlauf(VERLAUF_KAP),
                    "abschnitte": abschnitte,
                }))
            },
        );
    }
    {
        let p = prof.clone();
        seam.register(
            ToolSpec::new(
                "prof.frame",
                "Einen Frame notieren: 'ms' (0..=10000) — Tuere der Hauptschleife",
                json!({ "typ": "object", "felder": { "ms": { "typ": "number" } } }),
            ),
            move |args| {
                let ms = ms_wert(&args, "ms")?;
                let mut pr = lock_prof(&p)?;
                pr.frame(ms);
                Ok(json!({ "frames": pr.anzahl() }))
            },
        );
    }
    {
        let p = prof.clone();
        seam.register(
            ToolSpec::new(
                "prof.section",
                "Abschnitt notieren: 'name' (1..=40 Zeichen), 'ms' (0..=10000)",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "ms": { "typ": "number" }
                } }),
            ),
            move |args| {
                let name = abschnitt_name(&args)?;
                let ms = ms_wert(&args, "ms")?;
                lock_prof(&p)?.abschnitt(&name, ms);
                Ok(json!({ "name": name, "ms": ms }))
            },
        );
    }
    {
        let p = prof.clone();
        seam.register(
            ToolSpec::simple("prof.reset", "Alles vergessen (Laufzeit — kein Undo)"),
            move |_| {
                lock_prof(&p)?.vergess();
                Ok(json!({ "vergessen": true }))
            },
        );
    }
    {
        let p = prof.clone();
        seam.register(
            ToolSpec::simple(
                "prof.demo",
                "Deterministische Musterfolge (120 Frames) einsetzen",
            ),
            move |_| {
                let mut pr = lock_prof(&p)?;
                pr.demo();
                Ok(json!({ "frames": pr.anzahl() }))
            },
        );
    }
}

// ── Tests ──────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;

    fn ctx() -> EditorContext {
        EditorContext::new(glam::Vec3::ZERO)
    }

    #[test]
    fn prof_werkzeuge_sind_da_und_audit_kennt_das_panel() {
        let ctx = ctx();
        for name in [
            "prof.get",
            "prof.frame",
            "prof.section",
            "prof.reset",
            "prof.demo",
        ] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"]
            .as_array()
            .unwrap()
            .contains(&json!("prof")));
    }

    #[test]
    fn demo_ist_deterministisch_und_zaehlt_richtig() {
        let ctx = ctx();
        let a = ctx.call("prof.demo", json!({})).unwrap();
        assert_eq!(a["frames"], json!(120));
        let g1 = ctx.call("prof.get", json!({})).unwrap();
        ctx.call("prof.demo", json!({})).unwrap();
        let g2 = ctx.call("prof.get", json!({})).unwrap();
        assert_eq!(g1["mittel_ms"], g2["mittel_ms"], "gleiche Musterfolge");
        assert_eq!(g1["verlauf"], g2["verlauf"]);
        // Saegezahn um 16 ms: Mittel exakt, Rand aus der Folge.
        assert!(
            (g1["mittel_ms"].as_f64().unwrap() - 16.0).abs() < 1e-3,
            "{g1}"
        );
        assert!(g1["min_ms"].as_f64().unwrap() > 10.0);
        assert!(g1["max_ms"].as_f64().unwrap() < 22.0);
        // fps = 1000/mittel — gerundet 62..63.
        let fps = g1["fps"].as_f64().unwrap();
        assert!((61.0..64.0).contains(&fps), "{fps}");
        // Zwei Abschnitte mit festen Anteilen.
        let abs: Vec<&Value> = g1["abschnitte"].as_array().unwrap().iter().collect();
        assert_eq!(abs.len(), 2, "{g1}");
        assert_eq!(abs[0]["name"], json!("panels"));
        assert_eq!(abs[1]["name"], json!("render"));
        let anteil = abs[0]["mittel_ms"].as_f64().unwrap() / g1["mittel_ms"].as_f64().unwrap();
        assert!((anteil - 0.6).abs() < 1e-3, "panels-Anteil {anteil}");
    }

    #[test]
    fn frame_ring_verdraengt_und_mittel_folgt_dem_ring() {
        let ctx = ctx();
        ctx.call("prof.reset", json!({})).unwrap();
        for _ in 0..(RING_KAP + 40) {
            ctx.call("prof.frame", json!({ "ms": 20.0 })).unwrap();
        }
        let g = ctx.call("prof.get", json!({})).unwrap();
        assert_eq!(g["frames"], json!(RING_KAP as u32), "Ring voll");
        assert!(
            (g["mittel_ms"].as_f64().unwrap() - 20.0).abs() < 1e-3,
            "{g}"
        );
        // Einzelne Frames verschieben den Mittelwert in kleinen Schritten.
        ctx.call("prof.frame", json!({ "ms": 100.0 })).unwrap();
        let g = ctx.call("prof.get", json!({})).unwrap();
        assert!(g["mittel_ms"].as_f64().unwrap() > 20.3, "{g}");
        assert_eq!(g["max_ms"], json!(100.0));
    }

    #[test]
    fn abschnitte_sammeln_und_validierung_meckt_ehrlich() {
        let ctx = ctx();
        ctx.call("prof.section", json!({ "name": " panels", "ms": 4.0 }))
            .unwrap();
        let g = ctx.call("prof.get", json!({})).unwrap();
        let names: Vec<&str> = g["abschnitte"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&" panels"), "{g}");
        // Ausserhalb/leer/uebergrosse Namen: ehrliche Fehler.
        assert!(ctx.call("prof.frame", json!({ "ms": -1.0 })).is_err());
        assert!(ctx.call("prof.frame", json!({ "ms": 99999.0 })).is_err());
        assert!(ctx
            .call("prof.section", json!({ "name": "", "ms": 1.0 }))
            .is_err());
        let langer = "x".repeat(41);
        assert!(ctx
            .call("prof.section", json!({ "name": &langer, "ms": 1.0 }))
            .is_err());
        // Validate-Fluss: reset ist leer, nicht kaputt.
        ctx.call("prof.reset", json!({})).unwrap();
        let leer = ctx.call("prof.get", json!({})).unwrap();
        assert_eq!(leer["frames"], json!(0));
        assert_eq!(leer["fps"], json!(0.0));
        assert!(leer["abschnitte"].as_array().unwrap().is_empty());
    }

    #[test]
    fn profiler_schreibt_niemals_historie() {
        let ctx = ctx();
        let vor = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        ctx.call("prof.demo", json!({})).unwrap();
        ctx.call("prof.frame", json!({ "ms": 5.0 })).unwrap();
        ctx.call("prof.section", json!({ "name": "t", "ms": 1.0 }))
            .unwrap();
        ctx.call("prof.reset", json!({})).unwrap();
        let nach = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        assert_eq!(vor, nach, "Laufzeit-Telemetrie ist kein Dokument");
    }

    #[test]
    fn verlauf_ist_begrenzt_und_in_zeitfolge() {
        let ctx = ctx();
        ctx.call("prof.reset", json!({})).unwrap();
        for i in 0..200u32 {
            ctx.call("prof.frame", json!({ "ms": i as f64 })).unwrap();
        }
        let g = ctx.call("prof.get", json!({})).unwrap();
        let v = g["verlauf"].as_array().unwrap();
        assert_eq!(v.len(), VERLAUF_KAP);
        // Aeltestes zuerst: die letzten 120 Frames sind 80..199.
        assert_eq!(v[0], json!(80.0));
        assert_eq!(v[119], json!(199.0));
        assert!(
            v.windows(2)
                .all(|w| w[0].as_f64().unwrap() <= w[1].as_f64().unwrap()),
            "Zeitfolge"
        );
    }
}
