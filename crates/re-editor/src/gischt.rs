//! M14-Nacharbeit — Gischt- und Nässe-Speisung: die Verbraucher-Seite
//! der beiden Lesetüren aus Kiste 5c.
//!
//! Die Lesetüren standen schon: `schwimmen.aufschlag` meldet aus der
//! Energiebilanz des Durchtritts eine Teilchenzahl (`n = (E - Cap) /
//! E_TEILCHEN`) und `schwimmen.naesse` liest den Benetzungsgrad des
//! scrollenden Blatts an einer Weltstelle. Beide meldeten ihren Wert
//! bisher nur — hier holt sie die Verbraucher-Seite ab:
//!
//! * **Gischt** (`gischt.stoss`): der Aufschlag-Falt gibt sein
//!   Spritzwasser an den M8-Partikelpfad — eine echte [`FxWorld`] aus
//!   `re_vfx` nimmt je Stoß einen Burst von `teilchen` Teilchen, die
//!   Kette ist dokumentierter Teil der Parität: `Emit` → `Gravity` →
//!   `Drag`, in dieser Reihenfolge, für alle Stöße. Die Welt lebt in
//!   der Sammlung des Plug-ins: aufeinanderfolgende Stöße stapeln
//!   sich, `gischt.rollt` lässt sie altern, `gischt.stand` meldet das
//!   Buch (Stöße, Splitter, Gipfel, Prägung der Charge).
//! * **Nässe** (`gischt.wirkung`): der Benetzungsgrad der Lesetür legt
//!   sich als Materialwirkung aufs Kleid — derselbe
//!   `re_render::benetzt`-Kern hinter `meer.befeuchtung`, bitgleiche
//!   Parität (Tor); die trockene Welt (Benetzung 0) bleibt unbewegt.
//! * **Schaum** (`gischt.schaum`): der Schaumwert der Lesetür wird
//!   gestreut — so viele Körnchen, wie `schaum · korne` volllastig
//!   trunciert, gehen als Burst in dieselbe Gischt-Welt (Kette
//!   [`Emit → Gravity → Drag`](Module), Schaum-Preset: sanfter
//!   Quell, längeres Leben); ein Ort ohne Schaum schreibt kein Bit
//!   an die Welt und meldet `kein_schaum`.
//!
//! Takt-Doktrin wie im ganzen Haus: nur `+ - * /` und Literale, keine
//! Transzendente; der Falter selbst ist die unveränderte
//! `schwimmen::aufschlag`-Kernrechnung, die Nässe und der Schaum die
//! unveränderte `schwimmen::benetzung`-Kernrechnung — der Verbraucher
//! erfindet keine zweite Physik. Determinismus: gleiche Gaben,
//! frische Welt ⇒ bitgleiche Meldung (Tor). [`tafeln`] faltet die lebende
//! Charge zu kamera-zugewandten Billboard-Batches, die der Bildpfad
//! anhängt — eine leere Welt setzt kein Batch, jeder Goldstempel bleibt
//! bitgleich. Ehrliche Reste, in die Roadmap geschrieben: die
//! Materialwirkung endet an der Tür (die Szenen-Matte zapft den Körper
//! seit der Folge-Box über [`crate::felsfeuchte::abstreifen`]), und das
//! Szenen-Shading nasser Flächen hängt am Wasser im Viewport.

use re_agent::capability::ToolSpec;
use re_core::material::Material;
use re_core::mesh::Mesh;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_vfx::{Emitter, FxCfg, FxWorld, Module};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

use crate::flachwasser::{ganzzahl, zahl, G, SCHRITTE_MAX};
use crate::meer::stempel;
use crate::pcg::hex16;
use crate::schwimmen::{aufschlag, benetzung};

/// Dämpfung der Gischt je Takt (Anteil, kein Exponentiale) — die
/// Tröpfchen bremsen in der Luft, schießen aber nie über das Ziel
/// hinaus.
pub const GISCHT_ZUG: f32 = 0.01;
/// Der Schwerkraftvektor der Gischt-Kette (m/s², Hauswert [`G`]).
pub const GISCHT_G: [f32; 3] = [0.0, -(G as f32), 0.0];
/// Obergrenze Takte je Tür (wie im Flachwasser die Schritte).
const TAKTE_MAX: u64 = 4096;

/// Die Sammlung: die Gischt-Welt (M8-Partikelpfad) und ihr Buch.
pub struct GischtSammlung {
    welt: FxWorld,
    stoesse: u64,
    /// Summe der Teilchen, die die Fälte meldeten.
    splitter: u64,
    /// Summe der Teilchen, die wirklich in der Welt landeten
    /// (nach Budget-Kappe).
    gesetzt: u64,
    /// Stöße, deren Falter ehrlich kein Spritzwasser meldete.
    verneint: u64,
    /// Höchste je gesehene lebende Teilchenzahl (über alle Stöße).
    gipfel: usize,
    /// Schaum-Stöße (Takt der Streu-Tür).
    schaum_stoesse: u64,
    /// Summe der Körnchen, die die Schaumwerte meldeten.
    schaum_koerner: u64,
    /// Summe der Körnchen, die wirklich in der Welt landeten.
    schaum_gesetzt: u64,
    /// Schaum-Stöße an Orten ohne Schaum (kein Bit geschrieben).
    schaum_verneint: u64,
}

impl Default for GischtSammlung {
    fn default() -> Self {
        Self {
            welt: FxWorld::new(FxCfg::default()),
            stoesse: 0,
            splitter: 0,
            gesetzt: 0,
            verneint: 0,
            gipfel: 0,
            schaum_stoesse: 0,
            schaum_koerner: 0,
            schaum_gesetzt: 0,
            schaum_verneint: 0,
        }
    }
}

impl GischtSammlung {
    /// Die Charge dieser Welt als kamera-zugewandte Tafeln für den Bildpfad
    /// (siehe [`tafeln`]). Der Handle [`EditorContext`](crate::EditorContext)::gischt
    /// gibt sie der Ansicht — ohne eine zweite Welt zu bauen.
    pub fn tafeln_fuer(&self, kamera: &re_render::Camera) -> Vec<re_render::DrawBatch<'static>> {
        tafeln(&self.welt, kamera)
    }
}

/// Die gemeinsam hinter den fünf Türen lebende Sammlung.
pub type SharedGischt = Arc<Mutex<GischtSammlung>>;

/// Prägung der Billboard-Charge: FNV-1a über die Teilchen-Bytes
/// (dasselbe Haus-Hashverfahren wie [`stempel`], nur auf Bytes statt
/// auf f64 — die Charge liegt als Bytes vor).
fn praege(b: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for x in b {
        hash ^= u64::from(*x);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Kennung des Gischt-Plug-ins (Naht `gischt.`).
pub fn gischt_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-gischt".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "gischt.".into(),
        summary: "M14-Nacharbeit — Verbraucher-Seite der Schwimm-Lesetüren: \
                  der Aufschlag-Falt gibt sein Spritzwasser an den \
                  M8-Partikelpfad (Emit, Schwerkraft, Daempfung, Welt \
                  lebt in der Sammlung), die Nässe der Lesetür legt sich \
                  als Materialwirkung aufs Kleid (derselbe Benetzt-Kern \
                  wie meer.befeuchtung, bitgleiche Parität), und der \
                  Schaumwert der Lesetür streut Koerner in dieselbe \
                  Gischt-Welt — gleiche Gaben backen bitgleiche Meldung"
            .into(),
    }
}

