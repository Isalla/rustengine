//! Tore für M17 Kiste 3 (Blumenfeld-Kopplung): `re_editor::pollenflug`
//! sitzt als Konsument am M17-Feld. Vier Beweise, headless ohne
//! Adapter:
//! * **Stille hält bitfest** — kein Wind unter der Abhebe-Schwelle:
//!   zwanzig Takte bewegen kein Korn, kein Korn hebt ab — der Takt
//!   darf bei Nichtstun nichts anfassen.
//! * **Sturm hebt und trägt** — Wind über der Schwelle hebt alles in
//!   der ersten Runde, danach gleitet jede Bahn Takt für Takt um exakt
//!   `Wind·folge·dt`; nach der Schwebezeit sitzt alles wieder und die
//!   unter Wind stillgelegte Wiese friert auf der Stelle bitgenau ein.
//! * **Der Spieler scheucht auf und fort** — bei Wind, der nie heben
//!   könnte (Schwelle unerreichbar), hebt allein die Kreisnähe; ohne
//!   Wind fliegen die Körner senkrecht, landen am selben Platz und
//!   die Spur bleibt bitgleich zum Stand vor dem Spaziergeher.
//! * **Zwillinge bleiben bitgleich** — echte Szenenwind-Karte, Kamera-
//!   und Spielerspur über 120 Takte: Vollspur (Punkte + Luftzeiten)
//!   für Vollspur gleich, Aufscheuch-Zähler gleich.

use re_editor::pollenflug::{PollenCfg, Pollenflug};
use re_editor::wetter::Rahmen;
use re_editor::windfeld::{SzenenCfg, SzenenWind};
use re_fields::{Flow, StackCfg};

/// Gleichförmiger Probestrom — die eine Lese-Tür in ihrer reinsten Gestalt.
struct Gleich {
    wind: [f32; 2],
    wand: bool,
}

impl Flow for Gleich {
    fn flow(&self, _x: f32, _z: f32) -> [f32; 2] {
        self.wind
    }
    fn solid(&self, _x: f32, _z: f32) -> bool {
        self.wand
    }
}

fn wiese() -> PollenCfg {
    PollenCfg {
        count: 64,
        x0: 0.0,
        x1: 64.0,
        z0: 0.0,
        z1: 64.0,
        abheben: 2.0,
        schwebe: 5.0,
        folge: 1.0,
        radius: 8.0,
        seed: 7,
    }
}

#[test]
fn stille_haelt_jedes_korn() {
    let still = Gleich {
        wind: [0.0, 0.0],
        wand: false,
    };
    let mut bl = Pollenflug::neu(&wiese(), &still);
    let start: Vec<[f32; 2]> = bl.punkte().to_vec();
    assert_eq!(bl.punkte().len(), 64);
    for _ in 0..20 {
        bl.tick(&still, 1.0, None);
    }
    assert_eq!(bl.punkte(), &start[..], "die Stille scheuchte Körner fort");
    assert_eq!(bl.schwebend(), 0, "ohne Wind flog trotzdem etwas");
    assert_eq!(bl.aufgescheucht(), 0);
}

#[test]
fn sturm_hebt_und_traegt() {
    let sturm = Gleich {
        wind: [4.0, 0.0],
        wand: false,
    };
    let mut bl = Pollenflug::neu(&wiese(), &sturm);
    // Erste Runde: alle sitzen noch — der Sturm hebt alles ab.
    bl.tick(&sturm, 1.0, None);
    assert_eq!(bl.schwebend(), 64, "nicht alles war in der Luft");
    // Takte 2..6: je +4 m in x — Schritt für Schritt nachgerechnet.
    let stand = bl.punkte().to_vec();
    for _ in 0..5 {
        bl.tick(&sturm, 1.0, None);
    }
    for (i, (p, s)) in bl.punkte().iter().zip(&stand).enumerate() {
        let mut erwart = s[0];
        for _ in 0..5 {
            erwart += 4.0 * 1.0 * 1.0; // Wind·folge·dt, Takt für Takt
        }
        assert_eq!(p[0], erwart, "Korn {i} flog eine andere Bahn");
        assert_eq!(p[1], s[1], "Korn {i} driftete seitlich");
    }
    assert_eq!(bl.schwebend(), 0, "nach der Schwebezeit flog noch etwas");
    // Dauernder Sturm hebt wieder — unter der Schwelle muss die Wiese
    // dagegen bitgenau einfrieren (Fliegen bei Wind 0 bewegt nichts).
    bl.tick(&sturm, 1.0, None);
    assert_eq!(
        bl.schwebend(),
        64,
        "der Dauersturm ließ nicht wieder steigen"
    );
    let flaute = Gleich {
        wind: [1.0, 0.0],
        wand: false,
    };
    for _ in 0..6 {
        bl.tick(&flaute, 1.0, None); // die letzte Hebung schwebt aus
    }
    let fest = bl.punkte().to_vec();
    for _ in 0..10 {
        bl.tick(&flaute, 1.0, None);
    }
    assert_eq!(bl.schwebend(), 0);
    assert_eq!(
        bl.punkte(),
        &fest[..],
        "unter der Schwelle rollten Körner weiter"
    );
}

