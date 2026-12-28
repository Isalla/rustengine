//! Paket-Dateisystem-Tore: Format, Determinismus, Zufallslesung,
//! Overlay-Patches und Beschädigungserkennung.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use re_pack::{Archive, CreateOpts, Method, Mount};

/// Einmalige Arbeitsverzeichnisse pro Aufruf (Tests laufen parallel).
static FOLGE: AtomicUsize = AtomicUsize::new(0);

fn ablage(name: &str) -> PathBuf {
    let n = FOLGE.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("re-pack-{name}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    p
}

fn tree(files: &[(&str, &[u8])]) -> PathBuf {
    let root = ablage("baum");
    fs::create_dir_all(&root).unwrap();
    for (rel, bytes) in files {
        let full = root.join(rel);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, bytes).unwrap();
    }
    root
}

fn out(name: &str) -> PathBuf {
    let p = ablage(name);
    let _ = fs::remove_file(&p);
    p
}

const STORED: CreateOpts = CreateOpts {
    method: Method::Stored,
    block_size: 0,
};

#[test]
fn roundtrip_und_listung() {
    let root = tree(&[
        ("b/two.bin", b"222222"),
        ("one.txt", b"eins"),
        ("empty.dat", b""),
    ]);
    let a = out("roundtrip.rpak");
    let n = re_pack::create(&a, &root, STORED).unwrap();
    assert_eq!(n, 3);
    let mut arch = Archive::open(&a).unwrap();
    assert_eq!(arch.read("one.txt").unwrap(), b"eins");
    assert_eq!(arch.read("empty.dat").unwrap(), b"");
    assert_eq!(arch.read("b/two.bin").unwrap(), b"222222");
    let paths: Vec<String> = arch.entries.iter().map(|e| e.path.clone()).collect();
    assert_eq!(paths, ["b/two.bin", "empty.dat", "one.txt"]);
    assert!(arch.verify().unwrap().is_empty());
    fs::remove_dir_all(&root).unwrap();
    fs::remove_file(&a).unwrap();
}

#[test]
fn stored_archiv_hat_goldene_bytes() {
    // Golden: festgenagelte Strukturbytes für einen Minimalbaum.
    // Ändern sich diese Bytes, hat sich der Vertrag geändert
    // (docs/packagefs.md) — Bewusstsein statt Überraschung.
    let root = tree(&[("a.txt", b"hi")]);
    let a = out("golden.rpak");
    re_pack::create(&a, &root, STORED).unwrap();
    let bytes = fs::read(&a).unwrap();
    // Datensatzgroesse: 2 Pfadlaenge + 5 Pfad + 1 Methode + 1 Flag
    // + 2 reserviert + 8 Groesse + 4 Blockzahl + 12 (1 Block) + 32 SHA = 67.
    assert_eq!(&bytes[0..2], b"hi");
    assert_eq!(bytes.len(), 2 + 67 + 64);
    let footer = &bytes[bytes.len() - 64..];
    assert_eq!(&footer[0..8], b"RPAK1\0\0\0");
    assert_eq!(u32::from_le_bytes(footer[8..12].try_into().unwrap()), 1);
    assert_eq!(u64::from_le_bytes(footer[16..24].try_into().unwrap()), 1); // ein Eintrag
    assert_eq!(u64::from_le_bytes(footer[24..32].try_into().unwrap()), 2); // index_offset
    let idx = &bytes[2..69];
    assert_eq!(&idx[0..2], &[5u8, 0u8]); // Pfadlaenge "a.txt"
    assert_eq!(&idx[2..7], b"a.txt");
    assert_eq!(idx[7], 0); // Stored
    assert_eq!(&idx[8..11], &[0u8, 0u8, 0u8]); // Flag + reserviert
    assert_eq!(u64::from_le_bytes(idx[11..19].try_into().unwrap()), 2); // Dateigroesse
    assert_eq!(u32::from_le_bytes(idx[19..23].try_into().unwrap()), 1); // ein Block
    assert_eq!(u64::from_le_bytes(idx[23..31].try_into().unwrap()), 2); // kompakt
    assert_eq!(u32::from_le_bytes(idx[31..35].try_into().unwrap()), 2); // klar
    let sha: [u8; 32] = {
        use sha2::Digest as _;
        let mut h = sha2::Sha256::new();
        h.update(b"hi");
        h.finalize().into()
    };
    assert_eq!(&idx[35..67], &sha[..]);
    fs::remove_dir_all(&root).unwrap();
    fs::remove_file(&a).unwrap();
}