/// Das Gischt-Plug-in: fünf Türen an der Naht `gischt.`, dahinter die
/// gemeinsame Sammlung (Gischt-Welt + Buch).
pub struct GischtPlugin {
    desc: PluginDescriptor,
    sammlung: SharedGischt,
}

impl GischtPlugin {
    pub fn new() -> Self {
        Self {
            desc: gischt_descriptor(),
            sammlung: Arc::new(Mutex::new(GischtSammlung::default())),
        }
    }

    /// Baut das Plug-in auf eine mitgebrachte Sammlung. So teilt sich der
    /// Editor den Handle ([`EditorContext`](crate::EditorContext)::gischt)
    /// mit den Türen — das Muster von `prof` und `scheibe`: der Klon zeigt
    /// auf dieselbe Zelle, was eine Tür setzt, holt die Ansicht ab.
    pub fn mit_sammlung(sammlung: SharedGischt) -> Self {
        Self {
            desc: gischt_descriptor(),
            sammlung,
        }
    }
}

impl Default for GischtPlugin {
    fn default() -> Self {
        Self::new()
    }
}

/// Der Bildpfad holt die Gischt ab (M14-Nacharbeit, letzter Rest): die
/// Charge der Welt wird zu kamera-zugewandten Tafeln — ein Billboard je
/// lebendes Teilchen. Es ist keine zweite Physik, sondern reiner Verbraucher:
/// [`re_vfx::FxWorld::instances`] (die Auslage des letzten Schritts) wird Zug
/// für Zug in eine [`re_render`-Billboard-Matrix](re_render::billboard_matrix)
/// überführt — Mittelpunkt auf dem Teilchen, Kantenlänge in Metern wie die
/// Größe des Teilchens, zugewandt ohne Eigenkippen (`yaw_only`). Ein Riss,
/// der kein Teilchen trägt, ergibt keine Tafel: eine leere Welt (jeder
/// Goldstempel ruft keine Gischt-Tür) liefert ein leeres Feld, und der
/// Batch-Strom der Ansicht bleibt bitgenau unangetastet.
pub fn tafeln(welt: &FxWorld, kamera: &re_render::Camera) -> Vec<re_render::DrawBatch<'static>> {
    use re_render::billboard_matrix;
    // Die stehenden Ressourcen des Hauses: ein Einheits-Quad teilt sich jede
    // Tafel (Backend-Cache), der Gischt-Stoff ist helles, reißendes Weiß.
    static QUAD: std::sync::LazyLock<Mesh> = std::sync::LazyLock::new(re_render::unit_quad);
    static STOFF: std::sync::LazyLock<Material> = std::sync::LazyLock::new(|| Material {
        name: "gischt".into(),
        base_color: [1.0, 1.0, 1.0, 0.75],
        metallic: 0.0,
        roughness: 0.35,
        emissive: [0.85, 0.92, 0.97],
        double_sided: true,
        albedo_texture_id: None,
        normal_texture_id: None,
    });
    welt.instances()
        .iter()
        .map(|p| {
            let mitte = glam::Vec3::new(p.pos[0], p.pos[1], p.pos[2]);
            let kante = p.size.max(0.001);
            re_render::DrawBatch {
                mesh: &QUAD,
                material: &STOFF,
                world: billboard_matrix(kamera, mitte, kante, kante, true),
                sprite: None,
                cell: None,
                bones: None,
                terrain: false,
            }
        })
        .collect()
}

impl EnginePlugin for GischtPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_gischt_tools(&mut seam, self.sammlung.clone());
        Ok(())
    }
}

// ────────────────────────────── Türen ──────────────────────────────

fn samen_aus(args: &Value) -> Result<u64, String> {
    match args.get("samen") {
        None => Ok(0x5ea1),
        Some(v) => match v {
            Value::Number(n) => n
                .as_u64()
                .or_else(|| n.as_f64().map(|f| f as u64))
                .ok_or_else(|| "Parameter 'samen' keine Zahl".to_string()),
            Value::String(s) => u64::from_str_radix(s, 16)
                .map_err(|_| "Parameter 'samen' kein Hex-Wort".to_string()),
            _ => Err("Parameter 'samen' keine Zahl".into()),
        },
    }
}

/// Takte-Gabe: 0..=4096, Vorgabe vom Aufrufer.
fn takte_aus(args: &Value, vorgabe: i64) -> Result<u64, String> {
    let t = ganzzahl(args, "takte", vorgabe)?;
    if t < 0 || t as u64 > TAKTE_MAX {
        return Err(format!(
            "gischt: {t} Takte uebersteigen die Kappe von {TAKTE_MAX}"
        ));
    }
    Ok(t as u64)
}

/// dt-Gabe: Sekunden je Takt, Vorgabe 1/60.
fn dt_aus(args: &Value) -> Result<f32, String> {
    let d = zahl(args, "dt", 1.0 / 60.0)?;
    if !(d.is_finite() && (0.001..=0.25).contains(&d)) {
        return Err("gischt: dt muss zwischen 0.001 und 0.25 Sekunden liegen".into());
    }
    Ok(d as f32)
}

/// Die Gischt-Kette aus dem Falter: Ursprung an der Falz-Endstelle
/// knapp ueber der stillen Linie, Achse senkrecht, Streuung aus der
/// Gabe, Geschwindigkeit als rationale Anteile der Durchtritts-
/// geschwindigkeit, ein Burst, kein Nachschub. Die Kettenreihenfolge
/// ist Teil der Parität — gleiche Gaben, gleiche Taktfolgen.
fn gischt_kette(end: &[f64; 3], durchtritt_v: f64, spreizung: f32, burst: u32) -> Vec<Module> {
    let v = durchtritt_v.max(0.0);
    let lo = (v * 0.125).max(0.05);
    let hi = (v * 0.5).max(lo + 0.25);
    vec![
        Module::Emit(Emitter {
            origin: [end[0] as f32, 0.05, end[2] as f32],
            axis: [0.0, 1.0, 0.0],
            spread: spreizung,
            speed: [lo as f32, hi as f32],
            life: [0.4, 1.1],
            rate: 0.0,
            burst,
        }),
        Module::Gravity { g: GISCHT_G },
        Module::Drag {
            per_step: GISCHT_ZUG,
        },
    ]
}

/// Die Schaum-Kette: Ursprung knapp ueber der stillen Linie an der
/// Körperstelle, Achse senkrecht, sanfter Quell (Schaum steigt nicht,
/// er steht auf) und längeres Leben als Spritzwasser. Die
/// Kettenreihenfolge ist dieselbe wie in [`gischt_kette`] — `Emit` →
/// `Gravity` → `Drag` —, nur das Preset ist ein anderes.
fn schaum_kette(x: f64, z: f64, spreizung: f32, burst: u32) -> Vec<Module> {
    vec![
        Module::Emit(Emitter {
            origin: [x as f32, 0.06, z as f32],
            axis: [0.0, 1.0, 0.0],
            spread: spreizung,
            speed: [0.05, 0.35],
            life: [0.8, 2.2],
            rate: 0.0,
            burst,
        }),
        Module::Gravity { g: GISCHT_G },
        Module::Drag {
            per_step: GISCHT_ZUG,
        },
    ]
}

