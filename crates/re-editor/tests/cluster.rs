//! Tore für M18 Kiste 4 (Clustered Forward+): die `cluster.*`-Türen
//! antworten durch den echten Naht-Boot, treffen sich mit dem Kern auf
//! demselben Wort, und die Teilung beider Baustufen hält, was die
//! Roadmap schreibt. Vier Beweise, alle headless ohne Adapter:
//! * **Tür == Kern** — `cluster.pixel` gegen das gezaehlte Kern-Culling
//!   Zug-fuer-Zug (Index, Liste, Tiefe), `cluster.stufe` gegen
//!   `re_render::clustered::faktoren_fuer`.
//! * **Die Teilung stimmt** — beide Baustufen fuehren dieselben
//!   Faktoren; hundert Lichter bleiben hundert, der Verlust liegt
//!   offen im Protokoll.
//! * **Ueber der Kappe** — die Druse drueckt: volle Zellen, rote
//!   Zahlen, und kein Pixel behauptet eine Licht-Liste, die der Kern
//!   nicht auch haette.
//! * **Alle fünf Türen antworten** — Agent und Maus lesen dieselbe
//!   Zelle; Zwillinge bitgleich.

use re_editor::EditorContext;
use re_render::clustered::{cull_lichter, faktoren_fuer, gitter, projektion, schwarm};
use serde_json::json;

fn welt(name: &str) -> EditorContext {
    let ordner = std::env::temp_dir().join(format!("re-cluster-int-{name}-{}", std::process::id()));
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
fn tuer_und_kern_ein_wort() {
    let ctx = welt("kern");
    // stufe: Faktoren und Teilung.
    for browser in [false, true] {
        let v = ctx
            .call("cluster.stufe", json!({ "browser": browser }))
            .unwrap();
        let f = faktoren_fuer(browser);
        assert_eq!(v["kachel"].as_u64().unwrap(), f.kachel as u64);
        assert_eq!(v["scheiben"].as_u64().unwrap(), f.scheiben as u64);
        assert_eq!(v["kappe"].as_u64().unwrap(), f.kappe as u64);
        assert_eq!(
            v["geteilt"].as_bool().unwrap(),
            faktoren_fuer(true) == faktoren_fuer(false)
        );
    }
    // pixel: dieselbe Zelle, dieselbe Liste — Zug-fuer-Zug.
    let v = ctx
        .call(
            "cluster.pixel",
            json!({ "x": 88, "y": 51, "scheibe": 1, "anzahl": 150 }),
        )
        .unwrap();
    let grid = gitter(false, 320, 180, 0.1, 400.0);
    let proj = projektion(320, 180, 0.1, 400.0);
    let lichter = schwarm(150);
    let e = cull_lichter(&grid, &glam::Mat4::IDENTITY, &proj, &lichter);
    let (a, b) = grid.slice_bounds(1).unwrap();
    let tiefe = (a + b) * 0.5;
    let idx = grid.locate(88, 51, 16, tiefe).unwrap();
    assert_eq!(v["cluster"].as_u64().unwrap(), idx as u64);
    assert_eq!(v["tiefe"].as_f64().unwrap(), tiefe as f64);
    let liste: Vec<u64> = v["liste"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_u64().unwrap())
        .collect();
    let erwartet: Vec<u64> = e.listen[idx as usize].iter().map(|w| *w as u64).collect();
    assert_eq!(liste, erwartet, "Pixel-Liste divergiert vom Kern");
}

#[test]
fn teilung_hundert_lichter_redlich() {
    let ctx = welt("teilung");
    // Dieselben Faktoren, dieselbe Antwort — in beiden Baustufen.
    let d = ctx
        .call("cluster.aufnahme", json!({ "anzahl": 100 }))
        .unwrap();
    let b = ctx
        .call(
            "cluster.aufnahme",
            json!({ "anzahl": 100, "browser": true }),
        )
        .unwrap();
    assert_eq!(d["cluster"], b["cluster"]);
    assert_eq!(a_stempel(&d), a_stempel(&b));
    // Hundert Lichter bleiben hundert: Rohliste groesser als die Kappe,
    // der Verlust steht in Zahlen, nicht im Verborgenen.
    let u = ctx
        .call("cluster.ueberlauf", json!({ "anzahl": 100 }))
        .unwrap();
    assert!(u["groesste_rohliste"].as_u64().unwrap() > u["kappe"].as_u64().unwrap());
    assert!(u["gekappte"].as_u64().unwrap() > 0);
    assert!(u["verworfene"].as_u64().unwrap() > 0);
    // Kein Pixel sieht mehr als die Kappe, und gestutzt wird gemeldet.
    let p = ctx.call("cluster.pixel", json!({ "anzahl": 100 })).unwrap();
    assert!(p["anzahl"].as_u64().unwrap() <= u["kappe"].as_u64().unwrap());
    if p["bedeckung"].as_u64().unwrap() > p["anzahl"].as_u64().unwrap() {
        assert!(
            p["gestutzt"].as_u64().unwrap() > 0,
            "gestutzt verschluckt: {p}"
        );
    }
}

#[test]
fn alle_fuenf_tueren_antworten() {
    let ctx = welt("fuenf");
    for tuer in [
        "cluster.stufe",
        "cluster.schwarm",
        "cluster.aufnahme",
        "cluster.ueberlauf",
        "cluster.pixel",
    ] {
        assert!(
            ctx.call(tuer, json!({})).is_ok(),
            "Tür {tuer} antwortet nicht"
        );
    }
    // Zwilling über den Boot: zweimal derselbe Ruf, bitgleiches Wort.
    let a = ctx.call("cluster.pixel", json!({ "anzahl": 96 })).unwrap();
    let b = ctx.call("cluster.pixel", json!({ "anzahl": 96 })).unwrap();
    assert_eq!(a.to_string(), b.to_string(), "Zwillinge divergieren");
}

/// Kein Beweis, ein Messlauf: die Kostklasse des Cluster-Culls als
/// schiere Arbeit — die Schar von zweihundert Lichtern durch den
/// CPU-Beleg des Compute-Passes, Desktop-HD und Browser-Kleinschirm.
/// Gedruckt, nie asserted (Zeit ist auf CI launisch); die GPU-Zeit je
/// Pass bleibt M19-Punkt, hier zaehlt die CPU-Decke der Referenz.
#[test]
#[ignore = "Messlauf — cargo test -- --ignored zeigt die Zahlen"]
fn messlauf_kostklasse() {
    use std::time::Instant;
    let ctx = welt("mess");
    let runden = 3;
    for (label, breit, hohe) in [
        ("Desktop 1920x1080", 1920u32, 1080u32),
        ("Browser 1280x720", 1280, 720),
    ] {
        let t = Instant::now();
        for _ in 0..runden {
            let v = ctx
                .call(
                    "cluster.aufnahme",
                    json!({ "breit": breit, "hoch": hohe, "anzahl": 200 }),
                )
                .unwrap();
            std::hint::black_box(&v);
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / runden as f64;
        println!("Cull {label} x 200 Lichter (CPU-Referenz, ein Kern): {ms:.2} ms je Rahmen");
    }
}
