//! # feld — die Türen des Strömungsfeld-Kerns (M17, Kiste A)
//!
//! `re-fields` hängt seit M17 als Abhängigkeit im Editor (Meer, Wasser und
//! Schwimmen zapfen dasselbe Feld an), doch über die geteilte
//! Capability-Registry war seine Oberfläche bisher nicht erreichbar — weder
//! für die KI noch für den Entwickler. Dieses Modul schließt die Lücke nach
//! dem Muster von `belag`/`vsm`/`glanz`: eine Stufe-1-In-Tree-Plugin
//! (ADR-0007) mit fünf Türen unter dem Präfix `feld.`, die den
//! deterministischen CPU-Kernel von [`FieldStack`] direkt aufrufen.
//!
//! Die Türen sind bewusst **zustandslos und selbstenthaltend** (Paritäts-
//! Doktrin): jede Anfrage baut einen Stapel aus ihren Parametern, wirkt auf
//! ihn ein, taktet und meldet Messwerte samt einem bitgenauen Stempel der
//! Geschwindigkeitsspur ([`FieldStack::trace_bytes`]). Zwei Läufe mit
//! gleichen Parametern liefern denselben Stempel — das ist der Beweis, den
//! `re-fields` verspricht, hier als aufrufbare Capability. Wer ein *lebendes*
//! Szenen-Windfeld bearbeiten will, tut das über die Szenen-Wetter-Tür; diese
//! Türen sind der Rechen- und Abfrage-Kern dahinter.

use re_agent::capability::ToolSpec;
use re_fields::{FieldStack, Rect, StackCfg};
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

use crate::flachwasser::zahl;
use crate::meer::stempel;
use crate::pcg::hex16;

// ── Helfer ────────────────────────────────────────────────────────────

/// Eine Gleitkommazahl mit Vorgabe und Hüterbereich.
fn bereich(args: &Value, name: &str, vorgabe: f64, lo: f64, hi: f64) -> Result<f64, String> {
    let v = zahl(args, name, vorgabe)?;
    if !v.is_finite() || v < lo || v > hi {
        return Err(format!(
            "feld: '{name}' muss eine Zahl zwischen {lo} und {hi} sein"
        ));
    }
    Ok(v)
}

/// Eine ganze Zahl mit Vorgabe und Hüterbereich.
fn ganzzahl(args: &Value, name: &str, vorgabe: f64, lo: f64, hi: f64) -> Result<u32, String> {
    let v = zahl(args, name, vorgabe)?;
    if !v.is_finite() || v.fract() != 0.0 || v < lo || v > hi {
        return Err(format!(
            "feld: '{name}' muss eine ganze Zahl zwischen {lo:.0} und {hi:.0} sein"
        ));
    }
    Ok(v as u32)
}

/// Ein optionales Zweiervektor-Feld `[a, b]` mit Vorgabe.
fn vektor(args: &Value, name: &str, vorgabe: [f64; 2]) -> Result<[f64; 2], String> {
    match args.get(name) {
        None => Ok(vorgabe),
        Some(v) => {
            let a = v
                .as_array()
                .filter(|a| a.len() == 2)
                .ok_or_else(|| format!("feld: '{name}' muss ein Paar [a, b] sein"))?;
            let x = a[0]
                .as_f64()
                .ok_or_else(|| format!("feld: '{name}' keine Zahl"))?;
            let y = a[1]
                .as_f64()
                .ok_or_else(|| format!("feld: '{name}' keine Zahl"))?;
            if !x.is_finite() || !y.is_finite() {
                return Err(format!("feld: '{name}' nicht endlich"));
            }
            Ok([x, y])
        }
    }
}

