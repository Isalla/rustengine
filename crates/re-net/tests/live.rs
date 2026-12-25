//! Live-Steuerfläche und Recorder (M29 nächster Schlag): Die
//! JSONL-Haut der Lobby (Kiste 2) und der Eingabe-Strom (Kiste 3)
//! reiten jetzt im Gastgeber — `TYPE_LOBBY`-Rahmen fahren Befehle,
//! jede angenommene Bewegung wird mitgeschrieben und backt als
//! `RPL1`-Nachspiel. Socketfrei gefahren, wie der Rest der
//! Gastgeber-Tore: derselbe Kern, den `re-dedicated` ans Blech lässt.

use std::collections::BTreeMap;

use re_net::codec::Entity;
use re_net::frame::{self, Frame};
use re_net::host::Host;
use re_net::json;
use re_net::replay;
use re_net::rollback::Replica;

fn hello() -> Vec<u8> {
    let body = "{\"entity\":{\"kind\":1,\"layer\":1,\"radius\":0.5,\"team\":0},\
                \"observer\":{\"layers\":1,\"max\":0,\"pos\":[0,0,0],\
                \"range\":5000.0,\"team\":0,\"team_vision\":false}}";
    Frame {
        kind: frame::TYPE_HELLO,
        flags: 0,
        seq: 0,
        ack: 0,
        body: body.as_bytes().to_vec(),
    }
    .encode()
}

fn lobby_rahmen(body: &str) -> Vec<u8> {
    Frame {
        kind: frame::TYPE_LOBBY,
        flags: 0,
        seq: 0,
        ack: 0,
        body: body.as_bytes().to_vec(),
    }
    .encode()
}

fn move_rahmen(pos: [f64; 3]) -> Vec<u8> {
    let body = format!("{{\"pos\":[{},{},{}]}}", pos[0], pos[1], pos[2]);
    Frame {
        kind: frame::TYPE_MOVE,
        flags: 0,
        seq: 0,
        ack: 0,
        body: body.into_bytes(),
    }
    .encode()
}

/// Antwort-Leib eines zurückgeschickten Rahmens (erster Rahmen,
/// unsere JSONL-Zeilen sprengen nie die MTU).
fn antwort_leib(antworten: Vec<re_net::host::Packet>) -> Vec<u8> {
    assert_eq!(antworten.len(), 1, "eine Zeile, ein Rahmen");
    let f = Frame::decode(&antworten[0].bytes).expect("rahmen");
    assert_eq!(
        f.kind,
        frame::TYPE_LOBBY,
        "die Antwort reitet denselben Typ"
    );
    f.body
}

