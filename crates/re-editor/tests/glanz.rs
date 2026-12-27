//! Tore für M18 Kiste 3 (Screen-Space-Glanz): die `glanz.*`-Türen
//! antworten durch den echten Naht-Boot, treffen sich mit dem Kern auf
//! demselben Wort, und die Treppe fällt, wie die Roadmap es schreibt.
//! Vier Beweise, alle headless ohne Adapter:
//! * **Tür == Kern** — `glanz.stufe` gegen `re_render::glanz::stufe_fuer`
//!   und `glanz.dampf` gegen den Kernstempel in `to_bits`-Treue.
//! * **Die Treppe stimmt** — Desktop voll, Browser halb bis ein
//!   Megapixel, darüber der reine Dämpfungs-Boden.
//! * **Spiegel, Streu, Dampf auf einer Szene** — der Boden spiegelt,
//!   die Streuung bleibt unter der Spiegelung, am Kugelfuß knickt die
//!   Dämpfung, der Himmel bleibt offen.
//! * **Alle fünf Türen antworten** — Agent und Maus lesen dieselbe
//!   Stufe; Zwillinge bitgleich.

use re_editor::EditorContext;
use re_render::glanz::{dmpfen, kabinett, stufe_fuer, Dmpfung};
use serde_json::json;

