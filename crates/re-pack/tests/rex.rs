//! Ross-Last `.rex` (M21-Folge, 2026-12-20): ELF64 + Signatursatz nach
//! Ross §17. Geprüft wird die Form gegen Ross' Regeln (64-Bit, klein,
//! x86_64, startbarer Typ), das Goldbild des Schweifs Byte für Byte,
//! und der Rundlauf am echten ELF64 — dem Testbinär selbst.

use re_pack::rex::{self, MAGIC};
use re_pack::ross::{
    DevEchoVerifier, DevSigner, DevVerifier, PublisherList, PublisherVerifier, Sha256,
};

/// Elf-Kopf von Hand: 64 Byte, little-endian, Felder an den ELF-Orten.
fn kopf(klasse: u8, ordnung: u8, version: u8, typ: u16, maschine: u16) -> Vec<u8> {
    let mut b = vec![0u8; 64];
    b[0..4].copy_from_slice(b"\x7fELF");
    b[4] = klasse;
    b[5] = ordnung;
    b[6] = version;
    b[16..18].copy_from_slice(&typ.to_le_bytes());
    b[18..20].copy_from_slice(&maschine.to_le_bytes());
    b.extend_from_slice(b"\xf4\x90\x90\x90"); // Pseudo-Last
    b
}

fn elf64_gut() -> Vec<u8> {
    kopf(2, 1, 1, 3, 0x3E) // ET_DYN, x86_64 — der Normalfall (PIE)
}

#[test]
fn form_goldbild_des_signatursatzes() {
    let elf = elf64_gut();
    let signer = DevSigner::new("dev-1");
    let rex = rex::signiere(&elf, &Sha256, &signer).expect("signieren");

    let erwarteter_digest = re_pack::sha_of(&elf);
    let mut erwartet = elf.clone();
    erwartet.extend_from_slice(&erwarteter_digest); // sig = Echo (32 Byte)
    erwartet.extend_from_slice(b"dev-1"); // key_id
    erwartet.extend_from_slice(&5u16.to_le_bytes()); // key_id_len
    erwartet.extend_from_slice(&32u32.to_le_bytes()); // sig_len
    erwartet.extend_from_slice(MAGIC);
    assert_eq!(rex, erwartet, "Byte für Byte wie spezifiziert");

    // Rücklesung und Prüfung.
    let gelesen = rex::untersuchen(&rex).expect("rücklesbar");
    assert_eq!(gelesen.key_id, &b"dev-1"[..]);
    assert_eq!(gelesen.sig, erwarteter_digest);
    assert_eq!(gelesen.elf, elf.as_slice(), "verlustfrei abtrennbar");
    let info = rex::pruefe_signatur(&rex, &DevVerifier::new("dev-1"), &Sha256).expect("gilt");
    assert_eq!((info.typ, info.maschine), ("ET_DYN", "x86_64"));
    assert!(rex::pruefe_signatur(&rex, &DevVerifier::new("fremd"), &Sha256).is_err());
}

#[test]
fn manipulation_und_wiederholung() {
    let elf = elf64_gut();
    let signer = DevSigner::new("dev-1");
    let rex = rex::signiere(&elf, &Sha256, &signer).unwrap();
    // Zweiter Lauf aus demselben Bild: bytegleich (kein Zeitstempel).
    assert_eq!(rex, rex::signiere(&elf, &Sha256, &signer).unwrap());
    // Ein Bit im ELF-Teil: Struktur noch lesbar, Signatur bricht.
    let mut gezerrt = rex.clone();
    let treffer = 20; // mitten in der Kopf-Reserve
    gezerrt[treffer] ^= 0x01;
    assert!(rex::untersuchen(&gezerrt).is_ok(), "Form trägt noch");
    assert!(
        rex::pruefe_signatur(&gezerrt, &DevVerifier::new("dev-1"), &Sha256).is_err(),
        "Manipulation bricht die Signatur"
    );
    // Ein Bit im Signatursatz selbst: ebenso.
    let mut gezerrt2 = rex.clone();
    let letzte = gezerrt2.len() - 6; // im key_id-Längenfeld
    gezerrt2[letzte - 1] ^= 0x01;
    assert!(rex::pruefe_signatur(&gezerrt2, &DevVerifier::new("dev-1"), &Sha256).is_err());
}