fn register_gischt_tools(seam: &mut Seam, sammlung: SharedGischt) {
    // ── gischt.stoss — der Falter gibt sein Spritzwasser ab ────────
    let stoss_buch = sammlung.clone();
    seam.register(
        ToolSpec::new(
            "gischt.stoss",
            "Die Gischt-Speisung (M14-Nacharbeit): laesst eine Kugel wie bei `schwimmen.aufschlag` platschen (gleiche Gaben: 'kanten'/'masche'/'tiefe_see'/'anlauf'/'masse'/'radius'/'hoehe'/'quell_x'/'quell_z'/'schritte') und gibt dem Falter sein Spritzwasser ab — die gemeldete Teilchenzahl wird als Burst in die Gischt-Welt gesetzt (M8-Partikelpfad, Kette Emit→Gravity→Drag, Ursprung an der Endstelle, Speed-Anteile der Durchtrittsgeschwindigkeit, 'spreizung' 0..=1 Vorgabe 0.9) und laeuft 'takte' (0..=4096, Vorgabe 12) Takte à 'dt' (Vorgabe 1/60 s). Meldet energie, durchtritt_zeit/-v, quell_impuls, teilchen_des_falts, gesetzt (nach Budget-Kappe der Welt; 'ueberlauf' sagt ehrlich, wenn sie griff), kein_spritzwasser bei E unter dem Cap, lebendig nach den Takten, gipfel ueber alle Stoesse, prae_gung der Billboard-Charge, end und wellen_stempel des unveraenderten Kerns; zweimal gleiche Gaben in frischer Welt melden bitgleich",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "masche": { "typ": "number" },
                "tiefe_see": { "typ": "number" },
                "anlauf": { "typ": "number" },
                "masse": { "typ": "number" },
                "radius": { "typ": "number" },
                "hoehe": { "typ": "number" },
                "quell_x": { "typ": "number" },
                "quell_z": { "typ": "number" },
                "schritte": { "typ": "number" },
                "spreizung": { "typ": "number" },
                "takte": { "typ": "number" },
                "dt": { "typ": "number" }
            } }),
        ),
        move |args| {
            let kanten = {
                let k = ganzzahl(&args, "kanten", 32)?;
                if !(8..=64).contains(&k) || (k & (k - 1)) != 0 {
                    return Err("gischt: Kantenlaenge muss Zweierpotenz 8..=64 sein".into());
                }
                k as usize
            };
            let masche = zahl(&args, "masche", 2.0)?;
            let tiefe_see = zahl(&args, "tiefe_see", 8.0)?;
            let anlauf = zahl(&args, "anlauf", 400.0)?;
            let masse = zahl(&args, "masse", 200.0)?;
            let radius = zahl(&args, "radius", 0.4)?;
            let hoehe = zahl(&args, "hoehe", 5.0)?;
            let qx = ganzzahl(&args, "quell_x", 16)?;
            let qz = ganzzahl(&args, "quell_z", 24)?;
            if qx < 0 || qz < 0 {
                return Err("gischt: Startzelle negativ".into());
            }
            let schritte = {
                let s = ganzzahl(&args, "schritte", 900)?;
                if s < 0 || s as u64 > SCHRITTE_MAX {
                    return Err(format!(
                        "gischt: {s} Schritte uebersteigen die Kappe von {SCHRITTE_MAX}"
                    ));
                }
                s as u64
            };
            let spreizung = zahl(&args, "spreizung", 0.9)?;
            if !(spreizung.is_finite() && (0.0..=1.0).contains(&spreizung)) {
                return Err("gischt: 'spreizung' ausserhalb 0..=1".into());
            }
            let takte = takte_aus(&args, 12)?;
            let dt = dt_aus(&args)?;

            // Der Falter: unveränderter Kiste-5c-Kern.
            let e = aufschlag(
                kanten,
                masche,
                tiefe_see,
                anlauf,
                masse,
                radius,
                hoehe,
                (qx as usize, qz as usize),
                schritte,
            )?;
            let splitter = e.teilchen;

            let mut s = stoss_buch
                .lock()
                .map_err(|_| "gischt: Sammlung vergiftet".to_string())?;
            s.stoesse += 1;
            s.splitter = s.splitter.saturating_add(splitter);
            let budget = s.welt.cfg.max_particles - s.welt.live_count();
            let gesetzt = splitter.min(budget as u64).min(u64::from(u32::MAX));
            let ueberlauf = splitter > budget as u64;
            if gesetzt > 0 {
                s.welt
                    .play(gischt_kette(&e.end, e.durchtritt_v, spreizung as f32, gesetzt as u32));
            } else if splitter == 0 {
                s.verneint += 1;
            }
            let mut lebendig = s.welt.live_count();
            s.gipfel = s.gipfel.max(lebendig);
            for _ in 0..takte {
                s.welt.step(dt);
                lebendig = s.welt.live_count();
                s.gipfel = s.gipfel.max(lebendig);
            }
            s.gesetzt = s.gesetzt.saturating_add(gesetzt);
            Ok(json!({
                "energie": e.energie,
                "durchtritt_zeit": e.durchtritt_zeit,
                "durchtritt_v": e.durchtritt_v,
                "quell_impuls": e.quell_impuls,
                "teilchen_des_falts": splitter,
                "gesetzt": gesetzt,
                "ueberlauf": ueberlauf,
                "kein_spritzwasser": splitter == 0,
                "lebendig": lebendig,
                "gipfel": s.gipfel,
                "prae_gung": hex16(praege(s.welt.charge_bytes())),
                "end": e.end,
                "wellen_stempel": hex16(e.wellen_stempel),
                "stoesse": s.stoesse,
            }))
        },
    );

    // ── gischt.rollt — die Gischt altern lassen ────────────────────
    let walz = sammlung.clone();
    seam.register(
        ToolSpec::new(
            "gischt.rollt",
            "Laesst die Gischt-Welt altern: 'takte' (0..=4096, Vorgabe 30) Takte à 'dt' (Vorgabe 1/60 s) — Nachschub gibt es nie (Burst-Ketten ohne rate). Meldet lebendig, gipfel, prae_gung der Charge und stoesse",
            json!({ "typ": "object", "felder": {
                "takte": { "typ": "number" },
                "dt": { "typ": "number" }
            } }),
        ),
        move |args| {
            let takte = takte_aus(&args, 30)?;
            let dt = dt_aus(&args)?;
            let mut s = walz
                .lock()
                .map_err(|_| "gischt: Sammlung vergiftet".to_string())?;
            for _ in 0..takte {
                s.welt.step(dt);
                s.gipfel = s.gipfel.max(s.welt.live_count());
            }
            Ok(json!({
                "lebendig": s.welt.live_count(),
                "gipfel": s.gipfel,
                "prae_gung": hex16(praege(s.welt.charge_bytes())),
                "stoesse": s.stoesse,
            }))
        },
    );

    // ── gischt.stand — das Buch ─────────────────────────────────────
    let buch = sammlung.clone();
    seam.register(
        ToolSpec::new(
            "gischt.stand",
            "Das Gischt-Buch, reine Lese-Tuer: stoesse, verneint (Faelte ohne Spritzwasser), splitter (Teilchen, die die Faelte meldeten), gesetzt_summe (die wirklich anzogen), schaum_stoesse, schaum_verneint (Orte ohne Schaum), schaum_koerner und schaum_gesetzt (Schaum-Buch der Streu-Tuer), lebendig, gipfel, prae_gung der Billboard-Charge und kappe (max Teilchen der Welt)",
            json!({ "typ": "object", "felder": {} }),
        ),
        move |_args| {
            let s = buch
                .lock()
                .map_err(|_| "gischt: Sammlung vergiftet".to_string())?;
            Ok(json!({
                "stoesse": s.stoesse,
                "verneint": s.verneint,
                "splitter": s.splitter,
                "gesetzt_summe": s.gesetzt,
                "schaum_stoesse": s.schaum_stoesse,
                "schaum_verneint": s.schaum_verneint,
                "schaum_koerner": s.schaum_koerner,
                "schaum_gesetzt": s.schaum_gesetzt,
                "lebendig": s.welt.live_count(),
                "gipfel": s.gipfel,
                "prae_gung": hex16(praege(s.welt.charge_bytes())),
                "kappe": s.welt.cfg.max_particles,
            }))
        },
    );

    // ── gischt.wirkung — die Nässe legt sich aufs Kleid ─────────────
    seam.register(
        ToolSpec::new(
            "gischt.wirkung",
            "Die Nässe wird Material (M14-Nacharbeit): liest die Benetzung wie `schwimmen.naesse` (gleiche Gaben: 'kanten'/'laenge'/'wind_x'/'wind_z'/'staerke'/'samen'/'schub'/'zeit'/'x'/'z'/'y'/'tragmass'/'schwelle') und fuehrt sie dem Befeuchtungs-Kern aus M25 Kiste 5 zu — demselben `re_render::benetzt`, der hinter `meer.befeuchtung` sitzt (Material-Gaben wie dort: 'basis' Vorgabe Sand 0.62/0.55/0.42, 'saugkraft' 0.55, 'beimischung' 0.12, 'film_glanz' 0.4). Meldet benetzung, schaum_an_koerper und hoehe der Lesetuer, dazu feuchte (der Kern-Rundlauf), albedo, glanz, dunkel, kleid und wert_stempel — bitgleich zu `meer.befeuchtung` mit dieser Feuchte (Paritaets-Tor); ein trockener Koerper (Benetzung 0) laesst die Basis bitgenau liegen und meldet Glanz exakt null. Ehrlich: die Wirkung endet an der Tuer; der Schaumwert wird an der Tuer gischt.schaum gestreut, und die Szenen-Matte zapft den Koerper ueber felsfeuchte::abstreifen",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "wind_x": { "typ": "number" },
                "wind_z": { "typ": "number" },
                "staerke": { "typ": "number" },
                "samen": {},
                "schub": { "typ": "number" },
                "zeit": { "typ": "number" },
                "x": { "typ": "number" },
                "z": { "typ": "number" },
                "y": { "typ": "number" },
                "tragmass": { "typ": "number" },
                "schwelle": { "typ": "number" },
                "basis": {},
                "saugkraft": { "typ": "number" },
                "beimischung": { "typ": "number" },
                "film_glanz": { "typ": "number" }
            } }),
        ),
        |args| {
            let kanten = {
                let k = ganzzahl(&args, "kanten", 32)?;
                if !(2..=64).contains(&k) || (k & (k - 1)) != 0 {
                    return Err("gischt: Kantenlaenge muss Zweierpotenz 2..=64 sein".into());
                }
                k as usize
            };
            let laenge = {
                let l = zahl(&args, "laenge", 200.0)?;
                if !(l.is_finite() && (10.0..=4096.0).contains(&l)) {
                    return Err(
                        "gischt: Kachel-laenge muss zwischen 10 und 4096 Metern liegen".into()
                    );
                }
                l
            };
            let wind_x = zahl(&args, "wind_x", 10.0)?;
            let wind_z = zahl(&args, "wind_z", 0.0)?;
            if !(wind_x.is_finite()
                && wind_z.is_finite()
                && wind_x.abs() <= 60.0
                && wind_z.abs() <= 60.0)
            {
                return Err("gischt: Wind betragsmaessig bis 60 m/s".into());
            }
            let staerke = {
                let s = zahl(&args, "staerke", 1.0)?;
                if !(s.is_finite() && (0.0..=100.0).contains(&s)) {
                    return Err("gischt: Staerke muss zwischen 0 und 100 liegen".into());
                }
                s
            };
            let samen = samen_aus(&args)?;
            let schub = {
                let s = zahl(&args, "schub", 0.0)?;
                if !(s.is_finite() && (0.0..=60.0).contains(&s)) {
                    return Err("gischt: Schub muss zwischen 0 und 60 m/s liegen".into());
                }
                s
            };
            let zeit = {
                let z = zahl(&args, "zeit", 0.0)?;
                if !(z.is_finite() && (0.0..=100_000.0).contains(&z)) {
                    return Err("gischt: Zeit zwischen 0 und 100000 Sekunden".into());
                }
                z
            };
            let x = zahl(&args, "x", 0.0)?;
            let z = zahl(&args, "z", 0.0)?;
            let y = zahl(&args, "y", 0.0)?;
            let tragmass = zahl(&args, "tragmass", 0.5)?;
            let schwelle = zahl(&args, "schwelle", 0.3)?;

            // Die Lesetür-Kernrechnung, unverändert.
            let (benetzt, schaum, hoehe) = benetzung(
                kanten, laenge, (wind_x, wind_z), staerke, samen, schub, zeit, x, z, y, tragmass,
                schwelle,
            )?;

            // Die Materialwirkung: der M25-Kern, dieselbe Hand wie in
            // meer.befeuchtung.
            let basis = match args.get("basis") {
                None => [0.62_f64, 0.55, 0.42],
                Some(v) => {
                    let a = v.as_array().ok_or("Parameter 'basis' keine Liste")?;
                    if a.len() != 3 {
                        return Err("gischt: 'basis' braucht drei Kanale".into());
                    }
                    let mut b = [0.0_f64; 3];
                    for (i, k) in a.iter().enumerate() {
                        let w = k.as_f64().ok_or("Parameter 'basis' keine Zahl")?;
                        if !(w.is_finite() && (0.0..=1.0).contains(&w)) {
                            return Err("gischt: 'basis' ausserhalb 0..=1".into());
                        }
                        b[i] = w;
                    }
                    b
                }
            };
            let cfg = re_render::benetzt::BenetzCfg {
                feuchte: benetzt as f32,
                saugkraft: zahl(&args, "saugkraft", 0.55)? as f32,
                beimischung: zahl(&args, "beimischung", 0.12)? as f32,
                film_glanz: zahl(&args, "film_glanz", 0.4)? as f32,
            };
            let b = re_render::benetzt::benetzt(
                [basis[0] as f32, basis[1] as f32, basis[2] as f32],
                &cfg,
            )
            .map_err(|e| e.replace("benetzt:", "gischt.wirkung"))?;
            let kleid = if cfg.feuchte < 0.05 {
                "trocken"
            } else if cfg.feuchte < 0.35 {
                "dunkelt"
            } else if cfg.feuchte < 0.7 {
                "feucht"
            } else {
                "naess"
            };
            Ok(json!({
                "benetzung": benetzt,
                "schaum_an_koerper": schaum,
                "hoehe": hoehe,
                "feuchte": cfg.feuchte as f64,
                "albedo": [
                    b.albedo[0] as f64,
                    b.albedo[1] as f64,
                    b.albedo[2] as f64,
                ],
                "glanz": b.glanz as f64,
                "dunkel": b.dunkel as f64,
                "kleid": kleid,
                "wert_stempel": hex16(stempel(&[
                    b.albedo[0] as f64,
                    b.albedo[1] as f64,
                    b.albedo[2] as f64,
                    b.glanz as f64,
                    b.dunkel as f64,
                ])),
            }))
        },
    );

    // — gischt.schaum: der Schaumwert der Lesetuer wird gestreut —
    let schaum_buch = sammlung.clone();
    seam.register(
        ToolSpec::new(
            "gischt.schaum",
            "Streut den Schaum der Lesetuer (M14-Nacharbeit): dieselben \
             Gabeln wie gischt.wirkung (schwimmen.benetzung-Lesetuer), \
             doch der gemeldete Schaumwert bleibt nicht Zahl — so viele \
             Koerner, wie `schaum * korne` volllastig trunciert werden \
             (kein Nachlassen, kein Zufall), gehen als Burst in dieselbe \
             Gischt-Welt (Kette Emit, Schwerkraft, Daempfung; \
             Schaum-Preset: sanfter Quell, laengeres Leben als \
             Spritzwasser) und altern 'takte' Takte à 'dt'. Ein Ort ohne \
             Schaum meldet kein_schaum=true und setzt keinen Burst; \
             'ueberlauf' sagt ehrlich, wenn die Budget-Kappe der Welt \
             griff. Zweimal gleiche Gaben in frischer Welt melden \
             bitgleiche Prae_gung (Determinismus-Tor); ein \
             Schaum-freier Ort laesst die Billboard-Charge bitgenau \
             unbewegt, wie sie war",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "wind_x": { "typ": "number" },
                "wind_z": { "typ": "number" },
                "staerke": { "typ": "number" },
                "samen": { "typ": "integer" },
                "schub": { "typ": "number" },
                "zeit": { "typ": "number" },
                "x": { "typ": "number" },
                "z": { "typ": "number" },
                "y": { "typ": "number" },
                "tragmass": { "typ": "number" },
                "schwelle": { "typ": "number" },
                "korne": { "typ": "number" },
                "spreizung": { "typ": "number" },
                "takte": { "typ": "number" },
                "dt": { "typ": "number" }
            } }),
        ),
        move |args| {
            let kanten = {
                let k = ganzzahl(&args, "kanten", 32)?;
                if !(2..=64).contains(&k) || (k & (k - 1)) != 0 {
                    return Err("gischt: Kantenlaenge muss Zweierpotenz 2..=64 sein".into());
                }
                k as usize
            };
            let laenge = {
                let l = zahl(&args, "laenge", 200.0)?;
                if !(l.is_finite() && (10.0..=4096.0).contains(&l)) {
                    return Err(
                        "gischt: Kachel-laenge muss zwischen 10 und 4096 Metern liegen".into(),
                    );
                }
                l
            };
            let wind_x = zahl(&args, "wind_x", 10.0)?;
            let wind_z = zahl(&args, "wind_z", 0.0)?;
            if !(wind_x.is_finite()
                && wind_z.is_finite()
                && wind_x.abs() <= 60.0
                && wind_z.abs() <= 60.0)
            {
                return Err("gischt: Wind betragsmaessig bis 60 m/s".into());
            }
            let staerke = {
                let s = zahl(&args, "staerke", 1.0)?;
                if !(s.is_finite() && (0.0..=100.0).contains(&s)) {
                    return Err("gischt: Staerke muss zwischen 0 und 100 liegen".into());
                }
                s
            };
            let samen = samen_aus(&args)?;
            let schub = {
                let s = zahl(&args, "schub", 0.0)?;
                if !(s.is_finite() && (0.0..=60.0).contains(&s)) {
                    return Err("gischt: Schub muss zwischen 0 und 60 m/s liegen".into());
                }
                s
            };
            let zeit = {
                let z = zahl(&args, "zeit", 0.0)?;
                if !(z.is_finite() && (0.0..=100_000.0).contains(&z)) {
                    return Err("gischt: Zeit zwischen 0 und 100000 Sekunden".into());
                }
                z
            };
            // Die Gabeln bis hierhin sind bitgleich zu gischt.wirkung;
            // der Kern prueft Weltstelle, Tragmass und Schwelle selbst.
            let x = zahl(&args, "x", 0.0)?;
            let z = zahl(&args, "z", 0.0)?;
            let y = zahl(&args, "y", 0.0)?;
            let tragmass = zahl(&args, "tragmass", 0.5)?;
            let schwelle = zahl(&args, "schwelle", 0.3)?;
            let korne = {
                let k = ganzzahl(&args, "korne", 200)?;
                if !(1..=4096).contains(&k) {
                    return Err("gischt: Koerner muss zwischen 1 und 4096 liegen".into());
                }
                k as u32
            };
            let spreizung = {
                let s = zahl(&args, "spreizung", 0.45)?;
                if !(s.is_finite() && (0.05..=1.2).contains(&s)) {
                    return Err("gischt: Spreizung zwischen 0.05 und 1.2".into());
                }
                s as f32
            };
            let (benetzt, schaum, hoehe) = benetzung(
                kanten,
                laenge,
                (wind_x, wind_z),
                staerke,
                samen,
                schub,
                zeit,
                x,
                z,
                y,
                tragmass,
                schwelle,
            )
            .map_err(|e| e.replace("schwimmen:", "gischt.schaum"))?;
            let takte = takte_aus(&args, 6)?;
            let dt = dt_aus(&args)?;
            // Die stumpfe Volllast-Regel: der Schaumwert als Anteil der
            // Koerner, abwaerts trunciert — kein Nachlassen, kein
            // Zufall. Ohne Schaum: kein Burst, kein Bit an die Welt.
            let koerner = (schaum * korne as f64) as u32;
            let mut s = schaum_buch
                .lock()
                .map_err(|_| "gischt: Sammlung vergiftet".to_string())?;
            s.schaum_stoesse += 1;
            s.schaum_koerner = s.schaum_koerner.saturating_add(u64::from(koerner));
            if koerner == 0 {
                s.schaum_verneint += 1;
                return Ok(json!({
                    "benetzung": benetzt,
                    "schaum_an_koerper": schaum,
                    "hoehe": hoehe,
                    "koerner_gemeldet": 0u64,
                    "koerner_gesetzt": 0u64,
                    "ueberlauf": false,
                    "kein_schaum": true,
                    "lebendig": s.welt.live_count(),
                    "prae_gung": hex16(praege(s.welt.charge_bytes())),
                }));
            }
            let budget = s.welt.cfg.max_particles - s.welt.live_count();
            let gesetzt = koerner.min(budget as u32);
            let ueberlauf = koerner as usize > budget;
            if gesetzt > 0 {
                s.welt.play(schaum_kette(x, z, spreizung, gesetzt));
            }
            s.schaum_gesetzt = s.schaum_gesetzt.saturating_add(u64::from(gesetzt));
            let mut lebendig = s.welt.live_count();
            s.gipfel = s.gipfel.max(lebendig);
            for _ in 0..takte {
                s.welt.step(dt);
                lebendig = s.welt.live_count();
                s.gipfel = s.gipfel.max(lebendig);
            }
            Ok(json!({
                "benetzung": benetzt,
                "schaum_an_koerper": schaum,
                "hoehe": hoehe,
                "koerner_gemeldet": koerner as u64,
                "koerner_gesetzt": gesetzt as u64,
                "ueberlauf": ueberlauf,
                "kein_schaum": false,
                "lebendig": lebendig,
                "gipfel": s.gipfel,
                "prae_gung": hex16(praege(s.welt.charge_bytes())),
            }))
        },
    );
}

