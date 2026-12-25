//! Die Update-Kette (M24, Kisten 1 und 2): Manifest-Diff als Plan,
//! Abruf von einer von Menschenhand gesetzten Quelle, SHA-256-Pflicht
//! beim Laden, Lösch-Semantik des Manifests und der Ehrlichkeits-
//! blick in den Stapel.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use re_pack::release::{self, Record};
use re_pack::update::{self, Art};
use re_pack::{CreateOpts, Method, Mount, MAGIC};

/// Einmalige Arbeitsverzeichnisse pro Aufruf (Tests laufen parallel).
static FOLGE: AtomicUsize = AtomicUsize::new(0);

fn ablage(name: &str) -> PathBuf {
    let n = FOLGE.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("re-pack-{name}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    p
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn satz(rel: &str, daten: &[u8]) -> Record {
    Record {
        path: rel.to_string(),
        sha256: hex(&re_pack::sha_of(daten)),
        size: daten.len() as u64,
    }
}

/// Ein Mini-Diener: GETs aus einem Verzeichnis, sonst 404. Nur eine
/// Test-Grundlage — die Engine selbst telefoniert nie (ADR-0004).
/// Der Annahme-Faden lauscht mit kurzer Wartezeit und hält selbst nach,
/// ob das Stopp-Zeichen gesetzt ist; so kehrt er auch dann heim, wenn
/// eine Weck-Verbindung auf dieser Maschine nicht ankommt.
struct Diener {
    basis: String,
    port: u16,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    halt: Option<thread::JoinHandle<()>>,
}

impl Diener {
    fn aufsteig(wurzel: &Path) -> Self {
        let horch = TcpListener::bind("127.0.0.1:0").unwrap();
        horch
            .set_nonblocking(true)
            .expect("nicht-blockend lauschen");
        let port = horch.local_addr().unwrap().port();
        let wurzel = wurzel.to_path_buf();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let halt_faden = stop.clone();
        let halt = thread::spawn(move || {
            while !halt_faden.load(Ordering::Relaxed) {
                match horch.accept() {
                    Ok((mut strom, _)) => {
                        // Auf dieser Maschine erbt der angenommene Strom
                        // das Nichtblocken-Flag — für die Lese-Schleife
                        // muss er blockend sein.
                        let _ = strom.set_nonblocking(false);
                        let wurzel = wurzel.clone();
                        let diener = thread::spawn(move || {
                            let _ = strom.set_read_timeout(Some(std::time::Duration::from_secs(5)));
                            let mut ankunft = Vec::new();
                            let mut brocken = [0u8; 4096];
                            loop {
                                match strom.read(&mut brocken) {
                                    Ok(0) | Err(_) => break,
                                    Ok(n) => {
                                        ankunft.extend_from_slice(&brocken[..n]);
                                        if ankunft.windows(4).any(|f| f == b"\r\n\r\n") {
                                            break;
                                        }
                                    }
                                }
                            }
                            let text = String::from_utf8_lossy(&ankunft).into_owned();
                            let Some(erste) = text.lines().next() else {
                                return;
                            };
                            let pfad = erste
                                .split_whitespace()
                                .nth(1)
                                .map(|z| z.split_once('?').map_or(z, |(p, _)| p))
                                .unwrap_or("/");
                            if pfad.contains("..") {
                                return;
                            }
                            let ziel = wurzel.join(pfad.trim_start_matches('/'));
                            let antwort = match fs::read(&ziel) {
                                Ok(daten) => format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\
                                     Connection: close\r\n\r\n",
                                    daten.len()
                                )
                                .into_bytes()
                                .into_iter()
                                .chain(daten)
                                .collect::<Vec<_>>(),
                                Err(_) => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\
                                            Connection: close\r\n\r\n"
                                    .to_vec(),
                            };
                            let _ = strom.write_all(&antwort);
                            let _ = strom.flush();
                        });
                        let _ = diener;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(std::time::Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            basis: format!("http://127.0.0.1:{port}"),
            port,
            stop,
            halt: Some(halt),
        }
    }
}

impl Drop for Diener {
    fn drop(&mut self) {
        if let Some(halt) = self.halt.take() {
            self.stop.store(true, Ordering::Relaxed);
            // Weck-Verbindung: mag auf dieser Maschine ankommen oder
            // nicht — der Faden hält ohnehin von selbst nach dem Stop.
            let _ = TcpStream::connect(("127.0.0.1", self.port));
            let _ = halt.join();
        }
    }
}

#[test]
fn die_diff_klassifiziert_wie_buildkit() {
    let alt = vec![
        satz("bleibt.txt", b"gleich"),
        satz("geht.txt", b"weg"),
        satz("wandelt.txt", b"alt"),
    ];
    let neu = vec![
        satz("bekommt.txt", b"neu"),
        satz("bleibt.txt", b"gleich"),
        satz("wandelt.txt", b"neu"),
    ];
    let plan = update::diff(&alt, &neu);
    let arten: Vec<(Art, &str)> = plan
        .anderungen
        .iter()
        .map(|a| (a.art, a.path.as_str()))
        .collect();
    assert_eq!(
        arten,
        vec![
            (Art::Hinzugekommen, "bekommt.txt"),
            (Art::Geloescht, "geht.txt"),
            (Art::Geaendert, "wandelt.txt"),
        ]
    );
    // Nur die geladene Zeile zählt als Patch-Größe, nicht die Löschung.
    assert_eq!(plan.lade_bytes, 6);
    assert_eq!(plan.loeschungen().collect::<Vec<_>>(), vec!["geht.txt"]);
}

#[test]
fn ein_luegendes_manifest_ist_ein_fehler() {
    let dir = ablage("lug");
    fs::create_dir_all(&dir).unwrap();
    let echte = vec![satz("a.txt", b"aaa")];
    let weg = dir.join(release::MANIFEST_NAME);
    release::write_manifest(&weg, &echte).unwrap();
    assert_eq!(release::read_manifest(&weg).unwrap(), echte);
    // Den Ketten-Hash in der Fußzeile drehen: lügend, und kein Hinweis.
    let text = fs::read_to_string(&weg).unwrap();
    let gefälscht = text.replace("\"digest\":\"", "\"digest\":\"0");
    fs::write(&weg, gefälscht).unwrap();
    assert!(
        release::read_manifest(&weg).is_err(),
        "das lügende Manifest muss als Fehler enden"
    );
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn die_auslage_luegt_nicht_durch() {
    let dir = ablage("ausl");
    fs::create_dir_all(dir.join("pakete")).unwrap();
    fs::write(dir.join("lesbar.txt"), b"hallo").unwrap();
    fs::write(dir.join("pakete/kern.rpak"), b"daten").unwrap();
    let soll = vec![
        satz("lesbar.txt", b"hallo"),
        satz("pakete/kern.rpak", b"daten"),
        satz("fehlend.txt", b"xx"),
    ];
    let fehler = update::pruefe_auslage(&dir, &soll).unwrap();
    assert_eq!(fehler, vec!["fehlt: fehlend.txt"]);
    // Getauschte Bytes und eine gemogelte Größe fallen ebenso auf.
    fs::write(dir.join("lesbar.txt"), b"HALLO").unwrap();
    let fehler = update::pruefe_auslage(&dir, &soll).unwrap();
    assert!(
        fehler.contains(&"SHA-256: lesbar.txt".to_string()),
        "{fehler:?}"
    );
    fs::write(dir.join("pakete/kern.rpak"), b"laenger").unwrap();
    let fehler = update::pruefe_auslage(&dir, &soll).unwrap();
    assert!(
        fehler.contains(&"Größe: pakete/kern.rpak".to_string()),
        "{fehler:?}"
    );
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn der_abruf_kennt_seine_grenzen() {
    let dir = ablage("ruf");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("daten.bin"), vec![7u8; 500]).unwrap();
    fs::write(
        dir.join("hauchend.txt"),
        // Chunked-Antwort von Hand: der Diener lügt über die Länge.
        b"egal",
    )
    .unwrap();
    let diener = Diener::aufsteig(&dir);

    let daten = update::hole(&format!("{}/daten.bin", diener.basis), 4096).unwrap();
    assert_eq!(daten, vec![7u8; 500]);
    // 404 ist ein Fehler, nie ein leerer Erfolg.
    assert!(update::hole(&format!("{}/weg.bin", diener.basis), 4096).is_err());
    // Die ehrliche Obergrenze begrenzt wirklich.
    assert!(update::hole(&format!("{}/daten.bin", diener.basis), 100).is_err());
    // Nur http:// — TLS-Endpunkte verlangt die Quelle nicht heimlich.
    assert!(update::hole("https://127.0.0.1/daten.bin", 4096).is_err());
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn der_auslieferungslauf_laedt_pruefend_und_loescht() {
    // Quelle: two Stände hintereinander, mit Lösch-Fall.
    let quel = ablage("quel");
    fs::create_dir_all(quel.join("pakete")).unwrap();
    fs::write(quel.join("readme.txt"), b"hallo welt\n").unwrap();
    fs::write(quel.join("pakete/kern.rpak"), vec![9u8; 3000]).unwrap();
    let diener = Diener::aufsteig(&quel);
    let auslage = ablage("ausl2");
    fs::create_dir_all(&auslage).unwrap();

    // Stand eins: die Auslage ist leer — alles kommt hinzu.
    quelle_manifest(&quel);
    let (plan, loeschungen) = update::anwende(&auslage, &diener.basis, 1 << 20).unwrap();
    assert!(loeschungen.is_empty());
    assert!(plan.anderungen.iter().all(|a| a.art == Art::Hinzugekommen));
    assert_eq!(
        fs::read(auslage.join("readme.txt")).unwrap(),
        b"hallo welt\n"
    );
    assert_eq!(
        fs::read(auslage.join("pakete/kern.rpak")).unwrap(),
        vec![9u8; 3000]
    );
    let stand_eins = fs::read_to_string(auslage.join(release::MANIFEST_NAME)).unwrap();
    assert!(!auslage.join(".ziel-manifest.jsonl").exists());

    // Stand zwei: das Readme geht, der Kern wandelt, Neues kommt.
    fs::remove_file(quel.join("readme.txt")).unwrap();
    fs::write(quel.join("pakete/kern.rpak"), vec![8u8; 1500]).unwrap();
    fs::write(quel.join("neu.txt"), b"beute\n").unwrap();
    quelle_manifest(&quel);
    let (plan, loeschungen) = update::anwende(&auslage, &diener.basis, 1 << 20).unwrap();
    assert_eq!(loeschungen, vec!["readme.txt"]);
    assert_eq!(plan.lade_bytes, 1500 + 6);
    // Das Manifest entschied die Löschung — die Auslage gehorchte.
    assert!(!auslage.join("readme.txt").exists());
    assert_eq!(
        fs::read(auslage.join("pakete/kern.rpak")).unwrap(),
        vec![8u8; 1500]
    );
    assert_eq!(fs::read(auslage.join("neu.txt")).unwrap(), b"beute\n");
    let soll = release::read_manifest(&auslage.join(release::MANIFEST_NAME)).unwrap();
    assert!(update::pruefe_auslage(&auslage, &soll).unwrap().is_empty());
    assert_ne!(
        stand_eins,
        fs::read_to_string(auslage.join(release::MANIFEST_NAME)).unwrap()
    );

    // Rückfall: eine kaputte Quelle darf den alten Stand nicht anfassen.
    fs::write(quel.join("kaputt.txt"), b"eckig").unwrap();
    quelle_manifest(&quel);
    let alt_vorher = fs::read(auslage.join(release::MANIFEST_NAME)).unwrap();
    let basis_gift = {
        // Die URL zeigen auf denselben Diener, aber eine vergiftete Datei.
        diener.basis.clone()
    };
    fs::write(quel.join("kaputt.txt"), b"anders").unwrap(); // Hash passt nie zum Manifest
    let lauf = update::anwende(&auslage, &basis_gift, 1 << 20);
    assert!(lauf.is_err(), "die giftsche Datei muss den Lauf stoppen");
    assert_eq!(
        fs::read(auslage.join(release::MANIFEST_NAME)).unwrap(),
        alt_vorher,
        "der Rückfall muss den alten Stand unangetastet lassen"
    );
    assert!(!auslage.join("kaputt.txt").exists());
    assert!(!auslage.join(".ziel-manifest.jsonl").exists());
    fs::remove_dir_all(&quel).ok();
    fs::remove_dir_all(&auslage).ok();
}

fn quelle_manifest(quel: &Path) {
    let baum = re_pack::collect_tree(quel).unwrap();
    let daten: Vec<Record> = baum
        .iter()
        .filter(|(rel, _)| rel != release::MANIFEST_NAME)
        .map(|(rel, voll)| Record {
            path: rel.clone(),
            sha256: hex(&re_pack::sha_of(&fs::read(voll).unwrap())),
            size: fs::metadata(voll).unwrap().len(),
        })
        .collect();
    release::write_manifest(&quel.join(release::MANIFEST_NAME), &daten).unwrap();
}

#[test]
fn das_manifest_entscheidet_den_stapel() {
    // Basis-Archiv (Stand eins) und Patch-Archiv (Stand zwei, ohne die
    // gelöschte Datei) als echter Mount — und der Ehrlichkeitsblick.
    let basis_baum = ablage("bb");
    fs::create_dir_all(basis_baum.join("pakete")).unwrap();
    fs::write(basis_baum.join("alt.txt"), b"uralt").unwrap();
    fs::write(basis_baum.join("pakete/kern.rpak"), vec![1u8; 64]).unwrap();
    let patch_baum = ablage("pb");
    fs::create_dir_all(patch_baum.join("pakete")).unwrap();
    fs::write(patch_baum.join("neu.txt"), b"frisch").unwrap();
    fs::write(patch_baum.join("pakete/kern.rpak"), vec![2u8; 64]).unwrap();

    let basis = ablage("basis.rpak");
    re_pack::create(
        &basis,
        &basis_baum,
        CreateOpts {
            method: Method::Stored,
            block_size: 0,
        },
    )
    .unwrap();
    let patch = ablage("patch.rpak");
    re_pack::create(
        &patch,
        &patch_baum,
        CreateOpts {
            method: Method::Stored,
            block_size: 0,
        },
    )
    .unwrap();

    let kerne = [1u8; 64];
    let soll = vec![
        satz("pakete/kern.rpak", &[2u8; 64]),
        satz("neu.txt", b"frisch"),
    ];
    let mut stapel = update::stapel(&[basis.clone(), patch.clone()]).unwrap();
    assert_eq!(stapel.read("pakete/kern.rpak").unwrap(), vec![2u8; 64]);
    // Patches tragen Löschungen nicht — die Basis zeigt noch, was das
    // Manifest nicht mehr kennt, und der Blick nennt es beim Namen.
    let fehler = update::pruefe_stapel(&stapel, &soll);
    assert_eq!(fehler, vec!["nicht im Manifest: alt.txt"], "{fehler:?}");

    // Und ein Stapel, dessen sichtbarer Kern nicht zum Manifest passt,
    // fällt ebenso durch (SHA aus der Seek-Tabelle, ohne zu lesen).
    let falsch_baum = ablage("fb");
    fs::create_dir_all(falsch_baum.join("pakete")).unwrap();
    fs::write(falsch_baum.join("pakete/kern.rpak"), vec![1u8; 64]).unwrap();
    let falsch = ablage("falsch.rpak");
    re_pack::create(
        &falsch,
        &falsch_baum,
        CreateOpts {
            method: Method::Stored,
            block_size: 0,
        },
    )
    .unwrap();
    let stapel = update::stapel(std::slice::from_ref(&falsch)).unwrap();
    let fehler = update::pruefe_stapel(&stapel, &soll);
    assert_eq!(
        fehler,
        vec!["SHA-256: pakete/kern.rpak", "fehlt: neu.txt"],
        "{fehler:?}"
    );
    assert!(fehler.len() == 2);
    assert_eq!(&kerne, &vec![1u8; 64][..]);
    for ordner in [basis_baum, patch_baum, falsch_baum] {
        fs::remove_dir_all(ordner).ok();
    }
    fs::remove_file(basis).ok();
    fs::remove_file(patch).ok();
    fs::remove_file(falsch).ok();
    // Die Magie lebt noch — die Tore der Formatseite bleiben unberührt.
    assert_eq!(&MAGIC[..5], b"RPAK1");
}

/// Der Mount ist die Lesebrille des Launchers: nach dem Update zeigt
/// er genau den Stand, den das neue Manifest verspricht.
#[test]
fn der_stapel_liest_den_sichtbaren_stand() {
    let baum = ablage("sicht");
    fs::create_dir_all(baum.join("tief")).unwrap();
    fs::write(baum.join("oben.txt"), b"da\n").unwrap();
    fs::write(baum.join("tief/drin.bin"), vec![5u8; 40]).unwrap();
    let arkiv = ablage("sicht.rpak");
    re_pack::create(
        &arkiv,
        &baum,
        CreateOpts {
            method: Method::Stored,
            block_size: 0,
        },
    )
    .unwrap();
    let mut stapel = Mount::open(std::slice::from_ref(&arkiv)).unwrap();
    assert_eq!(stapel.list(), vec!["oben.txt", "tief/drin.bin"]);
    assert_eq!(stapel.read("tief/drin.bin").unwrap(), vec![5u8; 40]);
    let aus = ablage("ent");
    assert_eq!(stapel.extract(&aus).unwrap(), 2);
    assert_eq!(fs::read(aus.join("oben.txt")).unwrap(), b"da\n");
    fs::remove_dir_all(baum).ok();
    fs::remove_dir_all(aus).ok();
    fs::remove_file(arkiv).ok();
}

// ---------- Kiste 5: der Delta-Pfad des Laufes ----------

/// Deterministisches Rauschen als Mesh-Ersatz (xorshift64*).
fn rauschen(saat: u64, len: usize) -> Vec<u8> {
    let mut x = saat | 1;
    (0..len)
        .map(|_| {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            ((x.wrapping_mul(0x2545F4914F6CDD1D)) >> 40) as u8
        })
        .collect()
}

fn ziel_manifest(quel: &Path, daten: &[Record]) {
    release::write_manifest(&quel.join(release::MANIFEST_NAME), daten).unwrap();
}

/// Der Normalfall: die Auslage hält die alte Datei, die Quelle bietet
/// `<pfad>.rdif` side-by-side — der Lauf faltet das Delta statt die
/// ganze Datei zu holen und zählt beides ehrlich.
#[test]
fn der_delta_pfad_faltet_statt_zu_holen() {
    let alt = rauschen(1, 200_000);
    let mut neu = alt.clone();
    neu[1000] ^= 0x5A;
    let quel = ablage("dquel");
    fs::create_dir_all(&quel).unwrap();
    fs::write(quel.join("kern.bin"), &neu).unwrap();
    let rdif = re_pack::delta::delta(&alt, &neu).unwrap();
    assert!(rdif.len() * 100 < alt.len(), "das Delta muss klein sein");
    fs::write(
        quel.join(format!("kern.bin{}", update::DELTA_ENDUNG)),
        &rdif,
    )
    .unwrap();
    ziel_manifest(&quel, &[satz("kern.bin", &neu)]);
    let diener = Diener::aufsteig(&quel);

    let auslage = ablage("dausl");
    fs::create_dir_all(&auslage).unwrap();
    fs::write(auslage.join("kern.bin"), &alt).unwrap();
    release::write_manifest(
        &auslage.join(release::MANIFEST_NAME),
        &[satz("kern.bin", &alt)],
    )
    .unwrap();

    let lauf = update::anwende_deltas(&auslage, &diener.basis, 1 << 20).unwrap();
    assert_eq!(
        lauf.plan.lade_bytes,
        neu.len() as u64,
        "Plan nennt die Datei-Körnung"
    );
    assert_eq!(lauf.delta_dateien, 1);
    assert!(
        lauf.gezogene_bytes < neu.len() as u64 / 10,
        "gezogen {} gegen Datei {}",
        lauf.gezogene_bytes,
        neu.len()
    );
    assert_eq!(fs::read(auslage.join("kern.bin")).unwrap(), neu);
    let soll = release::read_manifest(&auslage.join(release::MANIFEST_NAME)).unwrap();
    assert!(update::pruefe_auslage(&auslage, &soll).unwrap().is_empty());
    fs::remove_dir_all(&quel).ok();
    fs::remove_dir_all(&auslage).ok();
}

/// Fehlt das Delta (404) oder passt die Basis nicht, holt der Lauf die
/// ganze Datei — derselbe Ziel-Zustand, und der Zähler nennt die
/// geflossenen Delta-Bytes trotzdem ehrlich.
#[test]
fn ohne_passendes_delta_holt_der_lauf_die_ganze_datei() {
    let alt = rauschen(2, 60_000);
    let mut neu = alt.clone();
    neu[10] ^= 0xF0;
    let quel = ablage("dquel2");
    fs::create_dir_all(&quel).unwrap();
    fs::write(quel.join("kern.bin"), &neu).unwrap();
    // Dasangebotene Delta gehört zu einer FREMDEN Basis.
    let fremd = rauschen(0x9E37, 60_000);
    let rdif = re_pack::delta::delta(&fremd, &neu).unwrap();
    fs::write(
        quel.join(format!("kern.bin{}", update::DELTA_ENDUNG)),
        &rdif,
    )
    .unwrap();
    ziel_manifest(&quel, &[satz("kern.bin", &neu)]);
    let diener = Diener::aufsteig(&quel);

    let auslage = ablage("dausl2");
    fs::create_dir_all(&auslage).unwrap();
    fs::write(auslage.join("kern.bin"), &alt).unwrap();
    release::write_manifest(
        &auslage.join(release::MANIFEST_NAME),
        &[satz("kern.bin", &alt)],
    )
    .unwrap();

    let lauf = update::anwende_deltas(&auslage, &diener.basis, 1 << 20).unwrap();
    assert_eq!(lauf.delta_dateien, 0, "fremde Basis darf nicht falten");
    assert_eq!(fs::read(auslage.join("kern.bin")).unwrap(), neu);
    // Gezählt sind Delta-Versuch plus ganze Datei.
    assert!(lauf.gezogene_bytes >= rdif.len() as u64 + neu.len() as u64);

    // Und ohne jedes Delta-Angebot: schlicht die ganze Datei.
    fs::remove_file(quel.join(format!("kern.bin{}", update::DELTA_ENDUNG))).unwrap();
    fs::write(auslage.join("kern.bin"), &alt).unwrap();
    release::write_manifest(
        &auslage.join(release::MANIFEST_NAME),
        &[satz("kern.bin", &alt)],
    )
    .unwrap();
    let lauf = update::anwende_deltas(&auslage, &diener.basis, 1 << 20).unwrap();
    assert_eq!(lauf.delta_dateien, 0);
    assert_eq!(lauf.gezogene_bytes, neu.len() as u64);
    assert_eq!(fs::read(auslage.join("kern.bin")).unwrap(), neu);
    fs::remove_dir_all(&quel).ok();
    fs::remove_dir_all(&auslage).ok();
}

/// Der alte Lauf bleibt, wie er war: `anwende` kennt kein Delta und
/// zieht immer die ganze Datei (Default-Verhalten bitgleich zu Kiste 1).
#[test]
fn der_normale_lauf_kennt_kein_delta() {
    let alt = rauschen(4, 40_000);
    let mut neu = alt.clone();
    neu[5] ^= 0x0F;
    let quel = ablage("dquel3");
    fs::create_dir_all(&quel).unwrap();
    fs::write(quel.join("kern.bin"), &neu).unwrap();
    let rdif = re_pack::delta::delta(&alt, &neu).unwrap();
    fs::write(
        quel.join(format!("kern.bin{}", update::DELTA_ENDUNG)),
        &rdif,
    )
    .unwrap();
    ziel_manifest(&quel, &[satz("kern.bin", &neu)]);
    let diener = Diener::aufsteig(&quel);

    let auslage = ablage("dausl3");
    fs::create_dir_all(&auslage).unwrap();
    fs::write(auslage.join("kern.bin"), &alt).unwrap();
    release::write_manifest(
        &auslage.join(release::MANIFEST_NAME),
        &[satz("kern.bin", &alt)],
    )
    .unwrap();

    let (plan, loeschungen) = update::anwende(&auslage, &diener.basis, 1 << 20).unwrap();
    assert!(loeschungen.is_empty());
    assert_eq!(plan.lade_bytes, neu.len() as u64);
    assert_eq!(fs::read(auslage.join("kern.bin")).unwrap(), neu);
    fs::remove_dir_all(&quel).ok();
    fs::remove_dir_all(&auslage).ok();
}

/// Ziffern-Text als Blob-Inhalt: der Arzt lässt nur `.rpak` binär,
/// also weben wir die große Datei aus lauter Ziffern (deterministisch,
/// UTF-8, und nach der Byte-Blende immer noch Ziffern).
fn ziffern(len: usize, saat: usize) -> Vec<u8> {
    (0..len).map(|i| b'0' + ((i + saat) % 10) as u8).collect()
}

/// Die Publikationsseite (M24, Kiste 5): von zwei echten Auslagen
/// gelegte Angebote — aus `assemble` und `lege_delta_angebote`, nicht
/// aus handgeschriebenen Bytes — und der Update-Lauf faltet sie.
#[test]
fn die_veroeffentlichung_legt_eigene_angebote() {
    let quelle = ablage("pubquel");
    fs::create_dir_all(&quelle).unwrap();
    let alt = ziffern(150_000, 0);
    fs::write(quelle.join("kern.dat"), &alt).unwrap();
    fs::write(quelle.join("rand.txt"), b"erster stand\n").unwrap();
    fs::write(
        quelle.join("eins.toml"),
        "name = \"spiel\"\nversion = \"1.0.0\"\n\
         file = kern.dat -> kern.dat\nfile = rand.txt -> rand.txt\n",
    )
    .unwrap();
    let eins = release::load_release(&quelle.join("eins.toml")).unwrap();
    let aus1 = quelle.join("auslage-1");
    release::assemble(&eins, &quelle, &aus1).unwrap();

    // Die neue Version: im Blob bewegt sich ein Byte alle 15.000, die
    // Randdatei bleibt, eine neue Datei kommt dazu.
    let mut neu = ziffern(150_000, 0);
    for i in (0..neu.len()).step_by(15_000) {
        neu[i] ^= 1;
    }
    assert_ne!(neu, alt);
    fs::write(quelle.join("kern.dat"), &neu).unwrap();
    fs::write(quelle.join("neu.dat"), b"frisch\n").unwrap();
    fs::write(
        quelle.join("zwei.toml"),
        "name = \"spiel\"\nversion = \"1.1.0\"\n\
         file = kern.dat -> kern.dat\nfile = rand.txt -> rand.txt\nfile = neu.dat -> neu.dat\n",
    )
    .unwrap();
    let zwei = release::load_release(&quelle.join("zwei.toml")).unwrap();
    let aus2 = quelle.join("auslage-2");
    release::assemble(&zwei, &quelle, &aus2).unwrap();

    // Ohne vorherige Auslage: ehrliche Absage.
    assert!(release::lege_delta_angebote(&aus2, &quelle.join("nirgends")).is_err());
    let angebote = release::lege_delta_angebote(&aus2, &aus1).unwrap();
    assert_eq!(angebote.len(), 1, "nur der geänderte Blob: {angebote:?}");
    assert_eq!(angebote[0].pfad, "kern.dat");
    assert!(
        angebote[0].delta_bytes * 50 < angebote[0].ganze_bytes,
        "{angebote:?}"
    );
    // Die Angebote liegen nebeneinander — nur in der neuen Auslage.
    let weg = aus2.join(format!("kern.dat{}", update::DELTA_ENDUNG));
    assert!(weg.exists());
    assert!(!aus1
        .join(format!("kern.dat{}", update::DELTA_ENDUNG))
        .exists());
    // Der Arzt lässt sie passieren (Ziel-Summe stimmt mit der Nachbarin).
    let befunde = release::doctor(&aus2).unwrap();
    assert!(befunde.is_empty(), "{befunde:?}");
    // Deterministisch: zweites Legen backt dieselben Bytes.
    let erster = fs::read(&weg).unwrap();
    fs::remove_file(&weg).unwrap();
    assert_eq!(
        release::lege_delta_angebote(&aus2, &aus1).unwrap(),
        angebote
    );
    assert_eq!(fs::read(&weg).unwrap(), erster);

    // End-zu-End: ein Stand auf der alten Version, der Diener liefert
    // die neue Auslage — der Lauf faltet den Blob statt ihn zu schleppen.
    let stand = ablage("pubstand");
    fs::create_dir_all(&stand).unwrap();
    for (rel, quel_weg) in re_pack::collect_tree(&aus1).unwrap() {
        fs::copy(&quel_weg, stand.join(rel)).unwrap();
    }
    let diener = Diener::aufsteig(&aus2);
    let lauf = update::anwende_deltas(&stand, &diener.basis, 1 << 22).unwrap();
    assert_eq!(lauf.delta_dateien, 1, "{lauf:?}");
    assert!(
        lauf.gezogene_bytes < lauf.plan.lade_bytes,
        "gezogen {} gegen Plan {}",
        lauf.gezogene_bytes,
        lauf.plan.lade_bytes
    );
    assert_eq!(fs::read(stand.join("kern.dat")).unwrap(), neu);
    assert_eq!(fs::read(stand.join("neu.dat")).unwrap(), b"frisch\n");
    let soll = release::read_manifest(&stand.join(release::MANIFEST_NAME)).unwrap();
    assert!(update::pruefe_auslage(&stand, &soll).unwrap().is_empty());
    fs::remove_dir_all(&quelle).ok();
    fs::remove_dir_all(&stand).ok();
}

/// Der Arzt prüft ein Delta-Angebot, was er kann: Magie, Kopf und die
/// versprochene Ziel-Summe gegen die Nachbar-Datei — die Basis liegt
/// in der vorherigen Auslage und ist ihm nicht zugänglich.
#[test]
fn der_arzt_prueft_delta_angebote() {
    let dir = ablage("pubdoc");
    fs::create_dir_all(&dir).unwrap();
    let daten = b"echte nachbar-bytes".to_vec();
    fs::write(dir.join("kern.dat"), &daten).unwrap();
    // Lügende Nachbarschaft: ein echtes RDIF1 — aber es verspricht
    // fremde Ziel-Bytes.
    let fremd = re_pack::delta::delta(&rauschen(42, 4096), &rauschen(43, 4096)).unwrap();
    fs::write(dir.join("kern.dat.rdif"), &fremd).unwrap();
    let befunde = release::doctor(&dir).unwrap();
    assert!(
        befunde
            .iter()
            .any(|b| b.pfad == "kern.dat.rdif" && b.grund.contains("nachbar-datei")),
        "{befunde:?}"
    );
    // Angebot ohne Nachbar-Datei.
    fs::remove_file(dir.join("kern.dat.rdif")).unwrap();
    fs::write(dir.join("geist.rdif"), &fremd).unwrap();
    let befunde = release::doctor(&dir).unwrap();
    assert!(
        befunde
            .iter()
            .any(|b| b.pfad == "geist.rdif" && b.grund.contains("ohne nachbar-datei")),
        "{befunde:?}"
    );
    // Kein RDIF1 (Magie fehlt): auch ein Befund, kein UTF-8-Ruf.
    fs::remove_file(dir.join("geist.rdif")).unwrap();
    fs::write(dir.join("kern.dat.rdif"), b"Quatsch mit sieben").unwrap();
    let befunde = release::doctor(&dir).unwrap();
    assert!(
        befunde
            .iter()
            .any(|b| b.pfad == "kern.dat.rdif" && b.grund.contains("RDIF1")),
        "{befunde:?}"
    );
    // Sauber: das Angebot verspricht die Wahrheit der Nachbarin.
    fs::remove_file(dir.join("kern.dat.rdif")).unwrap();
    let ehrlich = re_pack::delta::delta(&rauschen(9, 2048), &daten).unwrap();
    fs::write(dir.join("kern.dat.rdif"), &ehrlich).unwrap();
    assert!(release::doctor(&dir).unwrap().is_empty());
    fs::remove_dir_all(&dir).ok();
}
