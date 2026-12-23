//! Tore für M17 Kiste 3 (Wasser-Kopplung): `re_editor::duenst` hängt
//! das lebende Windfeld an die M14-Flachwasserkarte. Vier Beweise,
//! alle headless ohne Adapter:
//! * **Ohne Kraft kein Touch** — Einsatzschwelle unerreichbar hoch,
//!   Traganteil so klein, dass keine Zelle je verrückt wird: der
//!   gekoppelte Lauf bleibt bitgleich zum reinen Flachwasser-Löser,
//!   mitten im Branden (der Takt darf bei Nichtstun nichts anfassen).
//! * **Sturm-Weißkappen** — Wind über dem Einsatz schlägt Schaum auf
//!   die hohe See, wo der Brecher nie hinreicht; Land bleibt
//!   trockenen Hauptes und nichts läuft über 1.
//! * **Schaum wandert unterwind** — ein vorgeseiltes Schaumfeld
//!   wandert Takt für Takt mit dem Vorzeichen des Feldwindes an seinem
//!   Ort ab; ganzzahliges Umhängen, keine interpolatede Schmieren.
//! * **Zwillingsduenst** — gleiches Skript, zwei Läufe: Schaumfeld
//!   bitgleich bis zum letzten Bit — die Kopplung ist deterministisch
//!   wie beide Kerne.

use re_editor::duenst::{duensten, DuenstCfg};
use re_editor::flachwasser::FlachKarte;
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

/// Gold-Spülrinne des Löser-Tests: 32 Kanten, Masche 2 m, See 8 m,
/// Strandlauf 400 m — Zeile 0 Land, am flachen Ufer brandet ein
/// Puls ehrlich zu Schaum. Der Wind-Stapel hängt mittig über dem
/// 64·64-m-Becken.
fn becken() -> (FlachKarte, SzenenWind, [f64; 2]) {
    let karte = FlachKarte::setze(32, 2.0, 8.0, 400.0).expect("Becken");
    let anker = [0.0, 0.0];
    let cam = [anker[0] as f32 + 32.0, anker[1] as f32 + 32.0];
    let sc = SzenenCfg {
        stapel: stapel_cfg(),
        rahmen: rahmen(),
        zelle: None,
    };
    let wind = SzenenWind::new(sc, cam, 0.0).expect("Szenenwind");
    (karte, wind, anker)
}

/// Ein Schlag in der Rinne brandet sofort (Wassertiefe unter halber
/// Kamphöhe) — ohne Windkopplung die einzige Schaumquelle.
#[test]
fn duenst_ohne_kraft_laesst_alles_stehn() {
    let (mut rein, mut wind_rein, _) = becken();
    let (mut gek, mut wind_k, anker) = becken();
    let cfg = DuenstCfg {
        auftritt: 1e6, // unerreichbar: keine Weißkappen je
        zuwachs: 0.0,
        trag: 0.01,
        zeit: gek.dt, // 8 m/s · 0.01 · ~0.26 s / 2 m ≈ 0.01 Zelle → rundet auf 0
    };
    for takt in 0..220 {
        let zeit = takt as f64 / 15.0;
        if takt == 4 {
            rein.quelle(16, 24, 1.0).expect("Quelle rein");
            gek.quelle(16, 24, 1.0).expect("Quelle gek");
        }
        wind_rein.tick([32.0, 32.0], zeit).expect("Wind rein");
        wind_k.tick([32.0, 32.0], zeit).expect("Wind gek");
        rein.schritt().expect("Schritt rein");
        gek.schritt().expect("Schritt gek");
        duensten(&cfg, &wind_k, &mut gek, anker);
    }
    assert!(
        rein.schaum.iter().any(|s| *s > 0.0),
        "ohne Brandung im Grundlauf ist das Tor vakuös"
    );
    assert_eq!(
        rein.schaum, gek.schaum,
        "Nichtstun-Kopplung ließ den Brandungsschaum schimmern"
    );
}

#[test]
fn sturm_weisskappen_nur_aufs_wasser() {
    let (mut karte, mut wind, anker) = becken();
    let cfg = DuenstCfg {
        auftritt: 2.0,
        zuwachs: 0.5,
        trag: 0.0,
        zeit: karte.dt,
    };
    // Feld einschwingen lassen, damit es dem Kartenwind folgt.
    for takt in 0..80 {
        wind.tick([32.0, 32.0], takt as f64 / 15.0)
            .expect("Warmwind");
    }
    assert!(
        f32::hypot(wind.wind()[0], wind.wind()[1]) > cfg.auftritt,
        "der Kartenwind liegt selbst unter dem Einsatz — Skript taugt nicht"
    );
    for takt in 0..40 {
        karte.schritt().expect("Schritt");
        duensten(&cfg, &wind, &mut karte, anker);
        wind.tick([32.0, 32.0], 6.0 + takt as f64 / 15.0)
            .expect("Sturmwind");
    }
    let n = karte.kanten;
    // Hohe See (letzte Zeile): dort brandet nichts — aller Schaum
    // dort ist Windarbeit.
    let see = (0..n)
        .map(|x| karte.schaum[(n - 1) * n + x])
        .fold(0.0f64, f64::max);
    assert!(see > 0.5, "auf hoher See lag kein Weißkappenschaum: {see}");
    // Land (Zeile 0, Tiefe 0) bleibt staubig.
    assert!(
        karte.schaum[..n].iter().all(|s| *s == 0.0),
        "Schaum lag auf Land"
    );
    // Obergrenze hält überall.
    assert!(
        karte.schaum.iter().all(|s| *s <= 1.0),
        "Schaum lief über 1 hinaus"
    );
}

