//! M21-Folgeauftrag (2026-12-20): Ross-Export. Die `.rpp`-Spiegelung
//! (`re_pack::ross`) muß byte-genau das Format treffen, das Ross'
//! `rossmod::container` liest, und Manifeste schreiben, die Ross'
//! strenger `manifest::parse` annimmt. Geprüft wird beides: Layout an
//! von Hand gebauten Goldbildern, Grammatik an Ablehnungs-Ketten.

use std::path::{Path, PathBuf};

use re_pack::ross::{
    self, Class, Contents, DevSigner, DevVerifier, Manifest, PublisherList, PublisherVerifier,
    MAGIC, SUPPORTED_ABI,
};

fn probe(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("re-ross-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn manifest() -> Manifest {
    Manifest {
        name: "game.golden".into(),
        version: "1.2.3".into(),
        class: Class::Optional,
        abi: SUPPORTED_ABI.into(),
        capabilities: vec!["display".into(), "audio".into()],
    }
}

/// Das Goldbild: Layout von Hand zusammengesetzt, wie die
/// Ross-Spezifikation es vorschreibt — unabhängig vom implementierten
/// Schreiber, damit Feldreihenfolge und -breiten nicht fortlaufen.
#[test]
fn pack_trefft_das_rpp1_goldbild() {
    let manifest = b"m";
    let entries = vec![("bin/spiel".to_string(), b"PD".to_vec())];
    let signer = DevSigner::new("dev-1");
    let gepackt = ross::pack(manifest, &entries, &ross::Sha256, &signer).expect("pack");

    let mut expected: Vec<u8> = Vec::new();
    expected.extend_from_slice(MAGIC);
    expected.extend_from_slice(&1u32.to_le_bytes()); // manifest_len
    expected.extend_from_slice(manifest);
    expected.extend_from_slice(&1u32.to_le_bytes()); // n_files
    expected.extend_from_slice(&9u16.to_le_bytes()); // path_len
    expected.extend_from_slice(b"bin/spiel");
    expected.extend_from_slice(&2u32.to_le_bytes()); // data_len
    expected.extend_from_slice(b"PD");
    let digest = re_pack::sha_of(&expected); // Signatur über alles Vorherige
    let mut block = Vec::new();
    block.extend_from_slice(&5u16.to_le_bytes()); // key_id_len
    block.extend_from_slice(b"dev-1");
    block.extend_from_slice(&digest); // DevSigner: Echo
    expected.extend_from_slice(&(block.len() as u32).to_le_bytes());
    expected.extend_from_slice(&block);
    assert_eq!(gepackt, expected, "Byte für Byte wie spezifiziert");

    // Und der Prüfer bei Ross-artiger Reihenfolge: erst Signatur.
    ross::verify_signature(&gepackt, &DevVerifier::new("dev-1"), &ross::Sha256)
        .expect("Eigenbau-Signatur gilt");
    assert!(ross::verify_signature(&gepackt, &DevVerifier::new("andere"), &ross::Sha256).is_err());
}

#[test]
fn runderlauf_und_tamper_erkennung() {
    let text = manifest().to_toml();
    let entries = vec![
        ("data/spiel.rpak".to_string(), vec![7u8; 40]),
        ("icon.png".to_string(), vec![1, 2, 3]),
    ];
    let gepackt = ross::pack(
        text.as_bytes(),
        &entries,
        &ross::Sha256,
        &DevSigner::new("dev-1"),
    )
    .unwrap();
    let inhalt = ross::inspect(&gepackt).expect("streng parsen");
    assert_eq!(
        inhalt,
        Contents {
            manifest: text.into_bytes(),
            entries: entries.clone(),
            sig_block: inhalt.sig_block.clone(),
        }
    );
    // Ein Bit in den Datendaten: Struktur bleibt lesbar, Signatur bricht.
    let mut gezerrt = gepackt.clone();
    let treffer = gezerrt
        .windows(b"spiel.rpak".len())
        .position(|w| w == b"spiel.rpak")
        .unwrap();
    let daten_start = treffer + b"spiel.rpak".len() + 4; // hinter data_len
    gezerrt[daten_start + 5] ^= 0x80;
    assert!(ross::inspect(&gezerrt).is_ok(), "Struktur noch gültig");
    assert!(
        ross::verify_signature(&gezerrt, &DevVerifier::new("dev-1"), &ross::Sha256).is_err(),
        "Manipulation bricht die Signatur"
    );
}

#[test]
fn header_faelle_und_grenzen() {
    let text = manifest().to_toml();
    let entries = vec![("x".to_string(), b"a".to_vec())];
    let gut = ross::pack(
        text.as_bytes(),
        &entries,
        &ross::Sha256,
        &DevSigner::new("d"),
    )
    .unwrap();
    // Fremde Magie.
    assert!(ross::inspect(&[0u8; 16]).is_err());
    // Stumpf abgeschnitten.
    assert!(ross::inspect(&gut[..gut.len() - 3]).is_err());
    // Schweif nach dem Signatursatz.
    let mut schwanz = gut.clone();
    schwanz.push(0);
    assert!(ross::inspect(&schwanz).is_err(), "Schweif ist kein Puffer");
    // Aufgeblähte Header: n_files über der Kappe, Manifestlänge null.
    let mut bös = Vec::new();
    bös.extend_from_slice(MAGIC);
    bös.extend_from_slice(&1u32.to_le_bytes());
    bös.extend_from_slice(b"m");
    bös.extend_from_slice(&100_000u32.to_le_bytes());
    assert!(
        ross::inspect(&bös).is_err()
            || ross::verify_signature(&bös, &DevVerifier::new("d"), &ross::Sha256).is_err()
    );
    // Leeres Manifest, leere Dateiliste, unzulässige Pfade.
    let signer = DevSigner::new("d");
    assert!(ross::pack(b"", &entries, &ross::Sha256, &signer).is_err());
    assert!(ross::pack(b"m", &[], &ross::Sha256, &signer).is_err());
    for pfad in [
        "/absolut",
        "../hinaus",
        "leer//pfad",
        "./aktuell",
        &"a".repeat(256),
        "mit-\u{fc}nlaut",
    ] {
        let e = vec![(pfad.to_string(), b"x".to_vec())];
        assert!(
            ross::pack(b"m", &e, &ross::Sha256, &signer).is_err(),
            "Ross liest {pfad:?} nicht — Export auch nicht"
        );
    }
    // Leerer Signier-Schlüssel.
    struct KeinId;
    impl ross::Signer for KeinId {
        fn key_id(&self) -> Vec<u8> {
            Vec::new()
        }
        fn sign(&self, _d: &[u8; 32]) -> Vec<u8> {
            Vec::new()
        }
    }
    assert!(ross::pack(b"m", &entries, &ross::Sha256, &KeinId).is_err());
}

#[test]
fn doppelte_pfade_verboten() {
    let entries = vec![
        ("x".to_string(), b"1".to_vec()),
        ("x".to_string(), b"2".to_vec()),
    ];
    let blob = ross::pack(b"m", &entries, &ross::Sha256, &DevSigner::new("d")).unwrap();
    // Der Schreiber würde es durchlassen (Ross tat das nie — inspect
    // versiegelt es); der Leser muss es ablehnen.
    assert!(
        ross::inspect(&blob).is_err(),
        "Doppelpfad entscheidet die Reihenfolge"
    );
}

#[test]
fn manifest_goldbild_und_runderlauf() {
    assert_eq!(
        manifest().to_toml(),
        "name = \"game.golden\"\n\
         version = \"1.2.3\"\n\
         class = \"optional\"\n\
         abi = \"ross/1\"\n\
         capabilities = [\"display\", \"audio\"]\n"
    );
    // Ohne Capabilities fällt die Zeile weg (Ross' Minimalbild).
    let karg = Manifest::new("game.karg", "0.0.1");
    assert_eq!(
        karg.to_toml(),
        "name = \"game.karg\"\nversion = \"0.0.1\"\nclass = \"optional\"\nabi = \"ross/1\"\n"
    );
    let zurueck = ross::manifest_parse(&manifest().to_toml()).expect("Ross-gültig");
    assert_eq!(zurueck, manifest());
    // Kommentare und Leerenzeilen wie bei Ross.
    let m = ross::manifest_parse("# Ross\n\nname = \"game.raider\"\nversion = \"0.2.1\"\nclass = \"system\"\nabi = \"ross/1\"\n").unwrap();
    assert_eq!(m.class, Class::System);
    assert!(m.capabilities.is_empty());
}

#[test]
fn manifest_grammatik_lehnt_ab_wie_ross() {
    let grund = "version = \"1.0.0\"\nclass = \"optional\"\nabi = \"ross/1\"\n";
    // Pflichtfelder.
    assert!(ross::manifest_parse(grund).is_err(), "name fehlt");
    assert!(
        ross::manifest_parse("name = \"game.x\"\nclass = \"optional\"\nabi = \"ross/1\"\n")
            .is_err()
    );
    // Sektionen aus dem Zielbild — der M1-Parser kennt sie nicht.
    assert!(ross::manifest_parse(&format!("[id]\nname = \"game.x\"\n{grund}")).is_err());
    // Unbekannte Schlüssel, Doppelungen, Syntax.
    assert!(ross::manifest_parse(&format!("name = \"game.x\"\n{grund}hub = \"1\"\n")).is_err());
    assert!(ross::manifest_parse(&format!(
        "name = \"game.x\"\nname = \"game.y\"\n{}",
        &grund[18..]
    ))
    .is_err());
    assert!(
        ross::manifest_parse(
            "name = game.x\nversion = \"1.0.0\"\nclass = \"optional\"\nabi = \"ross/1\"\n"
        )
        .is_err(),
        "unquotiert"
    );
    // Namensregeln.
    for name in [
        "game",
        "Game.x",
        "9game.x",
        "game.X",
        "game..x",
        &format!("a.{}", "b".repeat(70)),
    ] {
        let text = format!("name = \"{name}\"\n{}", grund);
        assert!(
            !ross::manifest_parse(&text).is_ok_and(|m| m.name == name),
            "{name:?} muss scheitern"
        );
    }
    // Version und ABI.
    for bad in ["1.0", "1.0.0.0", "01.0.0", "1.0.x"] {
        let text = format!(
            "name = \"game.x\"\nversion = \"{bad}\"\nclass = \"optional\"\nabi = \"ross/1\"\n"
        );
        assert!(ross::manifest_parse(&text).is_err(), "{bad}");
    }
    let text = "name = \"game.x\"\nversion = \"1.0.0\"\nclass = \"optional\"\nabi = \"ross/2\"\n";
    assert!(ross::manifest_parse(text).is_err());
    let text = "name = \"game.x\"\nversion = \"1.0.0\"\nclass = \"wichtig\"\nabi = \"ross/1\"\n";
    assert!(ross::manifest_parse(text).is_err());
    // Capability-Regeln.
    let text = "name = \"game.x\"\nversion = \"1.0.0\"\nclass = \"optional\"\nabi = \"ross/1\"\ncapabilities = [\"DISPLAY\"]\n";
    assert!(ross::manifest_parse(text).is_err());
    let text = "name = \"game.x\"\nversion = \"1.0.0\"\nclass = \"optional\"\nabi = \"ross/1\"\ncapabilities = [\"mit leer\"]\n";
    assert!(ross::manifest_parse(text).is_err());
}

#[test]
fn export_legt_auslage_als_rpp_ab() {
    let welt = probe("export");
    let baum = welt.join("auslage");
    std::fs::create_dir_all(baum.join("daten")).unwrap();
    std::fs::write(baum.join("spiel.bin"), b"ELF-artige Last").unwrap();
    std::fs::write(baum.join("daten").join("inhalt.rpak"), b"\0\0RPAK").unwrap();
    std::fs::write(baum.join("icon.png"), [0x89, b'P', b'N', b'G']).unwrap();
    let m = Manifest {
        capabilities: vec!["display".into()],
        ..Manifest::new("game.export", "0.1.0")
    };
    let ausgang = welt.join("spiel.rpp");
    let n = ross::export(
        &baum,
        &m,
        &ausgang,
        &ross::Sha256,
        &DevSigner::new("re-pack-dev"),
    )
    .expect("Export");
    assert_eq!(n, 3);
    let bytes = std::fs::read(&ausgang).unwrap();
    let inhalt = ross::inspect(&bytes).expect("Ross-lesbar");
    assert_eq!(
        inhalt
            .entries
            .iter()
            .map(|(p, _)| p.as_str())
            .collect::<Vec<_>>(),
        vec!["daten/inhalt.rpak", "icon.png", "spiel.bin"],
        "Sortierung ist die Auslage-Determinante"
    );
    let zurueck = ross::manifest_parse(std::str::from_utf8(&inhalt.manifest).unwrap()).unwrap();
    assert_eq!(
        (
            zurueck.name.as_str(),
            zurueck.version.as_str(),
            zurueck.class.as_str()
        ),
        ("game.export", "0.1.0", "optional")
    );
    ross::verify_signature(&bytes, &DevVerifier::new("re-pack-dev"), &ross::Sha256).unwrap();
    // Noch einmal aus demselben Baum: bytegleich (kein Zeitstempel,
    // feste Reihenfolge) — und die Pakete wohnen außerhalb des Baums,
    // sonst sähe der zweite Lauf seine eigene Auslage.
    let zweiter = welt.join("spiel-2.rpp");
    ross::export(
        &baum,
        &m,
        &zweiter,
        &ross::Sha256,
        &DevSigner::new("re-pack-dev"),
    )
    .unwrap();
    assert_eq!(
        bytes,
        std::fs::read(&zweiter).unwrap(),
        "doppelt gemoppelt, bitgleich"
    );
    std::fs::remove_dir_all(&welt).unwrap();
}

#[test]
fn export_weist_unzulaessige_baeume_ab() {
    let welt = probe("abwehr");
    std::fs::write(welt.join("spielstand-\u{fc}bendat.dat"), b"x").unwrap();
    let ausgang = welt.join("p.rpp");
    let err = ross::export(
        &welt,
        &Manifest::new("game.abwehr", "1.0.0"),
        &ausgang,
        &ross::Sha256,
        &DevSigner::new("d"),
    )
    .expect_err("Ross liest keine Nicht-ASCII-Pfade — der Export auch nicht");
    assert!(err.to_string().contains("Exportpfad"), "{err}");
    assert!(!ausgang.exists(), "nichts halves geschrieben");
    std::fs::remove_dir_all(&welt).unwrap();

    // Leerer Baum: Ross verwirft n_files = 0, wir vorher.
    let leer = probe("leer");
    let err = ross::export(
        &leer,
        &Manifest::new("game.leer", "1.0.0"),
        &leer.join("p.rpp"),
        &ross::Sha256,
        &DevSigner::new("d"),
    )
    .expect_err("leere Auslage ist kein Paket");
    assert!(err.to_string().contains("Dateien"), "{err}");
    std::fs::remove_dir_all(&leer).unwrap();

    // Unsauberes Manifest scheitert, bevor eine Datei gelesen wird.
    let welt = probe("manifest");
    std::fs::write(welt.join("a"), b"a").unwrap();
    let falsch = Manifest {
        name: "Falsch.An".into(),
        ..Manifest::new("x.y", "1.0.0")
    };
    assert!(ross::export(
        &welt,
        &falsch,
        Path::new("/dev/null"),
        &ross::Sha256,
        &DevSigner::new("d")
    )
    .is_err());
    std::fs::remove_dir_all(&welt).unwrap();
}

#[test]
fn verlegerliste_spiegelt_ross_grenzen() {
    let mut liste = PublisherList::new();
    assert!(liste.is_empty());
    liste.add(b"dev-1", "Engine Dev").expect("gültiger Eintrag");
    assert_eq!(liste.len(), 1);
    assert_eq!(liste.publisher(b"dev-1"), Some("Engine Dev"));
    assert_eq!(liste.publisher(b"DEV-1"), None);
    assert_eq!(liste.publisher(b"fremd"), None);
    assert!(
        liste.add(b"dev-1", "Anderer Name").is_err(),
        "zwei Namen auf einem Schlüssel sind verboten"
    );
    assert_eq!(liste.publisher(b"dev-1"), Some("Engine Dev"));

    for schluessel in [
        Vec::new(),
        vec![b'k'; 33],
        vec![0x7f, 0x01],
        b"mit\ttab".to_vec(),
        "mit-ü".as_bytes().to_vec(),
    ] {
        assert!(
            liste.add(&schluessel, "Name").is_err(),
            "Schlüssel {schluessel:?} muss abgelehnt werden"
        );
    }
    for name in ["", &"n".repeat(49), "mit\tTab", "mit-ü", "Steuerung\n"] {
        assert!(
            liste.add(b"anderer-schluessel", name).is_err(),
            "Name {name:?} muss abgelehnt werden"
        );
    }

    // Die Grenzen selbst sind erlaubt; Leerzeichen und '=' sind druckbares
    // ASCII und darum Teil des Ross-Werts, nicht Syntax zum Trimmen.
    let schluessel = vec![b'k'; 32];
    let name = "n".repeat(48);
    liste.add(&schluessel, &name).expect("Grenzwert erlaubt");
    liste
        .add(b"key with spaces", "Name = mit =")
        .expect("ASCII erlaubt");
    assert_eq!(liste.publisher(&schluessel), Some(name.as_str()));
}

#[test]
fn verlegerliste_datei_ist_streng() {
    let liste = PublisherList::parse("dev-1\tEngine Dev\n\nother key\tOther = Publisher\r\n")
        .expect("Tab-getrennte Liste");
    assert_eq!(liste.len(), 2);
    assert_eq!(liste.publisher(b"dev-1"), Some("Engine Dev"));
    assert_eq!(liste.publisher(b"other key"), Some("Other = Publisher"));

    for text in [
        "dev-1 Engine Dev\n",            // Tabulator fehlt
        "dev-1\tName\textra\n",          // zu viele Felder
        "# Kommentar\n",                 // kein Kommentarformat
        "dev-1\tName\ndev-1\tAnderer\n", // Doppelung
        "dev-1\t\n",                     // leerer Name
        "\tName\n",                      // leerer Schlüssel
        "   \n",                         // kein stilles Trimmen
        "dev-1\tName\r",                 // CR ohne LF ist kein Zeilenende
    ] {
        assert!(
            PublisherList::parse(text).is_err(),
            "Listendatei muss abgelehnt werden: {text:?}"
        );
    }
    assert!(PublisherList::parse("").expect("leere Liste").is_empty());
}

#[test]
fn verleger_pruefung_geht_der_signatur_voran() {
    use std::cell::Cell;

    struct EchoZaehler(Cell<usize>);
    impl ross::SignatureVerifier for EchoZaehler {
        fn verify(&self, _key_id: &[u8], digest: &[u8; 32], sig: &[u8]) -> bool {
            self.0.set(self.0.get() + 1);
            sig == digest
        }
    }

    let blob = ross::pack(
        b"m",
        &[("x".to_string(), b"a".to_vec())],
        &ross::Sha256,
        &DevSigner::new("dev-1"),
    )
    .unwrap();
    let mut liste = PublisherList::new();
    liste.add(b"dev-1", "Engine Dev").unwrap();
    let zaehler = EchoZaehler(Cell::new(0));
    let verifier = PublisherVerifier::new(&liste, &zaehler);
    ross::verify_signature(&blob, &verifier, &ross::Sha256).expect("beglaubigt und echo-gültig");
    assert_eq!(
        zaehler.0.get(),
        1,
        "beglaubigter Schlüssel erreicht Backend"
    );

    // Derselbe Echo-Verifier würde den fremden Schlüssel sonst akzeptieren.
    // Die leere Liste muss ihn vor dem Backend stoppen.
    let fremd = ross::pack(
        b"m",
        &[("x".to_string(), b"a".to_vec())],
        &ross::Sha256,
        &DevSigner::new("fremd"),
    )
    .unwrap();
    let leer = PublisherList::new();
    let verifier = PublisherVerifier::new(&leer, &zaehler);
    assert!(ross::verify_signature(&fremd, &verifier, &ross::Sha256).is_err());
    assert_eq!(
        zaehler.0.get(),
        1,
        "unbeglaubigter Schlüssel wird nicht geprüft"
    );

    // Beglaubigung allein reicht nicht: ein geändertes Byte bricht das Echo.
    let mut gezerrt = blob;
    let treffer = gezerrt.windows(1).position(|w| w == b"a").unwrap();
    gezerrt[treffer] = b'b';
    let verifier = PublisherVerifier::new(&liste, &zaehler);
    assert!(ross::verify_signature(&gezerrt, &verifier, &ross::Sha256).is_err());
    assert_eq!(
        zaehler.0.get(),
        2,
        "beglaubigter Schlüssel erreicht Backend"
    );
}
