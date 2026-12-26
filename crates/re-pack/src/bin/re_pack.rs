//! re-pack — das Werkzeug zum Paket-Dateisystem (M10, docs/packagefs.md).
//!
//! ```text
//! re-pack create  <baum> -o <archiv.rpak> [-stored] [-block <bytes>]
//! re-pack list    <archiv.rpak>...
//! re-pack extract <archiv.rpak>... -o <ziel>
//! re-pack verify  <archiv.rpak>...
//! re-pack patch   <neuer-baum> -base <basis.rpak> -o <patch.rpak> [-stored] [-block <bytes>]
//! re-pack seal    <archiv.rpak>...                # Seitenwagen-Manifest
//! re-pack check   <archiv.rpak>...                # Seitenwagen nachprüfen
//! re-pack assemble <release.toml> -o <auslage>    # Release-Baum bauen
//!                 [-vorher <alte-auslage>]  # .rdif-Angebote für Geändert-Dateien legen
//! re-pack doctor  <auslage> [-strict]             # Abnahme-Hygiene
//! re-pack ross    <baum> -name <id> -version <x.y.z>
//!                 [-o <paket.rpp>] [-class optional] [-cap <c>]...
//!                 [-zwecke <verzeichnis.toml>]   # ross/2 mit Datei-Verzeichnis
//!                 [-key-id <kennung>]             # Ross-.rpp-Export
//! re-pack ross-check <paket.rpp>... [-key-id <k>] [-publishers <datei>]
//!                 # Struktur + Manifest + optionaler Verlegerliste
//! re-pack rex sign <elf> -o <spiel.rex> [-key-id <kennung>]
//!                 # Ross-.rex-Last: ELF64 pruefen + Signatursatz
//! re-pack rex check <spiel.rex>... [-key-id <k>] [-publishers <datei>]
//!                 # Form + Signaturstand
//! re-pack update plan|apply|check <auslage> [-from <http://…>] [-max <bytes>]
//!                 [-deltas]         # geänderte Dateien erst als Delta
//!                 # (side-by-side <pfad>.rdif), Rückfall auf die ganze
//! re-pack delta <alt> <neu> -o <delta.rdif>
//!                 # RDIF1-Binär-Delta backen (M24 Kiste 5)
//! re-pack falte <alt> <delta.rdif> -o <neu>
//!                 # Delta auf die Basis legen, beide Enden geprüft
//!                 # Update-Kette (M24): Manifest-Diff, Laden mit
//!                 # SHA-256-Pflicht, Löschungen entscheidet das Manifest
//! re-pack kette pruefe|weg|zeige <kette.jsonl> [-stand <hex>]
//!                 [-nach <hex> | -version <x.y.z>]
//!                 # Versions-Kette (M24): welcher Patch auf welchen
//!                 # Stand zieht — die Landkarte ehrlich auflösen
//! ```
//!
//! Mehrere Archive sind ein Overlay-Stapel: das letzte gewinnt. Der
//! `patch`-Befehl legt ein Archiv nur aus geänderten/neuen Dateien an —
//! Löschungen überlässt er der Manifest-Diff aus `services/buildkit`.
//! `assemble` und `doctor` sind die Zertifizierungs-Helfer (M10): sie
//! bauen eine launcher-fertige Auslage mit gesiegelten Paketen und
//! prüfen sie auf die Kleinigkeiten, an denen Konsolen-Abnahmen
//! sterben (Nicht-UTF-8, absolute Pfad-Spuren).

use std::path::{Path, PathBuf};

use anyhow::Context;
use anyhow::Result;

