//! End-to-end-Spiegel: Rust liest, was Go schrieb. Die Golden-Fixtures
//! aus `services/netd/testdata/` sind sprachübergreifender Vertrag
//! (docs/netcode.md) — Go beweist mit ihnen, dass es die Bytes
//! erzeugt, diese Tore beweisen, dass Rust sie bitgleich liest,
//! zurückschreibt und dieselben Gesetze anwendet.

use re_net::codec::{self, Delta, Entity};
use re_net::frame::{self, Assembler, Frame};
use re_net::host::Host;
use re_net::interest::{self, Observer};
use re_net::json;
use re_net::varint;
use re_net::view::View;

fn netd_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../services/netd")
        .canonicalize()
        .expect("services/netd muss neben dem Crate liegen")
}

fn fixture(name: &str) -> Vec<u8> {
    let raw = std::fs::read(netd_dir().join("testdata").join(name))
        .unwrap_or_else(|e| panic!("fixture {name}: {e}"));
    let text = String::from_utf8(raw)
        .expect("hex ist ASCII")
        .trim()
        .to_ascii_lowercase();
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("sauberes hex"))
        .collect()
}

fn golden_entity() -> Entity {
    Entity {
        id: 7,
        kind: 1,
        team: 2,
        alive: true,
        pos: [1.0, 2.0, 3.0],
        radius: 0.5,
        layer: 3,
    }
}

// ── Wire-Codec gegen Go-Goldene ──────────────────────────────────────

#[test]
fn schnappschuss_golden_liest_und_schreibt_bitgleich() {
    let bytes = fixture("snapshot.hex");
    let (tick, ents) = codec::decode_snapshot(&bytes).expect("Go-Golden muss lesbar sein");
    assert_eq!(tick, 42);
    assert_eq!(ents, vec![golden_entity()]);
    assert_eq!(
        codec::encode_snapshot(tick, &ents),
        bytes,
        "Rückkodierung muss bitgleich sein"
    );
}

#[test]
fn delta_golden_liest_und_schreibt_bitgleich() {
    let bytes = fixture("delta.hex");
    let d = codec::decode_delta(&bytes).expect("Go-Golden muss lesbar sein");
    assert_eq!(d.tick, 43);
    assert_eq!(d.added, vec![golden_entity()]);
    assert!(d.updated.is_empty());
    assert_eq!(d.removed, vec![9]);
    assert_eq!(
        codec::encode_delta(&d),
        bytes,
        "Rückkodierung muss bitgleich sein"
    );
}

#[test]
fn kodierung_ist_reihenfolge_unabhaengig() {
    let ents = vec![
        Entity {
            id: 9,
            kind: 3,
            team: 1,
            alive: false,
            pos: [-4.0, 0.0, 1.0],
            radius: 0.0,
            layer: 2,
        },
        golden_entity(),
        Entity {
            id: 555,
            kind: 0,
            team: 0,
            alive: true,
            pos: [0.0, 0.0, 0.0],
            radius: 0.0,
            layer: 1,
        },
    ];
    let a = codec::encode_snapshot(1000, &ents);
    let b = codec::encode_snapshot(1000, &[ents[2], ents[0], ents[1]]);
    assert_eq!(
        a, b,
        "Bytes dürfen nicht von der Eingabereihenfolge abhängen"
    );
    let (_, back) = codec::decode_snapshot(&a).expect("runde");
    // Der Draht ist canonisch ID-sortiert — die Ansicht kennt nur 7, 9, 555.
    let mut sortiert = ents.clone();
    sortiert.sort_by_key(|e| e.id);
    assert_eq!(
        back, sortiert,
        "Werte dürfen auf der Reise nicht verrutschen"
    );
    assert_eq!(back[0].id, 7);
    assert_eq!(back[2].id, 555);
}

// ── Defekte: dieselben Urteile wie Go ────────────────────────────────

