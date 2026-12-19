//! Textur-Laden über alle unterstützten Dateitypen hinweg.
//!
//! Die Engine liest Texturen immer als RGBA8. PNG/JPEG/TGA/BMP/QOI
//! übernimmt das `image`-Crate (nur Feature-Schalter, keine neuen
//! Pakete); **DDS** decodiert `re-io` selbst, denn das `image`-Crate
//! kennt das Format nicht und DDS ist der Hauslieferant für
//! GPU-Texturpakete: unkomprimiert (32-Bit nach Bitmaske — RGBA/BGRA/
//! A2B10G10R10, 16-Bit 5-6-5 und 1-5-5-5, 8-Bit Luminanz/Alpha) sowie
//! die blockkomprimierten BC1–BC5 (DXT1/3/4/5) sowie BC7 (`bc7`-Modul,
//! das Desktop-Format für RGBA-Qualität), inklusive DX10-Header.
//! BC6H meldet einen klaren Fehler, statt stillschweigend Müll zu
//! liefern — offen, bis es Float-Texturen gibt.
//!
//! **KTX2** liest `re-io` ebenfalls selbst: unkomprimierte Payloads
//! (R8/RGBA/BGRA), die BC-Formate über denselben Block-Decoder wie DDS
//! (Payloads sind bitgleich) sowie ETC2/EAC und ASTC (alle 14
//! 2D-Blockgrößen, UNORM und SRGB; eigene Decoder-Module mit
//! gegen zwei Referenzen fuzzvalidierter Bitgenauigkeit).
//! Basis-UASTC ist mitgelesen — seine Blöcke sind zulässige ASTC-4×4-
//! Blöcke und laufen über denselben Decoder (Profil aus dem DFD).
//! Zstd-superkomprimizierte Stufen packt das `ruzstd`-Crate (reines
//! Rust). Auch **ETC1S** decodiert `re-io` selbst: das `etc1s`-Modul
//! entfaltet Huffman-Tabellen, Codebücher und Scheibenbitströme zu
//! EAC-A8- plus ETC1-Wortblöcken — bytegenau gegen den
//! Binomial-Referenztranscoder verifiziert — und schiebt sie in den
//! `etc2`-Pfad.
//!
//! **OpenEXR** dekodiert das `exr`-Crate (reines Rust). EXR ist
//! linearer Fließkomma; für den RGBA8-Pfad wird klemmt und
//! sRGB-kodiert, damit Albedo aussieht wie eine PNG-Textur. Echte
//! HDR-Pipeline (Float-Texturen, Tonemapping im Shader) folgt später;
//! eigene Mip-Stufen aus der Datei ebenfalls.
//!
//! Mip-Ketten: DDS und KTX2 liefern eigene Stufen — alle
//! deklarierten und vollständigen wandern in [`Decoded::mips`];
//! abgeschnittene Ketten reduzieren sich auf die brauchbaren Stufen,
//! statt zu scheitern. Für Formate ohne Mips rechnet
//! [`build_mip_chain`] die Kette.

use anyhow::Result;
use std::fs;
use std::path::Path;

/// Dekodierte Textur: Breite, Höhe, RGBA-Bytes (Zeile für Zeile von
/// oben links).
#[derive(Debug)]
pub struct Decoded {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Weitere Stufen, wie die Datei sie liefert (DDS, KTX2); Formate
    /// ohne Mips lassen das Feld leer — aufrufende Seiten können die
    /// Kette mit [`build_mip_chain`] ergänzen.
    pub mips: Vec<Mip>,
}

/// Eine Mip-Stufe (Maße in Texel, RGBA wie bei [`Decoded`]).
#[derive(Debug)]
pub struct Mip {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Box-Filter-Kette für Formate ohne Mips im Kopf: jede Stufe
/// halbiert (abgerundet, mindestens 1) und mittelt 2×2 mit
/// Klemmen an ungeraden Kanten — billig, ohne Abhängigkeit, und
/// für Streaming näherungsweise GPU-trilinear.
pub fn build_mip_chain(rgba: &[u8], width: u32, height: u32) -> Vec<Mip> {
    let mut chain = Vec::new();
    let (mut w, mut h) = (width.max(1), height.max(1));
    let mut cur: Vec<u8> = rgba.to_vec();
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            let sy = (2 * y).min(h - 1);
            let sy1 = (2 * y + 1).min(h - 1);
            for x in 0..nw {
                let sx = (2 * x).min(w - 1);
                let sx1 = (2 * x + 1).min(w - 1);
                for c in 0..4 {
                    let a = cur[(sy * w + sx) as usize * 4 + c] as u32;
                    let b = cur[(sy * w + sx1) as usize * 4 + c] as u32;
                    let d = cur[(sy1 * w + sx) as usize * 4 + c] as u32;
                    let e = cur[(sy1 * w + sx1) as usize * 4 + c] as u32;
                    next[(y * nw + x) as usize * 4 + c] = ((a + b + d + e + 2) / 4) as u8;
                }
            }
        }
        chain.push(Mip {
            width: nw,
            height: nh,
            rgba: next,
        });
        cur = chain.last().unwrap().rgba.clone();
        w = nw;
        h = nh;
    }
    chain
}

/// Textur anhand des Dateiinhalts decodieren (Magie schlägt Endung).
pub fn decode(path: &Path) -> Result<Decoded> {
    let bytes = fs::read(path)?;
    let d = decode_bytes(&bytes).map_err(|e| e.context(format!("textur {}", path.display())))?;
    Ok(d)
}

/// wie [`decode`], aber mit fertigen Bytes (z. B. aus dem Paket-Puffer).
pub fn decode_bytes(bytes: &[u8]) -> anyhow::Result<Decoded> {
    decode_bytes_mit(bytes, true)
}

/// Wie [`decode_bytes`], aber mit dem Farm-Schalter (M20-Kiste 2):
/// `farm = true` dekomprimiert mehrstufige KTX2-Zstd-Texturen über den
/// gemeinsamen Kernpool von `re-tasks` — Stufe für Stufe, Join in
/// Stufenreihenfolge, bytegleich zum sequentiellen Pfad (Tor:
/// `ktx2_zstd_farm_und_sequenz_bytegleich`). Andere Formate kennen
/// noch keinen Farm-Pfad und laufen so oder so sequentiell.
pub fn decode_bytes_mit(bytes: &[u8], farm: bool) -> anyhow::Result<Decoded> {
    if bytes.starts_with(b"DDS ") {
        return dds::decode(bytes);
    }
    if bytes.starts_with(&ktx2::MAGIC) {
        return ktx2::decode_mit(bytes, farm);
    }
    if bytes.starts_with(&EXR_MAGIC) {
        return decode_exr(bytes);
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    if reader.format().is_none() {
        anyhow::bail!("unbekanntes Texturformat");
    }
    let img = reader.decode()?;
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    Ok(Decoded {
        width: w,
        height: h,
        rgba: rgba.into_raw(),
        mips: Vec::new(),
    })
}

/// Endungen, die [`decode`] versteht (für Auswahl-Dialoge/Doku).
pub const TEXTURE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "tga", "bmp", "qoi", "dds", "ktx2", "exr",
];

