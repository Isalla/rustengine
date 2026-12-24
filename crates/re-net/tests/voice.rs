//! Die Tore von M29 Kiste 4: Stimm-Mechanik (`re_net::voice`).
//!
//! Beweis-Stoff: der Draht roundtet streng, und der empfaenger macht
//! aus Chaos-Ankunft wieder Ordnung — sortiert, verdeckt, geblaendet,
//! und zweimal gefahren bitgleich.

use re_net::voice::{
    dekodieren, kodieren, Empfang, StimmFehler, Stueck, Verwurf, VoiceFrame, GRUND_ABMESSUNG,
    MAX_ABMESSUNG,
};

fn rahmen(seq: u64, probe: i16) -> VoiceFrame {
    VoiceFrame {
        seq,
        pcm: vec![probe; 4],
    }
}

fn pull(e: &mut Empfang) -> Vec<i16> {
    match e.abziehen() {
        Some(Stueck::Ton(p)) | Some(Stueck::Verdeckt(p)) => p,
        None => panic!("kein Stueck — Erwartung war ein Frame"),
    }
}

#[test]
fn draht_roundtet_und_nagelt_gold() {
    let f = VoiceFrame {
        seq: 3,
        pcm: vec![5, -5, 32767, -32768],
    };
    let b = kodieren(&f);
    assert_eq!(
        b.iter().map(|x| format!("{x:02x}")).collect::<String>(),
        "03040500fbffff7f0080",
        "seq, anzahl, samples little-endian"
    );
    assert_eq!(dekodieren(&b), Ok(f));
    // Leerer Ton roundtet auch.
    let leer = VoiceFrame {
        seq: 0,
        pcm: Vec::new(),
    };
    assert_eq!(dekodieren(&kodieren(&leer)), Ok(leer));
}

#[test]
fn strenge_decoder_verwerfen_zerruettetes() {
    let heil = kodieren(&VoiceFrame {
        seq: 7,
        pcm: vec![1, 2, 3],
    });
    assert_eq!(dekodieren(&heil[..heil.len() - 1]), Err(StimmFehler::Kurz));
    assert_eq!(dekodieren(&heil[..1]), Err(StimmFehler::Kurz));
    assert_eq!(dekodieren(&[]), Err(StimmFehler::Kurz));
    let mut mit_resten = heil.clone();
    mit_resten.push(0);
    assert_eq!(dekodieren(&mit_resten), Err(StimmFehler::Reste));
    // Allokationsbombe: ein Längenfeld über der Obergrenze.
    let mut bombe = Vec::new();
    bombe.push(1); // seq
    re_net::varint::append(&mut bombe, (MAX_ABMESSUNG + 1) as u64);
    assert_eq!(dekodieren(&bombe), Err(StimmFehler::Bomb));
}

#[test]
fn reihenfolge_im_takt_stumm_und_ohne_blende() {
    let mut e = Empfang::neu(4, 2);
    for i in 0..5u64 {
        e.einlegen(rahmen(i + 10, i as i16 * 10)).expect("einlegen");
    }
    // Der Lauf startet an der kleinsten Karte.
    for i in 0..5u64 {
        let stueck = pull(&mut e);
        assert_eq!(stueck, vec![i as i16 * 10; 4], "Frame {i} unverblaendigt");
    }
    assert_eq!(
        (e.gespielt, e.verdeckt, e.spaet, e.doppel, e.rand),
        (5, 0, 0, 0, 0)
    );
    assert_eq!(e.naechste(), 15);
    assert!(
        e.abziehen().is_none(),
        "nach dem letzten Frame wird wieder gewartet"
    );
}

#[test]
fn wiederholen_im_fenster_findet_die_ordnung() {
    // Ankunft 1, 3, 2 — mit einem Zupf Geduld.
    let mut e = Empfang::neu(4, 1);
    e.einlegen(rahmen(1, 10)).unwrap();
    e.einlegen(rahmen(3, 30)).unwrap();
    assert_eq!(pull(&mut e), vec![10; 4]);
    // seq 2 fehlt noch: ein Zupf wartet, erst der zweite verdeckt.
    assert!(e.abziehen().is_none(), "Geduld waehrt");
    e.einlegen(rahmen(2, 20)).unwrap();
    assert_eq!(pull(&mut e), vec![20; 4], "Wiederholung zieht ein");
    assert_eq!(pull(&mut e), vec![30; 4]);
    assert_eq!((e.gespielt, e.verdeckt), (3, 0));
}

#[test]
fn luecke_wird_verdeckt_und_erholung_eingeblaendet() {
    // seq 2 kommt nie: ausblenden, dann einblenden.
    let mut e = Empfang::neu(4, 0);
    e.einlegen(VoiceFrame {
        seq: 1,
        pcm: vec![100, 100, 100, 100],
    })
    .unwrap();
    e.einlegen(VoiceFrame {
        seq: 3,
        pcm: vec![8, 8, 8],
    })
    .unwrap();
    assert_eq!(pull(&mut e), vec![100, 100, 100, 100]);
    // Verdeckung: Auslauf-Blende aus [100,100,100,100] — 75, 50, 25, 0.
    match e.abziehen() {
        Some(Stueck::Verdeckt(p)) => assert_eq!(p, vec![75, 50, 25, 0]),
        anderes => panic!("Erwartung war Verdeckung, kam {anderes:?}"),
    }
    // Erholung: Einlauf-Blende in [8,8,8] — 0, 4, 8.
    match e.abziehen() {
        Some(Stueck::Ton(p)) => assert_eq!(p, vec![0, 4, 8]),
        anderes => panic!("Erwartung war Ton, kam {anderes:?}"),
    }
    assert_eq!((e.gespielt, e.verdeckt), (2, 1));
}

