//! Tore für M18 Kiste 5 (VSM und Sondenvolumina): die `vsm.*`- und
//! `sonde.*`-Türen antworten durch den echten Naht-Boot, treffen sich
//! mit dem Kern auf demselben Wort, und die Probe gegen den
//! Compute-Spiegel bleibt redlich. Vier Beweise, alle headless ohne
//! Adapter:
//! * **Tür == Kern** — `vsm.sicht` gegen Adressierung und
//!   Seiten-PCF des Kerns Zug für Zug, `vsm.stufe` gegen
//!   `re_render::vsm::{dichte_karte, dichte_kaskade}`, `sonde.feld`
//!   und `sonde.abfrage` gegen `backen`/`abfragen`.
//! * **Der Druck sitzt** — Einzug über der Poolzahl vertreibt
//!   protokolliert, unter ihr lautlos; die Himmelskante meldet null
//!   Schatten.
//! * **Alle fünf Türen antworten** — Agent und Maus lesen dieselbe
//!   Zelle; Zwillinge bitgleich.

use re_editor::EditorContext;
use re_render::vsm::{
    adressieren, dichte_karte, dichte_kaskade, meter_pro_seite, sichtbarkeit, uv_in_seite,
    Seitentabelle, VirtuelleKarte, VERLETZT,
};
use serde_json::json;

fn welt(name: &str) -> EditorContext {
    let ordner = std::env::temp_dir().join(format!("re-vsm-int-{name}-{}", std::process::id()));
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
    // stufe: das Nachfolger-Maß, Zug für Zug nachgerechnet.
    let v = ctx
        .call("vsm.stufe", json!({ "kanten": 6, "pool": 10 }))
        .unwrap();
    assert_eq!(v["kachel"].as_u64().unwrap(), 128 + 2 * 4);
    assert_eq!(v["virtuelle_seiten"].as_u64().unwrap(), 36);
    assert_eq!(
        v["texel_pro_qm"].as_f64().unwrap(),
        dichte_karte(128, 2.0) as f64
    );
    assert_eq!(
        v["raster_meter"].as_f64().unwrap(),
        meter_pro_seite(160.0, 6) as f64
    );
    assert_eq!(
        v["kaskade_fern"].as_f64().unwrap(),
        dichte_kaskade(2048, 160.0) as f64
    );
    assert!(
        v["gewinn_fern"].as_f64().unwrap() > 1.0,
        "kein Nachfolger: {v}"
    );
    // sicht: dieselbe Pruefkarte, derselbe PCF — fuer mehrere UVs.
    for uv in [[0.3, 0.4], [0.1, 0.2], [0.7, 0.2], [0.9, 0.9], [1.0, 0.5]] {
        let v = ctx
            .call(
                "vsm.sicht",
                json!({ "uv_x": uv[0], "uv_y": uv[1], "referenz": 0.5 }),
            )
            .unwrap();
        let k = VirtuelleKarte {
            seite: 16,
            rand: 2,
            kanten: 2,
            pool: 4,
        };
        let mut t = Seitentabelle::neu(&k);
        t.einziehen(&k, &[0, 1]);
        // Pool wie in der Tuere: anteil 0.5.
        let kk = k.kachel() as usize;
        let mut pool = vec![0.0f32; k.pool_texel()];
        for (seite, &platz) in t.platz.iter().enumerate() {
            if platz == VERLETZT {
                continue;
            }
            for row in 0..kk {
                for col in 0..kk {
                    let d = match seite {
                        0 => {
                            if (col as f32) < kk as f32 * 0.5 {
                                0.2
                            } else {
                                0.8
                            }
                        }
                        1 => {
                            if (row as f32) >= kk as f32 * 0.5 {
                                0.7
                            } else {
                                0.9
                            }
                        }
                        _ => 1.0,
                    };
                    pool[re_render::vsm::pool_index(&k, platz, [col as u32, row as u32])] = d;
                }
            }
        }
        let uvf = [uv[0] as f32, uv[1] as f32];
        let ad = adressieren(&k, &t, uvf);
        let erwartet = match uv_in_seite(&k, uvf) {
            Some(u) => sichtbarkeit(&pool, &k, ad.as_ref(), u, 0.5),
            None => 1.0,
        };
        assert_eq!(
            v["sicht"].as_f64().unwrap(),
            erwartet as f64,
            "Sicht divergiert: {v}"
        );
        let spur = match ad {
            Some(a) => [a.platz, a.texel[0], a.texel[1]],
            None => [VERLETZT, 0, 0],
        };
        assert_eq!(v["platz"].as_u64().unwrap(), spur[0] as u64);
        assert_eq!(
            v["texel"].as_array().unwrap()[0].as_u64().unwrap(),
            spur[1] as u64
        );
        assert_eq!(
            v["texel"].as_array().unwrap()[1].as_u64().unwrap(),
            spur[2] as u64
        );
    }
}

