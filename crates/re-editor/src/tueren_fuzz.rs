//! Tür-Fuzz — der Sicherheits-Rundgang an den Türen (2026-12-13).
//!
//! Doktrin (docs/bugs.md, M11: jede Fähigkeit eine Tür, und Türen
//! sprechen mit Agentinnen wie mit der Maus): das Argument einer Tür ist
//! unbewiesen. Diese Tests bespielen **jede** angemeldete Registry-Tür
//! mit einer Batterie bösartiger Gaben — leeres Objekt, Müll als Ganzes,
//! falsche Typen Feld für Feld, Randzahlen, Null, Listen, Riesenwerte —
//! und verlangen eine einzige Invariante: **keine Tür panikt**. Eine
//! Ablehnung als `Err` ist immer ehrend; ein Absturz ist ein Fund.

use serde_json::{json, Map, Value};
use std::panic::{catch_unwind, take_hook, AssertUnwindSafe};

fn welt(name: &str) -> crate::EditorContext {
    let ordner = std::env::temp_dir().join(format!("re-fuzz-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ordner);
    std::fs::create_dir_all(&ordner).unwrap();
    crate::EditorContext::new_gebootet_mit_workspace(
        glam::Vec3::ZERO,
        crate::settings::EngineBoot::default(),
        None,
        std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
    )
}

/// Die Gifte, die jede Feldstelle erreichen: Nicht-Zahlen, Null,
/// Randzahlen (negativ, Null, Riese, jenseits von u16/u32) und Müll.
fn gifte() -> Vec<Value> {
    vec![
        json!(null),
        json!(""),
        json!("kein Wert"),
        json!(true),
        json!([]),
        json!({}),
        json!(-1),
        json!(0),
        json!(1e18),
        json!(-1e18),
        json!(65_536),
        json!(4_294_967_296i64),
        json!(-999_999_999_999i64),
        json!(u64::MAX),
        json!("1e400"),
    ]
}

/// Die Batterie einer Tür: erst der allgemeine Müll, dann — falls das
/// Schema Felder nennt — jeder Feldname einzeln mit jedem Gift, und
/// einmal alle Felder zugleich mit falschem Typ.
fn batterie(felder: Option<&Map<String, Value>>) -> Vec<Value> {
    let mut out = vec![
        json!({}),
        Value::Null,
        json!([]),
        json!("x"),
        json!(42),
        json!(true),
    ];
    if let Some(felder) = felder {
        let mut muell = Map::new();
        for k in felder.keys() {
            muell.insert(k.clone(), json!("kein Wert"));
        }
        out.push(Value::Object(muell));
        for k in felder.keys() {
            for gift in gifte() {
                let mut m = Map::new();
                m.insert(k.clone(), gift);
                out.push(Value::Object(m));
            }
        }
    }
    out
}

#[test]
fn keine_tuer_panikt_vor_boesem_argument() {
    // Stille Buh-Männer: die Funde sammelt der Test selbst.
    let alt = take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let ctx = welt("tueren");
    let mut paniken: Vec<String> = Vec::new();
    let mut anrufe = 0usize;
    for spec in ctx.capabilities.specs() {
        let felder = spec.params.get("felder").and_then(|f| f.as_object());
        for args in batterie(felder) {
            let name = spec.name.clone();
            anrufe += 1;
            let r = catch_unwind(AssertUnwindSafe(|| ctx.call(&name, args.clone())));
            if let Err(p) = r {
                let msg = p
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| p.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "(Grund ohne Text)".into());
                paniken.push(format!("{name} ⟵ {args}: {msg}"));
            }
        }
    }
    std::panic::set_hook(alt);
    println!(
        "FUZZ: {} Türen, {anrufe} Anrufe, {} Panic(s)",
        ctx.capabilities.len(),
        paniken.len()
    );
    assert!(
        paniken.is_empty(),
        "Türen durfen nie paniken — Funde:\n{}",
        paniken.join("\n")
    );
}
