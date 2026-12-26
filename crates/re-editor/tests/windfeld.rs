//! Tore für M17 Kasten 1 (lebender Konsument): der Szenen-Stapel
//! `re_editor::windfeld::SzenenWind` hängt an der Wetterkarte aus
//! M14 Kiste 5d und führt einen Clipmap-Stapel über die Wetter-Tür.
//! Vier Beweise, alle headless ohne Adapter:
//! * **Relaxation ohne Drall** — eingefrorene Uhr (Zielwind
//!   konstant), Wirbelstärke aus: nach 600 Takten sitzt das Feld
//!   punktgenau auf dem Kartenwind (5 %).
//! * **Kameraspur** — Fußpfad über 512 m bei laufender Uhr (ohne
//!   Drall): Ebenen bauen um, und an der neuen Stelle folgt das
//!   Feld erneut punktgenau der Synoptik.
//! * **Drall-Anker** — bei vollem Drall blühen Wirbel aus dem
//!   Numerik-Rauschen auf (Einschnürungs-Doktrin: die Strömung
//!   wird mit Turbulenz gefüttert) — aber der Flächenmittel
//!   ankert auf dem Kartenwind (5 %), durch die ganze Blüte hindurch.
//! * **Zwillingslauf** — gleiches Skript (uhrlaufend, voller Drall),
//!   bitgleiche Vollspur: die stürmische Kopplung ist deterministisch.
//!
//! Warum die Aufteilung: die Karte driftet mit 8 m/s über eine
//! feine 128-m-Oktave, und die Wirbelstärke-Einschnürung amplifiziert
//! das Advektions-Rauschen — in suchenden Läufen misst man
//! punktuell ±2 m/s um den Zielwert und nach stürmischen Pur-Läufen
//! rectifiziert sich ein Kasten-Wirbel, dessen Schichtung den
//! Fenster-Mittel um ~1,8 m/s verziehen kann. Punktgleichheit mit
//! Drall zu verlangen wäre eine falsche Physik-Erwartung; ohne
//! Drall konvergiert dasselbe Skript in ~150 Takten auf 1e-4.

use re_editor::wetter::Rahmen;
use re_editor::windfeld::{SzenenCfg, SzenenWind};
use re_fields::StackCfg;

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

/// Flächenmittel der Ebene 0 (XZ).
fn mittel_ebene0(sw: &SzenenWind) -> [f32; 2] {
    let f = sw.stack().level(0);
    let (w, h) = f.dims();
    let mut s = [0.0f32; 2];
    for y in 0..h {
        for x in 0..w {
            let v = f.cell_vel(x, y);
            s[0] += v[0];
            s[1] += v[1];
        }
    }
    [s[0] / (w * h) as f32, s[1] / (w * h) as f32]
}

/// Größte punktweise Abweichung vom Flächenmittel (Blüten-Maß).
fn streuung_ebene0(sw: &SzenenWind) -> f32 {
    let f = sw.stack().level(0);
    let (w, h) = f.dims();
    let m = mittel_ebene0(sw);
    let mut d = 0.0f32;
    for y in 0..h {
        for x in 0..w {
            let v = f.cell_vel(x, y);
            d = d.max(((v[0] - m[0]).powi(2) + (v[1] - m[1]).powi(2)).sqrt());
        }
    }
    d
}

/// Vergleich eines Zeigers gegen den letzten Kartenwind mit Duld
/// (Relativfehler, Sockel bei Windstille).
fn dulde(sw: &SzenenWind, msg: &str, gemessen: [f32; 2], rel: f32) {
    let w = sw.wind();
    let betrag = (w[0] * w[0] + w[1] * w[1]).sqrt();
    let d = ((gemessen[0] - w[0]).powi(2) + (gemessen[1] - w[1]).powi(2)).sqrt();
    let duldet = (rel * betrag).max(0.1);
    assert!(
        d < duldet,
        "{msg}: wind {w:?} gemessen {gemessen:?} d {d:.3} duldet {duldet:.3}"
    );
}

