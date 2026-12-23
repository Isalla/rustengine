//! Die Versions-Kette (M24, Kiste 3): das Ketten-Buch als Vertrag und
//! die Landkarte als ehrlich auflösbare Wegsuche.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use re_pack::kette::{self, Kante};
use re_pack::release::{self, Record};

static FOLGE: AtomicUsize = AtomicUsize::new(0);

fn ablage(name: &str) -> PathBuf {
    let n = FOLGE.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("re-pack-{name}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    p
}

fn satz(rel: &str, daten: &[u8]) -> Record {
    Record {
        path: rel.to_string(),
        sha256: re_pack::sha_of(daten)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
        size: daten.len() as u64,
    }
}

fn kante(patch: &str, basis: &str, archiv: &str, von: &str, nach: &str) -> Kante {
    Kante {
        patch: patch.to_string(),
        basis: basis.to_string(),
        archiv: archiv.to_string(),
        von: von.to_string(),
        nach: nach.to_string(),
    }
}

/// 64-stellige Stände aus Text bauen (nur Testsprache).
fn stand(text: &str) -> String {
    let summe = re_pack::sha_of(text.as_bytes());
    summe.iter().map(|b| format!("{b:02x}")).collect()
}

/// Kurzform (12 Hexstellen) — das Buch erlaubt beide Längen.
fn kurz(text: &str) -> String {
    stand(text)[..12].to_string()
}

#[test]
fn das_buch_goert_und_kommt_wied() {
    let dir = ablage("buch");
    fs::create_dir_all(&dir).unwrap();
    let weg = dir.join("kette.jsonl");
    let kanten = vec![
        kante("1.1.0", "1.0.0", "p/1.1.0.rpak", &stand("a"), &stand("b")),
        kante("1.2.0", "1.1.0", "p/1.2.0.rpak", &stand("b"), &stand("c")),
    ];
    kette::schreibe(&weg, &kanten).unwrap();
    let gelesen = kette::lese(&weg).unwrap();
    assert_eq!(gelesen.len(), 2);
    // Deterministisch sortiert: dieselbe Menge, gleiche Bytes.
    let text = fs::read_to_string(&weg).unwrap();
    let umgekehrt = {
        let mut r = kanten.clone();
        r.reverse();
        let zweiter = dir.join("zweiter.jsonl");
        kette::schreibe(&zweiter, &r).unwrap();
        fs::read_to_string(&zweiter).unwrap()
    };
    assert_eq!(
        text, umgekehrt,
        "die Buch-Reihenfolge ist nicht die Eingabe"
    );
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn das_buch_kennt_kein_mogeln() {
    // Unbekannter Schlüssel, falsches Semver, eigenes Echo, aufsteigender
    // Pfad — jede Zeile, die das Buch nicht lesen darf, liegt als Datei
    // vor und scheitert beim Lesen.
    let (aa, bb) = (kurz("aa"), kurz("bb"));
    let kaputt = [
        format!("{{\"patch\":\"1.1.0\",\"base\":\"1.0.0\",\"archive\":\"p.rpak\",\"from\":\"{aa}\",\"to\":\"{bb}\",\"muell\":\"x\"}}"),
        format!("{{\"patch\":\"1.1\",\"base\":\"1.0.0\",\"archive\":\"p.rpak\",\"from\":\"{aa}\",\"to\":\"{bb}\"}}"),
        format!("{{\"patch\":\"1.1.0\",\"base\":\"*\",\"archive\":\"p.rpak\",\"from\":\"{aa}\",\"to\":\"{aa}\"}}"),
        format!("{{\"patch\":\"1.1.0\",\"base\":\"1.0.0\",\"archive\":\"../p.rpak\",\"from\":\"{aa}\",\"to\":\"{bb}\"}}"),
        format!("{{\"patch\":\"1.1.0\",\"base\":\"1.0.0\",\"from\":\"{aa}\",\"to\":\"{bb}\"}}"),
        "das ist kein json".to_string(),
    ];
    let dir = ablage("lug");
    fs::create_dir_all(&dir).unwrap();
    for (nr, zeile) in kaputt.iter().enumerate() {
        let weg = dir.join(format!("lug-{nr}.jsonl"));
        fs::write(&weg, format!("{zeile}\n")).unwrap();
        assert!(
            kette::lese(&weg).is_err(),
            "die zeile muss scheitern: {zeile}"
        );
    }
    fs::remove_dir_all(&dir).ok();
    // Doppelte Kante: gleicher Ausgangsstand, gleiche Patch-Version.
    let doppelt = vec![
        kante("1.1.0", "1.0.0", "a.rpak", &kurz("aa"), &kurz("bb")),
        kante("1.1.0", "1.0.0", "b.rpak", &kurz("aa"), &kurz("cc")),
    ];
    assert!(kette::pruefe(&doppelt).is_err());
    // Erlaubt ist dagegen derselbe Stand mit verschiedenen Versionen
    // (eine Gabel, die zwei Wege aus einem Stand ziehen lässt).
    let gabel = vec![
        kante("1.1.0", "1.0.0", "a.rpak", &kurz("aa"), &kurz("bb")),
        kante("2.0.0", "1.0.0", "b.rpak", &kurz("aa"), &kurz("cc")),
    ];
    assert!(kette::pruefe(&gabel).is_ok());
}

#[test]
fn der_weg_findet_hops_und_sackgassen() {
    let (a, b, c, d) = (stand("a"), stand("b"), stand("c"), stand("d"));
    let kanten = vec![
        kante("1.1.0", "1.0.0", "p/1.1.0.rpak", &a, &b),
        kante("1.2.0", "*", "p/1.2.0.rpak", &b, &c),
    ];
    let pfad = kette::weg(&kanten, &a, &c).unwrap();
    assert_eq!(pfad.len(), 2);
    assert_eq!(pfad[0].kante.archiv, "p/1.1.0.rpak");
    assert_eq!(pfad[1].an, c);
    // Der erste Schritt ist eine Löschung wert: a passt nur zu Kante 1.
    assert!(
        kette::weg(&kanten, &c, &a).is_err(),
        "rückwärts zieht nichts"
    );
    // Ein Stand, den die Landkarte nicht kennt, ist eine Sackgasse mit
    // Namen — keine leere Liste und kein stiller Rückfall.
    let fehler = kette::weg(&kanten, &d, &c).unwrap_err().to_string();
    assert!(fehler.contains("kein weg"), "{fehler}");
    assert!(
        fehler.contains(&format!("{} -> {}", kette::kurz(&a), kette::kurz(&b))),
        "die Meldung muss die bekannte Landkarte nennen: {fehler}"
    );
}

#[test]
fn die_version_waehlt_den_kuerzesten_ast() {
    // Zwei Wege auf 1.3.0: ein Dreier-Sprung und eine Abkürzung über
    // eine Sammel-Kante. Die Antwort muss fest sein: der kürzeste Weg.
    let (a, b, c, z) = (stand("a"), stand("b"), stand("c"), stand("z"));
    let kanten = vec![
        kante("1.1.0", "1.0.0", "eins.rpak", &a, &b),
        kante("1.2.0", "1.1.0", "zwei.rpak", &b, &c),
        kante("1.3.0", "1.2.0", "drei.rpak", &c, &z),
        kante("1.3.0", "*", "sprung.rpak", &a, &z),
    ];
    let pfad = kette::weg_nach_version(&kanten, &a, "1.3.0").unwrap();
    assert_eq!(pfad.len(), 1, "die Abkürzung gewinnt: {pfad:?}");
    assert_eq!(pfad[0].kante.archiv, "sprung.rpak");
    // Die Landkarte kennt 9.9.9 nicht — und sagt das.
    let fehler = kette::weg_nach_version(&kanten, &a, "9.9.9")
        .unwrap_err()
        .to_string();
    assert!(fehler.contains("kennt keinen patch"), "{fehler}");
    // Ein Stand ohne Anschluss erreicht 1.2.0 nie.
    let fehler = kette::weg_nach_version(&kanten, &z, "1.2.0")
        .unwrap_err()
        .to_string();
    assert!(fehler.contains("nicht erreichbar"), "{fehler}");
}

#[test]
fn die_halte_folgen_dem_semver_tor() {
    use std::cmp::Ordering;
    assert_eq!(kette::folge("1.9.9", "1.10.0").unwrap(), Ordering::Less);
    assert_eq!(kette::folge("2.0.0", "1.99.99").unwrap(), Ordering::Greater);
    assert_eq!(kette::folge("1.0.0", "1.0.0").unwrap(), Ordering::Equal);
    // Vorab-Ausgaben liegen vor der Ausgabe; Build-Metadaten sind gleich.
    assert_eq!(kette::folge("1.0.0-rc.1", "1.0.0").unwrap(), Ordering::Less);
    assert_eq!(
        kette::folge("1.0.0+b1", "1.0.0+b2").unwrap(),
        Ordering::Equal
    );
    // Die Semver-Reihenfolge der Vorab-Kette, wie im Vertrag steht.
    for (a, b) in [
        ("1.0.0-alpha", "1.0.0-alpha.1"),
        ("1.0.0-alpha.1", "1.0.0-alpha.beta"),
        ("1.0.0-alpha.beta", "1.0.0-beta"),
        ("1.0.0-beta", "1.0.0-beta.2"),
        ("1.0.0-beta.2", "1.0.0-beta.11"),
        ("1.0.0-beta.11", "1.0.0-rc.1"),
        ("1.0.0-rc.1", "1.0.0"),
    ] {
        assert_eq!(
            kette::folge(a, b).unwrap(),
            Ordering::Less,
            "{a} muss vor {b} liegen"
        );
        assert_eq!(kette::folge(b, a).unwrap(), Ordering::Greater);
    }
    // Was dem release.toml-Tor nicht passt, passt auch hier nicht.
    assert!(kette::folge("1.0", "1.0.0").is_err());
    assert!(kette::folge("01.0.0", "1.0.0").is_err());
}

#[test]
fn die_kette_haelt_zu_wirklichen_manifesten() {
    // Zwei echte Auslage-Stände: die Kanten-Hashe sind die
    // Ketten-Hashe ihrer Manifeste, und der Weg zieht genau dann, wenn
    // der lokale Stand der erwartete ist.
    let dir = ablage("echt");
    fs::create_dir_all(&dir).unwrap();
    let eins = vec![satz("a.txt", b"eins"), satz("b.txt", b"gleich")];
    let zwei = vec![satz("a.txt", b"zwei"), satz("c.txt", b"neu")];
    let stand_eins = release::chain_digest(&eins);
    let stand_zwei = release::chain_digest(&zwei);
    let kanten = vec![kante(
        "1.1.0",
        "1.0.0",
        "patches/spiel-1.1.0.rpak",
        &stand_eins,
        &stand_zwei,
    )];
    let buch = dir.join("kette.jsonl");
    kette::schreibe(&buch, &kanten).unwrap();

    let pfad = kette::weg_nach_version(&kette::lese(&buch).unwrap(), &stand_eins, "1.1.0").unwrap();
    assert_eq!(pfad.len(), 1);
    assert_eq!(pfad[0].an, stand_zwei);
    // Wer einen anderen Stand hat, zieht den Patch nicht — und die
    // Meldung sagt, wohin die Landkarte führt.
    assert!(
        kette::weg_nach_version(&kette::lese(&buch).unwrap(), &stand("fremd"), "1.1.0").is_err()
    );
    // Das Buch selbst ist prüfend lesbar, und die Landkarte zeigt es.
    let zeiger = kette::karte(&kette::lese(&buch).unwrap());
    assert!(zeiger.contains("1.1.0"), "{zeiger}");
    fs::remove_dir_all(&dir).ok();
}
