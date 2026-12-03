//! BWF-Träger (Immersive Box B): Broadcast-Wave-Datei, die neben der
//! Bett-Tonspur den REOF-Objektstrom als `reof`-Chunk einbettet — die
//! offene Austausch-Route neben dem reinen REOF-Byte-Strom.
//!
//! Warum ein eigener Container, wo `wav` doch hound kennt: hound
//! schreibt keine Fremd-Chunks. Der Träger ist aber winzig — ein
//! RIFF/WAVE mit `fmt ` (IEEE-Float 32), `bext` (BWF-Herkunft nach
//! EBU 3285), `data` und einem `reof`-Chunk. Jeder WAV-fähige Reader
//! ignoriert die Fremd-Chunks und sieht das Bett; jeder Reader mit
//! Verstand für `reof` (unsere Decoder wie der private NDA-Encoder)
//! hebt die Objektspur wieder heraus. Ein Format, keine Lizenzen.
//!
//! Streng wie im Rest von `immersive`: Der Leser lehnt Nicht-Float,
//! abgeschnittene Chunks, ungerade Chunk-Längen ohne Füllbyte und
//! fremde Mächte ab. RIFF ist Little-Endian — alle Zahlen hier sind
//! LE, keine Transzendenten, reine Byte-Arithmetik.

/// Kapazität des Ursprungsfelds in `bext` (EBU 3285: 256 Byte).
const DESCRIPTION_MAX: usize = 256;
const ORIGINATOR_MAX: usize = 32;

/// Herkunfts-Etikett eines BWF-Trägers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BwfMeta {
    /// Freitext bis 256 Bytes (ASCII) — Szene, Take, Zweck.
    pub description: String,
    /// Wer hat geschrieben (bis 32 Bytes), z. B. `"RE-Engine"`.
    pub originator: String,
    /// Zeitbezug der ersten Sampleebene in (1/2^32)-s Schritten seit
    /// Mitternacht (0 = Dateianfang — für uns der Normalfall).
    pub time_ref: u64,
}

impl Default for BwfMeta {
    fn default() -> Self {
        Self {
            description: String::new(),
            originator: "RE-Engine".into(),
            time_ref: 0,
        }
    }
}

/// Gelesener Träger: Bett-Sample + eingebetteter Objektstrom.
#[derive(Clone, Debug, PartialEq)]
pub struct Bwf {
    pub sample: crate::sample::Sample,
    pub meta: BwfMeta,
    /// Rohe REOF-Bytes aus dem `reof`-Chunk; `None` = reiner BWF.
    pub reof: Option<Vec<u8>>,
}

/// Zeiger-loses Stückchen Byte-Leser mit Absagen statt Panik.
struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .i
            .checked_add(n)
            .ok_or_else(|| "bwf: Länge überläuft".to_string())?;
        if end > self.b.len() {
            return Err("bwf: Chunk abgeschnitten".into());
        }
        let s = &self.b[self.i..end];
        self.i = end;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, String> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
}

fn fourcc(s: &[u8]) -> [u8; 4] {
    let mut a = [0u8; 4];
    a.copy_from_slice(s);
    a
}

/// ASCII-Feld fester Länge, mit Null abgeschnitten; Füllbyte 0x20
/// wie EBU 3285 es für Textfelder vorsieht.
fn text_field(s: &str, cap: usize) -> Result<Vec<u8>, String> {
    if s.len() > cap || !s.is_ascii() {
        return Err(format!(
            "bwf: Feld '{}' passt nicht in {cap} ASCII-Bytes",
            s.chars().take(24).collect::<String>()
        ));
    }
    let mut v = vec![b' '; cap];
    v[..s.len()].copy_from_slice(s.as_bytes());
    Ok(v)
}

fn ascii_field(raw: &[u8]) -> String {
    let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    // Leerzeichen-Schwanz (Füllung) ebenfalls abschneiden.
    let text = &raw[..end];
    let text2 = match text.iter().rposition(|&c| c != b' ') {
        Some(k) => &text[..=k],
        None => &[],
    };
    String::from_utf8_lossy(text2).into_owned()
}

fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(tag);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    if body.len() % 2 == 1 {
        out.push(0); // RIFF will gerade Chunk-Längen
    }
}