// ── DDS ──────────────────────────────────────────────────────────────

mod dds {
    use super::{Decoded, Mip};
    use anyhow::{bail, Result};

    const DDPF_ALPHAPIXELS: u32 = 0x1;
    const DDPF_FOURCC: u32 = 0x4;
    const DDPF_RGB: u32 = 0x40;
    const DDPF_LUMINANCE: u32 = 0x20_000;

    fn u32le(b: &[u8], off: usize) -> Result<u32> {
        let s = b
            .get(off..off + 4)
            .ok_or_else(|| anyhow::anyhow!("dds: Datei zu kurz"))?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn fourcc(b: &[u8], off: usize) -> [u8; 4] {
        [b[off], b[off + 1], b[off + 2], b[off + 3]]
    }

    /// 5-6-5 → RGB8 (Alpha 255).
    fn unpack565(c: u16) -> [u8; 3] {
        let r = ((c >> 11) & 0x1F) as u32;
        let g = ((c >> 5) & 0x3F) as u32;
        let b = (c & 0x1F) as u32;
        [
            ((r << 3) | (r >> 2)) as u8,
            ((g << 2) | (g >> 4)) as u8,
            ((b << 3) | (b >> 2)) as u8,
        ]
    }

    /// n-Bit-Feld normalisiert auf 8 Bit.
    fn widen(raw: u32, bits: u32) -> u8 {
        if bits == 0 {
            return 0;
        }
        if bits >= 8 {
            (raw >> (bits - 8)) as u8
        } else {
            ((raw * 255) / ((1u32 << bits) - 1)) as u8
        }
    }

    /// BC1-Farbpalette aus zwei 5-6-5-Endpunkten.
    fn bc1_palette(c0: u16, c1: u16) -> [[u8; 3]; 4] {
        let a = unpack565(c0);
        let b = unpack565(c1);
        let mut out = [[a[0], a[1], a[2]], [b[0], b[1], b[2]], [0u8; 3], [0u8; 3]];
        if c0 > c1 {
            out[2] = [
                ((2 * a[0] as u32 + b[0] as u32) / 3) as u8,
                ((2 * a[1] as u32 + b[1] as u32) / 3) as u8,
                ((2 * a[2] as u32 + b[2] as u32) / 3) as u8,
            ];
            out[3] = [
                ((a[0] as u32 + 2 * b[0] as u32) / 3) as u8,
                ((a[1] as u32 + 2 * b[1] as u32) / 3) as u8,
                ((a[2] as u32 + 2 * b[2] as u32) / 3) as u8,
            ];
        } else {
            out[2] = [
                ((a[0] as u32 + b[0] as u32) / 2) as u8,
                ((a[1] as u32 + b[1] as u32) / 2) as u8,
                ((a[2] as u32 + b[2] as u32) / 2) as u8,
            ];
            out[3] = [0, 0, 0]; // vierter Farbton = transparent (1-Bit-Alpha)
        }
        out
    }

    /// Ein 4×4-BC1-Farbblock expandieren (8 Byte Blockdaten).
    fn decode_bc1_block(blk: &[u8], out: &mut [[u8; 3]; 16]) {
        let c0 = u16::from_le_bytes([blk[0], blk[1]]);
        let c1 = u16::from_le_bytes([blk[2], blk[3]]);
        let pal = bc1_palette(c0, c1);
        for row in 0..4 {
            let bits = blk[4 + row];
            for col in 0..4 {
                let sel = ((bits >> (col * 2)) & 3) as usize;
                out[row * 4 + col] = pal[sel];
            }
        }
    }

    /// BC3/BC4-Alpha-Palette: zwei 8-Bit-Endpunkte, 6/7/8 Stufen.
    fn bc_alpha_table(a0: u8, a1: u8) -> [u8; 8] {
        let mut t = [0u8; 8];
        if a0 > a1 {
            for (i, v) in t.iter_mut().enumerate() {
                *v = (((7 - i) as u32 * a0 as u32 + i as u32 * a1 as u32) / 7) as u8;
            }
        } else {
            for (i, v) in t.iter_mut().take(6).enumerate() {
                *v = (((5 - i) as u32 * a0 as u32 + i as u32 * a1 as u32) / 5) as u8;
            }
            t[6] = 0;
            t[7] = 255;
        }
        t
    }

    /// 48 Bits als u64 (little-endian, 6 Byte).
    fn bits48(s: &[u8]) -> u64 {
        let mut v = 0u64;
        for (i, &byte) in s.iter().enumerate().take(6) {
            v |= (byte as u64) << (i * 8);
        }
        v
    }

    /// BC1/BC2/BC3/BC4/BC5/BC7 blockweise nach RGBA8 expandieren —
    /// shared von DDS und KTX2 (beide Payloads sind bitgleich).
    pub(super) fn decode_blocks(
        b: &[u8],
        off: usize,
        width: u32,
        height: u32,
        four: &[u8; 4],
        rgba: &mut [u8],
    ) -> Result<()> {
        let kind = match four {
            b"DXT1" | b"BC1 " => 1,
            b"DXT2" | b"DXT3" | b"BC2 " => 2,
            b"DXT4" | b"DXT5" | b"BC3 " => 3,
            b"ATI1" | b"BC4 " => 4,
            b"ATI2" | b"BC5 " => 5,
            b"BC7\0" => 7,
            other => bail!(
                "dds: VierCC '{}' wird nicht decodiert (BC6H gehört in die Offline-Pipeline)",
                String::from_utf8_lossy(other)
            ),
        };
        let block_bytes = if kind == 1 || kind == 4 { 8 } else { 16 };
        let bw = (width as usize).div_ceil(4);
        let bh = (height as usize).div_ceil(4);
        let need = off + bw * bh * block_bytes;
        if b.len() < need {
            bail!("dds: zu wenig Blockdaten ({} < {need})", b.len());
        }
        for by in 0..bh {
            for bx in 0..bw {
                let base = off + (by * bw + bx) * block_bytes;
                if kind == 7 {
                    // BC7 liefert RGBA in einem Durchgang (bc7-Modul).
                    let mut px = [[0u8; 4]; 16];
                    crate::bc7::decode_block(&b[base..base + 16], &mut px);
                    for (i, p) in px.iter().enumerate() {
                        let gx = bx * 4 + i % 4;
                        let gy = by * 4 + i / 4;
                        if gx >= width as usize || gy >= height as usize {
                            continue;
                        }
                        rgba[(gy * width as usize + gx) * 4..][..4].copy_from_slice(p);
                    }
                    continue;
                }
                let mut color = [[0u8; 3]; 16];
                let mut alpha = [255u8; 16];
                match kind {
                    1..=3 => {
                        let cblk = if kind == 1 { base } else { base + 8 };
                        decode_bc1_block(&b[cblk..cblk + 8], &mut color);
                        if kind == 2 {
                            // DXT3: 16 explizite 4-Bit-Alphas (8 Byte).
                            for i in 0..8 {
                                let byte = b[base + i];
                                alpha[i * 2] = (byte & 0xF) * 17;
                                alpha[i * 2 + 1] = (byte >> 4) * 17;
                            }
                        } else if kind == 3 {
                            // DXT5: interpolierte Alpha-Tabelle (8 Byte).
                            let t = bc_alpha_table(b[base], b[base + 1]);
                            let bits = bits48(&b[base + 2..base + 8]);
                            for i in 0..16 {
                                alpha[i] = t[((bits >> (i * 3)) & 7) as usize];
                            }
                        }
                    }
                    4 | 5 => {
                        // BC4: Rot aus der Alpha-Interpolation, BC5: + Grün.
                        let tr = bc_alpha_table(b[base], b[base + 1]);
                        let rbits = bits48(&b[base + 2..base + 8]);
                        let tg = if kind == 5 {
                            bc_alpha_table(b[base + 8], b[base + 9])
                        } else {
                            [0u8; 8]
                        };
                        let gbits = if kind == 5 {
                            bits48(&b[base + 10..base + 16])
                        } else {
                            0
                        };
                        for i in 0..16 {
                            color[i][0] = tr[((rbits >> (i * 3)) & 7) as usize];
                            color[i][1] = if kind == 5 {
                                tg[((gbits >> (i * 3)) & 7) as usize]
                            } else {
                                0
                            };
                        }
                    }
                    _ => unreachable!(),
                }
                for py in 0..4 {
                    for px in 0..4 {
                        let gx = bx * 4 + px;
                        let gy = by * 4 + py;
                        if gx >= width as usize || gy >= height as usize {
                            continue;
                        }
                        let o = (gy * width as usize + gx) * 4;
                        let i = py * 4 + px;
                        rgba[o] = color[i][0];
                        rgba[o + 1] = color[i][1];
                        rgba[o + 2] = color[i][2];
                        rgba[o + 3] = if kind == 4 { 255 } else { alpha[i] };
                    }
                }
            }
        }
        Ok(())
    }

    /// Nach Level entscheidbare Pixelformat-Auswahl.
    enum Sel {
        Blocks([u8; 4]),
        Rgba {
            bpp: u32,
            masks: [u32; 4],
            alpha: bool,
        },
        Luma {
            bpp: u32,
            alpha_only: bool,
            la8: bool,
        },
    }

    fn block_bytes(four: &[u8; 4]) -> usize {
        match four {
            b"DXT1" | b"BC1 " | b"ATI1" | b"BC4 " => 8,
            _ => 16,
        }
    }

    /// Bytes einer Mip-Stufe bei gegebenen Maßen.
    fn level_bytes(sel: &Sel, w: u32, h: u32) -> usize {
        match sel {
            Sel::Blocks(four) => {
                (w as usize).div_ceil(4) * (h as usize).div_ceil(4) * block_bytes(four)
            }
            Sel::Rgba { bpp, .. } | Sel::Luma { bpp, .. } => {
                (w as usize) * (h as usize) * (*bpp as usize / 8)
            }
        }
    }

    /// Eine Stufe nach RGBA decodieren; Datengröße muss die
    /// aufrufende Seite über [`level_bytes`] sichergestellt haben.
    fn decode_level(b: &[u8], off: usize, width: u32, height: u32, sel: &Sel) -> Result<Vec<u8>> {
        let pixels = (width as usize) * (height as usize);
        let mut rgba = vec![0u8; pixels * 4];
        match sel {
            Sel::Blocks(four) => decode_blocks(b, off, width, height, four, &mut rgba)?,
            Sel::Rgba { bpp, masks, alpha } => {
                // Unkomprimiert: nach Bitmasken entpacken.
                let take = |c: u64, m: u32| -> u8 {
                    if m == 0 {
                        return 0;
                    }
                    let lo = m.trailing_zeros();
                    let n = m.count_ones();
                    let raw = ((c >> lo) & (m >> lo) as u64) as u32;
                    widen(raw, n)
                };
                let [mr, mg, mb, ma] = *masks;
                for i in 0..pixels {
                    let step = (*bpp / 8) as usize;
                    let o = off + i * step;
                    if o + step > b.len() {
                        bail!("dds: Datendatei zu kurz");
                    }
                    let c = if *bpp == 32 {
                        u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as u64
                    } else {
                        u16::from_le_bytes([b[o], b[o + 1]]) as u64
                    };
                    rgba[i * 4] = take(c, mr);
                    rgba[i * 4 + 1] = take(c, mg);
                    rgba[i * 4 + 2] = take(c, mb);
                    rgba[i * 4 + 3] = if *alpha { take(c, ma) } else { 255 };
                }
            }
            Sel::Luma {
                bpp,
                alpha_only,
                la8,
            } => {
                // L8 / A8 / LA8 / L16 — Graustufen und reine Alpha-Kanäle.
                for i in 0..pixels {
                    if *bpp == 8 {
                        let o = off + i;
                        if o >= b.len() {
                            bail!("dds: Datendatei zu kurz");
                        }
                        let v = b[o];
                        let px = if *alpha_only {
                            [0, 0, 0, v]
                        } else {
                            [v, v, v, 255]
                        };
                        rgba[i * 4..i * 4 + 4].copy_from_slice(&px);
                    } else {
                        let o = off + i * 2;
                        if o + 2 > b.len() {
                            bail!("dds: Datendatei zu kurz");
                        }
                        let px = if *la8 {
                            [b[o], b[o], b[o], b[o + 1]]
                        } else {
                            let c = u16::from_le_bytes([b[o], b[o + 1]]);
                            let l = ((c as u32 * 255) / 65535) as u8;
                            [l, l, l, 255]
                        };
                        rgba[i * 4..i * 4 + 4].copy_from_slice(&px);
                    }
                }
            }
        }
        Ok(rgba)
    }

    pub fn decode(b: &[u8]) -> Result<Decoded> {
        if b.len() < 128 || !b.starts_with(b"DDS ") {
            bail!("dds: Kopf fehlt");
        }
        let height = u32le(b, 12)?;
        let width = u32le(b, 16)?;
        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            bail!("dds: Maße {width}x{height} unplausibel");
        }
        // DDS_HEADER: pixelFormat sitzt bei Dateiversatz 76 — dwFlags
        // also bei 80, dwFourCC bei 84, BitCount bei 88, Masken ab 92.
        let pf_flags = u32le(b, 80)?;
        let four = fourcc(b, 84);
        let bpp = u32le(b, 88)?;
        let masks = [u32le(b, 92)?, u32le(b, 96)?, u32le(b, 100)?, u32le(b, 104)?];
        let mut data_off = 128usize;

        // Formatwahl; DX10-Kopf trägt das Format im DXGI-Feld statt im VierCC.
        let sel = if four == *b"DX10" {
            if b.len() < 148 {
                bail!("dds: DX10-Kopf abgeschnitten");
            }
            let dxgi = u32le(b, 128)?;
            // DXGI_FORMAT-Werte: 71–73 BC1, 74–76 BC2, 77–79 BC3,
            // 80–82 BC4, 83–85 BC5, 98–100 BC7 (jeweils
            // TYPELESS/UNORM[SRGB]-Dreiergruppen).
            let four_like = match dxgi {
                71..=73 => *b"DXT1",
                74..=76 => *b"DXT3",
                77..=79 => *b"DXT5",
                80..=82 => *b"ATI1",
                83..=85 => *b"ATI2",
                98..=100 => *b"BC7\0",
                other => bail!(
                    "dds: DX10-Format {other} wird nicht decodiert (BC6H gehört in die Offline-Pipeline)"
                ),
            };
            data_off = 148;
            Sel::Blocks(four_like)
        } else if pf_flags & DDPF_FOURCC != 0 {
            Sel::Blocks(four)
        } else if pf_flags & DDPF_RGB != 0 {
            match bpp {
                32 | 16 => {
                    // 16-Bit ohne Masken: stillschweigend 5-6-5 annehmen.
                    let mut masks = masks;
                    if bpp == 16 && masks == [0, 0, 0, 0] {
                        masks = [0x7C00, 0x03E0, 0x001F, 0];
                    }
                    Sel::Rgba {
                        bpp,
                        masks,
                        alpha: pf_flags & DDPF_ALPHAPIXELS != 0,
                    }
                }
                other => bail!("dds: RGB mit {other} bit/pixel nicht unterstützt"),
            }
        } else if pf_flags & DDPF_LUMINANCE != 0 || pf_flags & 0x2 != 0 {
            match bpp {
                8 | 16 => Sel::Luma {
                    bpp,
                    alpha_only: pf_flags & DDPF_LUMINANCE == 0,
                    la8: bpp == 16 && pf_flags & DDPF_ALPHAPIXELS != 0,
                },
                other => bail!("dds: Luminanz/Alpha mit {other} bit/pixel nicht unterstützt"),
            }
        } else {
            bail!("dds: unbekanntes pixelFormat (flags {pf_flags:#x})");
        };

        // Mip-Stufen: dwMipMapCount bei 28 (0 gezählt wie 1).
        // Würfeldateien (dwCaps2 0x200/0x400) über springen die Stufen
        // über alle faces — für sie bleibt vorerst Stufe 0 von face 0.
        let want = u32le(b, 28)?.max(1);
        let cube = u32le(b, 112)? & 0x600 != 0;
        let mip_count = if cube { 1 } else { want };

        let mut base: Option<Vec<u8>> = None;
        let mut mips = Vec::new();
        let mut off = data_off;
        let (mut lw, mut lh) = (width, height);
        for i in 0..mip_count {
            let need = level_bytes(&sel, lw, lh);
            // Stufe 0 muss voll da sein, ehe decodiert (und alloziert)
            // wird — sonst erzwingt ein briefmarkengroßer Kopf mit
            // Lügen-Maßen eine Gigabyte-Allokation vor dem Bail
            // (Sicherheitsphase 2026-12-13).
            if i == 0 && off.checked_add(need).is_none_or(|e| e > b.len()) {
                bail!("dds: Datendatei kürzer als Stufe 0 ({need} Bytes nötig)");
            }
            if i > 0 && off + need > b.len() {
                // Abgeschnittene Kette: was vollständig da ist, gilt —
                // Stufe 0 bleibt trotzdem lesbar.
                break;
            }
            let px = decode_level(b, off, lw, lh, &sel)?;
            match &base {
                None => base = Some(px),
                Some(_) => mips.push(Mip {
                    width: lw,
                    height: lh,
                    rgba: px,
                }),
            }
            off += need;
            lw = (lw / 2).max(1);
            lh = (lh / 2).max(1);
        }
        let rgba = base.ok_or_else(|| anyhow::anyhow!("dds: Datendatei zu kurz"))?;
        Ok(Decoded {
            width,
            height,
            rgba,
            mips,
        })
    }
}

