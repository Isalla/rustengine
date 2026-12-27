//! Tor für M18 Kiste 7 (Belag-Kästchen): die `belag.*`-Türen antworten
//! durch den echten Naht-Boot, treffen sich mit dem Kern auf demselben
//! Wort, und die Probe gegen die GPU-Spiegel bleibt redlich (die
//! Parität selbst ist in `re-wgpu/tests/belag.rs` genagelt). Vier
//! Beweise, alle headless ohne Adapter:
//! * **Tür == Kern** — jede Tür gegen die entsprechende Kernrechnung,
//!   Zug für Zug nachgerechnet.
//! * **Die Treppe teilt redlich** — ein Kernel, zwei Kappen, offen
//!   gemeldet; Muster und Frische sitzen.
//! * **Alle sechs Türen antworten** — Agent und Maus lesen dieselbe
//!   Zelle; Zwillinge bitgleich.

use re_editor::EditorContext;
use re_render::belag::{
    abziehen, deckung_karte, fuellen, gewicht, heilen, kanonwand, stufe_fuer, treffende, vergehen,
    Abdruck, Art, Wand,
};
use re_render::film::luma;
use serde_json::json;

fn welt(name: &str) -> EditorContext {
    let ordner = std::env::temp_dir().join(format!("re-belag-int-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ordner);
    std::fs::create_dir_all(&ordner).unwrap();
    EditorContext::new_gebootet_mit_workspace(
        glam::Vec3::ZERO,
        re_editor::settings::EngineBoot::default(),
        None,
        std::sync::Arc::new(re_editor::workspace::Workspace::new(&ordner)),
    )
}

fn energie(w: &Wand) -> f64 {
    w.albedo.iter().map(|c| luma(*c) as f64).sum()
}

fn heilig(a: &Wand, b: &Wand) -> usize {
    a.albedo
        .iter()
        .zip(&b.albedo)
        .filter(|(x, y)| x == y)
        .count()
}

fn grundring(art: Art) -> Vec<Abdruck> {
    let grund = Abdruck::kanon(art);
    (-1i64..=1)
        .flat_map(|dy| {
            (-1i64..=1).map(move |dx| Abdruck {
                mittelpunkt: ((24 + dx * 8) as u32, (16 + dy * 8) as u32),
                ..grund
            })
        })
        .collect()
}

#[test]
fn tuer_und_kern_ein_wort() {
    let ctx = welt("kern");
    let w = kanonwand();

    // stufe: beide Stellungen, Zug fuer Zug.
    for browser in [false, true] {
        let v = ctx
            .call("belag.stufe", json!({ "browser": browser as u64 }))
            .unwrap();
        let s = stufe_fuer(browser);
        assert_eq!(
            v["muster_teilung"].as_u64().unwrap(),
            s.muster_teilung as u64
        );
        assert_eq!(v["max_pro_wand"].as_u64().unwrap(), s.max_pro_wand as u64);
        assert!(v["geteilt"].as_bool().unwrap());
    }
    // kannen: drei Wuerfe gegen die Kernkarte.
    for (art, rand, saat, tiefe, teilung) in [
        ("blut", 10u32, 7u32, 0.5f32, 1u32),
        ("russ", 16, 991, 0.5, 2),
        ("spray", 4, 13, 0.85, 1),
    ] {
        let v = ctx
            .call(
                "belag.kanne",
                json!({ "art": art, "rand": rand, "saat": saat, "tiefe": tiefe, "teilung": teilung }),
            )
            .unwrap();
        let a = Art::aus_name(art).unwrap();
        let d = Abdruck {
            art: a,
            rand,
            saat,
            tiefe,
            ..Abdruck::kanon(a)
        };
        let k = deckung_karte(&w, &d, teilung).unwrap();
        assert_eq!(
            v["treffende"].as_u64().unwrap(),
            treffende(&k) as u64,
            "treffende {art}"
        );
        assert_eq!(v["gewicht"].as_f64().unwrap(), gewicht(&k), "gewicht {art}");
        assert_eq!(
            v["hoechste"].as_f64().unwrap(),
            k.iter().fold(0.0f32, |x, &y| x.max(y)) as f64,
            "hoechste {art}"
        );
        assert_eq!(v["sickert"].as_u64().unwrap(), 0);
    }
    // abdruck: Mischung gegen den Kern.
    for (art, staeke) in [("blut", 1.0f32), ("spray", 0.5)] {
        let v = ctx
            .call("belag.abdruck", json!({ "art": art, "staeke": staeke }))
            .unwrap();
        let a = Art::aus_name(art).unwrap();
        let e = abziehen(&w, &Abdruck::kanon(a), staeke, 1).unwrap();
        assert_eq!(
            v["energie_vor"].as_f64().unwrap(),
            energie(&w),
            "Energie vor"
        );
        assert_eq!(
            v["energie_nach"].as_f64().unwrap(),
            energie(&e),
            "Energie nach"
        );
        assert_eq!(
            v["heilig"].as_u64().unwrap(),
            heilig(&w, &e) as u64,
            "heilig"
        );
        let verdunkelt = w
            .albedo
            .iter()
            .zip(&e.albedo)
            .filter(|(a, b)| luma(**b) < luma(**a))
            .count();
        let heller = w
            .albedo
            .iter()
            .zip(&e.albedo)
            .filter(|(a, b)| luma(**b) > luma(**a))
            .count();
        assert_eq!(
            v["verdunkelt"].as_u64().unwrap(),
            verdunkelt as u64,
            "verdunkelt"
        );
        assert_eq!(v["heller"].as_u64().unwrap(), heller as u64, "heller");
    }
    // muster: Dichte und Abstand gegen den Kern.
    let v = ctx
        .call("belag.muster", json!({ "art": "russ", "saat": 21 }))
        .unwrap();
    let grund = Abdruck::kanon(Art::Blut);
    let eigener = Abdruck {
        art: Art::Russ,
        saat: 21,
        ..grund
    };
    let karte = deckung_karte(&w, &eigener, 1).unwrap();
    assert_eq!(
        v["gewicht"].as_f64().unwrap(),
        gewicht(karte.as_slice()),
        "muster-Gewicht"
    );
    let eigene_treffende = treffende(karte.as_slice());
    assert_eq!(v["treffende"].as_u64().unwrap(), eigene_treffende as u64);
    let spray = deckung_karte(
        &w,
        &Abdruck {
            art: Art::Spray,
            saat: 21,
            ..grund
        },
        1,
    )
    .unwrap();
    assert_eq!(
        v["spray_treffende"].as_u64().unwrap(),
        treffende(&spray) as u64
    );
    assert_eq!(
        v["dichte"].as_f64().unwrap(),
        gewicht(karte.as_slice()) / eigene_treffende as f64,
        "dichte"
    );
    // alter: Frische und Gewichtsverfall.
    let v = ctx
        .call("belag.alter", json!({ "alter": 15.0, "lebensdauer": 60.0 }))
        .unwrap();
    let frisch = Abdruck {
        art: Art::Russ,
        ..Abdruck::kanon(Art::Russ)
    };
    let alt = Abdruck {
        alter: 15.0,
        ..frisch
    };
    assert_eq!(v["frisch"].as_f64().unwrap(), alt.frisch() as f64);
    assert_eq!(
        v["gewicht_alt"].as_f64().unwrap(),
        gewicht(&deckung_karte(&w, &alt, 1).unwrap())
    );
    assert_eq!(
        v["verschwunden"].as_bool().unwrap(),
        vergehen(&frisch, 15.0).is_none()
    );
    // heilen: Neuner-Ring, Kreis gegen Kern.
    for radius in [0u32, 9, 12] {
        let v = ctx
            .call("belag.heilen", json!({ "radius": radius }))
            .unwrap();
        let ring = grundring(Art::Blut);
        let (rest, weg) = heilen(&ring, 24, 16, radius);
        assert_eq!(
            v["entfernte"].as_u64().unwrap(),
            weg as u64,
            "entfernte r={radius}"
        );
        assert_eq!(v["ueberlebende"].as_u64().unwrap(), rest.len() as u64);
        let mut nach = 0.0f64;
        for d in &rest {
            nach += gewicht(&deckung_karte(&w, d, 1).unwrap());
        }
        assert_eq!(
            v["gewicht_nach"].as_f64().unwrap(),
            nach,
            "gewicht_nach r={radius}"
        );
    }
}

#[test]
fn treppe_trennt_redlich() {
    let ctx = welt("treppe");
    let d = ctx.call("belag.stufe", json!({})).unwrap();
    let b = ctx.call("belag.stufe", json!({ "browser": 1 })).unwrap();
    assert_eq!(d["muster_teilung"], 1);
    assert_eq!(b["muster_teilung"], 2);
    assert_eq!(d["max_pro_wand"], 64);
    assert_eq!(b["max_pro_wand"], 16);
    // Die Hundelter-Probe laeuft durch denselben Kernel — die Kappe
    // schneidet und meldet es offen.
    assert_eq!(d["gekappte_desktop"], 36);
    assert_eq!(b["gekappte_browser"], 84);
    assert!(d["geteilt"].as_bool().unwrap() && b["geteilt"].as_bool().unwrap());
    // Und der Kern sagt dasselbe: fuellen ueber hundert Wuerfen.
    let w = kanonwand();
    let grund = Abdruck::kanon(Art::Spray);
    let hundert: Vec<Abdruck> = (0..100)
        .map(|i| Abdruck {
            mittelpunkt: (4 + (i % 40) as u32, 4 + (i / 40) as u32),
            ..grund
        })
        .collect();
    let (bild, kap) = fuellen(&w, &hundert, 1.0, &stufe_fuer(true)).unwrap();
    assert_eq!(kap, 84);
    assert!(bild.albedo != w.albedo, "die Kappe frisst die ganze Liste");
}

#[test]
fn alle_sechs_tueren_antworten() {
    let ctx = welt("sechs");
    for tuer in [
        "belag.stufe",
        "belag.kanne",
        "belag.abdruck",
        "belag.muster",
        "belag.alter",
        "belag.heilen",
    ] {
        assert!(
            ctx.call(tuer, json!({})).is_ok(),
            "Tuer {tuer} antwortet nicht"
        );
    }
    // Hueter: Ausserhalb des Erlaubten weisen alle ab, nie Panik.
    assert!(ctx.call("belag.kanne", json!({ "rand": 0 })).is_err());
    assert!(ctx.call("belag.kanne", json!({ "art": "tinte" })).is_err());
    assert!(ctx.call("belag.abdruck", json!({ "staeke": 4.0 })).is_err());
    assert!(ctx
        .call("belag.alter", json!({ "lebensdauer": 0.0 }))
        .is_err());
    assert!(ctx.call("belag.heilen", json!({ "x": 48 })).is_err());
    // Zwilling ueber den Boot: zweimal derselbe Ruf, bitgleiches Wort.
    let a = ctx.call("belag.kanne", json!({ "saat": 42 })).unwrap();
    let b = ctx.call("belag.kanne", json!({ "saat": 42 })).unwrap();
    assert_eq!(a.to_string(), b.to_string(), "Zwillinge divergieren");
    let c = ctx.call("belag.abdruck", json!({ "art": "russ" })).unwrap();
    let d = ctx.call("belag.abdruck", json!({ "art": "russ" })).unwrap();
    assert_eq!(c["stempel"], d["stempel"]);
}

/// Kein Beweis, ein Messlauf: die Kost der Kanne auf einer Achtel-HD-
/// Mauer (320×180) — Gedruckt, nie asserted (Zeit ist auf CI launisch);
/// die GPU-Zeit je Pass bleibt M19-Punkt.
#[test]
#[ignore = "Messlauf — cargo test -- --ignored zeigt die Zahlen"]
fn messlauf_kostklasse() {
    use std::time::Instant;
    let breite = 320u32;
    let hohe = 180u32;
    let mut albedo = Vec::with_capacity((breite * hohe) as usize);
    let mut tiefe = Vec::with_capacity((breite * hohe) as usize);
    for y in 0..hohe {
        for x in 0..breite {
            let fugen = y % 8 < 1 || (x + if (y / 8) % 2 == 0 { 0 } else { 4 }) % 8 < 1;
            albedo.push(if fugen {
                [0.44, 0.41, 0.37]
            } else {
                [0.52, 0.29, 0.19]
            });
            tiefe.push(if fugen { 0.55 } else { 0.50 });
        }
    }
    let w = Wand {
        breite,
        hohe,
        albedo,
        tiefe,
    };
    let grund = Abdruck::kanon(Art::Blut);
    let decals: Vec<Abdruck> = (0..16)
        .map(|i| Abdruck {
            mittelpunkt: (20 + i * 18, 30 + (i % 4) * 30),
            ..grund
        })
        .collect();
    let stufe = stufe_fuer(false);
    let runden = 5;
    let t = Instant::now();
    for _ in 0..runden {
        let (b, kap) = fuellen(&w, &decals, 1.0, &stufe).unwrap();
        std::hint::black_box((b.albedo.len(), kap));
    }
    println!(
        "Fuellen 320x180 (16 Wuerfe je r=10): {:.2} ms",
        t.elapsed().as_secs_f64() * 1000.0 / runden as f64
    );
    let t = Instant::now();
    for _ in 0..runden {
        std::hint::black_box(deckung_karte(&w, &decals[0], 1).unwrap());
    }
    println!(
        "Deckungs-Karte 320x180 (ein Wurf r=10): {:.2} ms",
        t.elapsed().as_secs_f64() * 1000.0 / runden as f64
    );
}