#[test]
fn schnappschuss_defekte_wie_go() {
    let gut = codec::encode_snapshot(42, &[golden_entity()]);
    // Abschneiden: mitten im letzten Feld.
    assert_eq!(
        codec::decode_snapshot(&gut[..gut.len() - 1]),
        Err(codec::Error::Truncated)
    );
    // Restbytes hinter dem letzten Feld.
    let mut angehangen = gut.clone();
    angehangen.push(0xFF);
    assert_eq!(
        codec::decode_snapshot(&angehangen),
        Err(codec::Error::Trailing)
    );
    // Fremde Magier.
    assert_eq!(
        codec::decode_snapshot(b"XXXX........"),
        Err(codec::Error::Magic)
    );
    // Doppelte ID: count auf 2 heben, dieselbe Entity nochmals.
    let mut doppelt = gut.clone();
    doppelt[6] = 2;
    doppelt.extend_from_slice(&gut[7..]);
    assert_eq!(
        codec::decode_snapshot(&doppelt),
        Err(codec::Error::DuplicateId)
    );
    // Riesige count: die Klemme muss vor der Allokation an den Bytes scheitern.
    let mut bomb = b"WBN1\x00\x01".to_vec();
    bomb.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x0f]);
    assert_eq!(codec::decode_snapshot(&bomb), Err(codec::Error::Truncated));
    // Reservierte Flags.
    let mut flags = gut.clone();
    flags[4] = 1;
    assert_eq!(
        codec::decode_snapshot(&flags),
        Err(codec::Error::ReservedFlags)
    );
}

#[test]
fn delta_defekte_wie_go() {
    let d = Delta {
        tick: 5,
        added: vec![golden_entity()],
        updated: vec![],
        removed: vec![9, 12],
    };
    let gut = codec::encode_delta(&d);
    assert_eq!(codec::decode_delta(&gut).unwrap(), d);
    // Abgeschnitten.
    assert_eq!(
        codec::decode_delta(&gut[..gut.len() - 3]),
        Err(codec::Error::Truncated)
    );
    // removed ungeordnet: vertauschte IDs.
    let mut raw = b"WBD1\x00\x05".to_vec();
    varint::append(&mut raw, 0);
    varint::append(&mut raw, 0);
    varint::append(&mut raw, 2);
    varint::append(&mut raw, 12);
    varint::append(&mut raw, 9);
    assert_eq!(codec::decode_delta(&raw), Err(codec::Error::Unsorted));
    // Duplikate in removed: Go zählt das als Unsorted (>=-Vergleich).
    let mut dup = b"WBD1\x00\x05".to_vec();
    varint::append(&mut dup, 0);
    varint::append(&mut dup, 0);
    varint::append(&mut dup, 2);
    varint::append(&mut dup, 9);
    varint::append(&mut dup, 9);
    assert_eq!(codec::decode_delta(&dup), Err(codec::Error::Unsorted));
    // Ungeordnete added-Liste: IDs absteigend.
    let mut roh = b"WBD1\x00\x05".to_vec();
    varint::append(&mut roh, 2);
    roh.extend(entity_bytes(9));
    roh.extend(entity_bytes(7));
    varint::append(&mut roh, 0);
    varint::append(&mut roh, 0);
    assert_eq!(codec::decode_delta(&roh), Err(codec::Error::Unsorted));
}

/// Die Wire-Bytes eines Golden-artigen Eintrags (ohne Schnappschuss-Kopf).
fn entity_bytes(id: u64) -> Vec<u8> {
    let e = Entity {
        id,
        kind: 1,
        team: 2,
        alive: true,
        pos: [1.0, 2.0, 3.0],
        radius: 0.5,
        layer: 3,
    };
    let full = codec::encode_snapshot(0, &[e]);
    // Kopf: Magier (4) + flags (1) + tick-varint (1) + count-varint (1).
    full[7..].to_vec()
}

// ── Varint: Overflow-Parität zu Go ───────────────────────────────────