fn welt(name: &str) -> EditorContext {
    let ordner = std::env::temp_dir().join(format!("re-glanz-int-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ordner);
    std::fs::create_dir_all(&ordner).unwrap();
    EditorContext::new_gebootet_mit_workspace(
        glam::Vec3::ZERO,
        re_editor::settings::EngineBoot::default(),
        None,
        std::sync::Arc::new(re_editor::workspace::Workspace::new(&ordner)),
    )
}

fn a_stempel(v: &serde_json::Value) -> String {
    v["stempel"].as_str().unwrap().to_string()
}

#[test]
fn stufe_tuer_und_kern_ein_wort() {
    let ctx = welt("stufe");
    for (browser, w, h) in [
        (false, 1920u32, 1080u32),
        (true, 1280, 720),
        (true, 3840, 2160),
    ] {
        let v = ctx
            .call(
                "glanz.stufe",
                json!({ "browser": browser, "breit": w, "hoch": h }),
            )
            .expect("Tür antwortet");
        let kern = stufe_fuer(browser, w, h);
        assert_eq!(v["stufe"].as_str().unwrap(), kern.name());
        assert_eq!(v["spiegelung"].as_bool().unwrap(), kern.spiegelung_an());
        assert_eq!(v["streuung"].as_bool().unwrap(), kern.streuung_an());
        assert_eq!(v["dmpfung"].as_bool().unwrap(), kern.dmpfung_an());
        assert_eq!(v["pixel"].as_u64().unwrap(), w as u64 * h as u64);
    }
    // Die Treppe selbst: Desktop voll, kleiner Browser halb, großer Boden.
    let desktop = ctx.call("glanz.stufe", json!({})).unwrap();
    assert_eq!(desktop["stufe"], "voll");
    let browser = ctx
        .call(
            "glanz.stufe",
            json!({ "browser": true, "breit": 1024, "hoch": 768 }),
        )
        .unwrap();
    assert_eq!(browser["stufe"], "halb");
    let boden = ctx
        .call(
            "glanz.stufe",
            json!({ "browser": true, "breit": 1920, "hoch": 1080 }),
        )
        .unwrap();
    assert_eq!(boden["stufe"], "boden");
    assert_eq!(boden["dmpfung"], true);
}

#[test]
fn dampf_tuer_und_kern_ein_wort() {
    // Die Tür nennt ihre Regler-Wörter im Ergebnis; der Kern-stempel
    // der Dämpfung muss auf demselben Kabinett sitzen.
    let ctx = welt("dampf");
    let args = json!({ "breit": 48, "hoch": 32, "radius": 1.0, "stiche": 12, "samen": 11 });
    let v = ctx.call("glanz.dampf", args).unwrap();
    let d = Dmpfung {
        breit: 48,
        hohe: 32,
        nah: 0.1,
        fern: 100.0,
        tangens: 0.5774,
        format: 1.5,
        radius: 1.0,
        stiche: 12,
        staerke: 1.0,
        samen: 11,
    };
    let szene = kabinett(48, 32, 0.1, 100.0, 0.5774, 1.5);
    let ao = dmpfen(&szene.tiefe, &d).expect("Kern");
    // Himmel oben offen, Kern und Tür sehen dieselbe Welt.
    assert!(ao[24] > 0.99, "Kern dämpft den Himmel");
    assert!(
        v["kleinster"].as_f64().unwrap() < 0.95,
        "Tür kennt keinen Knick"
    );
    // Türwort in to_bits-Treue: dieselbe Mitte wie der Kern.
    let mitte = ao.iter().map(|x| *x as f64).sum::<f64>() / ao.len() as f64;
    assert_eq!(
        (mitte as f32).to_bits(),
        (v["mittel"].as_f64().unwrap() as f32).to_bits(),
        "Tür und Kern driften"
    );
}

#[test]
fn spiegel_streu_und_dampf_auf_einer_szene() {
    let ctx = welt("szene");
    let sp = ctx
        .call("glanz.spiegel", json!({ "schritte": 24 }))
        .unwrap();
    assert!(
        sp["groesster"].as_f64().unwrap() > 0.05,
        "Boden spiegelt nicht"
    );
    let st = ctx
        .call("glanz.streu", json!({ "spreizung": 0.5 }))
        .unwrap();
    let v = st["verhaeltnis"].as_f64().unwrap();
    assert!(
        v > 0.0 && v < 1.0,
        "Streu-Energie {v} nicht unter der Spiegelung"
    );
    let d = ctx.call("glanz.dampf", json!({ "radius": 0.8 })).unwrap();
    assert!(
        d["kleinster"].as_f64().unwrap() < 0.95,
        "Dämpfung bleibt flach"
    );
    // Zwillinge durch den Boot: derselbe Ruf, dasselbe Wort.
    let d2 = ctx.call("glanz.dampf", json!({ "radius": 0.8 })).unwrap();
    assert_eq!(a_stempel(&d), a_stempel(&d2));
}

#[test]
fn alle_fuenf_tueren_antworten() {
    let ctx = welt("fuenf");
    for tuer in [
        "glanz.stufe",
        "glanz.kabinett",
        "glanz.spiegel",
        "glanz.streu",
        "glanz.dampf",
    ] {
        assert!(
            ctx.call(tuer, json!({})).is_ok(),
            "Tür {tuer} antwortet nicht"
        );
    }
    // Zwilling über den Boot: zweimal derselbe Ruf, bitgleiches Wort.
    let a = ctx
        .call("glanz.spiegel", json!({ "schritte": 16 }))
        .unwrap();
    let b = ctx
        .call("glanz.spiegel", json!({ "schritte": 16 }))
        .unwrap();
    assert_eq!(a.to_string(), b.to_string(), "Zwillinge divergieren");
}

/// Kein Beweis, ein Messlauf: die Kostklasse der Screen-Space-Stufe
/// als schiere Arbeit — voller Marsch auf einem Achtel-HD-Schirm und
/// die Dämpfung in Halb-HD-Auflösung. Gedruckt, nie asserted (Zeit
/// ist auf CI launisch); die GPU-Zeit je Pass bleibt M19-Punkt, hier
/// zählt die CPU-Decke der Referenz.
#[test]
#[ignore = "Messlauf — cargo test -- --ignored zeigt die Zahlen"]
fn messlauf_kostklasse() {
    use std::time::Instant;
    let ctx = welt("mess");
    let runden = 3;
    let t = Instant::now();
    for _ in 0..runden {
        let v = ctx
            .call(
                "glanz.spiegel",
                json!({ "breit": 320, "hoch": 180, "schritte": 32 }),
            )
            .unwrap();
        std::hint::black_box(&v);
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / runden as f64;
    println!("Spiegelung 320x180 x 32 Tritte (CPU-Referenz, ein Kern): {ms:.2} ms je Rahmen");
    let t = Instant::now();
    for _ in 0..runden {
        let v = ctx
            .call(
                "glanz.dampf",
                json!({ "breit": 320, "hoch": 180, "stiche": 16 }),
            )
            .unwrap();
        std::hint::black_box(&v);
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / runden as f64;
    println!("Dämpfung 320x180 x 16 Taster (CPU-Referenz, ein Kern): {ms:.2} ms je Rahmen");
}