// ── KTX 2.0 ──────────────────────────────────────────────────────────

mod ktx2 {
    //! KTX2-Container: deklarierte Stufen wandern nach RGBA8 (wie bei
    //! DDS); abgeschnittene Ketten reduzieren sich, statt zu scheitern.
    //!
    //! Verstanden werden unkomprimizierte Payloads (R8, RGBA, BGRA —
    //! zeilenmajor von oben, wie DDS), die blockkomprimierten
    //! BC1–BC5/BC7-Daten über denselben Block-Decoder wie bei DDS
    //! (KTX2-Payloads sind bitidentisch zu DDS) sowie ETC2/EAC und
    //! ASTC in allen 14 2D-Blockgrößen (UNORM/SRGB). Bei
    //! `vkFormat = UNDEFINED` entscheidet der Data Format Descriptor:
    //! Basis-UASTC (Farbmodell 166) ist zulässiger ASTC-4×4-Stoff und
    //! läuft über denselben Decoder — die Transferfunktion aus dem DFD
    //! liefert das UNORM-/SRGB-Profil; die Kanal-IDs braucht der
    //! CPU-Pfad nicht, dekodierte RGBA-Texel sind bereits die Wahrheit.
    //! klare Fehler, bis der Transcoder einzieht; Zstd-Superkompression
    //! packt `ruzstd` pro Stufe (reines Rust). Cubemap,
    //! 3D und Arrays folgen später.

