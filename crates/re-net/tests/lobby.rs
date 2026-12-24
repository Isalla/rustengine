//! Die Tore von M29 Kiste 2: Wartezimmer (`re_net::lobby`).
//!
//! Beweis-Stoff ist die Mechanik: findbare, betretbare, verlassbare
//! Sitzungen mit Protokoll — und der eiserne Satz, dass dieselbe
//! Befehlsfolge bitgleiche Antworten backt, Auslage nach
//! (name, id) sortiert, und kein Schlüssel je auf die Leitung rutscht.

use re_net::lobby::{lese_befehl, schluessel_gleich, Befehl, Filter, Lobby, LobbyFehler, MAX_NAME};

fn zeile(b: &[u8]) -> String {
    String::from_utf8(b.to_vec()).expect("unsere Antworten sind UTF-8")
}

fn join(sitzung: u64, spieler: &str, geheim: &str) -> Vec<u8> {
    format!("{{\"op\":\"lobby_join\",\"player\":\"{spieler}\",\"secret\":\"{geheim}\",\"session\":{sitzung}}}\n")
        .into_bytes()
}

#[test]
fn gluecksweg_und_protokollspur() {
    let mut lobb = Lobby::neu();
    let id = lobb
        .erzeugen("porthall", "nord", 3, "ada", b"")
        .expect("erzeugen");
    assert_eq!(id, 1);
    lobb.beitreten(1, "bruno", b"").expect("beitreten");
    lobb.beitreten(1, "clara", b"").expect("beitreten");
    assert_eq!(lobb.sicht(id).expect("sicht").spieler, 3);
    assert_eq!(lobb.verlassen(id, "bruno"), Ok(()));
    assert_eq!(
        lobb.sicht(id).expect("sicht nach abschied").spieler,
        2,
        "ausgetreten, nicht geschlossen"
    );
    // Der Besitzer geht: die Runde schließt, Beitritte danach sind Fehler.
    assert_eq!(lobb.verlassen(id, "ada"), Ok(()));
    assert_eq!(lobb.sicht(id), None);
    assert_eq!(lobb.beitreten(id, "dana", b""), Err(LobbyFehler::Unbekannt));

    let folgen: Vec<u64> = lobb.protokoll().iter().map(|e| e.seq).collect();
    assert_eq!(folgen, vec![1, 2, 3, 4, 5, 6, 7], "seq monoton, lückenlos");
    use re_net::lobby::Ereignis::*;
    let art: Vec<&str> = lobb
        .protokoll()
        .iter()
        .map(|e| match e.ereignis {
            Erstellt { .. } => "erstellt",
            Beigetreten { .. } => "bei",
            Verlassen { .. } => "weg",
            Geschlossen { .. } => "zu",
        })
        .collect();
    assert_eq!(
        art,
        vec!["erstellt", "bei", "bei", "bei", "weg", "weg", "zu"],
        "erzeugen zaehlt den Besitzer-Beitritt mit"
    );
}

#[test]
fn abweisungen_sind_fehler_nie_winke() {
    let mut lobb = Lobby::neu();
    let id = lobb
        .erzeugen("arena", "sued", 2, "ada", b"offen")
        .expect("erzeugen");
    assert_eq!(
        lobb.beitreten(id, "bruno", b""),
        Err(LobbyFehler::Schluessel),
        "ohne Schluessel keine Tuer"
    );
    assert_eq!(
        lobb.beitreten(id, "bruno", b"offenx"),
        Err(LobbyFehler::Schluessel)
    );
    lobb.beitreten(id, "bruno", b"offen").expect("paar");
    assert_eq!(
        lobb.beitreten(id, "clara", b"offen"),
        Err(LobbyFehler::Voll),
        "zwei sind zwei"
    );
    assert_eq!(
        lobb.beitreten(id, "ada", b"offen"),
        Err(LobbyFehler::Doppelt),
        "derselbe name zweimal"
    );
    assert_eq!(lobb.beitreten(id, "", b"offen"), Err(LobbyFehler::Name));
    assert_eq!(
        lobb.beitreten(id, &"y".repeat(MAX_NAME + 1), b"offen"),
        Err(LobbyFehler::Name)
    );
    assert_eq!(lobb.verlassen(id, "nobody"), Err(LobbyFehler::Abwesend));
    assert_eq!(
        lobb.erzeugen("x", "", 2, "ada", b""),
        Err(LobbyFehler::Region)
    );
    assert_eq!(
        lobb.erzeugen("x", "nord", 0, "ada", b""),
        Err(LobbyFehler::Grenze)
    );
    assert_eq!(
        lobb.erzeugen("x", "nord", 9999, "ada", b""),
        Err(LobbyFehler::Grenze)
    );
    // Abgewiesene Versuche hinterlassen keine Protokoll-Spur: nur
    // erstellt + zwei echte Beitritte (ada, bruno).
    assert_eq!(lobb.protokoll().len(), 3);
}

