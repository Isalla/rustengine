//! perflauf — Lauf-Budgets (Werkbank): eine Verlangsamung reißt ein Tor,
//! statt mitzulaufen.
//!
//! Vier CPU-Simulations-Laende tragen ein gemessenes Budget in jeden
//! CI-Lauf: das Rauschfeld der PCG, die Relief-Hoehe, der Navigations-A*
//! und der Zwischensequenz-Interpreter. Sie sind bewusst GPU-frei und
//! datei-frei — deterministische Kernarbeit, auf jeder Maschine gleich.
//!
//! Die Kalibrierung gleicht das Tempo der Maschine aus: Neben jedem
//! Laend laeuft ein fester Rechen-Zirkel (Kalibrierung). Der Vergleich
//! gilt nicht in Millisekunden, sondern im Verhaeltnis Laend zu Zirkel.
//! Baumaschine-fest ist das Verhaeltnis aber nicht: der Zirkel ist
//! ALU-gepraegt, die Laenden sind speichergebunden, und je nach
//! Architektur wandern die Verhaeltnisse um Factors. Darum werden die
//! Grenzen auf der Maschine gezogen, auf der das Tor laeuft.
//!
//! Gemessen wird Best-of-Fuenf: das beste von fuenf aufeinanderfolgenden
//! Zuegen zaehlt, Ausreisser nach oben (Nachbarprozesse) werden so
//! verschmaeht. Die Budgets sitzen bewusst locker (Dreifaches des
//! Gemessenen): Das Tor ist eine grobe Reissleine, die echte
//! Verlangsamungen abfaengt — kein Wetzen um Prozente, das auf geteilten
//! Lauf-Ordnern ohnehin keiner halten kann.
//!
//! Der Bildpfad bleibt aus der Matrix draußen: Bild-Budgets haengen an
//! Treibern und Software-Rasterierern. Sie zaehlen lokal im Bild-Tor
//! (`scripts/ci/bild-tore.sh` gegen `scripts/ci/bild-sollbild.txt`,
//! docs/ci.md), das denselben Kalibrierungs-Zirkel benutzt — nur eben
//! auf der Maschine, die die Stempel auch malt.

use std::hint::black_box;
use std::time::Instant;

/// Zuege pro Laend (das beste Zaehlt).
const ZUEGE: usize = 5;

/// Ein einzelner Messlauf: Name, Bestzeit, Pruefsumme (gegen Wegoptimierung).
struct Lauf {
    name: &'static str,
    ms: f64,
    pruefsumme: u64,
}

// ── Die Laende ─────────────────────────────────────────────────────────

/// Kalibrierungs-Zirkel: eine feste F64-Kette, deren Ergebnis von keinem
/// Optimierer weggefaltet werden kann (black_box haelt die Abhaengigkeit).
fn kalibrierung() -> f64 {
    let mut x = 1.0f64;
    for i in 0..20_000_000u64 {
        x = black_box(x.mul_add(black_box(1.0000001), black_box(i as f64 * 1e-12)));
    }
    x
}

/// PCG-Rauschfeld: 400×400 Abtastungen mit drei Okaven.
fn laeuft_pcg() -> u64 {
    let mut summe = 0.0f64;
    for z in 0..400 {
        for x in 0..400 {
            for oktave in 0..3u32 {
                let wert = re_editor::pcg::feld(0x5EED, oktave, x as f64 * 0.37, z as f64 * 0.41)
                    .expect("endliche Koordinaten");
                summe += wert;
            }
        }
    }
    summe.to_bits()
}

/// Relief-Hoehe: 400×400 Abtastungen der Welt-Relief-Referenz.
fn laeuft_relief() -> u64 {
    re_world::relief::setze_weltgleich(7);
    let mut summe = 0.0f64;
    for z in 0..400 {
        for x in 0..400 {
            summe += re_world::relief::hoehe(x as f64 * 1.7, z as f64 * 2.3) as f64;
        }
    }
    summe.to_bits()
}

/// Navigations-A*: 60 Pfade ueber ein blockiertes 256×256-Raster.
fn laeuft_nav() -> u64 {
    let mut gitter = re_editor::nav::NavGrid::new(256, 256, 1.0, [0.0, 0.0]);
    // Ein vertikaler Wall mit zwei Luicken — die Pfade müssen um ihn herum.
    for y in 0..256u32 {
        if !(100..110).contains(&y) && !(200..210).contains(&y) {
            gitter.block_rect([128, y], [131, y]);
        }
    }
    let mut punkte = 0u64;
    for i in 0..60u32 {
        let start = [4.0 + i as f32 * 0.5, 8.0 + i as f32 * 3.1];
        let ziel = [250.0 - i as f32 * 0.7, 12.0 + i as f32 * 3.7];
        if let Some(pfad) = gitter.find_path(start, ziel) {
            punkte += pfad.len() as u64;
        }
    }
    punkte
}