    use super::{Decoded, Mip};
    use anyhow::{bail, Result};

    pub const MAGIC: [u8; 12] = [
        0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A,
    ];

    fn u32le(b: &[u8], off: usize) -> u32 {
        u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
    }

    fn u64le(b: &[u8], off: usize) -> u64 {
        u64::from_le_bytes(b[off..off + 8].try_into().unwrap())
    }

    fn u16le(b: &[u8], off: usize) -> u16 {
        u16::from_le_bytes(b[off..off + 2].try_into().unwrap())
    }

    /// Ein Zstd-Rahmen (Superkompression 2, je Stufe einer) → Vec.
    /// `cap` begrenzt das Entpackergebnis — ein bösartiger Rahmen mit
    /// gigantischer Entropie darf den Speicher nicht auffressen.
    fn zstd_unpack(src: &[u8], cap: usize) -> Result<Vec<u8>> {
        use std::io::Read;
        let mut dec = ruzstd::decoding::StreamingDecoder::new(src)
            .map_err(|e| anyhow::anyhow!("ktx2: Zstd-Rahmen: {e}"))?;
        let mut out = Vec::new();
        let got = dec
            .by_ref()
            .take((cap + 1) as u64)
            .read_to_end(&mut out)
            .map_err(|e| anyhow::anyhow!("ktx2: Zstd-Dekompression: {e}"))?;
        if got > cap {
            bail!("ktx2: Zstd-Stufe über Erwartung ({got} > {cap} Byte)");
        }
        Ok(out)
    }

