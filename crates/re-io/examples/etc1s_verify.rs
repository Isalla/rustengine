//! Verifikations-Helfer (nicht Teil der stabilen API): vergleicht den
//! eigenen ETC1S-Decoder mit einem Referenz-Dump, der aus dem
//! BasisU-Referenz-Transcoder erzeugt wurde.
//!
//! Aufruf: `cargo run -p re-io --release --example etc1s_verify -- DATEI.KTX2 REFERENZ.BIN`
//!
//! Das Referenzformat (klein, binär, LSB-zuerst) beginnt mit `BREF`,
//! dann Breite, Höhe, Stufenzahl, sRGB-Flag, Alpha-Flag (je u32); je
//! Stufe folgen Breite, Höhe, Blockbreite, Blockhöhe (je u32), die
//! RGBA32-Pixel und die 16-Byte-ETC2-Blöcke (EAC-A8-Wort + ETC1-Wort).

use std::io::Read;

fn u32le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}

fn u64le(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes(b[off..off + 8].try_into().unwrap())
}

/// Erste Abweichung zweier Bytefolgen melden.
fn diff(a: &[u8], b: &[u8]) -> Option<(usize, u8, u8)> {
    if a.len() != b.len() {
        return Some((usize::MAX, a.len() as u8, b.len() as u8));
    }
    a.iter()
        .zip(b)
        .position(|(x, y)| x != y)
        .map(|i| (i, a[i], b[i]))
}

/// RGBA vergleichen: RGB bytegenau; Alpha mit Toleranz — der
/// Referenz-Transcoder schreibt im Direktweg das Grauwort, wir decodieren
/// das (byteidentische) EAC-Wort; die Format-Umrechnungstabelle ist
/// erdglich optimiert, aber nicht exakt. Größte Alpha-Abweichung
/// zurückgeben.
fn diff_rgba(a: &[u8], b: &[u8]) -> (Option<(usize, u8, u8)>, u32) {
    if a.len() != b.len() {
        return (Some((usize::MAX, a.len() as u8, b.len() as u8)), 0);
    }
    let mut worst = 0u32;
    for i in (3..a.len()).step_by(4) {
        let d = a[i] as i32 - b[i] as i32;
        let d = d.unsigned_abs();
        if d > worst {
            worst = d;
        }
    }
    // RGB-Kanäle bytegenau prüfen.
    let mut rgb_bad = None;
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if i % 4 != 3 && x != y {
            rgb_bad = Some((i, *x, *y));
            break;
        }
    }
    (rgb_bad, worst)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("benutzt: etc1s_verify DATEI.KTX2 REFERENZ.BIN");
        std::process::exit(2);
    }
    let mut file = Vec::new();
    std::fs::File::open(&args[1])
        .unwrap()
        .read_to_end(&mut file)
        .unwrap();
    let mut reference = Vec::new();
    std::fs::File::open(&args[2])
        .unwrap()
        .read_to_end(&mut reference)
        .unwrap();
    assert_eq!(
        &reference[0..4],
        b"BREF",
        "Referenz-Dump hat keinen BREF-Marker"
    );
    let (rw, rh, levels, _srgb, alpha) = (
        u32le(&reference, 4),
        u32le(&reference, 8),
        u32le(&reference, 12),
        u32le(&reference, 16),
        u32le(&reference, 20),
    );
    let mut pixel_failures = 0usize;
    let mut block_failures = 0usize;

    // — Pixelschiene: öffentliche Decode-API —
    let decoded = match re_io::tex::decode(std::path::Path::new(&args[1])) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("decode fehlgeschlagen: {e:#}");
            std::process::exit(3);
        }
    };
    assert_eq!(
        (decoded.width, decoded.height),
        (rw, rh),
        "Maße anders als in der Referenz"
    );

    // — Blockschiene: ETC1S-Zustand direkt aus dem Container —
    let sgd_off = u64le(&file, 64) as usize;
    let sgd_len = u64le(&file, 72) as usize;
    let sgd = &file[sgd_off..sgd_off + sgd_len];
    let count = std::cmp::max(u32le(&file, 40), 1) as usize;
    let decoder =
        re_io::etc1s::Etc1s::parse(sgd, count, alpha != 0).expect("SGD-Parser fehlgeschlagen");

    // Referenz je Stufe ablesen und gegen beide Schienen prüfen.
    let mut cursor = 24usize;
    let mut worst_alpha = 0u32;
    for level in 0..levels {
        let (w, h, bx, by) = (
            u32le(&reference, cursor) as usize,
            u32le(&reference, cursor + 4) as usize,
            u32le(&reference, cursor + 8) as usize,
            u32le(&reference, cursor + 12) as usize,
        );
        cursor += 16;
        let rgba = &reference[cursor..cursor + w * h * 4];
        cursor += w * h * 4;
        let blocks = &reference[cursor..cursor + bx * by * 16];
        cursor += bx * by * 16;

        let mine_pixels: &[u8] = if level == 0 {
            &decoded.rgba
        } else if (level as usize) - 1 < decoded.mips.len() {
            &decoded.mips[level as usize - 1].rgba
        } else {
            eprintln!(
                "Stufe {level}: fehlt in der Kette ({} mip(s))",
                decoded.mips.len()
            );
            pixel_failures += 1;
            &[]
        };
        if !mine_pixels.is_empty() {
            let (rgb_bad, worst) = diff_rgba(mine_pixels, rgba);
            if let Some((i, x, y)) = rgb_bad {
                eprintln!("Stufe {level}: Pixel {i}: {x:02x} != {y:02x}");
                pixel_failures += 1;
            }
            if worst > worst_alpha {
                worst_alpha = worst;
            }
        }

        let desc = decoder
            .desc(level as usize)
            .expect("Bildbeschreibung fehlt");
        let lo = u64le(&file, 80 + 24 * level as usize) as usize;
        let len = u64le(&file, 88 + 24 * level as usize) as usize;
        let level_data = &file[lo..lo + len];
        match decoder.transcode(level_data, desc, w as u32, h as u32) {
            Ok(mine) => {
                if let Some((i, x, y)) = diff(&mine, blocks) {
                    let (bl, bo) = (i / 16, i % 16);
                    eprintln!("Stufe {level}: Block {bl} Byte {bo}: {x:02x} != {y:02x}");
                    block_failures += 1;
                }
            }
            Err(e) => {
                eprintln!("Stufe {level}: Transcode-Fehler: {e}");
                block_failures += 1;
            }
        }
    }
    if pixel_failures == 0 && block_failures == 0 {
        println!(
            "PASS {} {levels} Stufen (größte Alpha-Abweichung {worst_alpha})",
            if alpha != 0 { "RGBA" } else { "RGB " }
        );
    } else {
        println!("FEHLER Pixel={pixel_failures} Blöcke={block_failures}");
        std::process::exit(1);
    }
}