#[test]
fn schaum_wandert_unterwind() {
    let (mut karte, mut wind, anker) = becken();
    let cfg = DuenstCfg {
        auftritt: 1e6, // nur Drift, keine neue Quelle
        zuwachs: 0.0,
        trag: 1.0, // voller Wind als Transport
        zeit: 1.0, // ~2..6 m/s · 1 s / 2 m ≈ 1..3 Zellen je Takt
    };
    // Feld lang einschwingen lassen, damit es dem Synoptikwind folgt.
    for takt in 0..240 {
        wind.tick([32.0, 32.0], takt as f64 / 15.0)
            .expect("Warmwind");
    }
    let n = karte.kanten;
    // Richtung aus dem Feld an der Beckenmitte — nicht aus dem
    // Kartenwind, denn das Feld darf lokal abweichen.
    let probe = wind.stack().sample(32.0, 33.0);
    let (pw, pv) = (f64::from(probe[0]), f64::from(probe[1]));
    let achse_x = f64::abs(pw) >= f64::abs(pv);
    let achsenwert = if achse_x { pw } else { pv };
    // Breites Band (Spalten/Reihen 12..20) hält der Drift länger stand
    // als eine Ein-Zellen-Linie: selbst bei 3 Zellen/Takt bleibt nach
    // vier Takten something im Kessel.
    for z in 8..24 {
        for x in 12..20 {
            if achse_x || (12..20).contains(&z) {
                karte.schaum[z * n + x] = 1.0;
            }
        }
    }
    let schwer = |k: &FlachKarte| {
        let (mut s, mut m) = (0.0f64, 0.0f64);
        for z in 0..n {
            for x in 0..n {
                let v = k.schaum[z * n + x];
                s += v;
                m += v * if achse_x { x as f64 } else { z as f64 };
            }
        }
        (s, m / s.max(1e-9))
    };
    let (masse0, start) = schwer(&karte);
    for takt in 0..4 {
        karte.schritt().expect("Schritt");
        duensten(&cfg, &wind, &mut karte, anker);
        wind.tick([32.0, 32.0], 16.0 + takt as f64 / 15.0)
            .expect("Wind");
    }
    let (masse1, jetzt) = schwer(&karte);
    let vorzeichen = if achsenwert >= 0.0 { 1.0 } else { -1.0 };
    assert!(
        (jetzt - start) * vorzeichen > 2.0,
        "Schaum wanderte nicht unterwind: {start} → {jetzt} bei Feldwind {probe:?}"
    );
    // Ein reines Umhängen läßt Masse im Kessel (Zerfall des Lösers
    // über vier Takte ≈ 0.82, Lee-Verlust beim stärksten Feld eingepreist).
    assert!(
        masse1 > 0.4 * masse0,
        "Schaum verdampfte statt zu wandern: {masse0} → {masse1}"
    );
}

#[test]
fn zwillingsduenst_bleibt_bitgleich() {
    let (mut ka, mut wa, anker) = becken();
    let (mut kb, mut wb, _) = becken();
    let cfg = DuenstCfg {
        auftritt: 2.0,
        zuwachs: 0.5,
        trag: 0.25,
        zeit: ka.dt,
    };
    let fahrt = |i: u64| [32.0 + (i % 7) as f32 * 3.0, 32.0 - (i % 5) as f32 * 2.0];
    for takt in 0..80 {
        let zeit = takt as f64 / 15.0;
        let cam = fahrt(takt);
        wa.tick(cam, zeit).expect("Wind a");
        wb.tick(cam, zeit).expect("Wind b");
        if takt == 4 {
            ka.quelle(16, 24, 1.0).expect("Quelle a");
            kb.quelle(16, 24, 1.0).expect("Quelle b");
        }
        ka.schritt().expect("Schritt a");
        kb.schritt().expect("Schritt b");
        duensten(&cfg, &wa, &mut ka, anker);
        duensten(&cfg, &wb, &mut kb, [0.0, 0.0]);
    }
    assert!(
        ka.schaum.iter().any(|s| *s > 0.0),
        "beide Zwillinge blieben schaumlos"
    );
    assert_eq!(ka.schaum, kb.schaum, "Zwillingsduenst divergierte");
    assert_eq!(ka.eta, kb.eta, "der Löser hinter der Kopplung divergierte");
}