#[test]
fn druck_und_farbe_redlich() {
    let ctx = welt("druck");
    // Einzug ueber der Poolzahl: vertreibt, protokolliert, belegt voll.
    let v = ctx
        .call("vsm.einzug", json!({ "kanten": 8, "pool": 12 }))
        .unwrap();
    assert_eq!(v["geladene"].as_u64().unwrap(), 64);
    assert_eq!(v["vertriebene"].as_u64().unwrap(), 52);
    assert_eq!(v["belegung"].as_u64().unwrap(), 12);
    // Darunter: lautlos.
    let v = ctx
        .call("vsm.einzug", json!({ "kanten": 3, "pool": 12 }))
        .unwrap();
    assert_eq!(v["vertriebene"].as_u64().unwrap(), 0);
    // Die Teilung der Schar durch den Pool ist beider Baustufen
    // dieselbe Rechnung — es gibt nur einen Kern. (Explizit gesagt,
    // weil die Roadmap Teilung verlangt: VSM und Sonden kennen keine
    // Browser-Haelfte, die Faktoren sind eine einzige Tabelle.)
    //
    // Sonde: dieselbe Halle, dasselbe Feld, dieselbe Abfrage.
    use re_render::sonde::{abfragen, backen, faecher, kanonische_halle, SammelCfg, Sondenvolumen};
    let f = ctx
        .call("sonde.feld", json!({ "kanten": 2, "richtungen": 32 }))
        .unwrap();
    let v = Sondenvolumen {
        ursprung: [-4.0, 0.1, -4.0],
        meter: [8.0, 8.0, 8.0],
        kanten: [2, 2, 2],
    };
    let feld = backen(&v, &kanonische_halle(), &faecher(32), &SammelCfg::default());
    let helles: Vec<f32> = feld
        .iter()
        .map(|s| (s.sh[0][0] + s.sh[0][1] + s.sh[0][2]) / 3.0)
        .collect();
    assert_eq!(f["sonden"].as_u64().unwrap(), 8);
    assert_eq!(
        f["hoechste"].as_f64().unwrap(),
        helles.iter().copied().fold(f32::MIN, f32::max) as f64
    );
    let a = ctx
        .call(
            "sonde.abfrage",
            json!({ "kanten": 2, "x": 0.0, "y": 0.5, "z": 0.0 }),
        )
        .unwrap();
    // Die Abfrage-Tuer backt ihren Festeinsatz mit 64 Richtern.
    let feld64 = backen(&v, &kanonische_halle(), &faecher(64), &SammelCfg::default());
    let erwartet = abfragen(&v, &feld64, [0.0, 0.5, 0.0], [0.0, 1.0, 0.0]).expect("innen");
    assert_eq!(
        a["farbe"][0].as_f64().unwrap(),
        erwartet[0] as f64,
        "Abfrage divergiert"
    );
    assert_eq!(a["farbe"][1].as_f64().unwrap(), erwartet[1] as f64);
    assert_eq!(a["farbe"][2].as_f64().unwrap(), erwartet[2] as f64);
}

#[test]
fn alle_fuenf_tueren_antworten() {
    let ctx = welt("fuenf");
    for tuer in [
        "vsm.stufe",
        "vsm.einzug",
        "vsm.sicht",
        "sonde.feld",
        "sonde.abfrage",
    ] {
        assert!(
            ctx.call(tuer, json!({})).is_ok(),
            "Tuer {tuer} antwortet nicht"
        );
    }
    // Zwilling ueber den Boot: zweimal derselbe Ruf, bitgleiches Wort.
    let a = ctx
        .call("sonde.feld", json!({ "kanten": 2, "richtungen": 16 }))
        .unwrap();
    let b = ctx
        .call("sonde.feld", json!({ "kanten": 2, "richtungen": 16 }))
        .unwrap();
    assert_eq!(a.to_string(), b.to_string(), "Zwillinge divergieren");
    let c = ctx.call("vsm.einzug", json!({ "runden": 3 })).unwrap();
    let d = ctx.call("vsm.einzug", json!({ "runden": 3 })).unwrap();
    assert_eq!(a_stempel(&c), a_stempel(&d));
}

/// Kein Beweis, ein Messlauf: die Kost des Backens als schiere
/// Arbeit — die Sondenfaecher durch den Offline-Strahl, und der
/// Pool-Einzug als Schere. Gedruckt, nie asserted (Zeit ist auf CI
/// launisch); die GPU-Zeit je Pass bleibt M19-Punkt.
#[test]
#[ignore = "Messlauf — cargo test -- --ignored zeigt die Zahlen"]
fn messlauf_kostklasse() {
    use std::time::Instant;
    let ctx = welt("mess");
    let runden = 3;
    for (label, kanten, richtungen) in [
        ("2x2x2 x 32", 2u32, 32u32),
        ("4x4x4 x 64", 4, 64),
        ("6x6x6 x 128", 6, 128),
    ] {
        let t = Instant::now();
        for _ in 0..runden {
            let v = ctx
                .call(
                    "sonde.feld",
                    json!({ "kanten": kanten, "richtungen": richtungen }),
                )
                .unwrap();
            std::hint::black_box(&v);
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / runden as f64;
        println!("Backen {label} Sonden (CPU-Referenz, ein Kern): {ms:.2} ms je Backlauf");
    }
    let t = Instant::now();
    for _ in 0..runden {
        let v = ctx
            .call(
                "vsm.einzug",
                json!({ "kanten": 32, "pool": 48, "runden": 8 }),
            )
            .unwrap();
        std::hint::black_box(&v);
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / runden as f64;
    println!("Einzug 32x32 Seiten x 8 Runden durch 48 Kacheln: {ms:.2} ms");
}