#[test]
fn auslage_ist_kanonisch_sortiert() {
    // Die Auslage haengt an (name, id), nicht an der Einfuege-Ordnung
    // des Ordners — und derselbe Fahrplan, zweimal gefahren, backt
    // dieselbe Spur (Determinismus-Doktrin).
    let fahrplan = |namen: &[&str]| {
        let mut l = Lobby::neu();
        for n in namen {
            l.erzeugen(n, "nord", 4, "ada", b"").expect("erzeugen");
        }
        l.suchen(&Filter::default())
            .iter()
            .map(|x| format!("{}/{}", x.name, x.id))
            .collect::<Vec<_>>()
            .join(",")
    };
    let spur = fahrplan(&["delta", "alpha", "charlie", "beta", "alpha"]);
    assert_eq!(
        spur, "alpha/2,alpha/5,beta/4,charlie/3,delta/1",
        "Name vor Kennung, beide aufsteigend"
    );
    assert_eq!(
        spur,
        fahrplan(&["delta", "alpha", "charlie", "beta", "alpha"])
    );
    // Der Name zieht, auch wenn die Kennung dagegen spricht:
    assert_eq!(
        fahrplan(&["b", "a"]),
        "a/2,b/1",
        "a ist juenger, steht aber vorn"
    );
}

#[test]
fn filter_seihen_und_kappen() {
    let mut lobb = Lobby::neu();
    lobb.erzeugen("porthall", "nord", 4, "ada", b"").unwrap();
    lobb.erzeugen("porthall privat", "nord", 4, "ada", b"geheim")
        .unwrap();
    lobb.erzeugen("sandkiste", "sued", 4, "ada", b"").unwrap();

    let vorwurf = Filter {
        praefix: "port".into(),
        ..Default::default()
    };
    assert_eq!(lobb.suchen(&vorwurf).len(), 2);

    let sued = Filter {
        praefix: String::new(),
        region: Some("sued".into()),
        nur_oeffentlich: false,
        hoechstens: 0,
    };
    let treffer = lobb.suchen(&sued);
    assert_eq!(treffer.len(), 1);
    assert_eq!(treffer[0].name, "sandkiste");

    let offen = Filter {
        praefix: String::new(),
        region: None,
        nur_oeffentlich: true,
        hoechstens: 0,
    };
    assert_eq!(lobb.suchen(&offen).len(), 2, "die private faellt weg");
    assert!(lobb.suchen(&offen).iter().all(|l| !l.privat));

    let einer = Filter {
        hoechstens: 1,
        ..Default::default()
    };
    assert_eq!(lobb.suchen(&einer).len(), 1, "cap kappt die Spitze");
    // Der Cap kappt nach der Sortierung: alpha-Ordnung bleibt erhalten.
    assert_eq!(lobb.suchen(&einer)[0].name, "porthall");
}

#[test]
fn jsonl_gold_nageln_die_antworten() {
    let mut lobb = Lobby::neu();
    let erstellt = lobb.anwenden(
        1,
        b"{\"op\":\"lobby_create\",\"max\":2,\"name\":\"port hall\",\"owner\":\"ada\",\"region\":\"nord\"}",
    );
    assert_eq!(
        zeile(&erstellt),
        "{\"ereignis\":\"lobby_created\",\"sitzung\":1,\"seq\":1}\n"
    );
    let beitritt = lobb.anwenden(2, &join(1, "bruno", ""));
    assert_eq!(
        zeile(&beitritt),
        "{\"ereignis\":\"lobby_joined\",\"sitzung\":1,\"seq\":2}\n"
    );
    let liste = lobb.anwenden(3, b"{\"op\":\"lobby_list\"}");
    assert_eq!(
        zeile(&liste),
        "{\"ereignis\":\"lobby_list\",\"lobbies\":[{\"id\":1,\"max\":2,\"name\":\"port hall\",\
         \"privat\":false,\"region\":\"nord\",\"spieler\":2}],\"seq\":3}\n"
    );
    let abweis = lobb.anwenden(4, &join(9, "ada", ""));
    assert_eq!(
        zeile(&abweis),
        "{\"ereignis\":\"error\",\"seq\":4,\"why\":\"unbekannt\"}\n"
    );
    // Fremder Koerper: error, der Strom laeuft weiter.
    let fremd = lobb.anwenden(5, b"{\"op\":\"weltall\"}");
    assert!(zeile(&fremd).contains("\"why\":\"fremd: weltall\""));
    let muell = lobb.anwenden(6, b"kein json");
    assert_eq!(
        zeile(&muell),
        "{\"ereignis\":\"error\",\"seq\":6,\"why\":\"op\"}\n"
    );
}