    /// Was der DFD (KHR Data Format) bei `vkFormat = UNDEFINED` ankündigt.
    /// Zwei Schreibweisen tauchen in echten Dateien auf: Basis' eigene
    /// Werkzeuge schreiben das Farbdeskriptor-Wort bei Byte 12 mit der
    /// Transferfunktion in Bits 16–23; die Musterbeispiele der
    /// Spezifikation schieben es hinter einen Blockdeskriptor auf Byte
    /// 20 (Transfer bits 12–15). UASTC (166) wird als ASTC 4×4 gelesen —
    /// UASTC-Blöcke sind zulässige ASTC-Blöcke; ETC1S (163) läuft über
    /// den eigenen Transcoder; alles andere meldet klar zurück.
    fn basis_profile(b: &[u8]) -> Result<BasisKind> {
        let off = u32le(b, 48) as usize;
        let len = u32le(b, 52) as usize;
        let end = off
            .checked_add(len)
            .filter(|e| *e <= b.len())
            .filter(|_| len >= 24)
            .ok_or_else(|| anyhow::anyhow!("ktx2: vkFormat undefined ohne brauchbaren DFD"))?;
        let d = &b[off..end];
        let (model, transfer) = if u16le(d, 8) == 2 {
            // BasisU-Schreiber: Anbieter 2 (Khronos ETC) gleich an
            // erster Stelle, Farbwort bei 12, Transfer in Bits 16–23.
            let c = u32le(d, 12);
            (c & 0xFF, (c >> 16) & 0xFF)
        } else if u16le(d, 4) == 0 && u16le(d, 8) == 0 {
            // Musterlayout mit Blockdeskriptor (Anbieter 0) davor.
            let c = u32le(d, 20);
            (c & 0xFF, (c >> 12) & 0xF)
        } else {
            bail!("ktx2: DFD-Fremdanbieter oder kein Farbdeskriptor — kein Basis-Profil");
        };
        match model {
            // 3.10.2: Die Zahl der Samples entscheidet über Alpha —
            // 60 Byte DFD heißt zwei Sample-Blöcke (RGBA), 44 eines (RGB).
            163 => Ok(BasisKind::Etc1s {
                has_alpha: len == 60,
            }),
            167 => bail!("ktx2: UASTC HDR (DFD-Modell 167) — HDR-Texturen folgen später"),
            166 => Ok(BasisKind::Uastc {
                srgb: transfer == 2,
            }), // 2 = SRGB, 1 = linear
            m => bail!("ktx2: transcodierbares DFD-Modell {m} steht noch aus"),
        }
    }

    /// Die zwei Basis-Profile, die `vkFormat = UNDEFINED` tragen darf.
    #[derive(Clone, Copy, Debug)]
    enum BasisKind {
        Uastc { srgb: bool },
        Etc1s { has_alpha: bool },
    }

    /// Datenversatz der Grundstufe: aus dem Level-Index (eintrag 0
    /// sitzt direkt hinter dem 80-Byte-Kopf) oder — bei levelCount 0,
    /// wo kein Index geschrieben wird — hinter den Metadaten-Abschnitten.
    fn level0_offset(b: &[u8], levels: u32) -> Result<usize> {
        if levels >= 1 {
            if b.len() < 104 {
                bail!("ktx2: Level-Index abgeschnitten");
            }
            return Ok(u64le(b, 80) as usize);
        }
        let dfd_end = u32le(b, 48) as usize + u32le(b, 52) as usize;
        let kvd_end = u32le(b, 56) as usize + u32le(b, 60) as usize;
        let sgd_end = u64le(b, 64) as usize + u64le(b, 72) as usize;
        Ok(dfd_end.max(kvd_end).max(sgd_end).next_multiple_of(4))
    }

    /// Bytes einer Stufe bei gegebener vkFormat-Nummer.
    fn vk_bytes(vk: u32, w: u32, h: u32) -> usize {
        match vk {
            9 => (w as usize) * (h as usize),
            37 | 43 | 44 | 50 => (w as usize) * (h as usize) * 4,
            // BC4/ATI1 und ETC2 RGB8/RGB8A1/EAC R11: 8 Byte je Block.
            131..=134 | 139 | 147..=150 | 153 | 154 => {
                (w as usize).div_ceil(4) * (h as usize).div_ceil(4) * 8
            }
            // ASTC 2D (VK 157–184): 16 Byte je Block im echten Footprint.
            157..=184 => {
                let (bx, by) = crate::astc::block_dims(vk).unwrap_or((4, 4));
                (w as usize).div_ceil(bx) * (h as usize).div_ceil(by) * 16
            }
            _ => (w as usize).div_ceil(4) * (h as usize).div_ceil(4) * 16,
        }
    }