const USAGE: &str = "usage:
  re-pack create  <tree> -o <out.rpak> [-stored] [-block <bytes>]
  re-pack list    <archive.rpak>...
  re-pack extract <archive.rpak>... -o <dir>
  re-pack verify  <archive.rpak>...
  re-pack patch   <tree> -base <base.rpak> -o <patch.rpak> [-stored] [-block <bytes>]
  re-pack seal    <archive.rpak>...                  # sidecar manifest
  re-pack check   <archive.rpak>...                  # recheck sidecars
  re-pack assemble <release.toml> -o <staging-dir>   # release staging
  re-pack assemble … -vorher <old-staging-dir>       # lay .rdif delta offers for changed files
  re-pack doctor  <staging-dir> [-strict]            # cert hygiene audit
  re-pack ross    <tree> -name <rev.dotted> -version <x.y.z> [-o <pkg.rpp>] [-class optional] [-cap c]... [-zwecke <verzeichnis.toml>] [-key-id id]
  re-pack ross-check <pkg.rpp>... [-key-id id] [-publishers file]
  re-pack rex sign <elf> -o <game.rex> [-key-id id]   # Ross .rex payload: ELF64 check + sig trailer
  re-pack rex check <game.rex>... [-key-id id] [-publishers file]  # form + signature standing
  re-pack update plan|apply|check <staging-dir> [-from http://host/pfad] [-max bytes] [-deltas]  # M24 update chain
  re-pack delta <old> <new> -o <out.rdif>               # M24 binary delta (RDIF1)
  re-pack falte <old> <in.rdif> -o <new>                # apply a delta, both ends checked
  re-pack kette pruefe <kette.jsonl>                                  # M24 version chain
  re-pack kette weg <kette.jsonl> -stand <hex> (-nach <hex> | -version <x.y.z>)  # resolve the route
  re-pack kette zeige <kette.jsonl>                                   # the map as text
";

/// Aus args einen Flag-Wert ziehen (Positionale bleiben in Reihenfolge).
fn take_flag(args: &[String], name: &str) -> (Vec<String>, Option<String>) {
    let mut rest = Vec::new();
    let mut val = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == name && i + 1 < args.len() {
            val = Some(args[i + 1].clone());
            i += 2;
            continue;
        }
        rest.push(args[i].clone());
        i += 1;
    }
    (rest, val)
}

fn main() -> Result<()> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = argv.first() else {
        eprint!("{USAGE}");
        std::process::exit(2);
    };
    let args = &argv[1..];
    match cmd.as_str() {
        "create" => cmd_create(args),
        "list" => cmd_list(args),
        "extract" => cmd_extract(args),
        "verify" => cmd_verify(args),
        "patch" => cmd_patch(args),
        "seal" => cmd_seal(args),
        "check" => cmd_check(args),
        "assemble" => cmd_assemble(args),
        "doctor" => cmd_doctor(args),
        "update" => cmd_update(args),
        "delta" => cmd_delta(args),
        "falte" => cmd_falte(args),
        "kette" => cmd_kette(args),
        "ross" => cmd_ross(args),
        "ross-check" => cmd_ross_check(args),
        "rex" => cmd_rex(args),
        "-h" | "--help" | "help" => {
            print!("{USAGE}");
            Ok(())
        }
        other => {
            eprintln!("unbekannter befehl {other:?}\n\n{USAGE}");
            std::process::exit(2);
        }
    }
}

fn opts_from(args: &[String]) -> Result<(re_pack::CreateOpts, Vec<String>)> {
    let (rest, block) = take_flag(args, "-block");
    let stored = rest.iter().any(|a| a == "-stored");
    let rest: Vec<String> = rest.into_iter().filter(|a| a != "-stored").collect();
    let block_size: u32 = match block {
        Some(b) => b
            .parse()
            .map_err(|_| anyhow::anyhow!("-block braucht eine Zahl, kam {b:?}"))?,
        None => 1 << 20,
    };
    Ok((
        re_pack::CreateOpts {
            method: if stored {
                re_pack::Method::Stored
            } else {
                re_pack::Method::Zstd
            },
            block_size,
        },
        rest,
    ))
}

fn cmd_create(args: &[String]) -> Result<()> {
    let (args, out) = take_flag(args, "-o");
    let (opts, rest) = opts_from(&args)?;
    let [tree] = rest.as_slice() else {
        anyhow::bail!("create braucht <baum> -o <archiv>");
    };
    let out = out.ok_or_else(|| anyhow::anyhow!("create braucht -o <archiv>"))?;
    let n = re_pack::create(&PathBuf::from(out), &PathBuf::from(tree), opts)?;
    println!("{n} dateien gepackt");
    Ok(())
}

fn cmd_list(args: &[String]) -> Result<()> {
    anyhow::ensure!(!args.is_empty(), "list braucht mindestens ein archiv");
    let paths: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
    let mount = re_pack::Mount::open(&paths)?;
    for p in mount.list() {
        let size = mount.size(&p).unwrap_or(0);
        println!("{size}\t{p}");
    }
    Ok(())
}