/// Relaxation ohne Drall: eingefrorene Uhr, stehende Kamera,
/// Wirbelstärke aus. Ein gleichförmiger Zielwind ist der Attraktor
/// der Relaxation (10 % je Takt). Tor: 10 % nach 150, 5 % nach 600
/// Takten — an der Kamerastelle.
#[test]
fn ohne_drall_sitzt_die_synoptik() {
    let cam = [250.0f32, -120.0];
    let cfg = SzenenCfg {
        stapel: StackCfg {
            vorticity: 0.0,
            ..stapel_cfg()
        },
        rahmen: rahmen(),
        zelle: None,
    };
    let mut sw = SzenenWind::new(cfg, cam, 3600.0).expect("Kartenwind");
    for t in 1..600u64 {
        sw.tick(cam, 3600.0).expect("Takt");
        if t == 150 {
            let s = sw.stack().sample(cam[0], cam[1]);
            dulde(&sw, "nach 150 Takten", s, 0.10);
        }
    }
    let s = sw.stack().sample(cam[0], cam[1]);
    dulde(&sw, "nach 600 Takten", s, 0.05);
}

/// Kameraspur (ohne Drall, damit die Relaxation ungestört misst):
/// 64 Schritte à 8 m in +x bei laufender Uhr — weit über die
/// 128 m-Ebene 0, also Umbauten programm. Dann friert die Uhr, und
/// nach 600 Ruhe Takten sitzt das Feld an der neuen Kamerastelle
/// wieder auf dem dortigen Kartenwind (5 %).
#[test]
fn kameraspur_baut_um_und_folgt() {
    let cfg = SzenenCfg {
        stapel: StackCfg {
            vorticity: 0.0,
            ..stapel_cfg()
        },
        rahmen: rahmen(),
        zelle: None,
    };
    let mut sw = SzenenWind::new(cfg, [0.0, 0.0], 0.0).expect("Kartenwind");
    let mut umbauten = 0;
    for i in 1..=64u64 {
        let x = i as f32 * 8.0;
        umbauten += sw.tick([x, 0.0], i as f64 / 15.0).expect("Takt");
    }
    assert!(umbauten > 0, "Kameraspur baute keine Ebene um");
    assert!(sw.stack().rebuilt() >= umbauten);
    let cam = [512.0f32, 0.0];
    for _ in 0..600u64 {
        sw.tick(cam, 100.0).expect("Takt");
    }
    let s = sw.stack().sample(cam[0], cam[1]);
    dulde(&sw, "nach der Pur", s, 0.05);
}

/// Drall-Anker: sauberer Start, eingefrorene Uhr, voller Drall.
/// Zwei Aussagen, eine Messung: (1) der Flächenmittel ankert über
/// die ganzen 600 Takte auf dem Kartenwind (5 %) — Forcing und
/// Randheftung halten ihn dort, was die Einschnürung auch dreht;
/// (2) die punktweite Streuung um den Mittel blüht von ~0 auf > 1
/// m/s auf — die Doktrin, die die Strömung mit Turbulenz füttert,
/// ist wirksam und darf nicht versehentlich verpuffen.
#[test]
fn drall_naehrt_wirbel_der_mittel_ankert() {
    let cam = [512.0f32, 0.0];
    let cfg = SzenenCfg {
        stapel: stapel_cfg(),
        rahmen: rahmen(),
        zelle: None,
    };
    let mut sw = SzenenWind::new(cfg, cam, 100.0).expect("Kartenwind");
    for t in 0..600u64 {
        sw.tick(cam, 100.0).expect("Takt");
        if t % 50 == 49 {
            let m = mittel_ebene0(&sw);
            dulde(&sw, &format!("Anker bei Takt {t}"), m, 0.05);
        }
    }
    let s = streuung_ebene0(&sw);
    assert!(
        s > 1.0,
        "Wirbelblüte verpufft: Streuung nach 600 Takten nur {s:.3} m/s"
    );
}

/// Determinismus über die Kopplung: zwei Szenen-Winde durchlaufen
/// dasselbe Skript mit laufender Uhr (driftende Karte, Wirbel,
/// Umbauten), ihre Vollspuren sind bitgleich — derselbe Maßstab wie
/// bei allen Stempelläufen.
#[test]
fn zwillingslauf_bitgenau() {
    let cfg = SzenenCfg {
        stapel: stapel_cfg(),
        rahmen: rahmen(),
        zelle: None,
    };
    let mut a = SzenenWind::new(cfg.clone(), [10.0, 20.0], 100.0).expect("Kartenwind a");
    let mut b = SzenenWind::new(cfg, [10.0, 20.0], 100.0).expect("Kartenwind b");
    for t in 0..150u64 {
        let zeit = 100.0 + t as f64 / 15.0;
        let cam = [10.0 + t as f32 * 1.5, 20.0 - t as f32 * 0.5];
        a.tick(cam, zeit).expect("Takt a");
        b.tick(cam, zeit).expect("Takt b");
    }
    assert_eq!(a.stack().trace_bytes(), b.stack().trace_bytes());
}