#[test]
fn doppeltes_packen_ist_byte_identisch() {
    let y: Vec<u8> = vec![7u8; 100_000];
    let z: Vec<u8> = vec![9u8; 1000];
    let root = tree(&[("x/y.dat", &y), ("x/z.dat", &z)]);
    let a = out("det-a.rpak");
    let b = out("det-b.rpak");
    let opts = CreateOpts {
        method: Method::Zstd,
        block_size: 16384,
    };
    re_pack::create(&a, &root, opts).unwrap();
    re_pack::create(&b, &root, opts).unwrap();
    assert_eq!(fs::read(&a).unwrap(), fs::read(&b).unwrap());
    // Und der Rundgang durch den reinen Rust-Leser stimmt auch.
    let mut arch = Archive::open(&a).unwrap();
    assert_eq!(arch.read("x/y.dat").unwrap(), y);
    fs::remove_dir_all(&root).unwrap();
    fs::remove_file(&a).unwrap();
    fs::remove_file(&b).unwrap();
}

#[test]
fn zufallslesung_ueber_blockgrenze() {
    let payload: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
    let root = tree(&[("big.bin", &payload)]);
    let a = out("range.rpak");
    re_pack::create(
        &a,
        &root,
        CreateOpts {
            method: Method::Zstd,
            block_size: 1000,
        },
    )
    .unwrap();
    let mut arch = Archive::open(&a).unwrap();
    // Blockuebergreifend: 900 Byte ab Offset 950 (Blockgrenze bei 1000).
    let got = arch.read_range("big.bin", 950, 900).unwrap();
    assert_eq!(got, payload[950..1850]);
    // Ueber die Dateiende-Kante: gekappt, kein Fehler.
    let tail = arch.read_range("big.bin", 4990, 50).unwrap();
    assert_eq!(tail, payload[4990..]);
    // Ganze Datei wie Einzelblock-Lesung.
    assert_eq!(arch.read("big.bin").unwrap(), payload);
    fs::remove_dir_all(&root).unwrap();
    fs::remove_file(&a).unwrap();
}

#[test]
fn overlay_patch_gewinnt() {
    let basis = tree(&[("keep.txt", b"alt"), ("same.txt", b"gleich")]);
    let base_a = out("base.rpak");
    re_pack::create(&base_a, &basis, STORED).unwrap();
    let neu = tree(&[
        ("keep.txt", b"NEU"),
        ("same.txt", b"gleich"),
        ("extra.txt", b"x"),
    ]);
    let patch_a = out("patch.rpak");
    re_pack::create(&patch_a, &neu, STORED).unwrap();
    let mut mount = Mount::open(&[base_a.clone(), patch_a.clone()]).unwrap();
    assert_eq!(mount.read("keep.txt").unwrap(), b"NEU");
    assert_eq!(mount.read("same.txt").unwrap(), b"gleich");
    assert_eq!(mount.read("extra.txt").unwrap(), b"x");
    assert_eq!(
        mount.list(),
        vec![
            "extra.txt".to_string(),
            "keep.txt".into(),
            "same.txt".into()
        ]
    );
    // Ziel-Extraktion liefert den sichtbaren Stand.
    let dest = ablage("ziel");
    let n = mount.extract(&dest).unwrap();
    assert_eq!(n, 3);
    assert_eq!(fs::read(dest.join("keep.txt")).unwrap(), b"NEU");
    for p in [basis, neu, dest] {
        fs::remove_dir_all(p).unwrap();
    }
    fs::remove_file(&base_a).unwrap();
    fs::remove_file(&patch_a).unwrap();
}