#[test]
fn varint_overflow_wie_go() {
    // Zehn Byte mit Fortsetzungs-Bits: Go meldet Overflow — Rust auch.
    assert_eq!(varint::read(&[0x80; 10]), varint::ReadVarint::Overflow);
    // Eine überlaufende count kippt im Decoder auf Truncated (wie Go).
    let mut roh = b"WBN1\x00".to_vec();
    roh.extend_from_slice(&[0xff; 10]);
    assert_eq!(codec::decode_snapshot(&roh), Err(codec::Error::Truncated));
}

// ── Rahmen-Ebene ─────────────────────────────────────────────────────

#[test]
fn rahmen_roundtrip_und_split_grenzen() {
    let f = Frame {
        kind: frame::TYPE_SNAPSHOT,
        flags: 0,
        seq: 300,
        ack: 0,
        body: vec![7u8; 5000],
    };
    let parts = f.split();
    assert!(parts.len() >= 5, "5000 B brauchen mehrere Teilstücke");
    for p in &parts {
        assert!(
            p.encode().len() <= frame::MTU_BYTES,
            "Teilstück über die MTU-Klemme"
        );
    }
    let mut asm = Assembler::default();
    let mut wieder = None;
    for p in &parts {
        let (body, gap) = asm.push(p);
        assert!(!gap, "saubere Folge meldet keine Lücke");
        if let Some(b) = body {
            wieder = Some(b);
        }
    }
    assert_eq!(wieder.unwrap(), f.body);
    // Kleiner Rahmen bleibt ein Einzelstück mit FLAG_LAST.
    let klein = Frame {
        kind: frame::TYPE_PING,
        flags: 0,
        seq: 1,
        ack: 0,
        body: b"hi".to_vec(),
    };
    let teile = klein.split();
    assert_eq!(teile.len(), 1);
    assert_ne!(teile[0].flags & frame::FLAG_LAST, 0);
    assert_eq!(Frame::decode(&teile[0].encode()).unwrap(), teile[0]);
}

#[test]
fn assembler_luecke_ueberwirft_stueckwerk() {
    let f = Frame {
        kind: frame::TYPE_SNAPSHOT,
        flags: 0,
        seq: 4,
        ack: 0,
        body: vec![9u8; 5000],
    };
    let parts = f.split();
    let mut asm = Assembler::default();
    let (_, gap) = asm.push(&parts[0]);
    assert!(!gap);
    // Ein Einzelrahmen trägt FLAG_LAST — mit neuer Seq, während
    // Teilstücke fehlen: Lücke, aber der Rahmen selbst ist fertig.
    let fremd = Frame {
        kind: frame::TYPE_DELTA,
        flags: frame::FLAG_LAST,
        seq: 9,
        ack: 0,
        body: b"x".to_vec(),
    };
    let (body, gap) = asm.push(&fremd);
    assert!(gap, "Lücke muss gemeldet werden");
    assert_eq!(
        body.as_deref(),
        Some(&b"x"[..]),
        "der neue Einzelrahmen ist sofort fertig"
    );
}

// ── Interest-Golden (sprachübergreifend, Go-Generator) ───────────────