fn cmd_extract(args: &[String]) -> Result<()> {
    let (rest, out) = take_flag(args, "-o");
    anyhow::ensure!(!rest.is_empty(), "extract braucht archiv(e) -o <ziel>");
    let out = out.ok_or_else(|| anyhow::anyhow!("extract braucht -o <ziel>"))?;
    let paths: Vec<PathBuf> = rest.iter().map(PathBuf::from).collect();
    let mut mount = re_pack::Mount::open(&paths)?;
    let n = mount.extract(&PathBuf::from(out))?;
    println!("{n} dateien ausgepackt");
    Ok(())
}

fn cmd_verify(args: &[String]) -> Result<()> {
    anyhow::ensure!(!args.is_empty(), "verify braucht mindestens ein archiv");
    let mut schlecht = 0usize;
    for a in args {
        let mut arch = re_pack::Archive::open(&PathBuf::from(a))?;
        for fund in arch.verify()? {
            println!("{a}: {fund}");
            schlecht += 1;
        }
    }
    if schlecht > 0 {
        std::process::exit(1);
    }
    Ok(())
}

fn cmd_patch(args: &[String]) -> Result<()> {
    let (args, out) = take_flag(args, "-o");
    let (args, base) = take_flag(&args, "-base");
    let (opts, rest) = opts_from(&args)?;
    let [tree] = rest.as_slice() else {
        anyhow::bail!("patch braucht <neuer-baum> -base <basis> -o <patch>");
    };
    let base = base.ok_or_else(|| anyhow::anyhow!("patch braucht -base <basis.rpak>"))?;
    let out = out.ok_or_else(|| anyhow::anyhow!("patch braucht -o <patch.rpak>"))?;
    let paths = [PathBuf::from(&base)];
    let mount = re_pack::Mount::open(&paths)?;
    // Nur Dateien, die neu sind oder deren SHA-256 sich vom Basis-Stand
    // unterscheidet, in ein Zwischenverzeichnis legen und das daraus
    // packen — der Patch trägt keine unveränderten Lasten.
    let tmp = std::env::temp_dir().join(format!("re-pack-patch-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    for (rel, abs) in re_pack::collect_tree(&PathBuf::from(tree))? {
        let bytes = std::fs::read(&abs)?;
        let same = mount
            .entry_sha(&rel)
            .is_some_and(|sha| sha == re_pack::sha_of(&bytes));
        if !same {
            let dest = tmp.join(&rel);
            if let Some(dir) = dest.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&dest, &bytes)?;
        }
    }
    let n = re_pack::create(&PathBuf::from(&out), &tmp, opts)?;
    std::fs::remove_dir_all(&tmp)?;
    println!("{n} dateien im patch (aus {tree:?} gegen {base:?})");
    Ok(())
}

fn cmd_seal(args: &[String]) -> Result<()> {
    anyhow::ensure!(!args.is_empty(), "seal braucht mindestens ein archiv");
    for a in args {
        let side = re_pack::release::seal(&PathBuf::from(a))?;
        println!(
            "gesiegelt: {} -> {}",
            a,
            side.file_name().and_then(|s| s.to_str()).unwrap_or("?")
        );
    }
    Ok(())
}

fn cmd_check(args: &[String]) -> Result<()> {
    anyhow::ensure!(!args.is_empty(), "check braucht mindestens ein archiv");
    let mut schlecht = 0usize;
    for a in args {
        if let Err(e) = re_pack::release::check(&PathBuf::from(a)) {
            println!("{a}: {e}");
            schlecht += 1;
        }
    }
    if schlecht > 0 {
        std::process::exit(1);
    }
    println!("{} pakete passen zu ihren manifesten", args.len());
    Ok(())
}

fn cmd_assemble(args: &[String]) -> Result<()> {
    let (rest, out) = take_flag(args, "-o");
    let (rest, vorher) = take_flag(&rest, "-vorher");
    let [toml] = rest.as_slice() else {
        anyhow::bail!("assemble braucht <release.toml> -o <auslage> [-vorher <alte-auslage>]");
    };
    let out = out.ok_or_else(|| anyhow::anyhow!("assemble braucht -o <auslage>"))?;
    let toml_path = PathBuf::from(toml);
    let release = re_pack::release::load_release(&toml_path)?;
    let root = toml_path.parent().unwrap_or(Path::new("."));
    let auslage = PathBuf::from(&out);
    let n = re_pack::release::assemble(&release, root, &auslage)?;
    println!(
        "{}: {} dateien als {} in {} (launcher.manifest.jsonl geschrieben)",
        release.name, n, release.version, out
    );
    // Die Publikationsseite des Delta-Pfads (M24 Kiste 5): mit einer
    // vorherigen Auslage legt assemble die <pfad>.rdif-Angebote selbst.
    if let Some(alt) = vorher {
        let angebote = re_pack::release::lege_delta_angebote(&auslage, &PathBuf::from(&alt))?;
        let delta: u64 = angebote.iter().map(|a| a.delta_bytes).sum();
        let ganze: u64 = angebote.iter().map(|a| a.ganze_bytes).sum();
        println!(
            "{} delta-angebote gelegt: {} bytes statt {} (rdif neben der datei)",
            angebote.len(),
            delta,
            ganze
        );
    }
    Ok(())
}

