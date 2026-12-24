//! Die Tore von M29 Kiste 1: Vorhersage und Rückspulen (`re_net::rollback`).
//!
//! Beweis-Stoff ist ein zweidimensionaler Kugel-Verkehr mit ganzzahliger
//! Arithmetik — jede Bahn ist damit exakt und wiederholbar. Ein
//! *Gastgeber-Zwilling* fährt den ganzen Eingabe-Strom rückstandsfrei
//! (alle Eingaben vor dem Takt notiert, also ohne jede Schätzung); ein
//! *Kunden-Zwilling* eilt voraus und rollt nach. Beide müssen an der
//! Spitze denselben Stand treffen — die Determinismus-Doktrin, Tor für Tor.

use re_net::rollback::{decode_inputs, encode_inputs, Input, InputError, Replica};

/// Der Spiel-Stand: zwei Kugeln bei ganzzahliger Position.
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

/// Ein Schritt: je Eingabe schiebt ihre Bit-Geschwindigkeit die zugehörige
/// Kugel (Spieler 0 -> Kugel 0, Spieler 1 -> Kugel 1). Der Takt selbst ist
/// für dieses Spiel gleichgültig, wird aber gelesen, damit die Signatur
/// `FnMut(Takt, &[Eingabe], &Stand) -> Stand` geübt ist.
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

/// Der Gastgeber-Fahrplan: je Takt beide Eingaben, dann ein Schritt.
/// Kein Takt wird geschätzt, nichts muss je zurückgespult werden.
fn gastgeber(takte: u64) -> Verkehr {
    let mut lauf = Replica::new(Verkehr::ruhe(), 8, schritt);
    for t in 1..=takte {
        lauf.note(eingabe(0, t, t as i8, 1));
        lauf.note(eingabe(1, t, -1, t as i8));
        lauf.advance();
    }
    assert_eq!(lauf.guesses(), 0, "der Gastgeber rät nie");
    assert_eq!(lauf.rewinds(), 0, "der Gastgeber rollt nie zurück");
    assert_eq!(lauf.stale(), 0, "beim Gastgeber verjährt nichts");
    lauf.state().clone()
}

#[test]
fn kunde_holt_ein_und_endet_bytegleich_wie_der_gastgeber() {
    // Der Kunde eilt zwei Takt voraus und notiert jede Eingabe erst,
    // nachdem sie auf der Leitung nachträglich ankommt.
    let takte = 24;
    let gast = gastgeber(takte);

    let mut kunde = Replica::new(Verkehr::ruhe(), 8, schritt);
    for vorlauf in 0..takte {
        if vorlauf >= 2 {
            let t = vorlauf - 1;
            kunde.note(eingabe(0, t, t as i8, 1));
            kunde.note(eingabe(1, t, -1, t as i8));
        }
        kunde.advance();
    }
    // Die letzten beiden Eingaben nachliefern.
    for t in (takte - 1)..=takte {
        kunde.note(eingabe(0, t, t as i8, 1));
        kunde.note(eingabe(1, t, -1, t as i8));
    }

    assert_eq!(
        kunde.state(),
        &gast,
        "Vorhersage plus Rückspul-Arbeit muss exakt die Gastgeber-Bahn treffen"
    );
    assert!(kunde.guesses() > 0, "der Kunde hat vorgelaufen und geraten");
    assert!(
        kunde.rewinds() > 0,
        "und hat mindestens einmal zurückgespult"
    );
    assert_eq!(kunde.tick(), takte);
}

#[test]
fn rueckspul_arbeit_ist_nicht_umsonst_deterministisch() {
    // Derselbe Kunde-Fahrplan, zweimal gefahren, backt bitgleich —
    // sortierte Wahrheitstafel statt Hash-Glück.
    let fahrplan = |takte: u64| {
        let mut kunde = Replica::new(Verkehr::ruhe(), 8, schritt);
        let mut spur = Vec::new();
        for t in 1..=takte {
            kunde.note(eingabe(0, t, (t % 5) as i8, -1));
            kunde.advance();
            if t % 3 == 0 {
                kunde.note(eingabe(1, t, 1, (t % 4) as i8));
            }
            spur.push(kunde.state().clone());
        }
        spur
    };
    assert_eq!(fahrplan(20), fahrplan(20), "Nachbacken ist bitgleich");
}