#[test]
fn spieler_scheucht_auf_und_fort() {
    let cfg = PollenCfg {
        abheben: 999.0, // unerreichbar: allein der Spieler darf heben
        ..wiese()
    };
    let still = Gleich {
        wind: [0.0, 0.0],
        wand: false,
    };
    let mut bl = Pollenflug::neu(&cfg, &still);
    let start: Vec<[f32; 2]> = bl.punkte().to_vec();
    bl.tick(&still, 1.0, Some([32.0, 32.0]));
    assert!(
        bl.aufgescheucht() > 0,
        "mitten durch die Wiese — kein Korn ließ sich heben"
    );
    assert!(bl.schwebend() > 0);
    // Ohne Wind fliegen sie senkrecht: Orte bleiben, bis die Zeit abläuft.
    for _ in 1..10 {
        bl.tick(&still, 1.0, Some([4096.0, 4096.0]));
    }
    assert_eq!(bl.schwebend(), 0, "die Schwebezeit verging nicht");
    assert_eq!(
        bl.punkte(),
        &start[..],
        "gehobene Körner wanderten ohne Wind"
    );
}

#[test]
fn waende_fangen_den_flug() {
    let cfg = PollenCfg {
        abheben: 0.0, // jede Bö hebt — hier zählt der Flug
        ..wiese()
    };
    // Ein Strom, der ab x = 40 m Feststoff meldet, fängt jede Bahn ein
    // — und weist als Grund schon die Wand zurück, die Streuung liegt
    // also von Anfang an frei.
    struct Wandstrom;
    impl Flow for Wandstrom {
        fn flow(&self, _x: f32, _z: f32) -> [f32; 2] {
            [8.0, 0.0]
        }
        fn solid(&self, x: f32, _z: f32) -> bool {
            x >= 40.0
        }
    }
    let wand = Wandstrom;
    let mut bl = Pollenflug::neu(&cfg, &wand);
    for _ in 0..30 {
        bl.tick(&wand, 1.0, None);
    }
    assert!(
        bl.punkte().iter().all(|p| p[0] < 40.0),
        "Körner steckten in der Wand"
    );
    // Und sie sitzen fest, obwohl die Bö weiter über der Schwelle steht —
    // die Landung war an der Wand, der Neubeginn hebt am letzten freien Platz.
    let fest: Vec<[f32; 2]> = bl.punkte().to_vec();
    let max_x = fest.iter().map(|p| p[0]).fold(0.0f32, f32::max);
    assert!(max_x > 20.0, "kein Korn kam weit genug: {max_x}");
    for _ in 0..4 {
        bl.tick(&wand, 1.0, None); // Heben, Wand sofort, wieder sitzen
    }
    assert!(
        bl.punkte().iter().zip(&fest).all(|(p, f)| p == f),
        "die Wand ließ Körner durch"
    );
}

#[test]
fn zwillinge_segeln_bitgleich() {
    fn stapel_cfg() -> StackCfg {
        StackCfg {
            levels: 2,
            w: 32,
            h: 32,
            base_cell: 4.0,
            dt: 1.0 / 15.0,
            wind: [0.0, 0.0],
            turbulence: 0.0,
            vorticity: 2.0,
            iters: 12,
            seed: 7,
        }
    }
    let rahmen = Rahmen {
        kanten: 16,
        laenge: 2048.0,
        samen: 0x5ea1,
        zug: -8.0,
        halbkugel: 1.0,
        welt: None,
    };
    let sc = SzenenCfg {
        stapel: stapel_cfg(),
        rahmen,
        zelle: None,
    };
    let (mut wa, mut wb) = (
        SzenenWind::new(sc.clone(), [32.0, 32.0], 0.0).expect("Wind a"),
        SzenenWind::new(sc, [32.0, 32.0], 0.0).expect("Wind b"),
    );
    let (mut pa, mut pb) = (
        Pollenflug::neu(&wiese(), wa.stack()),
        Pollenflug::neu(&wiese(), wb.stack()),
    );
    for takt in 0..120u64 {
        let zeit = takt as f64;
        let cam = [
            32.0 + (takt % 7) as f32 * 3.0,
            32.0 - (takt % 5) as f32 * 2.0,
        ];
        let spieler = [16.0 + (takt % 33) as f32, 16.0 + (takt % 29) as f32 * 1.5];
        wa.tick(cam, zeit).expect("Wind a");
        wb.tick(cam, zeit).expect("Wind b");
        pa.tick(wa.stack(), 1.0, Some(spieler));
        pb.tick(wb.stack(), 1.0, Some(spieler));
    }
    assert!(
        pa.aufgescheucht() > 0,
        "die Karte ließ kein einziges Korn steigen"
    );
    assert_eq!(pa.aufgescheucht(), pb.aufgescheucht());
    assert_eq!(pa.bytes(), pb.bytes(), "Zwillinge segelten auseinander");
}
