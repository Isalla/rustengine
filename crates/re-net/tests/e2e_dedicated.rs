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

#[test]
fn dedicated_aufnahme_backt_aufs_brett() {
    // Der Recorder auf echtem Blech: --record schreibt den live
    // mitgeschriebenen Eingabe-Strom als RPL1-Datei unters Volk.
    let pfad = std::env::temp_dir().join(format!("re-net-record-{}.rpl", std::process::id()));
    let _ = std::fs::remove_file(&pfad);
    let mut ded = Serv::dedicated_record(20, "12", pfad.to_str().unwrap());
    let mut kunde = Client::connect(&ded.addr);
    let (session, _tick_ms, _ents) = kunde.handshake(5000.0, 1, true);
    // Ein paar Züge des Avatars — sie bilden den Strom.
    kunde.send(
        frame::TYPE_MOVE,
        1,
        format!("{{\"pos\":[{},0,0]}}", session as f64 + 3.0).as_bytes(),
    );
    std::thread::sleep(std::time::Duration::from_millis(150));
    kunde.send(frame::TYPE_MOVE, 2, b"{\"pos\":[9,0,0]}");
    // Der Bericht kommt am Laufende nach ded_done.
    let zeile = ded.warte_auf("ded_record", std::time::Duration::from_secs(20));
    assert!(zeile.contains("\"bytes\""), "{zeile}");
    let bytes = std::fs::read(&pfad).expect("rpl-datei");
    let _ = std::fs::remove_file(&pfad);
    assert_eq!(&bytes[..4], b"RPL1", "ein echter container aufs brett");
    let (kopf, inputs) = re_net::replay::lesen(&bytes).expect("nachspiel lesen");
    assert_eq!(kopf.spiel, "re-dedicated");
    assert_eq!(kopf.tick_rate, 50, "20 ms Takt = 50 Hz");
    assert!(
        inputs.iter().any(|e| e.player == session && e.tick >= 1),
        "die zuege sind drin: {inputs:?}"
    );
    assert!(
        inputs.len() >= 2,
        "zuege auf verschiedenen takten: {inputs:?}"
    );
}
