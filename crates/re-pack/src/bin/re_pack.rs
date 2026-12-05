//! re-pack — das Werkzeug zum Package-Dateisystem (M10, docs/packagefs.md).
//!
//! ```text
//! re-pack create <baum> -o <archiv.rpak> [-stored] [-block <bytes>]
//! re-pack list   <archiv.rpak>...
//! re-pack extract <archiv.rpak>... -o <ziel>
//! re-pack verify <archiv.rpak>...
//! re-pack patch  <neuer-baum> -base <basis.rpak> -o <patch.rpak> [-stored] [-block <bytes>]
//! ```
//!
//! Mehrere Archive sind ein Overlay-Stapel: das letzte gewinnt. Der
//! `patch`-Befehl legt ein Archiv nur aus geänderten/neuen Dateien an —
//! Löschungen überlässt er der Manifest-Diff aus `services/buildkit`.

use std::path::PathBuf;

use anyhow::Result;

const USAGE: &str = "usage:
  re-pack create <tree> -o <out.rpak> [-stored] [-block <bytes>]
  re-pack list   <archive.rpak>...
  re-pack extract <archive.rpak>... -o <dir>
  re-pack verify <archive.rpak>...
  re-pack patch  <tree> -base <base.rpak> -o <patch.rpak> [-stored] [-block <bytes>]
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
