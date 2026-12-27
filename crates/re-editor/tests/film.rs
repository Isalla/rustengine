//! Tor für M18 Kiste 6 (Film-Kästchen): die `film.*`-Türen antworten
//! durch den echten Naht-Boot, treffen sich mit dem Kern auf demselben
//! Wort, und die Probe gegen die GPU-Spiegel bleibt redlich (die
//! Parität selbst ist in `re-wgpu/tests/film.rs` genagelt). Vier
//! Beweise, alle headless ohne Adapter:
//! * **Tür == Kern** — jede Tür gegen die entsprechende
//!   Kernrechnung, Zug für Zug nachgerechnet.
//! * **Die Treppe sitzt** — Desktop ohne Boden, Browser mit, Korn
//!   auf beiden Stufen; `geteilt` bezeugt den einen Kernel.
//! * **Alle sechs Türen antworten** — Agent und Maus lesen dieselbe
//!   Zelle; Zwillinge bitgleich.

use re_editor::EditorContext;
use re_render::film::{
    bloom, fxaa, kantig, korn_wert, luma, nachtgrund, rand, schergesch, stufe_fuer, tiefenrampe,
    treppenbild, unschaerfe, zug, zwischen, Bild,
};
use serde_json::json;

fn welt(name: &str) -> EditorContext {
    let ordner = std::env::temp_dir().join(format!("re-film-int-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ordner);
    std::fs::create_dir_all(&ordner).unwrap();
    EditorContext::new_gebootet_mit_workspace(
        glam::Vec3::ZERO,
        re_editor::settings::EngineBoot::default(),
        None,
        std::sync::Arc::new(re_editor::workspace::Workspace::new(&ordner)),
    )
}

fn energie(b: &Bild) -> f64 {
    b.texel.iter().map(|c| luma(*c) as f64).sum()
}

fn heilig(a: &Bild, b: &Bild) -> usize {
    a.texel.iter().zip(&b.texel).filter(|(x, y)| x == y).count()
}

fn kante_x(b: &Bild) -> usize {
    let mut n = 0;
    for y in 0..b.hohe {
        for x in 1..b.breite {
            if (luma(b.texel[b.index(x, y)]) - luma(b.texel[b.index(x - 1, y)])).abs() > 0.5 {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn tuer_und_kern_ein_wort() {
    let ctx = welt("kern");
    // stufe: beide Stellungen, Zug fuer Zug.
    for browser in [false, true] {
        let v = ctx
            .call("film.stufe", json!({ "browser": browser as u64 }))
            .unwrap();
        let s = stufe_fuer(browser);
        assert_eq!(v["bloom_rand"].as_u64().unwrap(), s.bloom_rand as u64);
        assert_eq!(v["halb_aufloesung"].as_bool().unwrap(), s.halb_aufloesung);
        assert_eq!(v["schaerfe_an"].as_bool().unwrap(), s.schaerfe_an);
        assert_eq!(v["zug_an"].as_bool().unwrap(), s.zug_an);
        assert_eq!(v["korn_an"].as_bool().unwrap(), s.korn_an);
        assert_eq!(v["fxaa_an"].as_bool().unwrap(), s.fxaa_an);
        assert!(v["geteilt"].as_bool().unwrap(), "geteilt muss true sein");
    }
    // bloom: drei Stellungen gegen den Kern.
    for (schwelle, rand, staeke) in [(1.0f32, 5u32, 1.0f32), (0.5, 3, 2.0), (2.0, 8, 0.25)] {
        let v = ctx
            .call(
                "film.bloom",
                json!({ "schwelle": schwelle, "rand": rand, "staeke": staeke }),
            )
            .unwrap();
        let b = nachtgrund();
        let a = bloom(&b, schwelle, rand, staeke).unwrap();
        assert_eq!(
            v["energie_vor"].as_f64().unwrap(),
            energie(&b),
            "Energie vor"
        );
        assert_eq!(
            v["energie_nach"].as_f64().unwrap(),
            energie(&a),
            "Energie nach"
        );
        assert_eq!(
            v["heilig"].as_u64().unwrap(),
            heilig(&b, &a) as u64,
            "heilig"
        );
        assert_eq!(
            v["hellste"].as_f64().unwrap(),
            a.texel
                .iter()
                .map(|c| luma(*c) as f64)
                .fold(f64::MIN, f64::max),
            "hellste"
        );
    }
    // schaerfe: Kern und Tür auf derselben Rampe.
    let v = ctx
        .call(
            "film.schaerfe",
            json!({ "fokus": 0.25, "skala": 6.0, "max": 2 }),
        )
        .unwrap();
    let b = nachtgrund();
    let t = tiefenrampe(&b);
    let a = unschaerfe(&b, &t, 0.25, 6.0, 2).unwrap();
    assert_eq!(
        v["gerundet"].as_u64().unwrap(),
        (b.texel.len() - heilig(&b, &a)) as u64
    );
    assert_eq!(v["kantig_nach"].as_u64().unwrap(), kantig(&a, 0.5) as u64);
    // zug: Scherung, beide Achsmaße.
    let v = ctx
        .call("film.zug", json!({ "schritte": 3, "staerke": 2.0 }))
        .unwrap();
    let g = schergesch(&b, 2.0);
    let a = zug(&b, &g, 3).unwrap();
    assert_eq!(v["kante_x_nach"].as_u64().unwrap(), kante_x(&a) as u64);
    assert_eq!(v["kantig_nach"].as_u64().unwrap(), kantig(&a, 0.5) as u64);
    assert_eq!(
        v["mittel_nach"].as_f64().unwrap(),
        energie(&a) / a.texel.len() as f64
    );
    // korn: Vignette-Ecke, Kornwörter, Heller/Dunkler.
    let v = ctx
        .call(
            "film.korn",
            json!({ "stoerung": 0.4, "korn": 0.1, "saat": 13, "aberration": 0.3 }),
        )
        .unwrap();
    let a = rand(&b, 0.4, 0.1, 13, 0.3).unwrap();
    let nv = rand(&b, 0.4, 0.0, 13, 0.0).unwrap();
    assert_eq!(
        v["ecke"].as_f64().unwrap(),
        luma(nv.texel[nv.index(0, 0)]) as f64
    );
    assert_eq!(v["korn_0_0"].as_f64().unwrap(), korn_wert(13, 0, 0) as f64);
    let heller = b
        .texel
        .iter()
        .zip(&a.texel)
        .filter(|(x, y)| {
            y[0] as f64 + y[1] as f64 + y[2] as f64 > x[0] as f64 + x[1] as f64 + x[2] as f64
        })
        .count();
    assert_eq!(v["heller"].as_u64().unwrap(), heller as u64);
    // fxaa: Treppen-Urteil.
    let v = ctx.call("film.fxaa", json!({})).unwrap();
    let tp = treppenbild();
    let a = fxaa(&tp).unwrap();
    assert_eq!(v["kantig_vor"].as_u64().unwrap(), kantig(&tp, 0.5) as u64);
    assert_eq!(v["kantig_nach"].as_u64().unwrap(), kantig(&a, 0.5) as u64);
    assert_eq!(v["zwischen_nach"].as_u64().unwrap(), zwischen(&a) as u64);
    assert_eq!(v["heilig"].as_u64().unwrap(), heilig(&tp, &a) as u64);
}

#[test]
fn treppe_trennt_redlich() {
    let ctx = welt("treppe");
    let d = ctx.call("film.stufe", json!({})).unwrap();
    let b = ctx.call("film.stufe", json!({ "browser": 1 })).unwrap();
    assert!(!d["fxaa_an"].as_bool().unwrap() && b["fxaa_an"].as_bool().unwrap());
    assert!(d["schaerfe_an"].as_bool().unwrap() && !b["schaerfe_an"].as_bool().unwrap());
    assert!(d["korn_an"].as_bool().unwrap() && b["korn_an"].as_bool().unwrap());
    // Beide Stufen teilen denselben Kernel — die Tuere sagt es, und
    // es ist keine Aufloesungs-Luege: bloom_rand ist die einzige
    // Stufenzahl, die ueberhaupt unterscheidet (plus Halbaufloesung).
    assert!(d["geteilt"].as_bool().unwrap() && b["geteilt"].as_bool().unwrap());
    assert_ne!(
        d["bloom_rand"].as_u64().unwrap(),
        b["bloom_rand"].as_u64().unwrap()
    );
}

#[test]
fn alle_sechs_tueren_antworten() {
    let ctx = welt("sechs");
    for tuer in [
        "film.stufe",
        "film.bloom",
        "film.schaerfe",
        "film.zug",
        "film.korn",
        "film.fxaa",
    ] {
        assert!(
            ctx.call(tuer, json!({})).is_ok(),
            "Tuer {tuer} antwortet nicht"
        );
    }
    // Hueter: Ausserhalb des Erlaubten weisen alle ab, nie Panik.
    assert!(ctx.call("film.bloom", json!({ "rand": 0 })).is_err());
    assert!(ctx.call("film.schaerfe", json!({ "skala": 99 })).is_err());
    assert!(ctx.call("film.zug", json!({ "schritte": 9 })).is_err());
    assert!(ctx.call("film.korn", json!({ "korn": 2.0 })).is_err());
    // Zwilling ueber den Boot: zweimal derselbe Ruf, bitgleiches Wort.
    let a = ctx.call("film.bloom", json!({ "schwelle": 1.5 })).unwrap();
    let b2 = ctx.call("film.bloom", json!({ "schwelle": 1.5 })).unwrap();
    assert_eq!(a.to_string(), b2.to_string(), "Zwillinge divergieren");
    let c = ctx.call("film.korn", json!({ "saat": 123 })).unwrap();
    let d = ctx.call("film.korn", json!({ "saat": 123 })).unwrap();
    assert_eq!(c["stempel"], d["stempel"]);
}

/// Kein Beweis, ein Messlauf: die Kost des Kaestchens als schiere
/// Arbeit auf einem Achtel-HD-Bild (320x180) — Gedruckt, nie asserted
/// (Zeit ist auf CI launisch); die GPU-Zeit je Pass bleibt M19-Punkt.
#[test]
#[ignore = "Messlauf — cargo test -- --ignored zeigt die Zahlen"]
fn messlauf_kostklasse() {
    use std::time::Instant;
    let breite = 320u32;
    let hohe = 180u32;
    let mut texel = Vec::with_capacity((breite * hohe) as usize);
    for y in 0..hohe {
        for x in 0..breite {
            let dunkel = if (x / 4 + y / 4) % 2 == 0 { 0.06 } else { 0.02 };
            texel.push(if x % 40 == 8 && y % 36 == 8 {
                [3.2, 2.4, 1.6]
            } else {
                [dunkel, dunkel, dunkel * 1.25]
            });
        }
    }
    let b = Bild {
        breite,
        hohe,
        texel,
    };
    let runden = 5;
    let t = Instant::now();
    for _ in 0..runden {
        std::hint::black_box(bloom(&b, 1.0, 5, 1.0).unwrap());
    }
    println!(
        "Bloom 320x180 (Zeltkreuz r=5): {:.2} ms",
        t.elapsed().as_secs_f64() * 1000.0 / runden as f64
    );
    let tiefe = tiefenrampe(&b);
    let t = Instant::now();
    for _ in 0..runden {
        std::hint::black_box(unschaerfe(&b, &tiefe, 0.5, 4.0, 4).unwrap());
    }
    println!(
        "Schaerfe 320x180 (max r=4): {:.2} ms",
        t.elapsed().as_secs_f64() * 1000.0 / runden as f64
    );
    let gesch = schergesch(&b, 1.5);
    let t = Instant::now();
    for _ in 0..runden {
        std::hint::black_box(zug(&b, &gesch, 4).unwrap());
    }
    println!(
        "Zug 320x180 (4 Taps): {:.2} ms",
        t.elapsed().as_secs_f64() * 1000.0 / runden as f64
    );
    let t = Instant::now();
    for _ in 0..runden {
        std::hint::black_box(rand(&b, 0.3, 0.05, 7, 0.2).unwrap());
    }
    println!(
        "Korn 320x180 (Aberration+Vignette+Korn): {:.2} ms",
        t.elapsed().as_secs_f64() * 1000.0 / runden as f64
    );
    let t = Instant::now();
    for _ in 0..runden {
        std::hint::black_box(fxaa(&b).unwrap());
    }
    println!(
        "FXAA 320x180 (Boden): {:.2} ms",
        t.elapsed().as_secs_f64() * 1000.0 / runden as f64
    );
}
