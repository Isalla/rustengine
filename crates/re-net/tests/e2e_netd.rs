//! End-zu-End gegen den echten Go-Dienst: ein Rust-Kunde aus `re_net`
//! (Rahmen + Codec, keine Nachbauten) spricht UDP mit dem echten
//! `netd`-Prozess. Das ist der Beweis, dass die Leitungsverträge aus
//! docs/netcode.md nicht nur in Golden-Bytes, sondern im Betrieb
//! sprachübergreifend tragen (M9, ADR-0006).
//!
//! Das Tor braucht `NETD_BIN` (CI: erst `go build`, dann setzen).
//! Fehlt die Variable, skippen die Tore sauber — der Pi fährt sie mit
//! seiner Prüfroutine, die CI mit dediziertem Job.

#[path = "e2e_common/mod.rs"]
mod common;

use common::{control_add, Client, Serv};
use re_net::{codec, frame};

fn netd_pfad() -> Option<String> {
    match std::env::var("NETD_BIN") {
        Ok(p) if !p.is_empty() => Some(p),
        _ => {
            eprintln!("skip: NETD_BIN nicht gesetzt");
            None
        }
    }
}

// ── Steuer-Ebene: Rust als JSONL-Bediener ────────────────────────────

#[test]
fn steuer_kanal_netd_antwortet_auf_rustbefehle() {
    if netd_pfad().is_none() {
        return;
    }
    let mut netd = Serv::netd(50);
    // hello wurde beim Ready-Warten schon bestätigt — direkt weiter:
    // Zwei Einheiten setzen, State-Dump muss sie zeigen.
    let l = netd.steure(&control_add(7, 10.0, 1), "\"id\":7");
    assert!(l.contains("\"event\":\"ok\""), "add 7: {l}");
    let l = netd.steure(&control_add(9, 20.0, 2), "\"id\":9");
    assert!(l.contains("\"event\":\"ok\""), "add 9: {l}");
    let l = netd.steure("{\"cmd\":\"state\"}", "\"event\":\"state\"");
    assert!(
        l.contains("\"id\":7") && l.contains("\"id\":9"),
        "dump muss beide zeigen: {l}"
    );
    // Fehlerpfad: move auf unbekannte ID meldet error, nicht Panik.
    let l = netd.steure("{\"cmd\":\"entity_move\",\"id\":999,\"pos\":[0,0,0]}", "");
    assert!(l.contains("\"event\":\"error\""), "unbekannte id: {l}");
    // Sauber schließen: stdin zu ⇒ netd beendet sich von selbst.
    drop(netd.child.stdin.take());
    let status = netd.child.wait().expect("netd endet mit stdin");
    assert!(status.success(), "netd exit: {status}");
}

// ── Rahmen-Ebene: Rust-Kunde am Go-Dienst ────────────────────────────

#[test]
fn beguessungstanz_am_go_dienst() {
    if netd_pfad().is_none() {
        return;
    }
    let netd = Serv::netd(50);
    let mut kunde = Client::connect(&netd.addr);
    let (session, tick_ms, ents) = kunde.handshake(1000.0, 1, true);
    assert_eq!(tick_ms, 50, "Taktrate aus dem welcome");
    assert_eq!(session, 0, "erste Sitzung trägt ID 0");
    let ids: Vec<u64> = ents.iter().map(|e| e.id).collect();
    assert_eq!(ids, vec![0], "leere Welt zeigt nur den eigenen Avatar");
    kunde.bye();
}

#[test]
fn bewegungs_delta_vom_go_dienst() {
    if netd_pfad().is_none() {
        return;
    }
    let netd = Serv::netd(20);
    let mut kunde = Client::connect(&netd.addr);
    let (session, _tick_ms, _) = kunde.handshake(1000.0, 1, true);

    // Ping muss als Pong zurückkommen (Body wird durchgereicht).
    kunde.send(frame::TYPE_PING, 1, b"spitz");
    let pong = kunde.recv_body(frame::TYPE_PONG);
    assert_eq!(pong, b"spitz", "pong trägt den ping-body");

    // Eigenen Avatar bewegen: der Dienst meldet die Wahrheit als Delta.
    kunde.mv([123.5, -2.0, 7.25]);
    let body = kunde.recv_body(frame::TYPE_DELTA);
    let d = codec::decode_delta(&body).expect("delta-decode");
    let avatar = d
        .updated
        .iter()
        .find(|e| e.id == session)
        .unwrap_or_else(|| panic!("avatar {session} im update: {d:?}"));
    assert_eq!(
        avatar.pos,
        [123.5, -2.0, 7.25],
        "Position läuft durch die Leitung"
    );
    kunde.bye();
}

#[test]
fn grosser_schnappschuss_ueberlebt_die_trennung() {
    if netd_pfad().is_none() {
        return;
    }
    let mut netd = Serv::netd(20);
    // 150 Einheiten über die Steuer-Ebene: der Schnappschuss sprengt
    // die MTU-Klemme, der Dienst muss teilen — der Assembler flickt.
    netd.fuette(150, 1);
    let mut kunde = Client::connect(&netd.addr);
    let (session, _tick_ms, ents) = kunde.handshake(6000.0, 1, true);
    assert!(
        ents.len() >= 150,
        "alle Gespeisten plus Avatar sichtbar: {}",
        ents.len()
    );
    let ids: Vec<u64> = ents.iter().map(|e| e.id).collect();
    assert!(ids.contains(&session), "eigener Avatar mitten im Bild");
    for (i, e) in ents.iter().enumerate() {
        if e.id >= 1000 {
            assert_eq!(e.pos[0], (i as f64) * 20.0, "Einheit {} verrutscht", e.id);
        }
    }
    kunde.bye();
}

#[test]
fn luecke_kostet_nur_eine_runde_vollbild() {
    if netd_pfad().is_none() {
        return;
    }
    let netd = Serv::netd(20);
    let mut kunde = Client::connect(&netd.addr);
    kunde.handshake(1000.0, 1, true);
    // fullreq: der nächste Rahmen vom Dienst muss ein Voll-Bild sein.
    kunde.fullreq();
    let body = loop {
        let f = kunde.recv_frame();
        if f.kind == frame::TYPE_SNAPSHOT {
            if let Some(b) = kunde.finish(&f) {
                break b;
            }
        } else if f.kind == frame::TYPE_DELTA {
            kunde.finish(&f); // Deltas vor dem Umschalten einfach verdauen
        }
    };
    let (tick, ents) = codec::decode_snapshot(&body).expect("vollbild nach fullreq");
    assert!(tick > 0, "das Vollbild trägt einen frischen Takt");
    assert_eq!(ents.len(), 1, "nur der Avatar");
    kunde.bye();
}