/// Eine optionale Liste von Zahlen-Tupeln (Punkte, Rechtecke, Impulse).
/// Liefert jede Zeile als `Vec<f64>`; eine fehlende Liste ergibt leer.
fn tupel_liste(args: &Value, name: &str, kante: usize) -> Result<Vec<Vec<f64>>, String> {
    match args.get(name) {
        None => Ok(Vec::new()),
        Some(v) => {
            let a = v
                .as_array()
                .ok_or_else(|| format!("feld: '{name}' muss eine Liste sein"))?;
            let mut out = Vec::with_capacity(a.len());
            for (i, zeile) in a.iter().enumerate() {
                let z = zeile
                    .as_array()
                    .filter(|r| r.len() == kante)
                    .ok_or_else(|| {
                        format!("feld: '{name}'[{i}] muss ein Tupel von {kante} Zahlen sein")
                    })?;
                let mut re = Vec::with_capacity(kante);
                for f in z {
                    let x = f
                        .as_f64()
                        .ok_or_else(|| format!("feld: '{name}'[{i}] keine Zahl"))?;
                    if !x.is_finite() {
                        return Err(format!("feld: '{name}'[{i}] nicht endlich"));
                    }
                    re.push(x);
                }
                out.push(re);
            }
            Ok(out)
        }
    }
}

