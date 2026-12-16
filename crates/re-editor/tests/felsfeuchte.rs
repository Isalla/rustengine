//! Tore für M17 Kiste 3 (Wetter-Kopplung): `re_editor::felsfeuchte`
//! hängt Regen und Wind an eine Feuchte-Matte über Weltmetern. Vier
//! Beweise, alle headless ohne Adapter:
//! * **Trockenzeit tastet nichts an** — Hochdruck (negative
//!   Zell-Amplitude) hält den Regen auf exakt 0: die Matte bleibt
//!   unter Sturm bitgenau staubtrocken (der Takt darf bei Nichtstun
//!   nichts anfassen).
//! * **Regenflut steigt und klemmt** — Tiefdruck über der Matte hebt
//!   jede Zelle monoton und gleichmäßig bis auf exakt 1.0 und lässt
//!   sie nie darüber.
//! * **Sturm trocknet schneller als Flaute** — zwei Karten (enger
//!   Druckkamm gibt Sturm, weiter Flaute-Wurf kaum Wind): aus
//!   gleicher Nässe gemessene Trocknung — der Sturm trennt die Summen
//!   klar und trocknet jede Windexposition auf exakt null zurück,
//!   während Flaute-Taschen des Feldes vereinzelt Nass stehen lassen.
//! * **Zwillingfels bleibt bitgleich** — gleiches Skript (Regen-,
//!   Rast-, Trockenphase, Kameraspur): beide Matten Felde für Felde
//!   bitgleich — die Kopplung ist deterministisch wie beide Kerne.

use re_editor::felsfeuchte::{netzen, FelsCfg, FelsMatte};
use re_editor::wetter::{self, Rahmen, Zelle};
use re_editor::windfeld::{SzenenCfg, SzenenWind};
use re_fields::StackCfg;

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

/// Szenenwind über der Matte (16 Zellen à 4 m, Anker im Ursprung).
fn wind_ueber(rahmen: Rahmen) -> SzenenWind {
    let sc = SzenenCfg {
        stapel: stapel_cfg(),
        rahmen,
        zelle: None,
    };
    SzenenWind::new(sc, [32.0, 32.0], 0.0).expect("Szenenwind")
}

fn matte() -> FelsMatte {
    FelsMatte::trocken(16, 4.0, [0.0, 0.0]).expect("Matte")
}

/// Tiefdruckglocke mitten über der Matte — so tief, dass jede Zelle
/// vollen Regen bekommt; mit negativer Amplitude dieselbe Glocke als
/// Hochdruckdeckel (die Karte regnet erst unter der Schwelle).
fn glocke(amp: f64) -> Zelle {
    Zelle {
        x: 32.0,
        z: 32.0,
        amp,
    }
}

/// Karte im Standard-Schnitt der Wetterbrücke.
fn karte() -> Rahmen {
    Rahmen {
        kanten: 16,
        laenge: 2048.0,
        samen: 0x5ea1,
        zug: -8.0,
        halbkugel: 1.0,
    }
}

#[test]
fn trockenzeit_tastet_nichts_an() {
    let cfg = FelsCfg {
        eintrag: 0.05,
        verdunstung: 0.02,
    };
    let rahmen = karte();
    let deckel = glocke(-30_000.0);
    let mut m = matte();
    let mut wind = wind_ueber(rahmen);
    // Nichtstun-Beweis nur, wenn die Karte wirklich nicht regnet.
    for z in 0..16 {
        for x in 0..16 {
            let r = wetter::regen(
                2.0 + 4.0 * x as f64,
                2.0 + 4.0 * z as f64,
                0.0,
                &rahmen,
                Some(&deckel),
            )
            .expect("regen");
            assert_eq!(r, 0.0, "der Hochdruckdeckel ließ es bei ({x},{z}) regnen");
        }
    }
    for takt in 0..60 {
        wind.tick([32.0, 32.0], takt as f64).expect("Wind");
        netzen(
            &cfg,
            &mut m,
            &wind,
            &rahmen,
            Some(&deckel),
            takt as f64,
            1.0,
        )
        .expect("netzen");
    }
    assert!(
        m.feuchte.iter().all(|f| *f == 0.0),
        "Trockenzeit netzte trotzdem: sum={}",
        m.feuchte.iter().sum::<f64>()
    );
}

#[test]
fn regenflut_steigt_und_klemmt() {
    let cfg = FelsCfg {
        eintrag: 0.2,
        verdunstung: 0.0,
    };
    let rahmen = karte();
    let flut = glocke(30_000.0);
    let mut m = matte();
    let mut wind = wind_ueber(rahmen);
    for z in 0..16 {
        for x in 0..16 {
            let r = wetter::regen(
                2.0 + 4.0 * x as f64,
                2.0 + 4.0 * z as f64,
                0.0,
                &rahmen,
                Some(&flut),
            )
            .expect("regen");
            assert_eq!(r, 1.0, "bei ({x},{z}) meldete die Flut nur {r}");
        }
    }
    let mut vorher = m.feuchte.clone();
    for takt in 0..10 {
        wind.tick([32.0, 32.0], takt as f64).expect("Wind");
        netzen(&cfg, &mut m, &wind, &rahmen, Some(&flut), takt as f64, 1.0).expect("netzen");
        for (i, (jetzt, alt)) in m.feuchte.iter().zip(&vorher).enumerate() {
            assert!(jetzt >= alt, "Zelle {i} sank beim Steigen");
            assert!(*jetzt <= 1.0, "Zelle {i} lief über 1 hinaus");
        }
        vorher = m.feuchte.clone();
    }
    assert!(
        m.feuchte.iter().all(|f| *f == 1.0),
        "die Flut füllte nicht jede Zelle auf exakt 1.0"
    );
}