fn cmd_doctor(args: &[String]) -> Result<()> {
    let strict = args.iter().any(|a| a == "-strict");
    let rest: Vec<String> = args.iter().filter(|a| *a != "-strict").cloned().collect();
    let [dir] = rest.as_slice() else {
        anyhow::bail!("doctor braucht <auslage> [-strict]");
    };
    let befunde = re_pack::release::doctor(&PathBuf::from(dir))?;
    for b in &befunde {
        println!("{}: {}", b.pfad, b.grund);
    }
    if befunde.is_empty() {
        println!("auslage ist rein");
        return Ok(());
    }
    if strict {
        std::process::exit(1);
    }
    Ok(())
}

// ---------- Ross-Export (.rpp) ----------

/// Liest die lokale, strikte Verlegerliste. Sie ist eine Engine-Einstellung,
/// keine Angabe aus dem zu prüfenden Paket.
fn read_publisher_list(path: &str) -> Result<re_pack::ross::PublisherList> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("Verlegerliste {} lesen", path))?;
    re_pack::ross::PublisherList::parse(&text)
        .with_context(|| format!("Verlegerliste {} parsen", path))
}

/// Mehrfach-Flag aus args ziehen (Positionale bleiben in Reihenfolge).
fn take_all(args: &[String], name: &str) -> (Vec<String>, Vec<String>) {
    let mut vals = Vec::new();
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == name && i + 1 < args.len() {
            vals.push(args[i + 1].clone());
            i += 2;
            continue;
        }
        rest.push(args[i].clone());
        i += 1;
    }
    (vals, rest)
}

fn cmd_ross(args: &[String]) -> Result<()> {
    let (args, out) = take_flag(args, "-o");
    let (args, name) = take_flag(&args, "-name");
    let (args, version) = take_flag(&args, "-version");
    let (args, class) = take_flag(&args, "-class");
    let (args, key) = take_flag(&args, "-key-id");
    let (args, zwecke) = take_flag(&args, "-zwecke");
    let (caps, rest) = take_all(&args, "-cap");
    let [tree] = rest.as_slice() else {
        anyhow::bail!(
            "ross braucht <baum> -name <umgekehrter.name> -version <x.y.z> [-o <paket.rpp>] \
             [-zwecke <verzeichnis.toml>]"
        );
    };
    let name = name.ok_or_else(|| anyhow::anyhow!("ross braucht -name <umgekehrter.name>"))?;
    let version = version.ok_or_else(|| anyhow::anyhow!("ross braucht -version <x.y.z>"))?;
    // Mit -zwecke baut die CLI ein `ross/2`-Manifest aus der Deklaration; ohne
    // bleibt das flache `ross/1`. Zwecke werden NIE aus Dateiendungen geraten —
    // ohne Deklaration gibt es kein `ross/2` (§17).
    let mut manifest = match &zwecke {
        Some(pfad) => {
            let text = std::fs::read_to_string(pfad).with_context(|| format!("lesen {pfad}"))?;
            let verzeichnis = re_pack::ross::verzeichnis_parse(&text)?;
            re_pack::ross::Manifest::mit_verzeichnis(&name, &version, &verzeichnis)
        }
        None => re_pack::ross::Manifest::new(&name, &version),
    };
    if let Some(c) = &class {
        manifest.class = re_pack::ross::Class::parse(c)?;
    }
    manifest.capabilities = caps;
    // Ohne -o: der Name ist bereits dateiname-sicher (ASCII, Punkte).
    let out = out.unwrap_or_else(|| format!("{name}.rpp"));
    let key_id = key.unwrap_or_else(|| "re-pack-dev".into());
    let signer = re_pack::ross::DevSigner::new(&key_id);
    let n = re_pack::ross::export(
        &PathBuf::from(tree),
        &manifest,
        &PathBuf::from(&out),
        &re_pack::ross::Sha256,
        &signer,
    )?;
    let abi = manifest.abi.as_str();
    println!(
        "{n} dateien -> {out} (Ross .rpp, abi {abi}; Platzhalter-Signatur {key_id:?} — \
         Verleger-Vertrauen gibt es erst mit der Ross-Krypto-Freigabe)"
    );
    Ok(())
}