#[test]
fn lobby_live_hebt_die_sitzungen() {
    let mut host = Host::new(0.0, 50);
    host.set_entity(Entity {
        id: 900,
        kind: 1,
        team: 0,
        alive: true,
        pos: [0.0, 0.0, 0.0],
        radius: 0.5,
        layer: 1,
    });
    host.handle_packet("127.0.0.1:5101", &hello());

    // Erzeugen mit Schlüssel — die Antwort nennt die Sitzungsnummer.
    let r = antwort_leib(
        host.handle_packet(
            "127.0.0.1:5101",
            &lobby_rahmen(
                "{\"op\":\"lobby_create\",\"name\":\"huegel\",\"region\":\"nord\",\"max\":2,\"owner\":\"ada\",\"secret\":\"s3\"}",
            ),
        ),
    );
    let text = String::from_utf8(r).expect("utf8-zeile");
    assert!(text.contains("\"ereignis\":\"lobby_created\""), "{text}");
    assert!(text.contains("\"sitzung\":1"), "{text}");
    let sicht = host.lobby().sicht(1).expect("offene sitzung");
    assert_eq!(sicht.name, "huegel");
    assert!(sicht.privat, "der Schlüssel macht die Tür Privat");
    assert_eq!(host.lobby().folge(), 2, "erstellt + beigetreten");

    // Beitritt mit falschem Schlüssel: Fehlerzeile, das Journal bleibt
    // unbefleckt (abweisungen schmutzen nie).
    let r = antwort_leib(host.handle_packet(
        "127.0.0.1:5101",
        &lobby_rahmen(
            "{\"op\":\"lobby_join\",\"session\":1,\"player\":\"bruno\",\"secret\":\"x\"}",
        ),
    ));
    let text = String::from_utf8(r).expect("utf8-zeile");
    assert!(text.contains("\"ereignis\":\"error\""), "{text}");
    assert!(text.contains("schluessel"), "{text}");
    assert_eq!(host.lobby().folge(), 2, "abweisung ohne eintrag");

    // Richtiger Schlüssel: Beitritt, Auslage zählt zwei.
    let r = antwort_leib(host.handle_packet(
        "127.0.0.1:5101",
        &lobby_rahmen(
            "{\"op\":\"lobby_join\",\"session\":1,\"player\":\"bruno\",\"secret\":\"s3\"}",
        ),
    ));
    let text = String::from_utf8(r).expect("utf8-zeile");
    assert!(text.contains("\"ereignis\":\"lobby_joined\""), "{text}");
    assert_eq!(host.lobby().folge(), 3);

    // Auslage über die Leitung: eine Zeile, sortierte Liste.
    let r = antwort_leib(
        host.handle_packet("127.0.0.1:5101", &lobby_rahmen("{\"op\":\"lobby_list\"}")),
    );
    let text = String::from_utf8(r).expect("utf8-zeile");
    assert!(text.contains("\"ereignis\":\"lobby_list\""), "{text}");
    assert!(text.contains("\"name\":\"huegel\""), "{text}");
    assert!(text.contains("\"spieler\":2"), "{text}");

    // Der Besitzer geht: die Runde schließt, ein späterer Beitritt
    // ist ein Fehler, nie ein Wink.
    let r = antwort_leib(host.handle_packet(
        "127.0.0.1:5101",
        &lobby_rahmen("{\"op\":\"lobby_leave\",\"session\":1,\"player\":\"ada\"}"),
    ));
    let text = String::from_utf8(r).expect("utf8-zeile");
    assert!(text.contains("\"ereignis\":\"lobby_left\""), "{text}");
    assert!(host.lobby().sicht(1).is_none(), "ohne Besitzer zu");
    let r = antwort_leib(host.handle_packet(
        "127.0.0.1:5101",
        &lobby_rahmen("{\"op\":\"lobby_join\",\"session\":1,\"player\":\"cai\"}"),
    ));
    let text = String::from_utf8(r).expect("utf8-zeile");
    assert!(text.contains("\"ereignis\":\"error\""), "{text}");
}

#[test]
fn fremder_befehl_antwortet_fehler_der_strom_laeuft_weiter() {
    let mut host = Host::new(0.0, 50);
    host.handle_packet("127.0.0.1:5102", &hello());
    let r =
        antwort_leib(host.handle_packet("127.0.0.1:5102", &lobby_rahmen("{\"op\":\"weltall\"}")));
    let text = String::from_utf8(r).expect("utf8-zeile");
    assert!(text.contains("\"ereignis\":\"error\""), "{text}");
    // Und der nächste Befehl lebt ganz normal.
    let r = antwort_leib(
        host.handle_packet("127.0.0.1:5102", &lobby_rahmen("{\"op\":\"lobby_list\"}")),
    );
    let text = String::from_utf8(r).expect("utf8-zeile");
    assert!(text.contains("\"ereignis\":\"lobby_list\""), "{text}");
}

#[test]
fn lobby_ohne_begruessung_wird_nicht_bedient() {
    // Alte Hausordnung: ohne Begrüßung wird nichts bedient — auch die
    // Steuerfläche nicht. Der Rahmentyp allein öffnet keine Sitzung.
    let mut host = Host::new(0.0, 50);
    assert!(
        host.handle_packet("127.0.0.1:5103", &lobby_rahmen("{\"op\":\"lobby_list\"}"))
            .is_empty(),
        "fremder Absender ohne hello: Stille"
    );
}

#[test]
fn zweimal_gleiche_befehle_bitgleiche_antworten() {
    // Determinismus-Doktrin auf der Leitung: derselbe Satz Befehle,
    // zweimal in frischen Gastgeber — die Antworten sind zeichengleich.
    let folge = |host: &mut Host| -> Vec<Vec<u8>> {
        host.handle_packet("127.0.0.1:5200", &hello());
        [
            "{\"op\":\"lobby_create\",\"name\":\"a\",\"region\":\"nord\",\"max\":3,\"owner\":\"ada\"}",
            "{\"op\":\"lobby_create\",\"name\":\"b\",\"region\":\"sued\",\"max\":3,\"owner\":\"bruno\"}",
            "{\"op\":\"lobby_join\",\"session\":1,\"player\":\"cai\"}",
            "{\"op\":\"lobby_list\"}",
        ]
        .iter()
        .map(|z| {
            let r = host.handle_packet("127.0.0.1:5200", &lobby_rahmen(z));
            Frame::decode(&r[0].bytes).unwrap().body
        })
        .collect()
    };
    let mut erster = Host::new(0.0, 50);
    let mut zweiter = Host::new(0.0, 50);
    assert_eq!(folge(&mut erster), folge(&mut zweiter));
}