    /// Eine Stufe nach RGBA; Dekoder teilen sich den Block-Pfad mit DDS.
    /// `basis` trägt bei `vkFormat = UNDEFINED` das UASTC-Profil
    /// (sRGB-Flag aus dem DFD) — sonst `None`.
    fn decode_level(
        vk: u32,
        basis: Option<bool>,
        b: &[u8],
        off: usize,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>> {
        let pixels = (width as usize) * (height as usize);
        let mut rgba = vec![0u8; pixels * 4];
        let short = |what: &str| anyhow::anyhow!("ktx2: {what}");
        match vk {
            37 | 43 => {
                let src = b
                    .get(off..off + pixels * 4)
                    .ok_or_else(|| short("RGBA-Daten fehlen"))?;
                rgba.copy_from_slice(src);
            }
            44 | 50 => {
                let src = b
                    .get(off..off + pixels * 4)
                    .ok_or_else(|| short("BGRA-Daten fehlen"))?;
                for (d, s) in rgba.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
                }
            }
            9 => {
                let src = b
                    .get(off..off + pixels)
                    .ok_or_else(|| short("R8-Daten fehlen"))?;
                for (d, s) in rgba.chunks_exact_mut(4).zip(src.iter()) {
                    d.copy_from_slice(&[*s, *s, *s, 255]);
                }
            }
            131..=139 | 141 | 145 | 146 => {
                let four = match vk {
                    131..=134 => *b"DXT1",
                    135 | 136 => *b"DXT3",
                    137 | 138 => *b"DXT5",
                    139 => *b"ATI1",
                    141 => *b"ATI2",
                    _ => *b"BC7\0",
                };
                super::dds::decode_blocks(b, off, width, height, &four, &mut rgba)
                    .map_err(|e| e.context("ktx2"))?;
            }
            140 | 142 => {
                bail!("ktx2: signierte Blockformate (BC4/BC5 SNORM) passen nicht in RGBA8")
            }
            143 | 144 => bail!("ktx2: BC6H gehört in die Offline-Pipeline (HDR-Folge)"),
            147..=153 | 155 => {
                crate::etc2::decode_blocks(vk, b, off, width, height, &mut rgba)
                    .map_err(|e| e.context("ktx2"))?;
            }
            154 | 156 => bail!("ktx2: signierte EAC-Formate (SNORM) passen nicht in RGBA8"),
            157..=184 => {
                let fmt = crate::astc::astc_format(vk)
                    .ok_or_else(|| short("ASTC-vkFormat unplausibel"))?;
                crate::astc::decode_blocks(fmt, b, off, width, height, &mut rgba)
                    .map_err(|e| e.context("ktx2"))?;
            }
            0 => {
                // vkFormat UNDEFINED: nur UASTC kennt der Container —
                // zulässige ASTC-4×4-Blöcke, Profil kam aus dem DFD.
                let srgb = basis.ok_or_else(|| short("vkFormat undefined ohne UASTC-DFD"))?;
                let fmt = crate::astc::AstcFormat {
                    block_w: 4,
                    block_h: 4,
                    hdr: false,
                    srgb,
                };
                crate::astc::decode_blocks(fmt, b, off, width, height, &mut rgba)
                    .map_err(|e| e.context("ktx2"))?;
            }
            other => bail!("ktx2: vkFormat {other} wird nicht decodiert"),
        }
        Ok(rgba)
    }

    /// KTX2-Dekodierung mit Farm-Schalter: `farm` dekomprimiert
    /// mehrstufige Zstd-Ketten über den `re-tasks`-Brunnen (M20) —
    /// bytegleich zum sequentiellen Pfad, weil jede Stufe ihre eigene
    /// Scheibe liest und der Join der Stufenordnung folgt.
    pub fn decode_mit(b: &[u8], farm: bool) -> Result<Decoded> {
        if b.len() < 80 || !b.starts_with(&MAGIC) {
            bail!("ktx2: Kopf fehlt");
        }
        let vk = u32le(b, 12);
        let width = u32le(b, 20);
        let height = u32le(b, 24);
        let depth = u32le(b, 28);
        let layers = u32le(b, 32);
        let faces = u32le(b, 36);
        let levels = u32le(b, 40);
        let supercomp = u32le(b, 44);
        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            bail!("ktx2: Maße {width}x{height} unplausibel");
        }
        if depth != 0 || faces != 1 || layers > 1 {
            bail!("ktx2: nur 2D-Einzeltexturen (3D/Cube/Array kommen später)");
        }
        // `vkFormat = UNDEFINED` kündigt ein Basis-Format an: der DFD
        // entscheidet; UASTC läuft über den ASTC-Pfad, ETC1S über den
        // eigenen Transcoder.
        let basis = if vk == 0 {
            Some(basis_profile(b)?)
        } else {
            None
        };
        let etc1s = matches!(basis, Some(BasisKind::Etc1s { .. }));
        match supercomp {
            0 => {}
            // Schema 1 ist die ETC1S-eigene Entropiekodierung (BasisLZSS)
            // — die Scheiben liegen roh im Container und entziffert sie
            // `etc1s`. Andere Profile kennen dieses Schema nicht.
            1 => {
                if !etc1s {
                    bail!("ktx2: BasisLZSS (Schema 1) erwartet ETC1S-Profil im DFD");
                }
            }
            2 => {
                // Zstd je Stufe — packt `ruzstd`; zu ETC1S passt es nicht.
                if etc1s {
                    bail!("ktx2: ETC1S und Zstd-Vorspannung vertragen sich nicht");
                }
            }
            other => bail!("ktx2: Superkompression {other} unbekannt"),
        }

