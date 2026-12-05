//! End-zu-End gegen den Rust-Gastgeber: `re-dedicated` als echter
//! Prozess, der Kunde ist `re_net` über eine UDP-Leitung. Damit ist
//! auch die Gastgeber-Maschine des Dedicated Servers jenseits der
//! socketfreien Tore bewiesen (M9, Box C/D).

#[path = "e2e_common/mod.rs"]
mod common;

use common::{Client, Serv};
use re_net::{codec, frame};

#[test]
fn dedicated_gastgeber_spricht_mit_dem_rust_kunden() {
    let ded = Serv::dedicated(20, "12");
    let mut kunde = Client::connect(&ded.addr);
    let (session, tick_ms, ents) = kunde.handshake(5000.0, 1, true);
    assert_eq!(tick_ms, 20, "Taktrate aus dem welcome");
    assert_eq!(session, 0, "erste Sitzung trägt ID 0");
    assert!(
        ents.len() >= 7,
        "Driftfeld (6) plus eigener Avatar: {}",
        ents.len()
    );

    // Die Simulation läuft von selbst: der nächste Rahmen ist ein Delta.
    let body = kunde.recv_body(frame::TYPE_DELTA);
    let d = codec::decode_delta(&body).expect("delta vom gastgeber");
    assert!(
        !d.updated.is_empty() || !d.added.is_empty(),
        "driftende welt bewegt: {d:?}"
    );
    // Und die Ansicht bleibt dran: drei weitere Deltas obendrauf.
    let mut sicht = re_net::view::View::new();
    sicht.apply_snapshot(0, &ents);
    for _ in 0..3 {
        let body = kunde.recv_body(frame::TYPE_DELTA);
        let d = codec::decode_delta(&body).expect("delta-decode");
        sicht.apply_delta(&d).expect("delta auf gesunder basis");
    }
    assert!(
        sicht.tick() >= 4,
        "die ansicht ist mit der welt mitgezogen: {}",
        sicht.tick()
    );
    kunde.bye();
}

#[test]
fn dedicated_kunde_sieht_das_driftfeld_in_bewegung() {
    let ded = Serv::dedicated(20, "12");
    let mut kunde = Client::connect(&ded.addr);
    let (_session, _tick_ms, ents) = kunde.handshake(5000.0, 1, true);
    let erster = ents
        .iter()
        .find(|e| e.id >= 1000)
        .expect("drifteinheit im bild");
    let start_pos = erster.pos;
    // Einheiten bewegen sich linear — nach einer Weile muss sich
    // mindestens eine von der Startposition sichtbar entfernt haben.
    let mut verschoben = false;
    for _ in 0..20 {
        let body = kunde.recv_body(frame::TYPE_DELTA);
        let d = codec::decode_delta(&body).unwrap();
        for e in &d.updated {
            if e.id >= 1000 && e.pos != start_pos {
                verschoben = true;
            }
        }
        if verschoben {
            break;
        }
    }
    assert!(verschoben, "die Driftwelt steht still");
    kunde.bye();
}