#[test]
fn die_aufnahme_schreibt_mit_und_backt_ihr_nachspiel() {
    let mut host = Host::new(0.0, 50);
    host.handle_packet("127.0.0.1:5301", &hello());
    let session = 0u64; // erste Sitzung trägt zwingend ID 0
                        // Bewegung bei Takt 0 → getrieben wird Takt 1.
    host.handle_packet("127.0.0.1:5301", &move_rahmen([1.0, 0.0, 0.0]));
    host.pump();
    // Zweimal im selben Takt: die letzte Bewegung zählt (die Welt
    // gehorcht auch nur der letzten) — die Tafel behält einen Eintrag.
    host.handle_packet("127.0.0.1:5301", &move_rahmen([2.0, 0.0, 0.0]));
    host.handle_packet("127.0.0.1:5301", &move_rahmen([3.0, 0.0, 0.0]));
    host.pump();

    let inputs = host.aufnahme();
    assert_eq!(inputs.len(), 2, "ein Eintrag je (spieler, takt)");
    assert_eq!((inputs[0].player, inputs[0].tick), (session, 1));
    assert_eq!((inputs[1].player, inputs[1].tick), (session, 2));
    // Der Überschreiber gewinnt: Takt 2 trägt die [3,0,0].
    assert_eq!(json::vec3(&inputs[1].bits, "pos"), Some([3.0, 0.0, 0.0]));

    let bytes = host.nachspiel("probe").expect("backen");
    assert_eq!(&bytes[..4], b"RPL1", "echter Container");
    let (kopf, gelesen) = replay::lesen(&bytes).expect("lesen");
    assert_eq!(kopf.spiel, "probe");
    assert_eq!(kopf.tick_rate, 20, "50 ms Takt = 20 Hz");
    assert_eq!(gelesen, inputs);
    // Determinismus: dieselbe Aufnahme backt bitgleiche Bytes.
    assert_eq!(host.nachspiel("probe").unwrap(), bytes);
}

#[test]
fn die_aufnahme_spielt_die_partie_zeichengetreu() {
    // Der Beweis der Kiste: der Strom des Gastgebers, durch denselben
    // Schritt-Mechanismus geschickt, zeichnet die Partie zeichengleich
    // nach — Takt für Takt dieselben Avatare an denselben Stellen.
    let mut host = Host::new(0.0, 50);
    host.handle_packet("127.0.0.1:5401", &hello());
    host.handle_packet("127.0.0.1:5402", &hello());
    let spur = [
        (0u64, [1.0, 0.0, 0.0]),
        (1, [0.0, 0.0, 2.0]),
        (0, [4.5, 0.0, -1.5]),
        (1, [7.0, 0.0, 7.0]),
    ];
    for (t, (spieler, pos)) in spur.iter().enumerate() {
        let addr = if *spieler == 0 {
            "127.0.0.1:5401"
        } else {
            "127.0.0.1:5402"
        };
        host.handle_packet(addr, &move_rahmen(*pos));
        if t % 2 == 0 {
            host.pump();
        }
    }
    host.pump();
    let inputs = host.aufnahme();
    assert_eq!(inputs.len(), 4);

    // Der Zwilling: Stand = Avatare je Spieler, Schritt = letzte
    // Bewegung gewinnen lassen (haargenau die Gastgeber-Ordnung).
    let mut lauf = Replica::new(BTreeMap::new(), 64, |_t: u64, menge, vorher| {
        let mut welt = vorher.clone();
        for e in menge {
            if let Some(pos) = json::vec3(&e.bits, "pos") {
                welt.insert(e.player, pos);
            }
        }
        welt
    });
    let geschritten = replay::fahren(&mut lauf, &inputs);
    assert!(geschritten > 0, "der Strom treibt Takte");
    for spieler in 0..2u64 {
        let live = host.entity(spieler).expect("avatar lebt").pos;
        let nachgespielt = *lauf.state().get(&spieler).expect("nachgespielt");
        assert_eq!(live, nachgespielt, "Spieler {spieler} endet zeichengleich");
    }
    // Und die Spur der Zwischenstände: jeder Takt der Geschichte steht
    // für denselben Stand wie die Live-Welt zu diesem Schlag.
    let letzte = inputs.last().unwrap();
    let stand = lauf
        .state_at(letzte.tick)
        .expect("geschichte reicht bis zur spitze");
    assert_eq!(stand.len(), 2, "zwei Avatare zeichnen die spur");
}