// ────────────────────────────── Tests ──────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn welt(name: &str) -> crate::EditorContext {
        let ordner = std::env::temp_dir().join(format!("re-gischt-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        crate::EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }

    /// Der Beweisstoß: 200 kg, r=0.4, aus 5 m — E ≈ 9,8 kJ; über dem
    /// Cap von 2000 J bleiben ≈ 390 Splitter als Gischt.
    fn stoss_gaben() -> Value {
        json!({
            "kanten": 32, "masche": 2.0, "tiefe_see": 8.0, "anlauf": 400.0,
            "masse": 200.0, "radius": 0.4, "hoehe": 5.0,
            "quell_x": 16, "quell_z": 24, "schritte": 300, "takte": 12,
        })
    }

    #[test]
    fn der_stoss_speist_den_partikelpfad() {
        let ctx = welt("stoss");
        let r = ctx.call("gischt.stoss", stoss_gaben()).unwrap();
        let splitter = r["teilchen_des_falts"].as_u64().unwrap();
        assert!(splitter > 0, "der Falter muss Gischt melden: {r}");
        assert!(
            splitter < 4096,
            "der Beweisstoß bleibt unter der Kappe: {splitter}"
        );
        assert_eq!(r["gesetzt"].as_u64().unwrap(), splitter);
        assert_eq!(r["ueberlauf"], json!(false));
        assert_eq!(r["kein_spritzwasser"], json!(false));
        let lebendig = r["lebendig"].as_u64().unwrap();
        assert!(
            lebendig > 0 && lebendig <= splitter,
            "nach 12 Takten lebt der junge Schwall: {lebendig}/{splitter}"
        );
        assert_eq!(r["gipfel"].as_u64().unwrap(), splitter);
        assert_eq!(r["stoesse"].as_u64().unwrap(), 1);
        // Der Stand führt dasselbe Buch.
        let stand = ctx.call("gischt.stand", json!({})).unwrap();
        assert_eq!(stand["stoesse"].as_u64().unwrap(), 1);
        assert_eq!(stand["splitter"].as_u64().unwrap(), splitter);
        assert_eq!(stand["gesetzt_summe"].as_u64().unwrap(), splitter);
        assert_eq!(stand["verneint"].as_u64().unwrap(), 0);
        assert_eq!(stand["lebendig"].as_u64().unwrap(), lebendig);
    }

    #[test]
    fn der_falter_bleibt_der_unveraenderte_kern() {
        // Producer-Tür und Verbraucher melden aus derselben Rechnung
        // dieselben Zahlen — der Verbraucher erfindet keine zweite
        // Physik (Gold-Falz: 80 kg aus 2 m, unter dem Cap).
        let ctx = welt("kern");
        let gaben = json!({ "masse": 80.0, "radius": 0.3, "hoehe": 2.0 });
        let producer = ctx.call("schwimmen.aufschlag", gaben.clone()).unwrap();
        let verbraucher = ctx.call("gischt.stoss", gaben).unwrap();
        assert_eq!(
            verbraucher["wellen_stempel"].as_str().unwrap().to_string(),
            producer["wellen_stempel"].as_str().unwrap().to_string(),
        );
        assert_eq!(
            verbraucher["energie"].as_f64().unwrap(),
            producer["energie"].as_f64().unwrap(),
        );
        assert_eq!(
            verbraucher["durchtritt_v"].as_f64().unwrap(),
            producer["durchtritt_v"].as_f64().unwrap(),
        );
        // Unter dem Cap meldet der Falter ehrlich null Splitter:
        // kein Burst, kein Stau in der Welt.
        assert_eq!(producer["teilchen"].as_u64().unwrap(), 0);
        assert_eq!(verbraucher["kein_spritzwasser"], json!(true));
        assert_eq!(verbraucher["gesetzt"].as_u64().unwrap(), 0);
        assert_eq!(verbraucher["lebendig"].as_u64().unwrap(), 0);
        let stand = ctx.call("gischt.stand", json!({})).unwrap();
        assert_eq!(stand["verneint"].as_u64().unwrap(), 1);
        assert_eq!(
            stand["prae_gung"].as_str().unwrap().to_string(),
            hex16(praege(&[])).to_string(),
        );
    }

    #[test]
    fn zweimal_gleiche_gaben_bitgleich() {
        // Determinismus: zwei frische Welten, gleiche Gaben — die
        // Meldungen sind Feld für Feld gleich.
        let a = welt("deter-a").call("gischt.stoss", stoss_gaben()).unwrap();
        let b = welt("deter-b").call("gischt.stoss", stoss_gaben()).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn stoesse_stapeln_und_die_gischt_sinkt() {
        let ctx = welt("stapel");
        let eins = ctx.call("gischt.stoss", stoss_gaben()).unwrap();
        let zwei = ctx.call("gischt.stoss", stoss_gaben()).unwrap();
        let gesamt = eins["teilchen_des_falts"].as_u64().unwrap()
            + zwei["teilchen_des_falts"].as_u64().unwrap();
        assert_eq!(zwei["gipfel"].as_u64().unwrap(), gesamt);
        assert_eq!(zwei["stoesse"].as_u64().unwrap(), 2);
        // Leben lassen: nach langem Rollen ist die letzte Garde fort
        // (längste Lebensdauer 1.1 s, 300 Takte à 1/60 s = 5 s).
        let roll = ctx.call("gischt.rollt", json!({ "takte": 300 })).unwrap();
        assert_eq!(roll["lebendig"].as_u64().unwrap(), 0);
        assert_eq!(roll["gipfel"].as_u64().unwrap(), gesamt);
        let stand = ctx.call("gischt.stand", json!({})).unwrap();
        assert_eq!(stand["gesetzt_summe"].as_u64().unwrap(), gesamt);
    }

    #[test]
    fn die_naesse_wird_material_bitgleich() {
        // Paritäts-Tor: was die Lesetür meldet, durch den M25-Kern —
        // die Wirkung muss bitgleich zu meer.befeuchtung mit derselben
        // Feuchte sein.
        let ctx = welt("wirkung");
        let naesse = json!({
            "kanten": 32, "laenge": 256.0, "staerke": 8.0,
            "x": 48.0, "z": 32.0, "y": 0.0,
        });
        let gelesen = ctx.call("schwimmen.naesse", naesse.clone()).unwrap();
        let gemeldet = ctx.call("gischt.wirkung", naesse.clone()).unwrap();
        assert_eq!(
            gemeldet["benetzung"].as_f64().unwrap(),
            gelesen["benetzung"].as_f64().unwrap(),
        );
        assert_eq!(
            gemeldet["schaum_an_koerper"].as_f64().unwrap(),
            gelesen["schaum_an_koerper"].as_f64().unwrap(),
        );
        assert_eq!(
            gemeldet["hoehe"].as_f64().unwrap(),
            gelesen["hoehe"].as_f64().unwrap(),
        );
        let feuchte = gelesen["benetzung"].as_f64().unwrap();
        let direkt = ctx
            .call("meer.befeuchtung", json!({ "feuchte": feuchte }))
            .unwrap();
        assert_eq!(gemeldet["feuchte"], direkt["feuchte"]);
        assert_eq!(gemeldet["albedo"], direkt["albedo"]);
        assert_eq!(gemeldet["glanz"], direkt["glanz"]);
        assert_eq!(gemeldet["dunkel"], direkt["dunkel"]);
        assert_eq!(gemeldet["kleid"], direkt["kleid"]);
        assert_eq!(gemeldet["wert_stempel"], direkt["wert_stempel"]);
        // Ein tief gehaltener Körper ist naess — die Wirkung zeigt es.
        let nass = ctx
            .call(
                "gischt.wirkung",
                json!({
                    "kanten": 32, "laenge": 256.0, "staerke": 8.0,
                    "x": 48.0, "z": 32.0, "y": -2.0,
                }),
            )
            .unwrap();
        assert_eq!(nass["benetzung"].as_f64().unwrap(), 1.0);
        assert_eq!(nass["kleid"].as_str().unwrap(), "naess");
        assert!(nass["glanz"].as_f64().unwrap() > 0.0, "{nass}");
    }

    #[test]
    fn der_trockene_koerper_bleibt_unbewegt() {
        let ctx = welt("trocken");
        let r = ctx
            .call(
                "gischt.wirkung",
                json!({
                    "kanten": 32, "laenge": 256.0, "staerke": 8.0,
                    "x": 48.0, "z": 32.0, "y": 40.0,
                }),
            )
            .unwrap();
        assert_eq!(r["benetzung"].as_f64().unwrap(), 0.0);
        assert_eq!(r["kleid"].as_str().unwrap(), "trocken");
        assert_eq!(r["glanz"].as_f64().unwrap(), 0.0);
        // Die trockene Sandbasis liegt bitgenau da — auf den Kern-
        // Rundlauf f64→f32→f64 gerundet, wie in `meer.befeuchtung`.
        assert_eq!(
            r["albedo"],
            json!([(0.62_f32) as f64, (0.55_f32) as f64, (0.42_f32) as f64,])
        );
        assert_eq!(r["dunkel"].as_f64().unwrap(), 1.0);
    }

    // — gischt.schaum: der gemeldete Schaumwert wird zu Körnchen —

    /// Der schäumende Beweisort: dieselbe Lesetür-Gabe, doch der
    /// Schaumwert liegt hier hoch (≈0,94), sodass Streuen sichtbare
    /// Körnchen gibt.
    fn schaum_gaben(korne: i64, takte: i64) -> Value {
        json!({
            "kanten": 32, "laenge": 256.0, "staerke": 12.0, "schub": 2.0,
            "zeit": 5.0, "x": 48.0, "z": 32.0, "y": 0.0,
            "korne": korne, "takte": takte,
        })
    }

    #[test]
    fn der_schaum_streut_koerner() {
        let ctx = welt("schaum-streu");
        let r = ctx.call("gischt.schaum", schaum_gaben(500, 2)).unwrap();
        let schaum = r["schaum_an_koerper"].as_f64().unwrap();
        assert!(schaum > 0.5, "der Beweisort muss schäumen: {schaum}");
        // Die stumpfe Volllast-Regel: abwärts truncierter Anteil.
        let erwartet = (schaum * 500.0) as u64;
        assert_eq!(r["koerner_gemeldet"].as_u64().unwrap(), erwartet);
        assert_eq!(r["kein_schaum"], json!(false));
        assert_eq!(r["ueberlauf"], json!(false));
        assert_eq!(r["koerner_gesetzt"].as_u64().unwrap(), erwartet);
        // Zwei Takte altern, aber keine Körnchen sterben (kürzestes
        // Leben 0.8 s > 2·1/60 s) — die Welt trägt sie alle.
        assert_eq!(r["lebendig"].as_u64().unwrap(), erwartet);
        // Die Billboard-Charge ist gefüllt (step baute die Instanzen).
        assert_ne!(
            r["prae_gung"].as_str().unwrap(),
            hex16(praege(&[])),
            "ein Streu-Burst muss die Charge füllen"
        );
    }

    #[test]
    fn der_schaum_liest_die_selbe_tuer() {
        // Paritäts-Tor: derselbe Schaumwert, den gischt.wirkung meldet —
        // die Streu-Tür erfindet keine zweite Physiken.
        let ctx = welt("schaum-paritaet");
        let gaben = schaum_gaben(500, 0);
        let gestreut = ctx.call("gischt.schaum", gaben.clone()).unwrap();
        let gemeldet = ctx.call("gischt.wirkung", gaben.clone()).unwrap();
        let gelesen = ctx.call("schwimmen.naesse", gaben).unwrap();
        assert_eq!(gestreut["schaum_an_koerper"], gemeldet["schaum_an_koerper"]);
        assert_eq!(gestreut["schaum_an_koerper"], gelesen["schaum_an_koerper"]);
        let schaum = gestreut["schaum_an_koerper"].as_f64().unwrap();
        assert_eq!(
            gestreut["koerner_gemeldet"].as_u64().unwrap(),
            (schaum * 500.0) as u64,
        );
    }

    #[test]
    fn ohne_schaum_bleibt_die_welt_unbewegt() {
        // Ein windstiller Ort meldet Schaum 0 — kein Burst, kein Bit an
        // die Charge, die Welt bleibt die leere.
        let ctx = welt("schaum-leer");
        let r = ctx
            .call(
                "gischt.schaum",
                json!({
                    "kanten": 32, "laenge": 256.0, "staerke": 8.0,
                    "schub": 0.0, "zeit": 0.0, "x": 48.0, "z": 32.0,
                    "y": 0.0, "korne": 500, "takte": 0,
                }),
            )
            .unwrap();
        assert_eq!(r["kein_schaum"], json!(true));
        assert_eq!(r["koerner_gemeldet"].as_u64().unwrap(), 0);
        assert_eq!(r["koerner_gesetzt"].as_u64().unwrap(), 0);
        assert_eq!(r["lebendig"].as_u64().unwrap(), 0);
        assert_eq!(
            r["prae_gung"].as_str().unwrap(),
            hex16(praege(&[])),
            "ein Schaum-freier Ort rührt die Charge nicht an"
        );
        let stand = ctx.call("gischt.stand", json!({})).unwrap();
        assert_eq!(stand["schaum_verneint"].as_u64().unwrap(), 1);
        assert_eq!(stand["schaum_stoesse"].as_u64().unwrap(), 1);
    }

    #[test]
    fn gleiche_schaum_gaben_bitgleich() {
        // Determinismus: zwei frische Welten, gleiche Gabe — die
        // Meldung ist Feld für Feld gleich.
        let a = welt("schaum-det-a")
            .call("gischt.schaum", schaum_gaben(500, 2))
            .unwrap();
        let b = welt("schaum-det-b")
            .call("gischt.schaum", schaum_gaben(500, 2))
            .unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn die_schaum_kappe_meldet_ehrlich() {
        // Volle Kappe 4096, Gabe 4096 Körner, kein Altern (takte 0):
        // der erste Burst füllt fast ganz, der zweite meldet Überlauf
        // und setzt nur den Rest, die Welt geht nie über die Kappe.
        let ctx = welt("schaum-kappe");
        let eins = ctx.call("gischt.schaum", schaum_gaben(4096, 0)).unwrap();
        assert_eq!(eins["ueberlauf"], json!(false));
        let voll = eins["koerner_gesetzt"].as_u64().unwrap();
        assert!(voll > 0 && voll < 4096, "der erste Burst füllt: {voll}");
        let zwei = ctx.call("gischt.schaum", schaum_gaben(4096, 0)).unwrap();
        assert_eq!(zwei["ueberlauf"], json!(true), "die Kappe greift: {zwei}");
        assert!(zwei["koerner_gesetzt"].as_u64().unwrap() < voll);
        assert_eq!(zwei["lebendig"].as_u64().unwrap(), 4096);
        let drei = ctx.call("gischt.schaum", schaum_gaben(4096, 0)).unwrap();
        assert_eq!(drei["lebendig"].as_u64().unwrap(), 4096, "kein Stau drüber");
        assert_eq!(drei["koerner_gesetzt"].as_u64().unwrap(), 0);
    }

    #[test]
    fn das_schaum_buch_zaehlt() {
        let ctx = welt("schaum-buch");
        let streu = ctx.call("gischt.schaum", schaum_gaben(500, 0)).unwrap();
        let gemeldet = streu["koerner_gemeldet"].as_u64().unwrap();
        ctx.call(
            "gischt.schaum",
            json!({
                "kanten": 32, "laenge": 256.0, "staerke": 8.0, "schub": 0.0,
                "zeit": 0.0, "x": 48.0, "z": 32.0, "y": 0.0, "korne": 500,
                "takte": 0,
            }),
        )
        .unwrap();
        let stand = ctx.call("gischt.stand", json!({})).unwrap();
        assert_eq!(stand["schaum_stoesse"].as_u64().unwrap(), 2);
        assert_eq!(stand["schaum_verneint"].as_u64().unwrap(), 1);
        assert_eq!(stand["schaum_koerner"].as_u64().unwrap(), gemeldet);
        assert_eq!(stand["schaum_gesetzt"].as_u64().unwrap(), gemeldet);
        // Das Gischt-Buch (Stöße) bleibt unberührt — andere Tür.
        assert_eq!(stand["stoesse"].as_u64().unwrap(), 0);
        assert_eq!(stand["splitter"].as_u64().unwrap(), 0);
    }
}

#[cfg(test)]
mod bildpfad {
    use super::*;

    fn kamera() -> re_render::Camera {
        re_render::Camera::perspective(
            glam::Vec3::new(48.0, 6.0, 40.0),
            glam::Vec3::new(48.0, 0.0, 32.0),
            glam::Vec3::Y,
            0.9,
            1.6,
        )
    }

    fn welt(name: &str) -> crate::EditorContext {
        let ordner = std::env::temp_dir().join(format!("re-bild-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        crate::EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }

    #[test]
    fn eine_leere_welt_ergibt_keine_tafel() {
        // Pin-Sicherheit: die Gischt-Welt eines jeden Goldstempels ist leer
        // (kein Schuss ruft eine Gischt-Tür) — der Bildpfad setzt dann kein
        // einziges Batch, der Strom bleibt bitgenau unangetastet.
        let welt = FxWorld::new(FxCfg::default());
        assert!(
            tafeln(&welt, &kamera()).is_empty(),
            "leere Charge ⇒ leere Tafeln"
        );
    }

    #[test]
    fn der_burst_gibt_tafeln_auf_dem_teilchen() {
        // Ein Schaum-Burst, zwei Takte gealtert: eine Tafel je Teilchen,
        // ihr Mittelpunkt sitzt exakt auf dem Teilchen.
        let mut welt = FxWorld::new(FxCfg::default());
        welt.play(schaum_kette(48.0, 32.0, 2.0, 40));
        welt.step(1.0 / 60.0);
        welt.step(1.0 / 60.0);
        let lausch = welt.instances().to_vec();
        let tafeln = tafeln(&welt, &kamera());
        assert_eq!(
            tafeln.len(),
            lausch.len(),
            "eine Tafel je lebendes Teilchen"
        );
        assert!(!tafeln.is_empty());
        for (batch, teil) in tafeln.iter().zip(&lausch) {
            // yaw_only stellt das Quad um die Hochachse; der Mittelpunkt
            // bleibt der Translationsanteil der Matrix.
            let mitte = batch.world.w_axis.truncate();
            let erwartet = glam::Vec3::new(teil.pos[0], teil.pos[1], teil.pos[2]);
            assert!(
                (mitte - erwartet).length() < 1e-4,
                "Tafel-Mittelpunkt muss auf dem Teilchen sitzen"
            );
        }
    }

    #[test]
    fn zwei_frische_welten_bitgleiche_tafeln() {
        // Determinismus des Bildpfads: gleiche Gabe, zwei frische Welten ⇒
        // Feld für Feld bitgleiche Welt-Matrizen.
        let eine = {
            let mut welt = FxWorld::new(FxCfg::default());
            welt.play(schaum_kette(48.0, 32.0, 2.0, 40));
            welt.step(1.0 / 60.0);
            tafeln(&welt, &kamera())
        };
        let andere = {
            let mut welt = FxWorld::new(FxCfg::default());
            welt.play(schaum_kette(48.0, 32.0, 2.0, 40));
            welt.step(1.0 / 60.0);
            tafeln(&welt, &kamera())
        };
        assert_eq!(eine.len(), andere.len());
        for (x, y) in eine.iter().zip(&andere) {
            assert_eq!(x.world.to_cols_array(), y.world.to_cols_array());
        }
    }

    #[test]
    fn die_ansicht_holt_die_tuer_ab() {
        // Der geteilte Handle: was eine Streu-Tür in die Welt setzt, holt
        // die Ansicht über denselben Griff ab — kein zweiter Arc.
        let ctx = welt("schaum-bildpfad");
        ctx.call(
            "gischt.schaum",
            json!({
                "kanten": 32, "laenge": 256.0, "staerke": 12.0, "schub": 2.0,
                "zeit": 5.0, "x": 48.0, "z": 32.0, "y": 0.0, "korne": 500,
                "takte": 2,
            }),
        )
        .unwrap();
        let lebendig = ctx.call("gischt.stand", json!({})).unwrap()["lebendig"]
            .as_u64()
            .unwrap();
        assert!(lebendig > 0, "der Beweisort schäumt");
        let tafeln = ctx.gischt.lock().unwrap().tafeln_fuer(&kamera());
        assert_eq!(
            tafeln.len() as u64,
            lebendig,
            "die Ansicht sieht genau die Teilchen, die die Tür setzte"
        );
    }
}