#[test]
fn spaete_eingabe_korrigiert_nur_den_eigenen_lauf() {
    // Zwei Spieler: der eine ist pünktlich, der andere spät. Der
    // Gastgeber fährt beide pünktlich; der Kunde lässt Spieler 1 stets
    // einen Takt verziehen und holt am Ende auf.
    let gast = gastgeber(10);
    let mut kunde = Replica::new(Verkehr::ruhe(), 8, schritt);
    for t in 1..=10 {
        kunde.note(eingabe(0, t, t as i8, 1)); // pünktig
        kunde.advance();
        if t > 1 {
            kunde.note(eingabe(1, t - 1, -1, (t - 1) as i8)); // ein Takt spät
        }
    }
    kunde.note(eingabe(1, 10, -1, 10));
    assert_eq!(kunde.state(), &gast);
}

#[test]
fn verjaehrte_korrektur_zaehlt_statt_zu_panikieren() {
    // Ein enges Fenster: eine Korrektur, die tiefer liegt als die
    // Geschichte reicht, darf nie nachgespielt werden — sie zählt nur.
    let mut kunde = Replica::new(Verkehr::ruhe(), 2, schritt);
    kunde.note(eingabe(0, 1, 1, 1));
    kunde.advance(); // takt 1
    kunde.advance(); // takt 2
    kunde.advance(); // takt 3, boden = 1
                     // Takt 1 ist noch gerade erreichbar; eine Korrektur darunter (Takt 0)
                     // wäre verjährt. Wir erzwingen Verjährung über die Spitze hinweg.
    for _ in 0..6 {
        kunde.advance();
    }
    let vorher = kunde.state().clone();
    let alte_stale = kunde.stale();
    kunde.note(eingabe(0, 1, 9, 9)); // Takt 1 liegt weit unter dem Boden
    assert_eq!(
        kunde.stale(),
        alte_stale + 1,
        "die verjährte Korrektur zählt still"
    );
    assert_eq!(kunde.state(), &vorher, "und rührt den Stand nicht an");
}

#[test]
fn vorwaerts_siegel_wirft_die_alte_geschichte() {
    // Der Gastgeber bestätigt einen Stand, der weiter liegt als die
    // Kunde-Spitze (der Gast eilte voraus): das Siegel springt nach vorn.
    let mut kunde = Replica::new(Verkehr::ruhe(), 4, schritt);
    kunde.advance();
    kunde.advance();
    assert_eq!(kunde.tick(), 2);
    let wahr = Verkehr {
        kugeln: vec![(7, 7), (7, 7)],
    };
    assert!(kunde.confirm(10, &wahr), "ferner Takt versetzt das Siegel");
    assert_eq!(kunde.tick(), 10);
    assert_eq!(kunde.state(), &wahr);
}

#[test]
fn eingabe_strom_schreibt_und_liest_rund() {
    let menge = vec![
        eingabe(1, 5, -3, 4),
        eingabe(0, 5, 2, -1),
        eingabe(0, 9, 0, 0),
    ];
    let bytes = encode_inputs(&menge);
    let zurueck = decode_inputs(&bytes).expect("rundgang");
    // Sortiert nach (spieler, takt): 0/5, 0/9, 1/5.
    assert_eq!(
        zurueck,
        vec![
            eingabe(0, 5, 2, -1),
            eingabe(0, 9, 0, 0),
            eingabe(1, 5, -3, 4),
        ]
    );
    // Einfüge-Ordnung ändert die Bytes nicht: die Menge ist kanonisch.
    let umgeworfen = vec![
        eingabe(0, 9, 0, 0),
        eingabe(1, 5, -3, 4),
        eingabe(0, 5, 2, -1),
    ];
    assert_eq!(encode_inputs(&menge), encode_inputs(&umgeworfen));
}

#[test]
fn strenge_decoder_verwerfen_zerruettetes() {
    // Leere Folge kodiert zu einem Zähler-Null-Byte und liest leer zurück.
    assert_eq!(decode_inputs(&encode_inputs(&[])).unwrap(), vec![]);

    let heil = encode_inputs(&[eingabe(0, 1, 1, 2)]);

    // Abgeschnitten: mitten in einem Varint-Feld enden.
    assert_eq!(
        decode_inputs(&heil[..2]),
        Err(InputError::Truncated),
        "ein Feld ohne Ende ist Abschnitt, keine Bombe"
    );
    // Reste anhängen.
    let mut mit_resten = heil.clone();
    mit_resten.push(0xAA);
    assert_eq!(decode_inputs(&mit_resten), Err(InputError::Trailing));

    // Allokationsbombe: ein Längenfeld, das mehr verspricht als folgt.
    let bombe = vec![1, 0, 1, 127];
    assert_eq!(decode_inputs(&bombe), Err(InputError::Bomb));
}