#[test]
fn beschaedigung_faelmt_auf() {
    let payload: Vec<u8> = vec![42u8; 5000];
    let root = tree(&[("wichtig.dat", &payload)]);
    let a = out("broken.rpak");
    re_pack::create(&a, &root, STORED).unwrap();
    let mut bytes = fs::read(&a).unwrap();
    bytes[10] ^= 0xff; // Datenbyte drehen
    fs::write(&a, &bytes).unwrap();
    let mut arch = Archive::open(&a).unwrap();
    assert!(arch.read("wichtig.dat").is_err(), "SHA muss Fehler melden");
    let funde = arch.verify().unwrap();
    assert_eq!(funde.len(), 1, "verify meldet genau die Datei: {funde:?}");
    fs::remove_dir_all(&root).unwrap();
    fs::remove_file(&a).unwrap();
}

#[test]
fn leerer_baum_ist_erlaubt() {
    let leer = tree(&[]);
    let a = out("leer.rpak");
    assert_eq!(re_pack::create(&a, &leer, STORED).unwrap(), 0);
    let arch = Archive::open(&a).unwrap();
    assert!(arch.entries.is_empty());
    fs::remove_dir_all(&leer).unwrap();
    fs::remove_file(&a).unwrap();
}

#[test]
fn footer_luege_wird_abgewehrt() {
    let root = tree(&[("a", b"1")]);
    let a = out("lie.rpak");
    re_pack::create(&a, &root, STORED).unwrap();
    let mut bytes = fs::read(&a).unwrap();
    let n = bytes.len();
    bytes[n - 64 + 16] ^= 0x01; // entry_count im Footer drehen
    fs::write(&a, &bytes).unwrap();
    assert!(Archive::open(&a).is_err());
    fs::remove_dir_all(&root).unwrap();
    fs::remove_file(&a).unwrap();
}

// ── Bösartige Archive (Sicherheitsphase 2026-12-13) ───────────────────
//
// Der Leser muss dieselbe Güte fordern wie der Schreiber — sonst
// präparieren Dritte Pfade (ZIP-Slip), Größen (Allokations-Lüge) und
// Blöcke (Stored-Widerspruch, Zstd-Bombe), die Ausbruch, Abbruch oder
// Panik kosten. Diese Rohe sind bytegenau nach der Format-Spezifikation
// aus `create` gebaut.

fn leg(u: &mut Vec<u8>, v: u16) {
    u.extend_from_slice(&v.to_le_bytes());
}
fn leg32(u: &mut Vec<u8>, v: u32) {
    u.extend_from_slice(&v.to_le_bytes());
}
fn leg64(u: &mut Vec<u8>, v: u64) {
    u.extend_from_slice(&v.to_le_bytes());
}

/// Archiv-Rohling: Datenregion + rohe Seek-Tabelle + Footer nach Wahl.
fn roharchiv(daten: &[u8], index: &[u8], count: u64) -> Vec<u8> {
    let mut f = Vec::new();
    f.extend_from_slice(daten);
    f.extend_from_slice(index);
    let mut foot: Vec<u8> = Vec::new();
    foot.extend_from_slice(re_pack::MAGIC);
    leg32(&mut foot, re_pack::VERSION);
    leg32(&mut foot, 0);
    leg64(&mut foot, count);
    leg64(&mut foot, daten.len() as u64); // index_offset
    leg64(&mut foot, index.len() as u64); // index_len
    leg64(&mut foot, daten.len() as u64); // data_end == index_offset
    leg64(&mut foot, 0);
    foot.resize(64, 0);
    f.extend_from_slice(&foot);
    f
}

/// Einen Eintrag tabellieren, wie `create` es tut.
fn tabelle(pfad: &str, meth: u8, blocke: &[(u64, u32)], sha: [u8; 32]) -> Vec<u8> {
    let mut i = Vec::new();
    leg(&mut i, pfad.len() as u16);
    i.extend_from_slice(pfad.as_bytes());
    i.push(meth);
    i.push(0);
    leg(&mut i, 0);
    leg64(&mut i, blocke.iter().map(|b| b.1 as u64).sum());
    leg32(&mut i, blocke.len() as u32);
    for (c, p) in blocke {
        leg64(&mut i, *c);
        leg32(&mut i, *p);
    }
    i.extend_from_slice(&sha);
    i
}

