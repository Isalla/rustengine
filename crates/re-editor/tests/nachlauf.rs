//! Tore für M17 Kiste 3 (Gegenkopplung): die Einschuss-Türen
//! [`re_fields::FieldStack::add_wirbel`] / `add_schub` und ihre
//! Szenen-Varianten an [`re_editor::windfeld::SzenenWind`] kehren die
//! Kopplungs-Richtung um — der wandernde Körper wirft Drall und
//! Nachlauf ins Feld, statt nur daraus zu lesen. Vier Beweise, headless:
//! * **Null-Einschuss ändert nichts** — gamma 0 und Schub 0 pro Takt
//!   über 90 Takte: die Stapel-Vollspur bleibt bitgleich zum Zwilling
//!   ohne jeden Einschuss (die Nichtstun-Tür auch hier).
//! * **Der Einschuss zählt sofort** — direkt nach dem Takt misst
//!   `sample` an der Einschussstelle mehr Vorwärtskraft als vorher:
//!   die Tür wirkt im selben Takt, nicht erst nach Relaxation.
//! * **Windschatten-Korridor** — ein Läufer wirft pro Takt Schub hinter
//!   sich; ein Verfolger im Nachlauf maß klar mehr Vortrieb als ohne
//!   die Spur (die Auto-Tür: hintendran lesen, Tempo addieren).
//! * **Zwillinge mit Drall** — ruhende Kamera (sonst löscht jeder
//!   Einrast-Neuaufbau die Einschuss-Spur), Wirbel- und Schub-Einschuss
//!   über 120 Takte: Vollspur für Vollspur bitgleich, und messbar
//!   verschieden vom Zwilling ohne Gegenkopplung.

use re_editor::wetter::Rahmen;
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

fn szenenwind() -> SzenenWind {
    let sc = SzenenCfg {
        stapel: stapel_cfg(),
        rahmen: rahmen(),
        zelle: None,
    };
    SzenenWind::new(sc, [64.0, 64.0], 0.0).expect("Szenenwind")
}

#[test]
fn null_einschuss_aendert_nichts() {
    let mut a = szenenwind();
    let mut b = szenenwind();
    for takt in 0..90u64 {
        let zeit = takt as f64;
        let cam = [64.0 + (takt % 7) as f32 * 2.0, 64.0 - (takt % 5) as f32];
        a.tick(cam, zeit).expect("tick a");
        b.tick(cam, zeit).expect("tick b");
        a.wirbel(cam[0], cam[1], 0.0);
        a.schub(cam[0] - 6.0, cam[1], 0.0, 0.0);
    }
    let (ta, tb) = (a.stack().trace_bytes(), b.stack().trace_bytes());
    let first = ta.iter().zip(&tb).position(|(x, y)| x != y);
    assert_eq!(
        first,
        None,
        "der Null-Einschuss hat die Strömung trotzdem angefasst: Takt {} vs {}, Level {} Zelle {}",
        u64::from_le_bytes(ta[0..8].try_into().unwrap()),
        u64::from_le_bytes(tb[0..8].try_into().unwrap()),
        first.map(|i| (i - 8) / (32 * 32 * 8)).unwrap_or(0),
        first.map(|i| ((i - 8) % (32 * 32 * 8)) / 8).unwrap_or(0),
    );
}

#[test]
fn einschuss_zaehlt_sofort() {
    let mut w = szenenwind();
    for takt in 0..30 {
        w.tick([64.0, 64.0], takt as f64).expect("tick");
    }
    let vorher = w.stack().sample(64.0, 64.0);
    w.schub(64.0, 64.0, 4.0, 0.0);
    let nachher = w.stack().sample(64.0, 64.0);
    assert!(
        nachher[0] > vorher[0] + 1.0,
        "der Schub half nicht sofort: {vorher:?} -> {nachher:?}"
    );
}

#[test]
fn windschatten_korridor() {
    // Zwillinge, gleiches Skript: einer wirft pro Takt seinen Nachlauf
    // hinter sich, der andere nicht. Der Verfolger liest im Nachlauf.
    let mut mit = szenenwind();
    let mut ohne = szenenwind();
    let laeufer = |t: u64| [64.0 + t as f32 * 1.5, 64.0];
    let verfolgen = |t: u64| [laeufer(t)[0] - 10.0, 64.0];
    let (mut gain_m, mut gain_o) = (0.0f64, 0.0f64);
    for takt in 30..90u64 {
        let zeit = takt as f64;
        let cam = verfolgen(takt);
        mit.tick(cam, zeit).expect("tick mit");
        ohne.tick(cam, zeit).expect("tick ohne");
        let p = laeufer(takt);
        mit.schub(p[0] - 6.0, p[1], 3.0, 0.0);
        // X-Komponente an der Verfolgerstelle: die Vorwärtskraft.
        gain_m += f64::from(mit.stack().sample(cam[0], cam[1])[0]);
        gain_o += f64::from(ohne.stack().sample(cam[0], cam[1])[0]);
    }
    assert!(
        gain_m > gain_o + 20.0,
        "der Nachlauf half dem Verfolger nicht: {gain_m} vs {gain_o}"
    );
}

#[test]
fn zwillinge_mit_drall_bitgleich() {
    // Ruhende Kamera: sonst baute move_cam die Ebene fast jeden Takt neu
    // auf und löschte die Einschüsse — hier soll die Gegenkopplung im
    // Feld stehen bleiben und die Spur messbar verändern.
    let skript = |spiel: bool| {
        let mut w = szenenwind();
        for takt in 0..120u64 {
            let zeit = takt as f64;
            let cam = [64.0, 64.0];
            w.tick(cam, zeit).expect("tick");
            if spiel && takt % 4 == 0 {
                w.wirbel(cam[0] + 5.0, cam[1] + 5.0, 6.0);
            }
            if spiel && takt % 3 == 0 {
                w.schub(cam[0] - 6.0, cam[1], -2.5, 1.0);
            }
        }
        w.stack().trace_bytes()
    };
    let (a, b) = (skript(true), skript(true));
    let stumm = skript(false);
    assert_eq!(a, b, "Zwillinge mit Gegenkopplung divergierten");
    assert_ne!(a, stumm, "die Gegenkopplung traf das Feld nie");
}