fn cmd_ross_check(args: &[String]) -> Result<()> {
    let (rest, key) = take_flag(args, "-key-id");
    let (rest, publishers) = take_flag(&rest, "-publishers");
    anyhow::ensure!(!rest.is_empty(), "ross-check braucht <paket.rpp>...");
    let key_id = key.unwrap_or_else(|| "re-pack-dev".into());
    let publisher_list = publishers.as_deref().map(read_publisher_list).transpose()?;
    let mut trust_failures = 0usize;
    for p in &rest {
        let bytes = std::fs::read(p).with_context(|| format!("lesen {p}"))?;
        let inhalt = re_pack::ross::inspect(&bytes)?;
        let text = std::str::from_utf8(&inhalt.manifest)
            .map_err(|_| anyhow::anyhow!("manifest kein UTF-8"))?;
        let manifest = re_pack::ross::manifest_parse(text)?;
        let (kid, _) = re_pack::ross::sig_block_parts(&inhalt.sig_block)?;
        let signaturlage = if let Some(list) = &publisher_list {
            // Die Liste entscheidet zuerst; DevEchoVerifier prüft nur das Toy-Echo.
            let eigen = re_pack::ross::DevEchoVerifier;
            let verifier = re_pack::ross::PublisherVerifier::new(list, &eigen);
            match re_pack::ross::verify_signature(&bytes, &verifier, &re_pack::ross::Sha256) {
                Ok(()) => format!(
                    "Verleger {:?} beglaubigt; Eigenbau-Echo bestätigt",
                    list.publisher(kid).unwrap_or("unbekannt")
                ),
                Err(_) => {
                    trust_failures += 1;
                    format!(
                        "verworfen oder nicht beglaubigt (schlüssel {:?})",
                        String::from_utf8_lossy(kid)
                    )
                }
            }
        } else {
            let eigen = re_pack::ross::DevVerifier::new(&key_id);
            match re_pack::ross::verify_signature(&bytes, &eigen, &re_pack::ross::Sha256) {
                Ok(()) => "Eigenbau-Echo bestätigt".to_string(),
                Err(_) => format!(
                    "fremd oder offen (schlüssel {:?}) — die verlegerliste entscheidet",
                    String::from_utf8_lossy(kid)
                ),
            }
        };
        println!(
            "{p}: {} {} ({}) — {} dateien, signatur: {signaturlage}",
            manifest.name,
            manifest.version,
            manifest.class.as_str(),
            inhalt.entries.len()
        );
    }
    if trust_failures > 0 {
        std::process::exit(1);
    }
    Ok(())
}

// ---------- Ross-Last (.rex) ----------

fn cmd_rex(args: &[String]) -> Result<()> {
    let Some((unter, rest)) = args.split_first().map(|(u, r)| (u.as_str(), r.to_vec())) else {
        anyhow::bail!("rex braucht sign <elf> -o <spiel.rex> oder check <spiel.rex>...");
    };
    match unter {
        "sign" => cmd_rex_sign(&rest),
        "check" => cmd_rex_check(&rest),
        other => anyhow::bail!("rex kennt nur sign und check, nicht {other:?}"),
    }
}

fn cmd_rex_sign(args: &[String]) -> Result<()> {
    let (args, out) = take_flag(args, "-o");
    let (args, key) = take_flag(&args, "-key-id");
    let [elf] = args.as_slice() else {
        anyhow::bail!("rex sign braucht <elf> -o <spiel.rex> [-key-id kennung]");
    };
    let daten = std::fs::read(elf).with_context(|| format!("lesen {elf}"))?;
    let key_id = key.unwrap_or_else(|| "re-pack-dev".into());
    let signer = re_pack::ross::DevSigner::new(&key_id);
    let gepackt = re_pack::rex::signiere(&daten, &re_pack::ross::Sha256, &signer)?;
    let ausgang = out.ok_or_else(|| anyhow::anyhow!("rex sign braucht -o <spiel.rex>"))?;
    std::fs::write(&ausgang, &gepackt).with_context(|| format!("schreibe {ausgang}"))?;
    println!(
        "{elf} -> {ausgang} (Ross .rex: ELF64 bestaetigt, Signatursatz {key_id:?} — \
         Platzhalter bis zur Ross-Krypto-Freigabe)"
    );
    Ok(())
}