#[test]
fn interest_golden_aus_go_testdata() {
    let pfad = netd_dir().join("testdata").join("interest.txt");
    let text = std::fs::read_to_string(&pfad)
        .unwrap_or_else(|e| panic!("interest.txt fehlt (go run ./cmd/interest-corpus): {e}"));
    let mut faelle = 0usize;
    for (nr, zeile) in text.lines().enumerate() {
        let zeile = zeile.trim();
        if zeile.is_empty() {
            continue;
        }
        faelle += 1;
        let roh = zeile.as_bytes();
        let obs = json::object(roh, "observer").expect("observer-objekt");
        let observer = Observer {
            id: 0,
            pos: json::vec3(obs, "pos").unwrap_or([0.0; 3]),
            range: json::number(obs, "range").unwrap_or(0.0),
            layers: json::uint(obs, "layers").unwrap_or(0) as u32,
            team: json::uint(obs, "team").unwrap_or(0) as u8,
            team_vision: json::boolean(obs, "team_vision").unwrap_or(false),
            max: json::uint(obs, "max").unwrap_or(0) as usize,
        };
        let mut ents = Vec::new();
        for teil in json::object_list(roh, "entities").expect("entities-liste") {
            ents.push(Entity {
                id: json::uint(teil, "id").unwrap_or(0),
                kind: json::uint(teil, "kind").unwrap_or(0) as u16,
                team: json::uint(teil, "team").unwrap_or(0) as u8,
                alive: json::boolean(teil, "alive").unwrap_or(false),
                pos: json::vec3(teil, "pos").unwrap_or([0.0; 3]),
                radius: json::number(teil, "radius").unwrap_or(0.0),
                layer: json::uint(teil, "layer").unwrap_or(0) as u32,
            });
        }
        let want = json::uint_list(roh, "expected").expect("expected-liste");
        let got = interest::visible(&observer, &ents);
        assert_eq!(
            got,
            want,
            "musterfall zeile {} weicht vom Go-Golden ab",
            nr + 1
        );
    }
    assert!(
        faelle >= 8,
        "das Goldene muss die Regeln breit abdecken, fand {faelle} Fälle"
    );
}

// ── Gastgeber ↔ Ansicht: der Protokollfluss in Reinform ──────────────

fn hello_packet(addr: &str, range: f64, layers: u32, max: usize) -> (String, Vec<u8>) {
    let body = format!(
        "{{\"entity\":{{\"kind\":1,\"layer\":{layers},\"radius\":0.5,\"team\":0}},\
         \"observer\":{{\"layers\":{layers},\"max\":{max},\"pos\":[0,0,0],\
         \"range\":{range},\"team\":0,\"team_vision\":false}}}}"
    );
    (
        addr.to_string(),
        Frame {
            kind: frame::TYPE_HELLO,
            flags: 0,
            seq: 0,
            ack: 0,
            body: body.into_bytes(),
        }
        .encode(),
    )
}

#[test]
fn begruessung_liefert_willkommen_und_schnappschuss() {
    let mut host = Host::new(0.0, 50);
    host.set_entity(Entity {
        id: 100,
        kind: 1,
        team: 0,
        alive: true,
        pos: [5.0, 0.0, 0.0],
        radius: 0.5,
        layer: 1,
    });
    let (addr, bytes) = hello_packet("127.0.0.1:5001", 100.0, 1, 0);
    let antworten = host.handle_packet(&addr, &bytes);
    assert_eq!(antworten.len(), 2, "willkommen + schnappschuss");
    let begruessung = Frame::decode(&antworten[0].bytes).unwrap();
    assert_eq!(begruessung.kind, frame::TYPE_WELCOME);
    assert_eq!(antworten[0].to, addr);
    assert_eq!(json::uint(&begruessung.body, "tick_ms"), Some(50));
    let session = json::uint(&begruessung.body, "session").expect("sitzung");
    let snap = Frame::decode(&antworten[1].bytes).unwrap();
    assert_eq!(snap.kind, frame::TYPE_SNAPSHOT);
    assert_ne!(snap.flags & frame::FLAG_FULL, 0);
    let (tick, ents) = codec::decode_snapshot(&snap.body).unwrap();
    assert_eq!(tick, 0);
    let ids: Vec<u64> = ents.iter().map(|e| e.id).collect();
    assert!(ids.contains(&100), "gesetzte Einheit ist sichtbar");
    assert!(ids.contains(&session), "eigener Avatar gehört zur Sicht");
    assert_eq!(host.clients(), 1);
}