/// Der bitgenaue Fingerprint einer Geschwindigkeitsspur (FNV-1a → hex16).
/// Kein Maß der Engine, nur ein Lesezeichen für den Vergleich zweier Läufe.
fn spur_hex(spur: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in spur {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hex16(hash)
}

/// Baut den Stapel aus den gemeinsamen Konfig-Parametern der Anfrage —
/// Ebenen, Gitter, Zellenweite, Takt, Grundwind, Kräfte, Same — und legt
/// die Hindernis-Rechtecke an. Takten und Wirbel/Schuebe bleiben den Türen
/// überlassen, damit sie Vorher/Nachher-Messungen trennen koennen.
///
/// Vorgaben folgen den Paritaets-Tests von `re-fields` (Ebene 0 traegt
/// Zellenweite und Takt). Saemtliche Werte sind geklemmt, damit kein
/// Anfrageparameter die internen Zusicherungen von `FieldStack::new` trifft.
fn stapel_grund(args: &Value) -> Result<(FieldStack, StackCfg), String> {
    let cfg = StackCfg {
        levels: ganzzahl(args, "ebenen", 3.0, 1.0, 8.0)? as usize,
        w: ganzzahl(args, "kante", 48.0, 3.0, 128.0)? as usize,
        h: ganzzahl(args, "kante", 48.0, 3.0, 128.0)? as usize,
        base_cell: bereich(args, "zellenweite", 0.5, 0.01, 64.0)? as f32,
        dt: bereich(args, "taktdauer", 1.0 / 30.0, 1e-4, 1.0)? as f32,
        wind: {
            let w = vektor(args, "wind", [0.0, 0.0])?;
            [w[0] as f32, w[1] as f32]
        },
        turbulence: bereich(args, "turbulenz", 0.1, 0.0, 100.0)? as f32,
        vorticity: bereich(args, "wirbelkraft", 1.5, 0.0, 100.0)? as f32,
        iters: ganzzahl(args, "laeufe", 16.0, 1.0, 64.0)?,
        seed: ganzzahl(args, "samen", 1.0, 0.0, 1e15)? as u64,
    };
    let cam = vektor(args, "kamera", [0.0, 0.0])?;
    let mut stack = FieldStack::new(cfg, [cam[0] as f32, cam[1] as f32]);
    for r in tupel_liste(args, "hindernisse", 4)? {
        stack.add_rect(Rect {
            x0: r[0] as f32,
            z0: r[1] as f32,
            x1: r[2] as f32,
            z1: r[3] as f32,
        });
    }
    Ok((stack, cfg))
}

/// Die gewuenschte Anzahl Takte (0..=5000), Vorgabe 0.
fn schritte(args: &Value) -> Result<u32, String> {
    ganzzahl(args, "schritte", 0.0, 0.0, 5000.0)
}

/// Wirbel in den Stapel legen: jedes Tupel `[x, z, gamma]`.
fn lege_wirbel(stack: &mut FieldStack, args: &Value) -> Result<usize, String> {
    let liste = tupel_liste(args, "wirbel", 3)?;
    for w in &liste {
        stack.add_wirbel(w[0] as f32, w[1] as f32, w[2] as f32);
    }
    Ok(liste.len())
}

/// Schub in den Stapel legen: jedes Tupel `[x, z, sx, sz]`.
fn lege_schuebe(stack: &mut FieldStack, args: &Value) -> Result<usize, String> {
    let liste = tupel_liste(args, "schuebe", 4)?;
    for s in &liste {
        stack.add_schub(s[0] as f32, s[1] as f32, s[2] as f32, s[3] as f32);
    }
    Ok(liste.len())
}

/// Die gemeinsamen Kennzahlen eines Stapels: Ebenenzahl, Zellenweite und
/// Raster der feinsten Ebene, Norm der Divergenz Ebene 0 und die Spur.
fn kennzahlen(stack: &FieldStack) -> Value {
    json!({
        "ebenen": stack.origins().len(),
        "zellenweite": stack.cell(0),
        "raster": stack.dims().0 as u64 * stack.dims().1 as u64,
        "kante": stack.dims().0,
        "kamera": [stack.cam()[0], stack.cam()[1]],
        "divergenzen": divergenz(stack),
        "getaktet": stack.tick(),
    })
}

/// Die Norm der Divergenz der feinsten Ebene (Ebene 0), als Kern-Messwert.
fn divergenz(stack: &FieldStack) -> f32 {
    stack.level(0).divergence_norm()
}

/// Der Stempel der Anfrage-Parameter (identitaets-Fingerabdruck).
fn param_stempel(cfg: &StackCfg, cam: [f64; 2], sch: u32, n: [usize; 3]) -> String {
    hex16(stempel(&[
        cfg.levels as f64,
        cfg.w as f64,
        cfg.base_cell as f64,
        cfg.dt as f64,
        cfg.wind[0] as f64,
        cfg.wind[1] as f64,
        cfg.turbulence as f64,
        cfg.vorticity as f64,
        cfg.iters as f64,
        cfg.seed as f64,
        cam[0],
        cam[1],
        sch as f64,
        n[0] as f64,
        n[1] as f64,
        n[2] as f64,
    ]))
}

// ── Tueren ────────────────────────────────────────────────────────────

/// `feld.stapel` — der Baumeister: Stapel aus Parametern bauen, Hindernisse,
/// Wirbel und Schuebe einsetzen, takten, Kennzahlen und Spur melden.
fn stapel_werk(args: &Value) -> Result<Value, String> {
    let (mut stack, cfg) = stapel_grund(args)?;
    let n_rect = tupel_liste(args, "hindernisse", 4)?.len();
    let n_w = lege_wirbel(&mut stack, args)?;
    let n_s = lege_schuebe(&mut stack, args)?;
    let sch = schritte(args)?;
    for _ in 0..sch {
        stack.step();
    }
    let spur = stack.trace_bytes();
    Ok(json!({
        "kennzahlen": kennzahlen(&stack),
        "hindernisse": n_rect,
        "wirbel": n_w,
        "schuebe": n_s,
        "schritte": sch,
        "spur": spur_hex(&spur),
        "spur_laenge": spur.len(),
        "stempel": param_stempel(&cfg, [0.0, 0.0], sch, [n_rect, n_w, n_s]),
    }))
}

/// Eine Wirkungstuer: Stapel bauen, Spur vorher nehmen, eine Wirkung
/// (Wirbel oder Schuebe) aufbringen, Spur nachher — und melden, dass der
/// deterministische Kernel sich bitgenau geaendert hat.
fn wirkung_werk(args: &Value, wirbel: bool) -> Result<Value, String> {
    let (mut stack, cfg) = stapel_grund(args)?;
    let spur_vor = spur_hex(&stack.trace_bytes());
    let n = if wirbel {
        lege_wirbel(&mut stack, args)?
    } else {
        lege_schuebe(&mut stack, args)?
    };
    if n == 0 {
        return Err(if wirbel {
            "feld.wirbel: keine Wirbel gegeben ('wirbel': Liste [x, z, gamma])".into()
        } else {
            "feld.schub: keine Schuebe gegeben ('schuebe': Liste [x, z, sx, sz])".into()
        });
    }
    let divergenz_vor = divergenz(&stack);
    let spur_gesetzt = spur_hex(&stack.trace_bytes());
    let sch = schritte(args)?;
    for _ in 0..sch {
        stack.step();
    }
    let divergenz_nach = divergenz(&stack);
    Ok(json!({
        "art": if wirbel { "wirbel" } else { "schub" },
        "wirkung": n,
        "geaendert": spur_vor != spur_gesetzt,
        "divergenzen": divergenz_vor,
        "divergenzen_gesetzt": divergenz_nach,
        "spur_vor": spur_vor,
        "spur_gesetzt": spur_gesetzt,
        "spur": spur_hex(&stack.trace_bytes()),
        "schritte": sch,
        "stempel": param_stempel(&cfg, [0.0, 0.0], sch, [0, n, 0]),
    }))
}

/// `feld.abfrage` — die Lese-Tuer: Stapel bauen und takten, dann an
/// Weltkoordinaten die Geschwindigkeit und Feststoff abtasten.
fn abfrage_werk(args: &Value) -> Result<Value, String> {
    let (mut stack, cfg) = stapel_grund(args)?;
    let sch = schritte(args)?;
    for _ in 0..sch {
        stack.step();
    }
    let punkte = tupel_liste(args, "punkte", 2)?;
    let liste: Vec<Value> = punkte
        .iter()
        .map(|p| {
            let (x, z) = (p[0] as f32, p[1] as f32);
            let v = stack.sample(x, z);
            json!({
                "punkt": [x, z],
                "geschwindigkeit": [v[0], v[1]],
                "fest": stack.solid_at(x, z),
            })
        })
        .collect();
    if punkte.is_empty() {
        return Err("feld.abfrage: keine Punkte gegeben ('punkte': Liste [x, z])".into());
    }
    let spur = stack.trace_bytes();
    Ok(json!({
        "kennzahlen": kennzahlen(&stack),
        "punkte": liste,
        "spur": spur_hex(&spur),
        "schritte": sch,
        "stempel": param_stempel(&cfg, [0.0, 0.0], sch, [0, 0, punkte.len()]),
    }))
}

/// `feld.paritaet` — der Zwilling: derselbe Stapel einmal seriell getaktet,
/// einmal ueber den Aufgaben-Pool — die Spur muss bitgleich sein. Beweist,
/// dass KI und Entwickler auf exakt denselben Kernel hoeren.
fn paritaet_werk(args: &Value) -> Result<Value, String> {
    let sch = schritte(args)?;
    let n_wirbel = tupel_liste(args, "wirbel", 3)?.len();
    let n_schub = tupel_liste(args, "schuebe", 4)?.len();

    let (mut a, cfg) = stapel_grund(args)?;
    lege_wirbel(&mut a, args)?;
    lege_schuebe(&mut a, args)?;
    for _ in 0..sch {
        a.step();
    }
    let spur_a = a.trace_bytes();

    let (mut b, _) = stapel_grund(args)?;
    lege_wirbel(&mut b, args)?;
    lege_schuebe(&mut b, args)?;
    let pool = re_tasks::Pool::shared();
    for _ in 0..sch {
        b.step_par(pool);
    }
    let spur_b = b.trace_bytes();

    let (mut c, _) = stapel_grund(args)?;
    lege_wirbel(&mut c, args)?;
    lege_schuebe(&mut c, args)?;
    for _ in 0..sch {
        c.step();
    }
    let spur_c = c.trace_bytes();

    Ok(json!({
        "wirkung": n_wirbel + n_schub,
        "schritte": sch,
        "spur": spur_hex(&spur_a),
        "spur_laenge": spur_a.len(),
        "gleich_serien": spur_a == spur_c,
        "gleich_parallell": spur_a == spur_b,
        "stempel": param_stempel(&cfg, [0.0, 0.0], sch, [0, n_wirbel, n_schub]),
    }))
}

// ── Registry ──────────────────────────────────────────────────────────

/// Die feld-Tueren an den Seam haengen (fuenf Tueren, Praefix `feld.`).
pub fn register_feld_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "feld.stapel",
            "Der Baumeister der Windfelder (M17 Kiste A): baut einen Clipmap-Stapel aus 'ebenen' (1..=8, Vorgabe 3), 'kante' (3..=128 Rasterseite, Vorgabe 48), 'zellenweite' (0.01..=64 m, Vorgabe 0.5), 'taktdauer' (1e-4..=1 s, Vorgabe 1/30), 'wind' ([x, z], Vorgabe [0,0]), 'turbulenz' (0..=100, Vorgabe 0.1), 'wirbelkraft' (0..=100, Vorgabe 1.5), 'laeufe' (1..=64 Relaxationslaeufe, Vorgabe 16), 'samen' (0..=1e15, Vorgabe 1), 'kamera' ([x, z], Vorgabe [0,0]); setzt 'hindernisse' (Liste [x0,z0,x1,z1]), 'wirbel' (Liste [x,z,gamma]), 'schuebe' (Liste [x,z,sx,sz]) und taktet 'schritte' mal (0..=5000, Vorgabe 0) — meldet 'kennzahlen' (Ebenen, Zellenweite, Raster, Divergenz Ebene 0, Takt) samt der bitgenauen 'spur' der Geschwindigkeit; zweimal gleiche Parameter, zweimal bitgleiche Spur",
            json!({ "typ": "object", "felder": {
                "ebenen": { "typ": "number" },
                "kante": { "typ": "number" },
                "zellenweite": { "typ": "number" },
                "taktdauer": { "typ": "number" },
                "wind": { "typ": "array" },
                "turbulenz": { "typ": "number" },
                "wirbelkraft": { "typ": "number" },
                "laeufe": { "typ": "number" },
                "samen": { "typ": "number" },
                "kamera": { "typ": "array" },
                "hindernisse": { "typ": "array" },
                "wirbel": { "typ": "array" },
                "schuebe": { "typ": "array" },
                "schritte": { "typ": "number" }
            } }),
        ),
        |args| stapel_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "feld.wirbel",
            "Ein Punktwirbel in die Stroemung (M17 Kiste A): dieselben Bau-Parameter wie 'feld.stapel' plus 'wirbel' (Liste [x, z, gamma] — gamma die Staerke) und 'schritte'; meldet 'geaendert' ( Spur vor und nach dem Setzen verschieden — der Wirbel wirkt), 'divergenzen' vor und 'divergenzen_gesetzt' nachher, 'spur_vor', 'spur_gesetzt' und 'spur' samt 'stempel'; ein Wirbel dreht, er blaeht nicht auf, darum bleibt die Divergenz klein, waehrend sich die Spur bitgenau aendert",
            json!({ "typ": "object", "felder": {
                "wirbel": { "typ": "array" },
                "ebenen": { "typ": "number" },
                "kante": { "typ": "number" },
                "wind": { "typ": "array" },
                "kamera": { "typ": "array" },
                "samen": { "typ": "number" },
                "schritte": { "typ": "number" }
            } }),
        ),
        |args| wirkung_werk(&args, true),
    );
    seam.register(
        ToolSpec::new(
            "feld.schub",
            "Ein Impuls in die Stroemung (M17 Kiste A): dieselben Bau-Parameter wie 'feld.stapel' plus 'schuebe' (Liste [x, z, sx, sz] — die Schiebrichtung) und 'schritte'; meldet 'geaendert', 'divergenzen' vor und 'divergenzen_gesetzt' nachher (ein Schub blaeht auf, die Divergenz steigt messbar), 'spur_vor', 'spur_gesetzt' und 'spur' samt 'stempel'; zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "schuebe": { "typ": "array" },
                "ebenen": { "typ": "number" },
                "kante": { "typ": "number" },
                "wind": { "typ": "array" },
                "kamera": { "typ": "array" },
                "samen": { "typ": "number" },
                "schritte": { "typ": "number" }
            } }),
        ),
        |args| wirkung_werk(&args, false),
    );
    seam.register(
        ToolSpec::new(
            "feld.abfrage",
            "Die Lese-Tuer der Stroemung (M17 Kiste A): Stapel bauen und 'schritte' takten, dann 'punkte' (Liste [x, z] Weltmeter) abtasten — meldet je Punkt 'geschwindigkeit' (bilinear, in m/s) und 'fest' (von einem Hindernis verdeckt) sowie 'kennzahlen', 'spur' und 'stempel'; nimmt die feinste Ebene, die den Punkt deckt, ohne Naht zwischen den Ebenen",
            json!({ "typ": "object", "felder": {
                "punkte": { "typ": "array" },
                "ebenen": { "typ": "number" },
                "kante": { "typ": "number" },
                "wind": { "typ": "array" },
                "hindernisse": { "typ": "array" },
                "kamera": { "typ": "array" },
                "samen": { "typ": "number" },
                "schritte": { "typ": "number" }
            } }),
        ),
        |args| abfrage_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "feld.paritaet",
            "Der bitgenaue Zwilling (M17 Kiste A): derselbe Stapel aus denselben Parametern einmal seriell und einmal ueber den Aufgaben-Pool getaktet, dazu ein dritter serieller Lauf — meldet 'gleich_serien' (zwei serielle Laeufe bitgleich) und 'gleich_parallell' (seriell gegen Pool bitgleich) sowie 'spur' und 'stempel'; wahr heisst: KI und Entwickler hoeren auf exakt denselben Kernel, die Paritaets-Doktrin von re-fields haelt",
            json!({ "typ": "object", "felder": {
                "ebenen": { "typ": "number" },
                "kante": { "typ": "number" },
                "wind": { "typ": "array" },
                "wirbel": { "typ": "array" },
                "schuebe": { "typ": "array" },
                "kamera": { "typ": "array" },
                "samen": { "typ": "number" },
                "schritte": { "typ": "number" }
            } }),
        ),
        |args| paritaet_werk(&args),
    );
}