/// Öffnen muss fehlschlagen; liefert die Fehlermelung.
fn abgewiesen(a: &std::path::Path) -> String {
    match Archive::open(a) {
        Ok(_) => panic!("Archiv hätte abgewiesen werden müssen"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn ausbrech_pfade_werden_beim_oeffnen_abgewiesen() {
    for pfad in [
        "../ausbruch.txt",
        "/absolut.txt",
        "C:dat.txt",
        "ordner//doppelt.txt",
        "ordner/../hoch.txt",
        "./heute.txt",
    ] {
        let index = tabelle(pfad, 0, &[(2, 2)], re_pack::sha_of(b"hi"));
        let datei = roharchiv(b"hi", &index, 1);
        let a = out("slip.rpak");
        fs::write(&a, &datei).unwrap();
        let e = abgewiesen(&a);
        assert!(e.to_string().contains("unerlaubter Pfad"), "{pfad}: {e}");
        fs::remove_file(&a).unwrap();
    }
}

#[test]
fn count_luege_stoppt_vor_der_allokation() {
    let index = tabelle("a", 0, &[(2, 2)], re_pack::sha_of(b"hi"));
    let datei = roharchiv(b"hi", &index, 1 << 40);
    let a = out("count.rpak");
    fs::write(&a, &datei).unwrap();
    let e = abgewiesen(&a);
    assert!(e.to_string().contains("zu klein"), "{e}");
    fs::remove_file(&a).unwrap();
}

#[test]
fn stored_widerspruch_wird_abgewiesen() {
    // comp != plain war der Zufallslese-Panikfall.
    let index = tabelle("a", 0, &[(2, 16)], re_pack::sha_of(b"hi"));
    let datei = roharchiv(b"hi", &index, 1);
    let a = out("stored.rpak");
    fs::write(&a, &datei).unwrap();
    let e = abgewiesen(&a);
    assert!(e.to_string().contains("Stored-Block"), "{e}");
    fs::remove_file(&a).unwrap();
}

#[test]
fn zstd_bremse_wird_abgewiesen() {
    // 16 GiB Klartext aus 2 Bytes — Bomben-Muster.
    let index = tabelle("b", 1, &[(2, 1 << 30)], re_pack::sha_of(b"hi"));
    let datei = roharchiv(b"hi", &index, 1);
    let a = out("bombe.rpak");
    fs::write(&a, &datei).unwrap();
    let e = abgewiesen(&a);
    assert!(e.to_string().contains("unverhältnismäßig"), "{e}");
    fs::remove_file(&a).unwrap();
}

#[test]
fn sauberes_roharchiv_offnet_und_liefert() {
    let sha = re_pack::sha_of(b"hi");
    let index = tabelle("ordner/datei.txt", 0, &[(2, 2)], sha);
    let datei = roharchiv(b"hi", &index, 1);
    let a = out("rein.rpak");
    fs::write(&a, &datei).unwrap();
    let mut arch = Archive::open(&a).unwrap();
    assert_eq!(arch.read("ordner/datei.txt").unwrap(), b"hi");
    assert_eq!(arch.read_range("ordner/datei.txt", 1, 5).unwrap(), b"i");
    fs::remove_file(&a).unwrap();
}

// Auf Windows legt NTFS den Namen um: "heiss" wird die Datei,
// "namlich.txt" ihr Datenstrom — die Voraussetzung, ein unpackbarer
// Name im Baum, ist dort nicht bau-bar.
#[cfg(unix)]
#[test]
fn unpackbare_namen_erreichen_die_tabelle_nicht() {
    let root = tree(&[("heiss:namlich.txt", b"x")]);
    let a = out("namensrecht.rpak");
    assert!(re_pack::create(&a, &root, STORED).is_err());
    fs::remove_dir_all(&root).unwrap();
}