#[test]
fn stille_welt_sendet_nichts_und_bewegung_als_delta() {
    let mut host = Host::new(0.0, 50);
    let (addr, bytes) = hello_packet("127.0.0.1:5002", 1000.0, 1, 0);
    host.handle_packet(&addr, &bytes);
    // Stille Welt: der nächste Takt darf keinen Rahmen produzieren.
    assert!(host.pump().is_empty(), "stille Welt sendet nichts");
    // Bewegung des Avatars per move-Rahmen → nächster Takt: Delta.
    // Die erste Sitzung bekommt zwingend ID 0 (next_id sucht die Lücke).
    let session = 0u64;
    let move_body = format!("{{\"pos\":[{},0,0]}}", session as f64 + 4.0);
    let mv = Frame {
        kind: frame::TYPE_MOVE,
        flags: 0,
        seq: 1,
        ack: 0,
        body: move_body.into_bytes(),
    };
    assert!(
        host.handle_packet(&addr, &mv.encode()).is_empty(),
        "move beantwortet nichts"
    );
    let pumps = host.pump();
    assert_eq!(pumps.len(), 1, "Bewegung löst genau ein Delta aus");
    let f = Frame::decode(&pumps[0].bytes).unwrap();
    assert_eq!(f.kind, frame::TYPE_DELTA);
    let d = codec::decode_delta(&f.body).unwrap();
    assert!(
        d.updated.iter().any(|e| e.id == session && e.pos[0] == 4.0),
        "Avatar wandert im Delta: {d:?}"
    );
    assert_eq!(
        host.entity(session).expect("avatar").pos[0],
        4.0,
        "die Wahrheit bewegt sich"
    );
}

#[test]
fn ping_pong_und_verabschiedung_raeumt_auf() {
    let mut host = Host::new(0.0, 50);
    let (addr, bytes) = hello_packet("127.0.0.1:5003", 100.0, 1, 0);
    let antworten = host.handle_packet(&addr, &bytes);
    let session = json::uint(&Frame::decode(&antworten[0].bytes).unwrap().body, "session").unwrap();
    let ping = Frame {
        kind: frame::TYPE_PING,
        flags: 0,
        seq: 1,
        ack: 0,
        body: b"12".to_vec(),
    };
    let antworten = host.handle_packet(&addr, &ping.encode());
    assert_eq!(antworten.len(), 1);
    let pong = Frame::decode(&antworten[0].bytes).unwrap();
    assert_eq!(pong.kind, frame::TYPE_PONG);
    assert_eq!(pong.body, b"12", "Ping-Inhalt wird zurückgereicht");
    let bye = Frame {
        kind: frame::TYPE_BYE,
        flags: 0,
        seq: 2,
        ack: 0,
        body: Vec::new(),
    };
    assert!(host.handle_packet(&addr, &bye.encode()).is_empty());
    assert_eq!(host.clients(), 0, "bye räumt die Sitzung ab");
    assert!(
        host.entity(session).is_none(),
        "der Avatar folgt der Sitzung"
    );
}

#[test]
fn unbefugte_adressen_und_muell_werden_nicht_bedient() {
    let mut host = Host::new(0.0, 50);
    // Rahmenmüll: keine Antwort.
    assert!(host.handle_packet("127.0.0.1:6001", b"quot").is_empty());
    // Bewegung ohne Begrüßung: keine Antwort, keine Sitzung.
    let mv = Frame {
        kind: frame::TYPE_MOVE,
        flags: 0,
        seq: 0,
        ack: 0,
        body: b"{\"pos\":[1,2,3]}".to_vec(),
    };
    assert!(host
        .handle_packet("127.0.0.1:6002", &mv.encode())
        .is_empty());
    assert_eq!(host.clients(), 0);
    // Hello ohne Beobachter: abgelehnt.
    let leer = Frame {
        kind: frame::TYPE_HELLO,
        flags: 0,
        seq: 0,
        ack: 0,
        body: b"{}".to_vec(),
    };
    assert!(host
        .handle_packet("127.0.0.1:6003", &leer.encode())
        .is_empty());
    assert_eq!(host.clients(), 0);
}