/// Bett + optionalen REOF-Strom als BWF schreiben. `reof` wird
/// unverändert als `reof`-Chunk hinter `data` gelegt — verlustfrei.
pub fn encode(
    bed: &crate::sample::Sample,
    reof: Option<&[u8]>,
    meta: &BwfMeta,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    let ch = bed.channels();
    if ch == 0 || ch > 2 {
        return Err(format!("bwf: {ch} Kanäle unterstützt der Träger nicht"));
    }
    let rate = bed.rate();
    if rate == 0 {
        return Err("bwf: Satzrate 0".into());
    }
    let description = text_field(&meta.description, DESCRIPTION_MAX)?;
    let originator = text_field(&meta.originator, ORIGINATOR_MAX)?;

    // fmt  — IEEE-Float, wie hound ihn schreibt (Tag 3).
    let mut fmt = Vec::with_capacity(16);
    fmt.extend_from_slice(&3u16.to_le_bytes());
    fmt.extend_from_slice(&(ch as u16).to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * ch as u32 * 4).to_le_bytes()); // Byte-Rate (u32!)
    fmt.extend_from_slice(&((ch as u16) * 4).to_le_bytes()); // Block-Ausrichtung (u16!)
    fmt.extend_from_slice(&32u16.to_le_bytes());

    // bext — EBU 3285: Beschreibung, Ursprung, Zeitbezug, Version, UMID.
    let mut bext = Vec::with_capacity(602);
    bext.extend_from_slice(&description);
    bext.extend_from_slice(&originator);
    bext.extend_from_slice(&text_field("REOF", ORIGINATOR_MAX)?); // Herkunftsverweis
    bext.extend_from_slice(&text_field("2026-01-01", 10)?); // Datum (fix: kein Uhrzeit-Zug)
    bext.extend_from_slice(&text_field("00:00:00", 8)?);
    bext.extend_from_slice(&meta.time_ref.to_le_bytes());
    bext.extend_from_slice(&1u16.to_le_bytes()); // Version
    bext.extend_from_slice(&[0u8; 64]); // UMID
    bext.extend_from_slice(&[0u8; 190]); // reserviert

    // data — f32 wie im Kern verschachtelt.
    let frames = bed.frames();
    let mut data = Vec::with_capacity(frames * ch * 4);
    for i in 0..frames * ch {
        data.extend_from_slice(&bed.frame_value(i).to_le_bytes());
    }

    let riff_len = 4
        + (8 + fmt.len())
        + (8 + bext.len())
        + (8 + data.len() + (data.len() % 2))
        + reof.map_or(0, |r| 8 + r.len() + (r.len() % 2));
    out.clear();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(riff_len as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    chunk(out, b"fmt ", &fmt);
    chunk(out, b"bext", &bext);
    chunk(out, b"data", &data);
    if let Some(r) = reof {
        chunk(out, b"reof", r);
    }
    Ok(())
}

/// BWF lesen (strikt): Chunks werden an ihren deklarierten Längen
/// entlang geschoben; `bext` zurück in `BwfMeta`, `reof` heraus,
/// `data` als f32-Sample (Satzrate aus `fmt `).
pub fn decode(bytes: &[u8]) -> Result<Bwf, String> {
    let mut r = Reader { b: bytes, i: 0 };
    if fourcc(r.take(4)?) != *b"RIFF" {
        return Err("bwf: kein RIFF".into());
    }
    let riff_len = r.u32()? as usize;
    if riff_len.saturating_add(8) > bytes.len() {
        return Err("bwf: RIFF-Länge lügt".into());
    }
    if fourcc(r.take(4)?) != *b"WAVE" {
        return Err("bwf: kein WAVE".into());
    }
    let mut fmt: Option<(u16, u32, u16)> = None; // (Kanäle, Rate, Bits)
    let mut meta = BwfMeta::default();
    let mut data: Option<Vec<f32>> = None;
    let mut reof: Option<Vec<u8>> = None;
    while r.i < 8 + riff_len {
        let tag = fourcc(r.take(4)?);
        let len = r.u32()? as usize;
        let body = r.take(len)?;
        if len % 2 == 1 {
            r.take(1)?; // Füllbyte muss da sein
        }
        match &tag {
            b"fmt " => {
                let mut f = Reader { b: body, i: 0 };
                let tag_fmt = f.u16()?;
                let ch = f.u16()?;
                let rate = f.u32()?;
                f.u32()?; // Byte-Rate (redundant)
                f.u16()?; // Block-Ausrichtung
                let bits = f.u16()?;
                if tag_fmt != 3 || bits != 32 {
                    return Err("bwf: nur IEEE-Float-32 im Träger".into());
                }
                if ch == 0 || ch > 2 {
                    return Err(format!("bwf: {ch} Kanäle nicht unterstützt"));
                }
                fmt = Some((ch, rate, bits));
            }
            b"bext" => {
                if body.len() < 602 {
                    return Err("bwf: bext zu kurz".into());
                }
                meta.description = ascii_field(&body[..DESCRIPTION_MAX]);
                meta.originator = ascii_field(&body[256..288]);
                let mut tr = [0u8; 8];
                tr.copy_from_slice(&body[338..346]); // Zeitbezug nach EBU 3285
                meta.time_ref = u64::from_le_bytes(tr);
            }
            b"data" => {
                if body.len() % 4 != 0 {
                    return Err("bwf: data nicht f32-gradzahlig".into());
                }
                let mut v = Vec::with_capacity(body.len() / 4);
                let mut d = Reader { b: body, i: 0 };
                while d.i + 4 <= body.len() {
                    let s = d.take(4)?;
                    v.push(f32::from_le_bytes([s[0], s[1], s[2], s[3]]));
                }
                data = Some(v);
            }
            b"reof" => reof = Some(body.to_vec()),
            _ => {} // fremde Chunks tragen wir mit Fassung davon
        }
    }
    let (ch, rate, _) = fmt.ok_or("bwf: fmt fehlt")?;
    let vals = data.ok_or("bwf: data fehlt")?;
    if vals.is_empty() {
        return Err("bwf: Feld ohne Samples".into());
    }
    if vals.len() % ch as usize != 0 {
        return Err("bwf: Samplezahl passt nicht zu den Kanälen".into());
    }
    let sample = crate::sample::Sample::new(vals, ch as usize)
        .ok_or("bwf: interner Samplebau schlägt fehl")?
        .at(rate);
    Ok(Bwf { sample, meta, reof })
}