/// Zwischensequenz-Interpreter: eine Partitur, 4000 Abtastungen.
fn laeuft_seq() -> u64 {
    let text = "\
spur kurve camera
key kurve 0.0 pos 0 2 0 blick 5 1 5 fov 0.9
key kurve 1.0 pos 6 2 4 blick 1 1 1 fov 1.2";
    let doc = re_editor::seq::SeqDoc::from_text(text).expect("mustere partitur");
    let mut gegen = 0u64;
    for i in 0..4000u64 {
        let t = i as f64 / 4000.0;
        if let Ok(wert) = doc.sample("kurve", t) {
            // Der Wert selbst haelt den Interpreter bei Arbeit.
            for c in wert.to_string().chars() {
                if (c as u64) & 1 == 0 {
                    gegen += 1;
                }
            }
        }
    }
    gegen
}

// ── Messung ────────────────────────────────────────────────────────────

fn bestes_ms<R>(mut laende: impl FnMut() -> R) -> f64 {
    let mut bestes = f64::MAX;
    for _ in 0..ZUEGE {
        let start = Instant::now();
        laende();
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        if ms < bestes {
            bestes = ms;
        }
    }
    bestes
}

fn messen() -> (f64, Vec<Lauf>) {
    let kal_ms = bestes_ms(|| black_box(kalibrierung()));
    let laeufe = vec![
        Lauf {
            name: "pcg-feld",
            ms: bestes_ms(|| black_box(laeuft_pcg())),
            pruefsumme: black_box(laeuft_pcg()),
        },
        Lauf {
            name: "relief",
            ms: bestes_ms(|| black_box(laeuft_relief())),
            pruefsumme: black_box(laeuft_relief()),
        },
        Lauf {
            name: "nav-ast",
            ms: bestes_ms(|| black_box(laeuft_nav())),
            pruefsumme: black_box(laeuft_nav()),
        },
        Lauf {
            name: "seq-spur",
            ms: bestes_ms(|| black_box(laeuft_seq())),
            pruefsumme: black_box(laeuft_seq()),
        },
    ];
    (kal_ms, laeufe)
}

// ── Sollbild und Tor ───────────────────────────────────────────────────

fn sollbild_lesen(pfad: &str) -> Result<Vec<(String, f64)>, String> {
    let text = std::fs::read_to_string(pfad).map_err(|e| format!("Sollbild: {e}"))?;
    let mut budget = Vec::new();
    for zeile in text.lines() {
        let zeile = zeile.trim();
        if zeile.is_empty() || zeile.starts_with('#') {
            continue;
        }
        let felder: Vec<&str> = zeile.split_whitespace().collect();
        if felder.len() != 2 {
            return Err(format!("Sollbild-Zeile: {zeile}"));
        }
        let grenze = felder[1]
            .parse::<f64>()
            .map_err(|_| format!("Zahl erwartet: {zeile}"))?;
        budget.push((felder[0].to_string(), grenze));
    }
    Ok(budget)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let sollbild = match args.first().map(|s| s.as_str()) {
        Some("--sollbild") => args
            .get(1)
            .cloned()
            .ok_or("--sollbild braucht einen Pfad")?,
        None => String::new(),
        Some(anderes) => {
            eprintln!("unknown flag: {anderes} (erwartet: --sollbild <pfad>)");
            std::process::exit(2);
        }
    };

    let (kal_ms, laeufe) = messen();
    let budget = if sollbild.is_empty() {
        None
    } else {
        Some(sollbild_lesen(&sollbild)?)
    };

    let mut fehler = 0usize;
    let mut zeilen = Vec::new();
    for lauf in &laeufe {
        let ratio = lauf.ms / kal_ms;
        match &budget {
            Some(b) => {
                let grenze = b
                    .iter()
                    .find(|(name, _)| name == lauf.name)
                    .map(|(_, g)| *g)
                    .ok_or_else(|| format!("Sollbild kennt Laend '{}' nicht", lauf.name))?;
                if ratio <= grenze {
                    zeilen.push(format!(
                        "SOLLBILD [{}]: ratio={ratio:.5} grenze={grenze:.5} ms={:.1}",
                        lauf.name, lauf.ms
                    ));
                } else {
                    zeilen.push(format!(
                        "ABWEICHUNG [{}]: ratio={ratio:.5} statt <= {grenze:.5} (ms={:.1})",
                        lauf.name, lauf.ms
                    ));
                    fehler += 1;
                }
            }
            None => zeilen.push(format!(
                "BERICHT [{}]: ratio={ratio:.5} ms={:.1} kal={:.1} pruefe={}",
                lauf.name, lauf.ms, kal_ms, lauf.pruefsumme
            )),
        }
    }
    for zeile in &zeilen {
        println!("{zeile}");
    }
    if let Some(b) = &budget {
        for (name, _) in b {
            if !laeufe.iter().any(|l| l.name == name) {
                eprintln!("Sollbild nennt unbekannten Laend: {name}");
                fehler += 1;
            }
        }
    }
    if fehler > 0 {
        eprintln!("lauf-budgete gerissen — {fehler} Laende ueber der Grenze");
        std::process::exit(1);
    }
    Ok(())
}