fn cmd_rex_check(args: &[String]) -> Result<()> {
    let (rest, key) = take_flag(args, "-key-id");
    let (rest, publishers) = take_flag(&rest, "-publishers");
    anyhow::ensure!(!rest.is_empty(), "rex check braucht <spiel.rex>...");
    let key_id = key.unwrap_or_else(|| "re-pack-dev".into());
    let publisher_list = publishers.as_deref().map(read_publisher_list).transpose()?;
    let mut trust_failures = 0usize;
    for p in &rest {
        let daten = std::fs::read(p).with_context(|| format!("lesen {p}"))?;
        // Erst die Form: ohne tragfaehiges ELF64 ist alles Weitere müßig.
        if re_pack::rex::hat_sig(&daten) {
            let rex = re_pack::rex::untersuchen(&daten)?;
            let info = re_pack::rex::elf64_pruefen(rex.elf)?;
            let stand = if let Some(list) = &publisher_list {
                let eigen = re_pack::ross::DevEchoVerifier;
                let verifier = re_pack::ross::PublisherVerifier::new(list, &eigen);
                match re_pack::rex::pruefe_signatur(&daten, &verifier, &re_pack::ross::Sha256) {
                    Ok(_) => format!(
                        "Verleger {:?} beglaubigt; Eigenbau-Echo bestaetigt",
                        list.publisher(rex.key_id).unwrap_or("unbekannt")
                    ),
                    Err(_) => {
                        trust_failures += 1;
                        format!(
                            "verworfen oder nicht beglaubigt (schluessel {:?})",
                            String::from_utf8_lossy(rex.key_id)
                        )
                    }
                }
            } else {
                let eigen = re_pack::ross::DevVerifier::new(&key_id);
                match re_pack::rex::pruefe_signatur(&daten, &eigen, &re_pack::ross::Sha256) {
                    Ok(_) => "Eigenbau-Echo bestaetigt".to_string(),
                    Err(_) => format!(
                        "fremd oder offen (schluessel {:?}) — die Verlegerliste entscheidet",
                        String::from_utf8_lossy(rex.key_id)
                    ),
                }
            };
            println!("{p}: {} {} — Signatur: {stand}", info.typ, info.maschine);
        } else {
            let info = re_pack::rex::elf64_pruefen(&daten)?;
            if publisher_list.is_some() {
                trust_failures += 1;
            }
            println!(
                "{p}: {} {} — offen (kein Signatursatz); .rex will die Signatur vor dem Start",
                info.typ, info.maschine
            );
        }
    }
    if trust_failures > 0 {
        std::process::exit(1);
    }
    Ok(())
}

// ---------- Update (M24: Auslieferungs-Kreislauf) ----------