#[test]
fn form_regeln_wehren_ab_wie_ross_siebt() {
    // Zu kurz, fremde Magie.
    assert!(rex::elf64_pruefen(b"kurz").is_err());
    assert!(rex::elf64_pruefen(&[0u8; 64]).is_err());
    // Ross hat keinen 32-Bit-Loader.
    assert!(rex::elf64_pruefen(&kopf(1, 1, 1, 3, 0x3E)).is_err());
    // … und keinen Big-Endian-Lader.
    assert!(rex::elf64_pruefen(&kopf(2, 2, 1, 3, 0x3E)).is_err());
    // EV_VERSION muß 1 sein.
    assert!(rex::elf64_pruefen(&kopf(2, 1, 2, 3, 0x3E)).is_err());
    // Nur startbare Typen: ET_REL und ET_CORE sind keine Last.
    assert!(rex::elf64_pruefen(&kopf(2, 1, 1, 1, 0x3E)).is_err());
    assert!(rex::elf64_pruefen(&kopf(2, 1, 1, 4, 0x3E)).is_err());
    // ET_EXEC gilt, ET_DYN auch.
    assert!(rex::elf64_pruefen(&kopf(2, 1, 1, 2, 0x3E)).is_ok());
    assert!(rex::elf64_pruefen(&kopf(2, 1, 1, 3, 0x3E)).is_ok());
    // Maschine: nur x86_64 (0x3E); das alte i386 (0x03) ist 32-Bit.
    assert!(rex::elf64_pruefen(&kopf(2, 1, 1, 3, 0x03)).is_err());
    assert!(rex::elf64_pruefen(&kopf(2, 1, 1, 3, 0xB7)).is_err()); // AArch64
                                                                   // Programmtabelle, die aus dem Bild ragt.
    let mut ragend = elf64_gut();
    ragend[32..40].copy_from_slice(&1000u64.to_le_bytes()); // phoff jenseits
    ragend[54..56].copy_from_slice(&56u16.to_le_bytes()); // phentsize
    ragend[56..58].copy_from_slice(&2u16.to_le_bytes()); // phnum
    assert!(rex::elf64_pruefen(&ragend).is_err());
    // Signieren verlangt die Form vorher.
    let signer = DevSigner::new("d");
    assert!(rex::signiere(&kopf(1, 1, 1, 3, 0x3E), &Sha256, &signer).is_err());
    // Leere Schlüsselkennung.
    struct KeinId;
    impl re_pack::ross::Signer for KeinId {
        fn key_id(&self) -> Vec<u8> {
            Vec::new()
        }
        fn sign(&self, d: &[u8; 32]) -> Vec<u8> {
            d.to_vec()
        }
    }
    assert!(rex::signiere(&elf64_gut(), &Sha256, &KeinId).is_err());
    // Leere Signatur.
    struct KeineSig;
    impl re_pack::ross::Signer for KeineSig {
        fn key_id(&self) -> Vec<u8> {
            b"d".to_vec()
        }
        fn sign(&self, _d: &[u8; 32]) -> Vec<u8> {
            Vec::new()
        }
    }
    assert!(rex::signiere(&elf64_gut(), &Sha256, &KeineSig).is_err());
}

#[test]
fn schweif_faelle_beim_lesen() {
    let elf = elf64_gut();
    let rex = rex::signiere(&elf, &Sha256, &DevSigner::new("d")).unwrap();
    // Nacktes ELF: kein Satz.
    assert!(rex::untersuchen(&elf).is_err());
    assert!(!rex::hat_sig(&elf));
    // Stumpf abgeschnitten.
    assert!(rex::untersuchen(&rex[..rex.len() - 3]).is_err());
    // Satz ohne ELF davor: nur Schweif-Müll.
    let schwanz = rex[rex.len() - 40..].to_vec();
    assert!(
        rex::untersuchen(&schwanz).is_err(),
        "Satz ohne Bild ist kein rex"
    );
    // Aufgeblähte sig_len über der Kappe.
    let mut bös = rex.clone();
    let at = bös.len() - 8;
    bös[at..at + 4].copy_from_slice(&100_000u32.to_le_bytes());
    assert!(rex::untersuchen(&bös).is_err());
    // Der Satz selbst bleibt unangetastet gültig ELF-geprüft: ein
    // ELF-Fremdling mit angehängtem REX1-Satz wird abgelehnt.
    let mut fremd = vec![0u8; 64];
    fremd.extend_from_slice(&rex[rex.len() - 50..]);
    assert!(rex::untersuchen(&fremd).is_err());
}

/// Der lebende Beweis: das Testbinär ist selbst ein x86_64-ELF64
/// (ET_DYN, PIE). Ihn zu signieren, zu prüfen und den Satz wieder
/// abzulösen ist dieselbe Straße, die ein Spiel-Build nimmt.
#[cfg(target_os = "linux")]
// Der Beweis braucht ein ELF als eigenes Binär: auf Windows heisst
// das Testbinär PE, auf macOS Mach-O — nur Linux liefert die
// unterschriftsfähige Ross-Form.
#[test]
fn echter_elf64_runderlauf() {
    let pfad = std::env::current_exe().expect("Testbinär");
    let elf = std::fs::read(&pfad).expect("lesbar");
    let info = rex::elf64_pruefen(&elf).expect("Ross-formtuechtig");
    assert_eq!(info.maschine, "x86_64");
    assert!(matches!(info.typ, "ET_EXEC" | "ET_DYN"));
    let signer = DevSigner::new("re-pack-dev");
    let rex = rex::signiere(&elf, &Sha256, &signer).expect("signieren");
    assert_eq!(rex.len(), elf.len() + 32 + b"re-pack-dev".len() + 10);
    let info = rex::pruefe_signatur(&rex, &DevVerifier::new("re-pack-dev"), &Sha256).unwrap();
    assert_eq!(info.maschine, "x86_64");
    assert_eq!(
        rex::ohne_sig(&rex).unwrap(),
        elf.as_slice(),
        "Losschnitt bytegleich"
    );
}

#[test]
fn verlegerliste_gilt_auch_fuer_rex() {
    let rex = rex::signiere(&elf64_gut(), &Sha256, &DevSigner::new("dev-1")).unwrap();
    let mut liste = PublisherList::new();
    liste.add(b"dev-1", "Engine Dev").unwrap();
    let eigen = DevEchoVerifier;
    let verifier = PublisherVerifier::new(&liste, &eigen);
    assert!(
        rex::pruefe_signatur(&rex, &verifier, &Sha256).is_ok(),
        "beglaubigter Schlüssel und gültiges Echo"
    );

    let leer = PublisherList::new();
    let verifier = PublisherVerifier::new(&leer, &eigen);
    assert!(
        rex::pruefe_signatur(&rex, &verifier, &Sha256).is_err(),
        "auch ein gültiges Echo ist ohne Beglaubigung nicht vertrauenswürdig"
    );
}
