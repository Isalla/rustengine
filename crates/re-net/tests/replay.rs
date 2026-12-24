//! Die Tore von M29 Kiste 3: Nachspiele (`re_net::replay`).
//!
//! Beweis-Stoff ist derselbe Kugel-Verkehr wie in `tests/rollback.rs`:
//! Wer eine aufgezeichnete Eingabe-Folge durch denselben Lauf schickt
//! wie die Live-Partie, muss die Partie zeichengleich zurückbekommen —
//! und dieselbe Aufzeichnung muss bitgleich backen, so oft man will.

use re_net::replay::{backen, fahren, lesen, Kopf, ReplayError};
use re_net::rollback::{Input, Replica};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Verkehr {
    kugeln: Vec<(i32, i32)>,
}

impl Verkehr {
    fn ruhe() -> Self {
        Verkehr {
            kugeln: vec![(0, 0), (0, 0)],
        }
    }
}

fn schritt(_takt: u64, eingaben: &[Input], vorher: &Verkehr) -> Verkehr {
    let mut k = vorher.kugeln.clone();
    for e in eingaben {
        let vx = e.bits.first().copied().unwrap_or(0) as i8 as i32;
        let vy = e.bits.get(1).copied().unwrap_or(0) as i8 as i32;
        let i = e.player as usize;
        if i < k.len() {
            k[i].0 += vx;
            k[i].1 += vy;
        }
    }
    Verkehr { kugeln: k }
}

fn eingabe(spieler: u64, takt: u64, vx: i8, vy: i8) -> Input {
    Input {
        player: spieler,
        tick: takt,
        bits: vec![vx as u8, vy as u8],
    }
}

fn kopf() -> Kopf {
    Kopf {
        spiel: "porthall".to_string(),
        tick_rate: 20,
    }
}

fn partie(takte: u64) -> Vec<Input> {
    let mut v = Vec::new();
    for t in 1..=takte {
        v.push(eingabe(0, t, (t % 5) as i8 - 2, 1));
        v.push(eingabe(1, t, -1, (t % 4) as i8));
    }
    v
}

#[test]
fn aufzeichnung_rundet_und_backt_bitgleich() {
    let menge = partie(12);
    let a = backen(&kopf(), &menge).expect("backen");
    let b = backen(&kopf(), &menge).expect("Nachbacken");
    assert_eq!(a, b, "dieselbe Menge backt bitgleiche Bytes");
    // Auch in anderer Einfüge-Reihenfolge: die Tafel kanonisiert.
    let umgeworfen: Vec<Input> = menge.iter().rev().cloned().collect();
    assert_eq!(backen(&kopf(), &umgeworfen).unwrap(), a);

    let (kopf_z, menge_z) = lesen(&a).expect("lesen");
    assert_eq!(kopf_z, kopf());
    // Kanonisch sortiert nach (spieler, takt).
    assert_eq!(menge_z.len(), menge.len());
    assert!(menge_z
        .windows(2)
        .all(|w| (w[0].player, w[0].tick) < (w[1].player, w[1].tick)));
}