// ── Tore ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;

    fn bed() -> Sample {
        Sample::stereo(vec![0.0, 0.25, -0.5, 1.0, 0.125, -0.0625]).at(48000)
    }

    #[test]
    fn traeger_roundtrip_ist_bitgenau_und_verlustfrei() {
        let reof = b"REOF-Rohling-\xf0\x9f\x8e\xa7".to_vec();
        let mut bytes = Vec::new();
        let meta = BwfMeta {
            description: "Take 3, Objekt-Mitschnitt".into(),
            originator: "RE-Engine".into(),
            time_ref: 42,
        };
        encode(&bed(), Some(&reof), &meta, &mut bytes).expect("kodiert");
        let got = decode(&bytes).expect("dekodiert");
        assert_eq!(got.sample, bed(), "Bett drifft");
        assert_eq!(
            got.reof.as_deref(),
            Some(reof.as_slice()),
            "reof-Chunk verlust?"
        );
        assert_eq!(got.meta.description, meta.description);
        assert_eq!(got.meta.originator, "RE-Engine");
        assert_eq!(got.meta.time_ref, 42);
    }

    #[test]
    fn reines_bwf_ohne_reof_und_leser_streng() {
        let mut bytes = Vec::new();
        encode(&bed(), None, &BwfMeta::default(), &mut bytes).expect("kodiert");
        let got = decode(&bytes).expect("dekodiert");
        assert!(got.reof.is_none());
        assert!(got.meta.description.is_empty());
        // Müll und abgeschnittene Träger sagen ab.
        assert!(decode(b"RIFF....WAVEquatsch").is_err());
        let n = bytes.len() / 2;
        assert!(decode(&bytes[..n]).is_err(), "halber Träger gelesen");
    }

    #[test]
    fn traeger_ist_hound_kompatibel_fremde_fmt_lehnen_ab() {
        // Unser Träger muss als gewöhnliches WAV durchgehen: hound
        // sieht nur fmt /data und überspringt bext/reof.
        let mut bytes = Vec::new();
        let reof = vec![1u8, 2, 3, 4, 5]; // ungerade Länge -> Füllbyte
        encode(
            &Sample::mono(vec![0.5, -0.25, 0.125]).at(48000),
            Some(&reof),
            &BwfMeta::default(),
            &mut bytes,
        )
        .expect("kodiert");
        let (back, rate) = crate::wav::decode(&bytes).expect("hound liesst den Traeger");
        assert_eq!(rate, 48000);
        assert_eq!(back.frames(), 3, "Bett bei hound verstümmelt");
        assert_eq!(back.frame_value(0), 0.5);
        // Int16-fmt (Tag 1) ist kein Träger — Ablehnung statt
        // Fehldeutung. Dazu das AudioFormat-Feld im eigenen Träger
        // patchen: RIFF-Kopf (12) + Chunk-Kopf (8) = fmt-Nutzdaten.
        let at = 12 + 8;
        bytes[at] = 1;
        bytes[at + 1] = 0;
        let e = decode(&bytes).unwrap_err();
        assert!(e.contains("Float"), "Falschgrund: {e}");
    }

    #[test]
    fn felder_muessen_ins_ascii_korsett() {
        let mut bytes = Vec::new();
        let meta = BwfMeta {
            description: "ü".repeat(2), // Nicht-ASCII
            originator: "RE".into(),
            time_ref: 0,
        };
        assert!(encode(&bed(), None, &meta, &mut bytes).is_err());
        let lang = BwfMeta {
            description: "x".repeat(DESCRIPTION_MAX + 1),
            ..Default::default()
        };
        assert!(encode(&bed(), None, &lang, &mut bytes).is_err());
    }
}