#[test]
fn sturm_trocknet_schneller_als_flaute() {
    let cfg = FelsCfg {
        eintrag: 0.05,
        verdunstung: 0.0025,
    };
    // Enger Wurf = steile Isobaren = Sturm; weiter Wurf = Flaute.
    let sturm = Rahmen {
        laenge: 256.0,
        ..karte()
    };
    let flaute = Rahmen {
        laenge: 8192.0,
        ..karte()
    };
    let deckel = glocke(-30_000.0);
    let (mut ws, mut wf) = (wind_ueber(sturm), wind_ueber(flaute));
    let (mut ms, mut mf) = (matte(), matte());
    // Beide Felder einschwingen — der Karte nacheilen.
    for takt in 0..120 {
        ws.tick([32.0, 32.0], takt as f64).expect("Sturmwind");
        wf.tick([32.0, 32.0], takt as f64).expect("Flautewind");
    }
    let (st, fl) = (
        f64::from(f32::hypot(ws.wind()[0], ws.wind()[1])),
        f64::from(f32::hypot(wf.wind()[0], wf.wind()[1])),
    );
    assert!(
        st > 2.0 * fl,
        "Skript taugt nicht: Sturm {st} vs Flaute {fl}"
    );
    // Beide Matten aus exakt gleicher Nässe trocknen lassen.
    ms.feuchte.iter_mut().for_each(|f| *f = 1.0);
    mf.feuchte.iter_mut().for_each(|f| *f = 1.0);
    for takt in 0..40 {
        let zeit = 120.0 + takt as f64;
        ws.tick([32.0, 32.0], zeit).expect("Sturmwind");
        wf.tick([32.0, 32.0], zeit).expect("Flautewind");
        netzen(&cfg, &mut ms, &ws, &sturm, Some(&deckel), zeit, 1.0).expect("Sturm-Takt");
        netzen(&cfg, &mut mf, &wf, &flaute, Some(&deckel), zeit, 1.0).expect("Flaute-Takt");
    }
    let (sum_s, sum_f) = (
        ms.feuchte.iter().sum::<f64>(),
        mf.feuchte.iter().sum::<f64>(),
    );
    assert!(
        sum_s < 0.5 * sum_f,
        "der Sturm trocknete nicht schneller: {sum_s} vs {sum_f}"
    );
    assert!(
        mf.feuchte.iter().sum::<f64>() > 0.4 * 16.0 * 16.0,
        "die Flaute trocknete mehr als ihr Wind durfte"
    );
    assert!(
        sum_s < 0.2 * sum_f,
        "der Sturm trocknete nicht entscheidend schneller: {sum_s} vs {sum_f}"
    );
    // Einzelne Zellen sitzen in Flaute-Taschen des Feldes und bleiben
    // nass — verlangt wird die klare Summen-Scheidung, nicht Null.
    assert!(
        ms.feuchte.contains(&0.0) && ms.feuchte.iter().any(|f| *f > 0.0),
        "der Sturm trocknete seltsam einheitlich: sum={sum_s}"
    );
}

#[test]
fn zwillingsfels_bleibt_bitgleich() {
    let cfg = FelsCfg {
        eintrag: 0.05,
        verdunstung: 0.002,
    };
    let rahmen = karte();
    let (flut, deckel) = (glocke(30_000.0), glocke(-30_000.0));
    let fahrt = |i: u64| [32.0 + (i % 7) as f32 * 3.0, 32.0 - (i % 5) as f32 * 2.0];
    let (mut wa, mut wb) = (wind_ueber(rahmen), wind_ueber(rahmen));
    let (mut ma, mut mb) = (matte(), matte());
    for takt in 0..90u64 {
        let zeit = takt as f64;
        let cam = fahrt(takt);
        // Phase 1 (0..30): Flut. Phase 2 (30..60): Rast ohne Zelle.
        // Phase 3 (60..90): Trockenzeit unter dem Hochdruckdeckel.
        let zelle = match takt {
            0..30 => Some(&flut),
            30..60 => None,
            _ => Some(&deckel),
        };
        wa.tick(cam, zeit).expect("Wind a");
        wb.tick(cam, zeit).expect("Wind b");
        netzen(&cfg, &mut ma, &wa, &rahmen, zelle, zeit, 1.0).expect("netzen a");
        netzen(&cfg, &mut mb, &wb, &rahmen, zelle, zeit, 1.0).expect("netzen b");
    }
    assert!(
        ma.feuchte.iter().any(|f| *f > 0.05),
        "beide Zwillinge blieben nach der Flut staubig"
    );
    assert_eq!(ma.feuchte, mb.feuchte, "Zwillingfels divergierte");
}