#[test]
fn golddaten_nageln_das_layout() {
    // Ein winziges Beispiel, Byte für Byte festgenagelt: eine Änderung
    // am Format kann nicht unbemerkt einziehen.
    let eine = vec![eingabe(1, 2, 7, -6)];
    let b = backen(
        &Kopf {
            spiel: "hi".into(),
            tick_rate: 10,
        },
        &eine,
    )
    .expect("backen");
    assert_eq!(
        hex(&b),
        "52504c3100000000\
         026869\
         0a\
         01\
         0102\
         0207fa\
         f2fd91a7a9dbd118",
        "RPL1-Gold: Magie, Name, Takt rate, Eingabe, Prüfsumme"
    );
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn doppelgaenger_und_takt_null_sind_fehler() {
    let doppel = vec![eingabe(0, 3, 1, 1), eingabe(0, 3, 2, 2)];
    assert_eq!(
        backen(&kopf(), &doppel),
        Err(ReplayError::Doppelt { player: 0, tick: 3 })
    );
    assert_eq!(
        backen(&kopf(), &[eingabe(0, 0, 1, 1)]),
        Err(ReplayError::TaktNull)
    );
}

#[test]
fn zerruettetes_endet_stets_als_fehler() {
    let heil = backen(&kopf(), &partie(4)).expect("backen");
    // Jeder einzelne Byte-Flip muss ein Fehler sein.
    for i in 0..heil.len() {
        let mut kaputt = heil.clone();
        kaputt[i] ^= 0x40;
        assert!(lesen(&kaputt).is_err(), "Flip an Byte {i} rutscht durch");
    }
    // Jede Abschneide-Stelle: Fehler, nie Panic.
    for i in 0..heil.len() {
        assert!(lesen(&heil[..i]).is_err(), "Abschnitt bei {i}");
    }
    // Reste anhängen.
    let mut mit_resten = heil.clone();
    mit_resten.push(0xAA);
    assert!(lesen(&mit_resten).is_err());
    let mut falsche_magie = heil.clone();
    falsche_magie[..8].copy_from_slice(b"XPL1\0\0\0\0");
    assert_eq!(lesen(&falsche_magie), Err(ReplayError::Magie));
    assert_eq!(lesen(b"kurz"), Err(ReplayError::Kurz));
}

#[test]
fn nachspiel_zeichnet_die_partie_zeichengleich_nach() {
    // Der Live-Lauf: pünktlich notiert, Takt für Takt geschritten.
    let menge = partie(20);
    let mut live = Replica::new(Verkehr::ruhe(), 8, schritt);
    let mut spur_live = Vec::new();
    for t in 1..=20u64 {
        for e in menge.iter().filter(|e| e.tick == t) {
            live.note(e.clone());
        }
        live.advance();
        spur_live.push(live.state().clone());
    }

    // Dasselbe aus der Aufzeichnung — durch das Format und zurück.
    let bytes = backen(&kopf(), &menge).expect("backen");
    let (kopf_z, menge_z) = lesen(&bytes).expect("lesen");
    assert_eq!(kopf_z.tick_rate, 20);
    let mut spule = Replica::new(Verkehr::ruhe(), 8, schritt);
    let geschritten = fahren(&mut spule, &menge_z);
    assert_eq!(geschritten, 20);
    assert_eq!(spule.state(), live.state(), "die Spitze trifft");

    // Und die ganze Spur: Takt für Takt, nicht nur am Ende. Der
    // decoded Strom, noch einmal pünktlich gefahren, muss dieselbe
    // Spur hinterlassen wie die Live-Partie.
    let bytes2 = backen(&kopf(), &menge).expect("Nachbacken bitgleich");
    assert_eq!(bytes, bytes2);
    let (_, noch_einmal) = lesen(&bytes2).expect("lesen");
    let mut spul = Replica::new(Verkehr::ruhe(), 8, schritt);
    let mut spur_spul = Vec::new();
    for t in 1..=20u64 {
        for e in noch_einmal.iter().filter(|e| e.tick == t) {
            spul.note(e.clone());
        }
        spul.advance();
        spur_spul.push(spul.state().clone());
    }
    assert_eq!(spur_spul, spur_live, "die Spur trifft Takt für Takt");
}

#[test]
fn leere_aufzeichnung_und_voraus_eilender_lauf() {
    // Leere Folge: backen, lesen, fahren — nichts bewegt sich.
    let leer = backen(&kopf(), &[]).expect("backen");
    let (kopf_z, menge_z) = lesen(&leer).expect("lesen");
    assert_eq!(kopf_z, kopf());
    assert!(menge_z.is_empty());
    let mut lauf = Replica::new(Verkehr::ruhe(), 8, schritt);
    assert_eq!(fahren(&mut lauf, &menge_z), 0);
    assert_eq!(lauf.tick(), 0);

    // Ein Lauf, der bereits über Takte hinweg ist, nimmt nur spätere
    // Eingaben auf — die früheren fallen still hinaus.
    let mut vorus = Replica::new(Verkehr::ruhe(), 8, schritt);
    vorus.advance();
    vorus.advance();
    let n = fahren(&mut vorus, &partie(5));
    assert_eq!(n, 3, "nur Takte 3..5 schreiten");
    assert_eq!(vorus.tick(), 5);
}