#[test]
fn stummer_kunde_faellt_nach_der_idle_schwelle() {
    let mut host = Host::new(0.0, 50);
    let (addr, bytes) = hello_packet("127.0.0.1:5004", 1000.0, 1, 0);
    host.handle_packet(&addr, &bytes);
    assert_eq!(host.clients(), 1);
    for _ in 0..re_net::host::IDLE_TICKS {
        host.pump();
    }
    assert_eq!(
        host.clients(),
        1,
        "knapp unter der Schwelle bleibt der Kunde"
    );
    host.pump(); // einer drüber: fallen
    assert_eq!(host.clients(), 0, "stummer Kunde fällt nach idle_ticks");
}

#[test]
fn ansicht_und_gastgeber_bleiben_gleichlauf() {
    // Der klassische Tanz: Schnappschuss, Takt-Deltas, Voll-Anforderung —
    // die Ansicht muss der Wahrheit folgen.
    let mut host = Host::new(0.0, 50);
    host.set_entity(Entity {
        id: 100,
        kind: 1,
        team: 0,
        alive: true,
        pos: [5.0, 0.0, 0.0],
        radius: 0.5,
        layer: 1,
    });
    host.set_entity(Entity {
        id: 101,
        kind: 2,
        team: 1,
        alive: true,
        pos: [50.0, 0.0, 0.0],
        radius: 1.0,
        layer: 1,
    });
    let (addr, bytes) = hello_packet("127.0.0.1:5005", 100.0, 1, 0);
    let begruessung = host.handle_packet(&addr, &bytes);
    let mut view = View::new();
    let mut asm = Assembler::default();
    for p in &begruessung {
        let f = Frame::decode(&p.bytes).unwrap();
        if f.kind != frame::TYPE_SNAPSHOT {
            continue;
        }
        let (body, _gap) = asm.push(&f);
        let body = body.expect("einzelteil");
        let (tick, ents) = codec::decode_snapshot(&body).unwrap();
        view.apply_snapshot(tick, &ents);
    }
    assert!(view.is_seeded());
    assert!(view.get(100).is_some() && view.get(101).is_some());

    // Die Welt bewegt 100 fort und entfernt 101.
    let mut fortschritt = 5.0f64;
    for _ in 0..3 {
        fortschritt += 2.0;
        host.move_entity(100, [fortschritt, 0.0, 0.0]);
        host.remove_entity(101);
        apply_pumps(&mut host, &mut view, &mut asm);
        assert_eq!(view.get(100).unwrap().pos[0], fortschritt);
        assert!(
            view.get(101).is_none(),
            "entfernte Einheit muss aus der Ansicht verschwinden"
        );
    }

    // fullreq: der nächste Takt bringt statt des Deltas einen Voll-Schnappschuss.
    let req = Frame {
        kind: frame::TYPE_FULLREQ,
        flags: 0,
        seq: 7,
        ack: 0,
        body: Vec::new(),
    };
    host.handle_packet(&addr, &req.encode());
    let pumpe = host.pump();
    assert_eq!(pumpe.len(), 1);
    let f = Frame::decode(&pumpe[0].bytes).unwrap();
    assert_eq!(
        f.kind,
        frame::TYPE_SNAPSHOT,
        "nach fullreq kommt ein Voll-Bild"
    );
    let (tick, ents) = codec::decode_snapshot(&f.body).unwrap();
    view.apply_snapshot(tick, &ents);
    assert_eq!(view.tick(), tick);
    assert_eq!(view.len(), 2, "100 + eigener Avatar");

    // Und das Delta danach trifft eine gesunde Basis.
    host.move_entity(100, [fortschritt + 3.0, 0.0, 0.0]);
    apply_pumps(&mut host, &mut view, &mut asm);
    assert_eq!(view.get(100).unwrap().pos[0], fortschritt + 3.0);
}