#[test]
fn schluessel_wohnen_nicht_auf_der_leitung() {
    let mut lobb = Lobby::neu();
    lobb.anwenden(
        1,
        b"{\"op\":\"lobby_create\",\"max\":4,\"name\":\"tresor\",\"owner\":\"ada\",\"region\":\"nord\",\"secret\":\"wortiger\"}",
    );
    let antwort = lobb.anwenden(2, b"{\"op\":\"lobby_list\"}");
    let text = String::from_utf8(antwort).expect("utf-8");
    assert!(text.contains("\"privat\":true"));
    assert!(
        !text.contains("wortiger"),
        "der schluessel steht nie in der auslage"
    );
    // Und der Vergleich selbst: gleich, ungleich, unterschiedlich lang.
    assert!(schluessel_gleich(b"wortiger", b"wortiger"));
    assert!(!schluessel_gleich(b"wortiger", b"wortige"));
    assert!(!schluessel_gleich(b"wortiger", b"wurtiger"));
    assert!(!schluessel_gleich(b"", b"x"));
    assert!(schluessel_gleich(b"", b""));
}

#[test]
fn flucht_und_felder_ueberleben_sonderlinge() {
    // Ein Name mit Anfuehrungszeichen und Escape muss die Runde
    // heil verlassen — auf der Leitung und beim Wiederlesen.
    let mut lobb = Lobby::neu();
    let cmd = b"{\"op\":\"lobby_create\",\"max\":2,\"name\":\"\\\"zitiert\\\"\",\"owner\":\"ada\\\\x\",\"region\":\"nord\"}";
    let b = lese_befehl(cmd).expect("zerlegen");
    match &b {
        Befehl::Erzeugen { name, besitzer, .. } => {
            assert_eq!(name, "\"zitiert\"");
            assert_eq!(besitzer, "ada\\x");
        }
        anderes => panic!("fremder befehl: {anderes:?}"),
    }
    lobb.anwenden(1, cmd);
    let liste = lobb.anwenden(2, b"{\"op\":\"lobby_list\"}");
    let text = zeile(&liste);
    assert!(
        text.contains("\"name\":\"\\\"zitiert\\\"\""),
        "escapes ueberleben die antwort: {text}"
    );
    // Und ein Beitritt mit Sonderlings-Namen durch die JSONL-Ebene.
    let bei = b"{\"op\":\"lobby_join\",\"player\":\"clara\",\"secret\":\"\",\"session\":1}";
    assert!(lese_befehl(bei).is_ok());
    let antwort = lobb.anwenden(3, bei);
    assert_eq!(
        zeile(&antwort),
        "{\"ereignis\":\"lobby_joined\",\"sitzung\":1,\"seq\":3}\n"
    );
}

#[test]
fn nachfahren_backt_bitgleiche_spur() {
    // Derselbe Fahrplan, zweimal gefahren: jede Antwort bytegleich,
    // das Protokoll zeichengleich — die Determinismus-Doktrin.
    let fahrplan = || {
        let mut lobb = Lobby::neu();
        let spur = vec![
            lobb.anwenden(
                1,
                b"{\"op\":\"lobby_create\",\"max\":3,\"name\":\"arena\",\"owner\":\"ada\",\"region\":\"west\",\"secret\":\"s1\"}",
            ),
            lobb.anwenden(2, &join(1, "bruno", "s1")),
            lobb.anwenden(3, &join(1, "clara", "")),
            lobb.anwenden(4, b"{\"op\":\"lobby_list\",\"public_only\":true}"),
            lobb.anwenden(5, b"{\"op\":\"lobby_list\",\"prefix\":\"are\"}"),
            lobb.anwenden(
                6,
                b"{\"op\":\"lobby_leave\",\"player\":\"ada\",\"session\":1}",
            ),
        ];
        (spur, lobb.protokoll().to_vec())
    };
    let (spur_a, protokoll_a) = fahrplan();
    let (spur_b, protokoll_b) = fahrplan();
    assert_eq!(spur_a, spur_b, "Antwort fur Antwort bytegleich");
    assert_eq!(protokoll_a, protokoll_b, "das Protokoll zeichnet gleich");
    // Der fehlerhafte Beitritt (3) ohne Schluessel ist in der Spur:
    assert!(zeile(&spur_a[2]).contains("\"why\":\"schluessel\""));
}