/// Launcher-Seite: `update plan|apply|check <auslage> [-from
/// <http://…>] [-max <bytes>]`. Die Quelle ist immer ein von
/// Menschenhand gesetztes `http://`-Ziel (ADR-0004) — die Engine
/// telefoniert nie von selbst.
fn cmd_update(args: &[String]) -> Result<()> {
    let Some(art) = args.first() else {
        anyhow::bail!("update braucht plan|apply|check <auslage> [-from <url>] [-max <bytes>]");
    };
    let (rest, quelle) = take_flag(&args[1..], "-from");
    let (rest, max) = take_flag(&rest, "-max");
    let deltas = rest.iter().any(|a| a == "-deltas");
    let rest: Vec<String> = rest.into_iter().filter(|a| a != "-deltas").collect();
    let max_bytes: u64 = match max {
        Some(m) => m
            .parse()
            .map_err(|_| anyhow::anyhow!("-max braucht eine Bytezahl, kam {m:?}"))?,
        None => 1 << 28,
    };
    let [auslage] = rest.as_slice() else {
        anyhow::bail!("update {art} braucht <auslage>");
    };
    let wurzel = PathBuf::from(auslage);
    match art.as_str() {
        "plan" => {
            let quelle =
                quelle.ok_or_else(|| anyhow::anyhow!("update plan braucht -from <url>"))?;
            let plan = plan_aus(&wurzel, &quelle, max_bytes)?;
            for a in &plan.anderungen {
                let wort = match a.art {
                    re_pack::update::Art::Hinzugekommen => "+",
                    re_pack::update::Art::Geloescht => "-",
                    re_pack::update::Art::Geaendert => "~",
                };
                println!("{wort} {} ({} bytes)", a.path, a.groesse);
            }
            println!(
                "plan: {} änderungen, {} bytes zu laden",
                plan.anderungen.len(),
                plan.lade_bytes
            );
        }
        "apply" => {
            let quelle =
                quelle.ok_or_else(|| anyhow::anyhow!("update apply braucht -from <http://…>"))?;
            if deltas {
                let lauf = re_pack::update::anwende_deltas(&wurzel, &quelle, max_bytes)?;
                println!(
                    "gelandet: {} geladen ({} als delta gefaltet), {} gelöscht, \
                     {} bytes geplant, {} gezogen",
                    lauf.plan.ladungen().count(),
                    lauf.delta_dateien,
                    lauf.loeschungen.len(),
                    lauf.plan.lade_bytes,
                    lauf.gezogene_bytes
                );
            } else {
                let (plan, loeschungen) = re_pack::update::anwende(&wurzel, &quelle, max_bytes)?;
                println!(
                    "gelandet: {} geladen, {} gelöscht, {} bytes bewegt",
                    plan.ladungen().count(),
                    loeschungen.len(),
                    plan.lade_bytes
                );
            }
        }
        "check" => {
            let weg = wurzel.join(re_pack::release::MANIFEST_NAME);
            let soll = re_pack::release::read_manifest(&weg)?;
            let fehler = re_pack::update::pruefe_auslage(&wurzel, &soll)?;
            for f in &fehler {
                println!("{f}");
            }
            if fehler.is_empty() {
                println!(
                    "auslage ehrlich: {} dateien, stand {}",
                    soll.len(),
                    re_pack::update::stand_von(&soll)
                );
            } else {
                std::process::exit(1);
            }
        }
        other => anyhow::bail!("update kennt plan|apply|check, nicht {other:?}"),
    }
    Ok(())
}

/// RDIF1-Delta backen (M24, Kiste 5): `re-pack delta <alt> <neu>
/// -o <delta.rdif>`. Deterministisch — derselbe Input backt bitgleich.
fn cmd_delta(args: &[String]) -> Result<()> {
    let (rest, aus) = take_flag(args, "-o");
    let [alt, neu] = rest.as_slice() else {
        anyhow::bail!("delta braucht <alt> <neu> -o <delta.rdif>");
    };
    let alte = std::fs::read(alt).with_context(|| format!("lesen {alt:?}"))?;
    let neue = std::fs::read(neu).with_context(|| format!("lesen {neu:?}"))?;
    let rdif = re_pack::delta::delta(&alte, &neue)?;
    let weg = aus.ok_or_else(|| anyhow::anyhow!("delta braucht -o <delta.rdif>"))?;
    std::fs::write(&weg, &rdif).with_context(|| format!("schreiben {weg:?}"))?;
    println!(
        "delta: {} -> {} bytes in {weg} ({} % der neuen Datei)",
        neue.len(),
        rdif.len(),
        100 * rdif.len() / neue.len().max(1)
    );
    Ok(())
}

/// Delta auf die Basis legen: `re-pack falte <alt> <delta.rdif>
/// -o <neu>`. Beide Enden werden geprüft — falsche Basis oder
/// beschädigtes Delta sind Fehler, nie ein halbes Bild.
fn cmd_falte(args: &[String]) -> Result<()> {
    let (rest, aus) = take_flag(args, "-o");
    let [alt, rdif] = rest.as_slice() else {
        anyhow::bail!("falte braucht <alt> <delta.rdif> -o <neu>");
    };
    let alte = std::fs::read(alt).with_context(|| format!("lesen {alt:?}"))?;
    let d = std::fs::read(rdif).with_context(|| format!("lesen {rdif:?}"))?;
    let neue = re_pack::delta::anwende(&alte, &d)?;
    let weg = aus.ok_or_else(|| anyhow::anyhow!("falte braucht -o <neu>"))?;
    std::fs::write(&weg, &neue).with_context(|| format!("schreiben {weg:?}"))?;
    println!("gefaltet: {} bytes -> {weg}", neue.len());
    Ok(())
}