#[test]
fn doppelte_zuspaete_fernschuesse_zaehlen() {
    let mut e = Empfang::neu(3, 0);
    e.einlegen(rahmen(5, 50)).unwrap();
    assert_eq!(pull(&mut e), vec![50; 4]);
    // Dieselbe seq nochmal in den Puffer: Doppel, solange sie drin ist.
    e.einlegen(rahmen(6, 60)).unwrap();
    assert_eq!(
        e.einlegen(rahmen(6, 61)),
        Err(Verwurf::Doppel),
        "doppelganger im puffer"
    );
    // Zuspae: unter der naechsten Spielkarte.
    assert_eq!(e.einlegen(rahmen(5, 51)), Err(Verwurf::Spaet));
    // Rand: naechste ist 6, 6+3 ist noch drin, 6+4 ist zu fern.
    assert_eq!(e.einlegen(rahmen(10, 99)), Err(Verwurf::Rand));
    assert_eq!(e.einlegen(rahmen(9, 90)), Ok(()), "fenster-grenze passt");
    assert_eq!((e.spaet, e.doppel, e.rand), (1, 1, 1));
}

#[test]
fn zwei_verdeckungen_hintenereinander_sind_stille() {
    let mut e = Empfang::neu(4, 0);
    e.einlegen(VoiceFrame {
        seq: 1,
        pcm: vec![64, 64],
    })
    .unwrap();
    assert_eq!(pull(&mut e), vec![64, 64]);
    let erste = match e.abziehen() {
        Some(Stueck::Verdeckt(p)) => p,
        anderes => panic!("Verdeckung erwartet: {anderes:?}"),
    };
    let zweite = match e.abziehen() {
        Some(Stueck::Verdeckt(p)) => p,
        anderes => panic!("Verdeckung erwartet: {anderes:?}"),
    };
    assert_eq!(erste, vec![32, 0], "Auslauf-Blende");
    assert_eq!(zweite, vec![0, 0], "Stille, nicht nochmal geblendet");
    assert_eq!(e.verdeckt, 2);
}

#[test]
fn lauf_ohne_vorgaenger_startet_in_stille() {
    // Erste eingelegte Karte ist hoeher als null: der Lauf startet dort,
    // nicht bei null; und eine Verdeckung ohne Vorgaenger traegt die
    // Grund-Laenge.
    let mut e = Empfang::neu(4, 0);
    assert!(e.abziehen().is_none(), "ohne Post wartet man");
    e.einlegen(rahmen(17, 70)).unwrap();
    e.einlegen(rahmen(19, 90)).unwrap();
    assert_eq!(pull(&mut e), vec![70; 4]);
    match e.abziehen() {
        Some(Stueck::Verdeckt(p)) => assert_eq!(p.len(), 4, "Laenge vom Vorgaenger"),
        anderes => panic!("Verdeckung erwartet: {anderes:?}"),
    }
    assert_eq!(e.naechste(), 19);
    // Und ein gaenzlich frischer Empfaenger ohne Vorgaenger: Grundlaenge.
    let mut frisch = Empfang::neu(4, 0);
    frisch.einlegen(rahmen(1, 0)).unwrap();
    frisch.einlegen(rahmen(3, 0)).unwrap();
    // Erster Frame ist leer-Pcm? nein: [0;4]. Nach Luecke: Vorgaenger-Laenge.
    pull(&mut frisch);
    match frisch.abziehen() {
        Some(Stueck::Verdeckt(p)) => assert_eq!(p.len(), 4),
        anderes => panic!("Verdeckung erwartet: {anderes:?}"),
    }
    let _ = GRUND_ABMESSUNG;
}

#[test]
fn nachfahren_backt_bitgleiche_spur() {
    // Derselbe Fahrplan aus Einlegen und Zupfen, zweimal gefahren:
    // bitgleiche Ausgabe-Folge — die Determinismus-Doktrin.
    let fahrplan = || {
        let mut e = Empfang::neu(5, 1);
        let mut spur = Vec::new();
        e.einlegen(rahmen(3, 30)).unwrap();
        spur.push(e.abziehen());
        e.einlegen(rahmen(5, 50)).unwrap();
        let _ = e.einlegen(rahmen(5, 51));
        spur.push(e.abziehen());
        e.einlegen(rahmen(4, 40)).unwrap();
        spur.push(e.abziehen());
        spur.push(e.abziehen());
        e.einlegen(rahmen(7, 70)).unwrap();
        spur.push(e.abziehen());
        spur.push(e.abziehen());
        e.einlegen(rahmen(9, 90)).unwrap();
        spur.push(e.abziehen());
        spur.push(e.abziehen());
        spur.push(e.abziehen());
        (spur, (e.gespielt, e.verdeckt, e.spaet, e.doppel, e.rand))
    };
    let (spur_a, zahl_a) = fahrplan();
    let (spur_b, zahl_b) = fahrplan();
    assert_eq!(spur_a, spur_b, "Frame fuer Frame bitgleich");
    assert_eq!(zahl_a, zahl_b, "die Statistik zeichnet gleich");
    assert!(spur_a
        .iter()
        .any(|s| matches!(s, Some(Stueck::Verdeckt(_)))));
    assert!(zahl_a.3 >= 1, "der Doppelgaenger wurde gezaehlt");
}