/// Der Deskriptor der Feld-Stufe: alle Tueren unter `feld.`.
pub fn feld_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-feld".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "feld.".into(),
        summary: "Türen des Strömungsfeld-Kerns (M17): der Clipmap-Stapel \
                  mit Wirbel-, Schub- und Abfrage-Türen über dasselbe \
                  deterministische Windfeld, das Meer, Wasser und Schwimmen \
                  anzapfen — zustandslos, bitstabil, seriell wie parallel \
                  gespiegelt"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `feld.*`-Türen. Reine Rechnungen
/// ohne eigenen Zustand — der Stapel lebt in der Anfrage.
pub struct FeldPlugin {
    desc: PluginDescriptor,
}

impl FeldPlugin {
    pub fn new() -> Self {
        Self {
            desc: feld_descriptor(),
        }
    }
}

impl Default for FeldPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for FeldPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_feld_tools(&mut seam);
        Ok(())
    }
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hueter_wehren_unfug() {
        assert!(stapel_werk(&json!({ "ebenen": 0 })).is_err());
        assert!(stapel_werk(&json!({ "ebenen": 9 })).is_err());
        assert!(stapel_werk(&json!({ "kante": 2 })).is_err());
        assert!(stapel_werk(&json!({ "zellenweite": 0.0 })).is_err());
        assert!(stapel_werk(&json!({ "schritte": -1 })).is_err());
    }

    #[test]
    fn baumeister_stellt_feld() {
        let a = stapel_werk(&json!({ "ebenen": 2, "kante": 16, "schritte": 3 })).unwrap();
        assert_eq!(a["kennzahlen"]["ebenen"], 2);
        assert_eq!(a["schritte"], 3);
        assert_eq!(a["kennzahlen"]["getaktet"], 3);
        // Leeres Feld: keine Wirkung gesetzt.
        assert_eq!(a["wirbel"], 0);
        assert_eq!(a["schuebe"], 0);
    }

    #[test]
    fn zweimal_bitgleich() {
        let args = json!({ "ebenen": 2, "kante": 16, "schritte": 5, "samen": 7 });
        let a = stapel_werk(&args).unwrap();
        let b = stapel_werk(&args).unwrap();
        assert_eq!(a["spur"], b["spur"]);
        assert_ne!(a["spur"], "0000000000000000");
    }

    #[test]
    fn zweimal_gleiche_wirkung_zaehlt() {
        let args = json!({
            "ebenen": 2,
            "kante": 16,
            "wirbel": [[0.0, 0.0, 2.0]],
            "schuebe": [[1.0, 1.0, 0.0, 1.0]],
        });
        assert_eq!(
            stapel_werk(&args).unwrap()["spur"],
            stapel_werk(&args).unwrap()["spur"]
        );
    }

    #[test]
    fn wirbel_aendert_die_spur() {
        let out = wirkung_werk(
            &json!({
                "ebenen": 2,
                "kante": 16,
                "wirbel": [[0.0, 0.0, 3.0]],
                "schritte": 2
            }),
            true,
        )
        .unwrap();
        assert_eq!(out["geaendert"], true);
        assert_ne!(out["spur_vor"], out["spur_gesetzt"]);
        // Kein Wirbel gegeben: klare Absage, keine Tuer ohne Inhalt.
        assert!(wirkung_werk(&json!({ "ebenen": 1, "kante": 8 }), true).is_err());
    }

    #[test]
    fn schub_blaeht_auf() {
        let out = wirkung_werk(
            &json!({
                "ebenen": 2,
                "kante": 16,
                "schuebe": [[4.0, 4.0, 1.0, 0.0]],
                "schritte": 1
            }),
            false,
        )
        .unwrap();
        assert_eq!(out["geaendert"], true);
        assert!(
            out["divergenzen_gesetzt"].as_f64().unwrap() > out["divergenzen"].as_f64().unwrap()
        );
    }

    #[test]
    fn abfrage_liest_geschwindigkeit() {
        let out = abfrage_werk(&json!({
            "ebenen": 2,
            "kante": 16,
            "wind": [2.0, 0.0],
            "punkte": [[0.0, 0.0]],
            "schritte": 4,
        }))
        .unwrap();
        assert_eq!(out["punkte"].as_array().unwrap().len(), 1);
        // Grundwind advektiert: an der Kamerastelle weht es in X.
        assert!(out["punkte"][0]["geschwindigkeit"][0].as_f64().unwrap() > 0.0);
        // Kein Punkt gegeben: Absage.
        assert!(abfrage_werk(&json!({ "ebenen": 1, "kante": 8 })).is_err());
    }

    #[test]
    fn hindernis_macht_fest() {
        let out = abfrage_werk(&json!({
            "ebenen": 2,
            "kante": 16,
            "hindernisse": [[-1.0, -1.0, 1.0, 1.0]],
            "punkte": [[0.0, 0.0]],
        }))
        .unwrap();
        assert_eq!(out["punkte"][0]["fest"], true);
    }

    #[test]
    fn paritaet_haelt_seruell_und_parallel() {
        let out = paritaet_werk(&json!({
            "ebenen": 3,
            "kante": 16,
            "wind": [1.0, 0.5],
            "schuebe": [[3.0, 3.0, 1.0, 0.0]],
            "schritte": 6,
        }))
        .unwrap();
        assert_eq!(out["gleich_serien"], true);
        assert_eq!(out["gleich_parallell"], true);
    }
}