/// Der Plan einer Auslage gegen eine Quelle: das Ziel-Manifest holen
/// und gegen den lokalen Stand diffen, ohne etwas in der Auslage zu
/// schreiben.
fn plan_aus(wurzel: &Path, quelle_basis: &str, max_bytes: u64) -> Result<re_pack::update::Plan> {
    anyhow::ensure!(
        !quelle_basis.ends_with('/'),
        "Quellen-Basis darf nicht auf '/' enden"
    );
    let url = format!("{quelle_basis}/{}", re_pack::release::MANIFEST_NAME);
    let ziel = re_pack::update::hole(&url, max_bytes)?;
    let text = String::from_utf8(ziel).context("Ziel-Manifest ist kein UTF-8")?;
    let weg = std::env::temp_dir().join(format!("re-pack-plan-{}.jsonl", std::process::id()));
    std::fs::write(&weg, &text)?;
    let plan = (|| -> Result<re_pack::update::Plan> {
        let neu = re_pack::release::read_manifest(&weg)?;
        let alte_datei = wurzel.join(re_pack::release::MANIFEST_NAME);
        let alt = if alte_datei.exists() {
            re_pack::release::read_manifest(&alte_datei)?
        } else {
            Vec::new()
        };
        Ok(re_pack::update::diff(&alt, &neu))
    })();
    std::fs::remove_file(&weg).ok();
    plan
}

// ---------- Versions-Kette (M24, Kiste 3) ----------

/// Ketten-Buch: `kette pruefe|weg|zeige`. Der aktuelle Stand kommt aus
/// `-stand <hex>` oder aus einer Auslage (`-auslage <verzeichnis>`,
/// dessen Manifest-Hash gerechnet wird) — beides zusammen ist ein
/// Widerspruch und deshalb ein Fehler.
fn cmd_kette(args: &[String]) -> Result<()> {
    let Some(art) = args.first() else {
        anyhow::bail!("kette braucht pruefe|weg|zeige <kette.jsonl> […]");
    };
    let (rest, stand) = take_flag(&args[1..], "-stand");
    let (rest, auslage) = take_flag(&rest, "-auslage");
    let (rest, nach) = take_flag(&rest, "-nach");
    let (rest, version) = take_flag(&rest, "-version");
    let [buch] = rest.as_slice() else {
        anyhow::bail!("kette {art} braucht <kette.jsonl>");
    };
    let kanten = re_pack::kette::lese(&PathBuf::from(buch))?;
    match art.as_str() {
        "pruefe" => {
            println!(
                "buch ehrlich: {} kanten, {} äste",
                kanten.len(),
                kanten
                    .iter()
                    .map(|k| re_pack::kette::kurz(&k.von).to_string())
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
            );
        }
        "zeige" => print!("{}", re_pack::kette::karte(&kanten)),
        "weg" => {
            anyhow::ensure!(
                stand.is_none() || auslage.is_none(),
                "kette weg will -stand ODER -auslage, nicht beide"
            );
            let jetzt = match (&stand, &auslage) {
                (Some(s), _) => s.clone(),
                (None, Some(ordner)) => {
                    let weg = PathBuf::from(ordner).join(re_pack::release::MANIFEST_NAME);
                    re_pack::release::chain_digest(&re_pack::release::read_manifest(&weg)?)
                }
                (None, None) => {
                    anyhow::bail!("kette weg braucht -stand <hex> oder -auslage <verzeichnis>")
                }
            };
            let pfad = match (&nach, &version) {
                (Some(z), None) => re_pack::kette::weg(&kanten, &jetzt, z)?,
                (None, Some(v)) => re_pack::kette::weg_nach_version(&kanten, &jetzt, v)?,
                _ => anyhow::bail!("kette weg braucht -nach <hex> oder -version <x.y.z>"),
            };
            if pfad.is_empty() {
                println!("stand {jetzt} ist schon das ziel — kein schritt nötig");
            }
            for (nr, schritt) in pfad.iter().enumerate() {
                println!(
                    "{}. {} -> {}  [patch {}, {}]",
                    nr + 1,
                    re_pack::kette::kurz(&schritt.aus),
                    re_pack::kette::kurz(&schritt.an),
                    schritt.kante.patch,
                    schritt.kante.archiv
                );
            }
            println!(
                "weg: {} schritt(e), ziel-stand {}",
                pfad.len(),
                pfad.last().map(|s| s.an.as_str()).unwrap_or(&jetzt)
            );
        }
        anderer => anyhow::bail!("kette kennt pruefe|weg|zeige, nicht {anderer:?}"),
    }
    Ok(())
}
