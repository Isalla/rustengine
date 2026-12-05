//! Zertifizierungs-Helfer & Veröffentlichungs-Pipeline (Box H):
//! Manifest-Vertrag zu buildkit, Siegeln, release.toml, Auslage,
//! Arztbefund.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use re_pack::release::{self, Befund, Record};

static FOLGE: AtomicUsize = AtomicUsize::new(0);

fn ablage(name: &str) -> PathBuf {
    let n = FOLGE.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("re-pack-h-{}-{name}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

/// Der Manifest-Vertrag aus docs/buildfarm.md, von Hand nachgerechnet:
/// SHA-256 über jede Datensatzzeile plus LF, Verkettung. Das ist das
/// sprachübergreifende Golden — unsere Zeilen müssen buildkit passen.
#[test]
fn manifest_kette_ist_buildkit_vertrag() {
    let recs = vec![
        Record {
            path: "data/core.rpak".into(),
            sha256: "a".repeat(64),
            size: 1234,
        },
        Record {
            path: "readme.txt".into(),
            sha256: "b".repeat(64),
            size: 7,
        },
    ];
    let mut bytes = Vec::new();
    for r in &recs {
        // exakt die Zeilenform des Vertrags
        let zeile = format!(
            "{{\"path\":\"{}\",\"sha256\":\"{}\",\"size\":{}}}\n",
            r.path, r.sha256, r.size
        );
        assert_eq!(
            zeile.as_bytes(),
            format!("{}\n", offen(r)).as_bytes(),
            "Zeilenformat muss dem Vertrag folgen"
        );
        bytes.extend_from_slice(zeile.as_bytes());
    }
    let von_hand = sha2_digest(&bytes);
    assert_eq!(von_hand, release::chain_digest(&recs));
}

fn offen(r: &Record) -> String {
    // kleiner Spiegel von Record.line() für die Gleichungs-Behauptung
    // (nutzt den öffentlichen Leseweg: Manifestdatei rundschreiben).
    let dir =
        std::env::temp_dir().join(format!("re-pack-h-offen-{}-{}", std::process::id(), r.size));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let p = dir.join("m.jsonl");
    release::write_manifest(&p, std::slice::from_ref(r)).unwrap();
    let erste = fs::read_to_string(&p)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_string();
    let _ = fs::remove_dir_all(&dir);
    erste
}

fn sha2_digest(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    let mut h = sha2::Sha256::new();
    h.update(bytes);
    let out: [u8; 32] = h.finalize().into();
    out.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn manifest_leser_verwirft_luegen() {
    let dir = ablage("man");
    let p = dir.join("m.jsonl");
    let recs = vec![
        Record {
            path: "a.bin".into(),
            sha256: "c".repeat(64),
            size: 3,
        },
        Record {
            path: "b.bin".into(),
            sha256: "d".repeat(64),
            size: 4,
        },
    ];
    release::write_manifest(&p, &recs).unwrap();
    // Ehrlich: rundgelesen, identisch.
    assert_eq!(release::read_manifest(&p).unwrap(), recs);
    // Fußzeile lügt über den count.
    let text = fs::read_to_string(&p).unwrap();
    let luege = text.replace("\"count\":2", "\"count\":3");
    fs::write(&p, &luege).unwrap();
    assert!(
        release::read_manifest(&p).is_err(),
        "count-Lüge muss fehlschlagen"
    );
    // Datensatz-Hash gedreht, Fußzeile unangetastet.
    let text = text.replace(&"c".repeat(64), &"e".repeat(64));
    fs::write(&p, &text).unwrap();
    assert!(
        release::read_manifest(&p).is_err(),
        "Ketten-Bruch muss fehlschlagen"
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn siegeln_und_pruefen_eines_archivs() {
    let root = ablage("quel");
    fs::write(root.join("spiel.dat"), vec![3u8; 4096]).unwrap();
    let pkg = root.join("spiel.rpak");
    re_pack::create(
        &pkg,
        &root,
        re_pack::CreateOpts {
            method: re_pack::Method::Zstd,
            block_size: 1024,
        },
    )
    .unwrap();
    let side = release::seal(&pkg).unwrap();
    assert_eq!(
        side.file_name().unwrap().to_str().unwrap(),
        "spiel.rpak.manifest.jsonl"
    );
    release::check(&pkg).unwrap();
    // Getauschtes Paket fällt auf: ein Byte im Footer drehen.
    let mut bytes = fs::read(&pkg).unwrap();
    let letztes = bytes.len() - 1;
    bytes[letztes] ^= 0xff;
    fs::write(&pkg, &bytes).unwrap();
    assert!(
        release::check(&pkg).is_err(),
        "getauschtes Paket muss fehlschlagen"
    );
    fs::remove_dir_all(&root).unwrap();
}

fn muster_release(dir: &std::path::Path) -> PathBuf {
    // Quelle: ein Unterverzeichnis mit Daten, zwei Paketen und einer Textdatei.
    let quel = dir.join("quel");
    fs::create_dir_all(&quel).unwrap();
    fs::write(dir.join("readme.txt"), "Hallo Welt\n").unwrap();
    let d = quel.join("d");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("eins.bin"), vec![1u8; 300]).unwrap();
    fs::write(d.join("zwei.bin"), vec![2u8; 5000]).unwrap();
    let pk1 = dir.join("core.rpak");
    re_pack::create(&pk1, &d, STORED).unwrap();
    let pk2 = dir.join("cells.rpak");
    re_pack::create(
        &pk2,
        &d,
        re_pack::CreateOpts {
            method: re_pack::Method::Zstd,
            block_size: 2048,
        },
    )
    .unwrap();
    let toml = dir.join("release.toml");
    fs::write(
        &toml,
        "# Muster-Release\nname = \"unser-spiel\"\nversion = \"1.4.2-rc.1\"\n\
         file = readme.txt -> readme.txt\n\
         file = core.rpak -> packages/core.rpak\n\
         file = cells.rpak -> packages/cells.rpak\n",
    )
    .unwrap();
    toml
}

const STORED: re_pack::CreateOpts = re_pack::CreateOpts {
    method: re_pack::Method::Stored,
    block_size: 0,
};

#[test]
fn auslage_deterministisch_und_buildkit_vertrag() {
    let dir = ablage("asm");
    let toml = muster_release(&dir);
    let rel = release::load_release(&toml).unwrap();
    assert_eq!(rel.name, "unser-spiel");
    assert_eq!(rel.version, "1.4.2-rc.1");
    let a = dir.join("auslage-a");
    let b = dir.join("auslage-b");
    assert_eq!(release::assemble(&rel, &dir, &a).unwrap(), 3);
    assert_eq!(release::assemble(&rel, &dir, &b).unwrap(), 3);
    // Vollständiger Vergleich: Manifest, release.info, Seitenwagen.
    for rel_pfad in [
        release::MANIFEST_NAME,
        "release.info",
        "packages/core.rpak.manifest.jsonl",
        "packages/cells.rpak.manifest.jsonl",
        "packages/core.rpak",
    ] {
        assert_eq!(
            fs::read(a.join(rel_pfad)).unwrap(),
            fs::read(b.join(rel_pfad)).unwrap(),
            "Auslage nicht deterministisch: {rel_pfad}"
        );
    }
    // Die Auslage enthält genau die erwarteten Träger.
    let mut sichtbare: Vec<String> = re_pack::collect_tree(&a)
        .unwrap()
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    sichtbare.sort();
    assert_eq!(
        sichtbare,
        [
            "launcher.manifest.jsonl",
            "packages/cells.rpak",
            "packages/cells.rpak.manifest.jsonl",
            "packages/core.rpak",
            "packages/core.rpak.manifest.jsonl",
            "readme.txt",
            "release.info",
        ]
    );
    // Das Manifest liest sich selbst als ehrlicher buildkit-Datensatz:
    // Ketten-Hash von Hand über die rohen Zeilen nachgerechnet.
    let text = fs::read_to_string(a.join(release::MANIFEST_NAME)).unwrap();
    let zeilen: Vec<&str> = text.lines().collect();
    let (fuss, daten) = zeilen.split_last().unwrap();
    assert!(fuss.contains("\"kind\":\"manifest\""));
    let hands: String = {
        let mut bytes = Vec::new();
        for z in daten {
            bytes.extend_from_slice(z.as_bytes());
            bytes.push(b'\n');
        }
        sha2_digest(&bytes)
    };
    assert!(
        fuss.contains(&format!("\"digest\":\"{hands}\"")),
        "Fußzeile muss die von-Hand-Kette tragen"
    );
    // Und jeder Datensatz nennt die wahre Größe/Hash der Auslagedatei.
    let recs = release::read_manifest(&a.join(release::MANIFEST_NAME)).unwrap();
    for r in &recs {
        let bytes = fs::read(a.join(&r.path)).unwrap();
        assert_eq!(bytes.len() as u64, r.size, "{}", r.path);
        assert_eq!(sha2_digest(&bytes), r.sha256, "{}", r.path);
    }
    // Seitenwagen existieren und prüfen sauber.
    release::check(&a.join("packages/core.rpak")).unwrap();
    release::check(&a.join("packages/cells.rpak")).unwrap();
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn release_vertrag_haelt_unfug_auf() {
    let dir = ablage("bad");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("d.dat"), b"x").unwrap();
    // version ohne patch-Anteil
    fs::write(
        dir.join("r1.toml"),
        "name = \"spiel\"\nversion = \"1.2\"\nfile = d.dat -> d.dat\n",
    )
    .unwrap();
    assert!(release::load_release(&dir.join("r1.toml")).is_err());
    // führendes Null-Semver
    fs::write(
        dir.join("r2.toml"),
        "name = \"spiel\"\nversion = \"1.02.3\"\nfile = d.dat -> d.dat\n",
    )
    .unwrap();
    assert!(release::load_release(&dir.join("r2.toml")).is_err());
    // Grobuchstaben im Namen
    fs::write(
        dir.join("r3.toml"),
        "name = \"Spiel\"\nversion = \"1.2.3\"\nfile = d.dat -> d.dat\n",
    )
    .unwrap();
    assert!(release::load_release(&dir.join("r3.toml")).is_err());
    // Ausstiegs-Ziel
    fs::write(
        dir.join("r4.toml"),
        "name = \"spiel\"\nversion = \"1.2.3\"\nfile = d.dat -> ../d.dat\n",
    )
    .unwrap();
    assert!(release::load_release(&dir.join("r4.toml")).is_err());
    // absolutes Ziel
    fs::write(
        dir.join("r5.toml"),
        "name = \"spiel\"\nversion = \"1.2.3\"\nfile = d.dat -> /etc/passwd\n",
    )
    .unwrap();
    assert!(release::load_release(&dir.join("r5.toml")).is_err());
    // doppeltes Ziel
    fs::write(
        dir.join("r6.toml"),
        "name = \"spiel\"\nversion = \"1.2.3\"\nfile = d.dat -> a.dat\nfile = d.dat -> a.dat\n",
    )
    .unwrap();
    assert!(release::load_release(&dir.join("r6.toml")).is_err());
    // saubere Grenzen als Gegenprobe
    for v in [
        "0.0.0",
        "1.2.3",
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0+build.7",
        "1.0.0-rc.1+x",
    ] {
        fs::write(
            dir.join("gut.toml"),
            format!("name = \"spiel\"\nversion = \"{v}\"\nfile = d.dat -> d.dat\n"),
        )
        .unwrap();
        assert!(
            release::load_release(&dir.join("gut.toml")).is_ok(),
            "semver {v}"
        );
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn arzt_findt_abnahme_suenden() {
    let dir = ablage("doc");
    let toml = muster_release(&dir);
    let rel = release::load_release(&toml).unwrap();
    let aus = dir.join("auslage");
    release::assemble(&rel, &dir, &aus).unwrap();
    // sauber: keine Befunde
    assert!(
        release::doctor(&aus).unwrap().is_empty(),
        "saubere Auslage muss rein sein"
    );
    // Suende 1: Textdatei mit NAS-/Home-Leck (zur Laufzeit
    // zusammengebaut, damit das Repo die Muster nicht trägt).
    let leck = format!("/{}x/special", "hom");
    let leck2 = format!("/srv/{}-disk-by/queue", "dev");
    fs::write(
        aus.join("hinweis.txt"),
        format!("baue unter {leck} und {leck2}\n"),
    )
    .unwrap();
    let befunde = release::doctor(&aus).unwrap();
    let pfade: Vec<&str> = befunde.iter().map(|b| b.pfad.as_str()).collect();
    assert!(
        pfade.contains(&"hinweis.txt"),
        "pfad-leck muss gefunden werden: {befunde:?}"
    );
    fs::remove_file(aus.join("hinweis.txt")).unwrap();
    // Suende 2: Binärblob, der kein Archiv ist
    fs::write(aus.join("fremd.bin"), [0xffu8, 0xfe, 0x00, 0x80]).unwrap();
    let befunde = release::doctor(&aus).unwrap();
    assert!(
        befunde
            .iter()
            .any(|b| b.pfad == "fremd.bin" && b.grund.contains("UTF-8")),
        "Nicht-UTF-8 muss gefunden werden: {befunde:?}"
    );
    fs::remove_file(aus.join("fremd.bin")).unwrap();
    // Suende 3: kaputtes Manifest
    let man = aus.join(release::MANIFEST_NAME);
    let text = fs::read_to_string(&man).unwrap();
    fs::write(&man, text.replace("\"count\":4", "\"count\":9")).unwrap();
    let befunde = release::doctor(&aus).unwrap();
    assert!(
        befunde
            .iter()
            .any(|b: &Befund| b.pfad == release::MANIFEST_NAME),
        "lügendes Manifest muss gefunden werden: {befunde:?}"
    );
    fs::remove_dir_all(&dir).unwrap();
}