        // Stufen: mit levelCount >= 1 steht der Index (24 Byte je
        // Eintrag) direkt hinter dem Kopf; bei levelCount 0 fehlt er —
        // dann gibt es genau die eine berechnete Grundstufe.
        let count = if levels >= 1 { levels } else { 1 };
        // ETC1S: Codebücher, Tabellen und Bildbeschreibungen sitzen im
        // Global-Daten-Abschnitt des Containers (SGD) — einmal gelesen
        // gelten sie für alle Stufen. Einträge je Bild: Ebenen × Flächen
        // × Stufen, hier wegen der 2D-Beschränkung genau die Stufenzahl.
        let decoder = match &basis {
            Some(BasisKind::Etc1s { has_alpha }) => {
                if u64le(b, 72) == 0 {
                    bail!("ktx2: ETC1S ohne Global-Daten-Abschnitt");
                }
                let sgd_off = u64le(b, 64) as usize;
                let end = sgd_off
                    .checked_add(u64le(b, 72) as usize)
                    .filter(|e| *e <= b.len())
                    .ok_or_else(|| anyhow::anyhow!("ktx2: ETC1S-Global-Daten abgeschnitten"))?;
                let sgd = &b[sgd_off..end];
                Some(
                    crate::etc1s::Etc1s::parse(sgd, count as usize, *has_alpha)
                        .map_err(|e| e.context("ktx2"))?,
                )
            }
            _ => None,
        };
        // Der ASTC-Helper will nur das UASTC-SRGB-Flag sehen.
        let uastc_srgb = match basis {
            Some(BasisKind::Uastc { srgb }) => Some(srgb),
            _ => None,
        };
        // Vorweg: Stufe für Stufe die Datengrenzen abgehen — dieselbe
        // Bruchlogik wie je Stufe (Level 0 bürgt, abgeschnittene Ketten
        // enden ehrlich). Dekodiert wird danach, sequentiell oder auf
        // der Farm (M20): die Stufen lesen disjunkte Scheiben, der
        // Join folgt der Stufenordnung, Fehler meldet die erste Stufe
        // in Reihenfolge — Wort für Wort wie im Sequenzlauf.
        let mut stufen: Vec<(usize, usize, u32, u32)> = Vec::new();
        let (mut lw, mut lh) = (width, height);
        for i in 0..count {
            let (off, len) = if levels >= 1 {
                if b.len() < 80 + (i as usize + 1) * 24 {
                    break; // Index abgeschnitten
                }
                let e = 80 + i as usize * 24;
                (u64le(b, e) as usize, u64le(b, e + 8) as usize)
            } else {
                if i > 0 {
                    break;
                }
                let o = level0_offset(b, 0)?;
                (o, b.len().saturating_sub(o))
            };
            // Bei Zstd und ETC1S steht im Index die gespeicherte Größe —
            // die ist hier der Maßstab, sonst jeder Stufe ihr roher
            // Blockbedarf.
            let packed = if supercomp == 2 || decoder.is_some() {
                len
            } else {
                vk_bytes(vk, lw, lh)
            };
            // Stufe 0 muss im Kopf der Datei wurzeln, ehe decodiert
            // (und alloziert) wird — dieselbe Gatterregel wie bei DDS
            // (Sicherheitsphase 2026-12-13).
            if i == 0 && off.checked_add(packed).is_none_or(|e| e > b.len()) {
                bail!("ktx2: Datendatei kürzer als Stufe 0 ({packed} Byte nötig)");
            }
            if i > 0 && off + packed > b.len() {
                break; // abgeschnittene Kette: Rest weglassen, Stufe 0 gilt
            }
            stufen.push((off, len, lw, lh));
            lw = (lw / 2).max(1);
            lh = (lh / 2).max(1);
        }
        // Dekodierung. Die Farm kommt nur für Zstd-Stufen ohne
        // ETC1S-Transcoder in Frage — dort sitzt die
        // Streaming-Dekompression, und jede Stufe ist ein eigener
        // Brocken. Alles andere bleibt der sequentielle Referenzpfad.
        // Auf Web-Zielen ohne Fäden (wasm32) bleibt die Farm stets zu:
        // dort rechnet der Rufer allein — Ergebnis wie überall, nur
        // eben auf einem Faden.
        let auf_farm = farm
            && !cfg!(target_arch = "wasm32")
            && supercomp == 2
            && decoder.is_none()
            && stufen.len() > 1;
        let pxs: Vec<Result<Vec<u8>>> = if auf_farm {
            let zeiger: Vec<usize> = (0..stufen.len()).collect();
            re_tasks::Pool::shared().map_scoped(zeiger, |i| {
                let (off, len, lw, lh) = stufen[i];
                let blob = b
                    .get(off..off + len)
                    .ok_or_else(|| anyhow::anyhow!("ktx2: Zstd-Stufe abgeschnitten"))?;
                let raw = zstd_unpack(blob, vk_bytes(vk, lw, lh) + (1 << 16))?;
                decode_level(vk, uastc_srgb, &raw, 0, lw, lh)
            })
        } else {
            let mut pxs = Vec::with_capacity(stufen.len());
            for (j, &(off, len, lw, lh)) in stufen.iter().enumerate() {
                let px = if let Some(d) = &decoder {
                    let lvl = b
                        .get(off..off + len)
                        .ok_or_else(|| anyhow::anyhow!("ktx2: ETC1S-Stufe abgeschnitten"))?;
                    let desc = d
                        .desc(j)
                        .ok_or_else(|| anyhow::anyhow!("ktx2: ETC1S-Bildeintrag fehlt"))?;
                    d.decode_rgba(lvl, desc, lw, lh)
                        .map_err(|e| e.context("ktx2"))?
                } else if supercomp == 2 {
                    let blob = b
                        .get(off..off + len)
                        .ok_or_else(|| anyhow::anyhow!("ktx2: Zstd-Stufe abgeschnitten"))?;
                    let raw = zstd_unpack(blob, vk_bytes(vk, lw, lh) + (1 << 16))?;
                    decode_level(vk, uastc_srgb, &raw, 0, lw, lh)?
                } else {
                    decode_level(vk, uastc_srgb, b, off, lw, lh)?
                };
                pxs.push(Ok(px));
            }
            pxs
        };
        let mut base: Option<Vec<u8>> = None;
        let mut mips: Vec<Mip> = Vec::new();
        for (i, px) in pxs.into_iter().enumerate() {
            let px = px?;
            match &base {
                None => base = Some(px),
                Some(_) => mips.push(Mip {
                    width: stufen[i].2,
                    height: stufen[i].3,
                    rgba: px,
                }),
            }
        }
        let rgba = base.ok_or_else(|| anyhow::anyhow!("ktx2: Datendatei zu kurz"))?;
        Ok(Decoded {
            width,
            height,
            rgba,
            mips,
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Kopf-Attrap ohne Level-Index: DFD direkt bei 80.
        fn head(dfd: &[u8]) -> Vec<u8> {
            let mut b = vec![0u8; 80];
            b[12..16].copy_from_slice(&0u32.to_le_bytes()); // vkFormat undefined
            b[48..52].copy_from_slice(&80u32.to_le_bytes());
            b[52..56].copy_from_slice(&(dfd.len() as u32).to_le_bytes());
            b.extend_from_slice(dfd);
            b
        }

        /// Ein Farbdeskriptor (8 Byte Blockkopf + 8 Byte Sample).
        fn dfd(model: u32, transfer: u32) -> Vec<u8> {
            let mut d = vec![0u8; 24];
            d[0..4].copy_from_slice(&24u32.to_le_bytes()); // totalSize
            d[6..8].copy_from_slice(&2u16.to_le_bytes()); // descriptorVersion
            d[12..14].copy_from_slice(&4u16.to_le_bytes()); // blockDescSize (Wörter)
            d[16..20].copy_from_slice(&0x7000u32.to_le_bytes()); // Sample-Position/Länge
            d[20..24].copy_from_slice(&(model | (transfer << 12)).to_le_bytes());
            d
        }

        /// Die Schreibweise von Basis' eigenen Werkzeugen: Anbieter 2
        /// (Khronos ETC) an erster Stelle, Farbwort bei 12, Transfer
        /// in Bits 16–23, Blockmaße bei 16. `alpha` verlängert auf das
        /// Zwei-Sample-DFD (60 Byte), wie es echte RGBA-Dateien tragen.
        fn dfd_basisu(model: u32, transfer: u32, alpha: bool) -> Vec<u8> {
            let len = if alpha { 60 } else { 44 };
            let mut d = vec![0u8; len];
            d[0..4].copy_from_slice(&(len as u32).to_le_bytes());
            d[8..10].copy_from_slice(&2u16.to_le_bytes());
            d[10..12].copy_from_slice(&((len - 4) as u16).to_le_bytes());
            d[12..16].copy_from_slice(&(model | (transfer << 16)).to_le_bytes());
            d[16..20].copy_from_slice(&0x0303u32.to_le_bytes()); // 4×4-Block
            d
        }

        #[test]
        fn uastc_profil_aus_dem_dfd() {
            match basis_profile(&head(&dfd(166, 1))).unwrap() {
                BasisKind::Uastc { srgb } => assert!(!srgb),
                BasisKind::Etc1s { .. } => panic!("UASTC-Modell als ETC1S gelesen"),
            }
            match basis_profile(&head(&dfd(166, 2))).unwrap() {
                BasisKind::Uastc { srgb } => assert!(srgb),
                BasisKind::Etc1s { .. } => panic!("UASTC-Modell als ETC1S gelesen"),
            }
        }

        #[test]
        fn basisu_schreibweise_des_dfd_wird_erkannt() {
            // Echte Dateien der Basis-Werkzeuge: beide Profile, mit und
            // ohne Alpha-Scheibe (DFD-Länge entscheidet).
            match basis_profile(&head(&dfd_basisu(166, 1, false))).unwrap() {
                BasisKind::Uastc { srgb } => assert!(!srgb),
                BasisKind::Etc1s { .. } => panic!("UASTC-Modell als ETC1S gelesen"),
            }
            match basis_profile(&head(&dfd_basisu(166, 2, false))).unwrap() {
                BasisKind::Uastc { srgb } => assert!(srgb),
                BasisKind::Etc1s { .. } => panic!("UASTC-Modell als ETC1S gelesen"),
            }
            match basis_profile(&head(&dfd_basisu(163, 1, false))).unwrap() {
                BasisKind::Etc1s { has_alpha } => assert!(!has_alpha),
                BasisKind::Uastc { .. } => panic!("ETC1S-Modell als UASTC gelesen"),
            }
            match basis_profile(&head(&dfd_basisu(163, 2, true))).unwrap() {
                BasisKind::Etc1s { has_alpha } => assert!(has_alpha),
                BasisKind::Uastc { .. } => panic!("ETC1S-Modell als UASTC gelesen"),
            }
        }

        #[test]
        fn fremde_modelle_melden_klar() {
            let e = format!("{}", basis_profile(&head(&dfd(167, 1))).unwrap_err());
            assert!(e.contains("HDR"), "klare Ansage: {e}");
            let e = format!("{}", basis_profile(&head(&dfd(165, 1))).unwrap_err());
            assert!(e.contains("Modell 165"), "klare Ansage: {e}");
        }

        #[test]
        fn fehlender_oder_fremder_dfd_meldet_klar() {
            let e = format!("{}", basis_profile(&head(&[])).unwrap_err());
            assert!(e.contains("DFD"), "klare Ansage: {e}");
            let mut d = dfd(166, 1);
            d[4..6].copy_from_slice(&7u16.to_le_bytes()); // Fremdvendor
            let e = format!("{}", basis_profile(&head(&d)).unwrap_err());
            assert!(e.contains("Fremdanbieter"), "klare Ansage: {e}");
        }
    }
}

// ── OpenEXR ──────────────────────────────────────────────────────────

/// EXR-Magic: 0x01312F76 little-endian.
const EXR_MAGIC: [u8; 4] = [0x76, 0x2f, 0x31, 0x01];

/// RGBA8-Speicher für den EXR-Durchstich; der Wächter sitzt im
/// Konstruktor der Deklaration (kein Panic bei Riesenköpfen).
struct ExrRgba {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

/// Lineares Fließkomma nach RGBA8: klemmen, dann sRGB-kodieren —
/// damit ein EXR-Albedo dieselbe Bytesprache spricht wie PNG. Wer
/// echtes HDR will, wartet auf Float-Texturen (BC6H-Zweig).
fn exr_ldr(v: f32) -> u8 {
    (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0 + 0.5) as u8
}

fn decode_exr(b: &[u8]) -> Result<Decoded> {
    use exr::prelude::*;
    let img = read()
        .no_deep_data()
        .largest_resolution_level()
        .rgba_channels(
            |resolution: Vec2<usize>, _| {
                let (w, h) = (resolution.x(), resolution.y());
                let n = match w.checked_mul(h) {
                    Some(n) if w <= 16384 && h <= 16384 && n > 0 => n,
                    _ => 0,
                };
                ExrRgba {
                    w,
                    h,
                    px: vec![0u8; n.saturating_mul(4)],
                }
            },
            |store: &mut ExrRgba, Vec2(x, y), (r, g, b_, a): (f32, f32, f32, f32)| {
                if x >= store.w || y >= store.h {
                    return; // Wächter hat abgelehnt — Rest ignoriert
                }
                let o = (y * store.w + x) * 4;
                store.px[o] = exr_ldr(r);
                store.px[o + 1] = exr_ldr(g);
                store.px[o + 2] = exr_ldr(b_);
                store.px[o + 3] = (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            },
        )
        .first_valid_layer()
        .all_attributes()
        .from_buffered(std::io::Cursor::new(b))?;
    let store = img.layer_data.channel_data.pixels;
    if store.px.is_empty() {
        anyhow::bail!("exr: Maße {}x{} unplausibel", store.w, store.h);
    }
    Ok(Decoded {
        width: store.w as u32,
        height: store.h as u32,
        rgba: store.px,
        mips: Vec::new(),
    })
}
