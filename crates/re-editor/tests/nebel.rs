//! Tore für M18 Kiste 2 (Nebel und Lichtschächte): die `nebel.*`-Türen
//! antworten durch den echten Naht-Boot, treffen sich mit dem Kern auf
//! demselben Wort, und die Treppe fällt, wie die Roadmap es schreibt.
//! Vier Beweise, alle headless ohne Adapter:
//! * **Tür == Kern** — `nebel.stufe` gegen `re_render::froxel::stufe_fuer`
//!   auf allen Achsen und `alpha` in `to_bits`.
//! * **Die Treppe stimmt** — Desktop voll, Browser halb mit
//!   Zeitmittelung, Boden ohne Raster mit God-Rays.
//! * **Schacht und Uhrzeit** — der Kegel mehrt das Streulicht durch
//!   die Tür, und die Weltuhr dimmt die Sonnenglut nachts auf null.
//! * **God-Rays durch die Tür** — Zwillinge bitgleich, Verstell
//!   dämpft den Mittelwert.

use re_editor::EditorContext;
use re_render::froxel::stufe_fuer;
use serde_json::json;

fn welt(name: &str) -> EditorContext {
    let ordner = std::env::temp_dir().join(format!("re-nebel-int-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ordner);
    std::fs::create_dir_all(&ordner).unwrap();
    EditorContext::new_gebootet_mit_workspace(
        glam::Vec3::ZERO,
        re_editor::settings::EngineBoot::default(),
        None,
        std::sync::Arc::new(re_editor::workspace::Workspace::new(&ordner)),
    )
}

#[test]
fn stufe_tuer_und_kern_ein_wort() {
    let ctx = welt("stufe");
    for (browser, volumen, w, h) in [
        (false, true, 1920u32, 1080u32),
        (true, true, 1280, 720),
        (true, false, 800, 600),
    ] {
        let v = ctx
            .call(
                "nebel.stufe",
                json!({ "browser": browser, "volumen": volumen, "breit": w, "hoch": h }),
            )
            .expect("Tür antwortet");
        let kern = stufe_fuer(browser, volumen, w, h);
        let grid = v["grid"].as_array().unwrap();
        assert_eq!(grid[0].as_u64().unwrap() as u32, kern.grid[0]);
        assert_eq!(grid[1].as_u64().unwrap() as u32, kern.grid[1]);
        assert_eq!(grid[2].as_u64().unwrap() as u32, kern.grid[2]);
        assert_eq!(
            v["alpha"].as_f64().unwrap() as f32,
            kern.alpha,
            "alpha divergiert"
        );
        assert_eq!(
            (v["alpha"].as_f64().unwrap() as f32).to_bits(),
            kern.alpha.to_bits()
        );
        assert_eq!(v["zeit"].as_bool().unwrap(), kern.zeit);
        assert_eq!(v["godrays"].as_bool().unwrap(), kern.godrays);
    }
    // Die Treppe selbst: volle Stufe, halbe mit Zeit, Boden ohne Raster.
    let desktop = ctx.call("nebel.stufe", json!({})).unwrap();
    assert_eq!(desktop["stufe"], "voll");
    let browser = ctx.call("nebel.stufe", json!({ "browser": true })).unwrap();
    assert_eq!(browser["stufe"], "halb");
    assert_eq!(browser["zeit"], true);
    let boden = ctx
        .call("nebel.stufe", json!({ "browser": true, "volumen": false }))
        .unwrap();
    assert_eq!(boden["stufe"], "boden");
    assert_eq!(boden["godrays"], true);
}

#[test]
fn schacht_mehrt_durch_die_tuer() {
    let ctx = welt("schacht");
    let args = json!({
        "auge": [0.0, 2.0, 0.0], "blick": [0.0, 0.0, -40.0],
        "abstand": 300.0, "sonnenkraft": 0.0, "ambient": [0.0, 0.0, 0.0],
        "schacht_pos": [0.0, 22.0, -30.0], "schacht_richtung": [0.0, -1.0, -0.35],
        "schacht_sterke": 900.0
    });
    let v = ctx.call("nebel.schacht", args.clone()).unwrap();
    let summe = |key: &str| -> f64 {
        v[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap())
            .sum()
    };
    assert!(summe("inscatter") > summe("ohne_schacht"), "Schacht still?");
    let t = v["transmittanz"].as_f64().unwrap();
    assert!((0.0..=1.0).contains(&t), "Transmittanz {t} außer Rand");
    // Zwillinge: derselbe Ruf, dasselbe Wort.
    let b = ctx.call("nebel.schacht", args).unwrap();
    assert_eq!(a_stempel(&v), a_stempel(&b));
}

fn a_stempel(v: &serde_json::Value) -> String {
    v["stempel"].as_str().unwrap().to_string()
}

#[test]
fn weltuhr_dimmt_durch_die_tuer() {
    let ctx = welt("uhr");
    let mittag = ctx
        .call(
            "nebel.strahl",
            json!({ "zeit": 43_200.0, "abstand": 250.0 }),
        )
        .unwrap();
    assert_eq!(mittag["sonne"], "weltuhr");
    let nacht = ctx
        .call(
            "nebel.strahl",
            json!({ "zeit": 0.0, "abstand": 250.0, "ambient": [0.0, 0.0, 0.0] }),
        )
        .unwrap();
    let summe = |v: &serde_json::Value| -> f64 {
        v["inscatter"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap())
            .sum()
    };
    assert!(summe(&mittag) > summe(&nacht));
    assert!(summe(&nacht) < 1e-6, "nachts glüht es: {nacht}");
}

#[test]
fn godrays_durch_die_tuer_zwillinge_und_verstell() {
    let ctx = welt("glow");
    let args = json!({ "breit": 32, "hoch": 24, "stiche": 12,
                       "balken": [[4.0, 4.0, 20.0, 10.0]] });
    let a = ctx.call("nebel.godrays", args.clone()).unwrap();
    let b = ctx.call("nebel.godrays", args).unwrap();
    assert_eq!(a_stempel(&a), a_stempel(&b), "Zwillinge divergieren");
    let frei = ctx
        .call("nebel.godrays", json!({ "breit": 32, "hoch": 24 }))
        .unwrap();
    assert!(
        a["mittel"].as_f64().unwrap() < frei["mittel"].as_f64().unwrap(),
        "Verstell dämpft nicht"
    );
    // Alle fünf Türen antworten durch denselben Boot — doppelte
    // Adressierbarkeit (Agent und Maus lesen dieselbe Treppe).
    for tuer in [
        "nebel.stufe",
        "nebel.feld",
        "nebel.strahl",
        "nebel.schacht",
        "nebel.godrays",
    ] {
        assert!(
            ctx.call(tuer, json!({})).is_ok(),
            "Tür {tuer} antwortet nicht"
        );
    }
}

/// Kein Beweis, ein Messlauf: die Nachweise der 1-3-ms-Klasse als
/// schiere Arbeit — desktop-großes Raster injizieren und marschieren,
/// der God-Rays-Boden im halben Quarter-HD-Fenster. Gedruckt, nie
/// asserted (Zeit ist auf CI launisch); die GPU-Zeit je Pass bleibt
/// M19-Punkt, hier zählt die Operationenarithmetik und die CPU-Decke.
#[test]
#[ignore = "Messlauf — cargo test -- --ignored zeigt die Zahlen"]
fn messlauf_kostklasse() {
    use std::time::Instant;
    let ctx = welt("mess");
    let t = Instant::now();
    let runden = 3;
    for _ in 0..runden {
        let v = ctx
            .call(
                "nebel.strahl",
                json!({ "raster_x": 120, "raster_y": 68, "raster_z": 32 }),
            )
            .unwrap();
        std::hint::black_box(&v);
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / runden as f64;
    println!("Injektion 120x68x32 + Marsch (CPU-Referenz, ein Kern): {ms:.2} ms je Rahmen");
    let t = Instant::now();
    for _ in 0..runden {
        let v = ctx
            .call(
                "nebel.godrays",
                json!({ "breit": 256, "hoch": 144, "stiche": 64 }),
            )
            .unwrap();
        std::hint::black_box(&v);
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / runden as f64;
    println!("God-Rays 256x144 x 65 Tritte (CPU-Referenz, ein Kern): {ms:.2} ms je Rahmen");
}