fn apply_pumps(host: &mut Host, view: &mut View, asm: &mut Assembler) {
    for p in host.pump() {
        let f = Frame::decode(&p.bytes).unwrap();
        if f.kind != frame::TYPE_DELTA {
            continue;
        }
        let (body, _gap) = asm.push(&f);
        let Some(body) = body else { continue };
        let d = codec::decode_delta(&body).expect("Host schreibt gültige Deltas");
        view.apply_delta(&d).expect("Delta auf gesunder Basis");
    }
}

// ── Interest-Gesetz (Rust-Referenz, Paragrahentreu zu Go) ────────────

#[test]
fn klemme_holt_die_naechsten_und_ordnet_ids() {
    let ents: Vec<Entity> = (0..10)
        .map(|i| Entity {
            id: i,
            kind: 0,
            team: 0,
            alive: true,
            pos: [i as f64, 0.0, 0.0],
            radius: 0.0,
            layer: 1,
        })
        .collect();
    let o = Observer {
        id: 0,
        pos: [0.0; 3],
        range: 100.0,
        layers: 1,
        team: 0,
        team_vision: false,
        max: 4,
    };
    assert_eq!(interest::visible(&o, &ents), vec![0, 1, 2, 3]);
    // Gleichstände nach Abstand brechen über die ID (negative Achse).
    let spieg = vec![
        Entity {
            id: 9,
            kind: 0,
            team: 0,
            alive: true,
            pos: [3.0, 0.0, 0.0],
            radius: 0.0,
            layer: 1,
        },
        Entity {
            id: 4,
            kind: 0,
            team: 0,
            alive: true,
            pos: [-3.0, 0.0, 0.0],
            radius: 0.0,
            layer: 1,
        },
    ];
    let o2 = Observer {
        id: 0,
        pos: [0.0; 3],
        range: 3.0,
        layers: 1,
        team: 0,
        team_vision: false,
        max: 1,
    };
    assert_eq!(interest::visible(&o2, &spieg), vec![4]);
    // max = 0 heißt unbegrenzt.
    let o3 = Observer { max: 0, ..o2 };
    assert_eq!(interest::visible(&o3, &spieg), vec![4, 9]);
}

#[test]
fn tote_und_geistersicht_wie_go() {
    let ents = vec![
        Entity {
            id: 1,
            kind: 0,
            team: 3,
            alive: false,
            pos: [0.0; 3],
            radius: 0.0,
            layer: 1,
        },
        Entity {
            id: 2,
            kind: 0,
            team: 4,
            alive: false,
            pos: [1.0; 3],
            radius: 0.0,
            layer: 1,
        },
        Entity {
            id: 3,
            kind: 0,
            team: 3,
            alive: true,
            pos: [2.0; 3],
            radius: 0.0,
            layer: 1,
        },
    ];
    let ohne_geist = Observer {
        id: 0,
        pos: [0.0; 3],
        range: 50.0,
        layers: 1,
        team: 3,
        team_vision: false,
        max: 0,
    };
    assert_eq!(interest::visible(&ohne_geist, &ents), vec![3]);
    let geist = Observer {
        team_vision: true,
        ..ohne_geist
    };
    assert_eq!(
        interest::visible(&geist, &ents),
        vec![1, 3],
        "nur die eigene Farbe als Geist"
    );
}

#[test]
fn ansicht_sortiert_unabhaengig_von_der_ankunft() {
    fn e(id: u64) -> Entity {
        Entity {
            id,
            kind: 0,
            team: 0,
            alive: true,
            pos: [0.0; 3],
            radius: 0.0,
            layer: 1,
        }
    }
    let mut v = View::new();
    v.apply_snapshot(1, &[e(30), e(10), e(20)]);
    let ids: Vec<u64> = v.entities().map(|x| x.id).collect();
    assert_eq!(
        ids,
        [10, 20, 30],
        "Ankunftsreihenfolge darf die Sicht nicht ordnen"
    );
}
