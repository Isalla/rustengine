//! Tore für M18 Kiste 1 (die Weltuhr): die Uhr speist die M14-Wetter-
//! kiste durch ein ganzes Jahr, und die Tür spricht mit dem Kern auf
//! dasselbe Bit. Drei Beweise, alle headless ohne Adapter:
//! * **Das Jahr geht durch** — die Wettertür nimmt jede Stunde eines
//!   vollen Uhrjahres (0..=360 Tage), meldet endlichen Druck in jedem
//!   Fall; 367 Tage lehnt sie ehrlich ab (die Kappe hob auf das
//!   Schaltjahr).
//! * **Die Karte driftet, sie springt nicht** — Sekunde für Sekunde
//!   durch eine Stunde: der Druckabfall zwischen zwei Nachbarn bleibt
//!   unter einer festgenagelten Schwelle (Toleranz aus dem ersten
//!   ehrlichen Lauf, 2026-12-17, x86_64).
//! * **Tür == Kern über die Uhrzeit** — die Tür rechnet in Tagen, der
//!   Kern in Sekunden; an drei Proben des Jahres treffen sie sich auf
//!   dasselbe Wort (`to_bits`).

use re_editor::weltuhr::{weltzeit, Satz};
use re_editor::wetter::{druck, Rahmen, TAGE_SEK};
use serde_json::json;

fn welt(name: &str) -> re_editor::EditorContext {
    let ordner = std::env::temp_dir().join(format!("re-weltuhr-int-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ordner);
    std::fs::create_dir_all(&ordner).unwrap();
    re_editor::EditorContext::new_gebootet_mit_workspace(
        glam::Vec3::ZERO,
        re_editor::settings::EngineBoot::default(),
        None,
        std::sync::Arc::new(re_editor::workspace::Workspace::new(&ordner)),
    )
}

fn karte(zeit_tage: f64) -> serde_json::Value {
    json!({ "kanten": 16, "laenge": 2048.0, "samen": "5ea1", "zug": -8.0,
            "halbkugel": 1.0, "zeit": zeit_tage, "x": 250.0, "z": -600.0 })
}

fn rahmen() -> Rahmen {
    Rahmen {
        kanten: 16,
        laenge: 2048.0,
        samen: 0x5ea1,
        zug: -8.0,
        halbkugel: 1.0,
        welt: None,
    }
}

#[test]
fn uhr_speist_die_karte_durchs_ganze_jahr() {
    let ctx = welt("m18-jahr");
    let s = Satz {
        start_s: 0.0,
        ..Satz::default()
    };
    let jahre_s = s.tag_s * s.jahres_tage;
    // Stunde für Stunde durchs Jahr: die Uhr speist, die Karte antwortet
    // überall mit endellem Druck im plausiblemen Rahmen.
    let mut zeit = 0.0;
    let mut stunden = 0;
    while zeit <= jahre_s + 0.5 {
        let z = weltzeit(zeit, &s).expect("Uhrzeit im Jahr");
        let v = ctx
            .call("meer.wetterkarte", karte(z / TAGE_SEK))
            .expect("das Uhrjahr muss die Karte speisen");
        let d = v["druck"].as_f64().unwrap();
        assert!(
            d.is_finite() && (90_000.0..=110_000.0).contains(&d),
            "Druck {d}"
        );
        zeit += 3600.0;
        stunden += 1;
    }
    assert_eq!(stunden, 8641, "360 Tage stundenweise plus Endstunde");
    // Und die Kappe sitzt: Tag 366 geht noch, 367 nicht mehr.
    assert!(ctx.call("meer.wetterkarte", karte(366.0)).is_ok());
    assert!(ctx.call("meer.wetterkarte", karte(367.0)).is_err());
}

#[test]
fn karte_driftet_ohn_zu_springen() {
    let ctx = welt("m18-trost");
    let s = Satz {
        start_s: 0.0,
        ..Satz::default()
    };
    // Sekunde für Sekunde durch eine Stunde: bei −8 m/s Drift wandert
    // die Karte 8 m je Schritt — der Nachbarabstand des Druckfeldes
    // darf keinen Sprung zeigen (Nahtlosigkeit der Zeit-Achse).
    let mut letzter: Option<f64> = None;
    let mut sprung_max = 0.0f64;
    for schritt in 0..3600 {
        let z = weltzeit(schritt as f64, &s).unwrap();
        let v = ctx.call("meer.wetterkarte", karte(z / TAGE_SEK)).unwrap();
        let d = v["druck"].as_f64().unwrap();
        if let Some(l) = letzter {
            sprung_max = sprung_max.max((d - l).abs());
        }
        letzter = Some(d);
    }
    // Festgenagelt aus dem ersten ehrlichen Lauf (2026-12-17, x86_64):
    // der groesste Nachbar-Schritt (8 m Drift je Sekunde) mass
    // 104.85 Pa — das Feld laeuft, es springt nicht. Schwelle mit Luft.
    assert!(
        sprung_max < 150.0,
        "Druck sprang {sprung_max} Pa zwischen Nachbarsekunden"
    );
}

#[test]
fn tuer_und_kern_treffen_die_uhrzeit() {
    let ctx = welt("m18-paritaet");
    let r = rahmen();
    // Die Tuer rechnet Tage mal TAGE_SEK zu Sekunden — dieselbe
    // Umrechnung, auf dasselbe Wort, nicht ueber eine Rundreise.
    for tage in [0.0, 142.5, 360.0] {
        let zeit_s = tage * TAGE_SEK;
        let kern = druck(250.0, -600.0, zeit_s, &r).unwrap();
        let tuer = ctx.call("meer.wetterkarte", karte(tage)).unwrap();
        assert_eq!(
            tuer["druck"].as_f64().unwrap().to_bits(),
            kern.to_bits(),
            "Probe bei {tage} Tagen"
        );
    }
}
