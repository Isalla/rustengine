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

/// Nachsichtiger WAV-Leser für Provider-Antworten (M11 KI-Stimmen-Box):
/// nimmt PCM16 und IEEE-Float-32, mono oder stereo (zu mono gemittelt),
/// und übersieht Fremd-Chunks samt Füllbyte — genau die Formatwelt der
/// TTS-Endpunkte, die der strenge Träger-Leser ablehnt. Unbekannte
/// Formate werden ehrlich abgewiesen, statt geraten.
pub fn decode_pcm(bytes: &[u8]) -> Result<(u32, Vec<f32>), String> {
    if bytes.len() < 12 {
        return Err("wav: zu kurz".into());
    }
    let mut r = Reader { b: bytes, i: 0 };
    if fourcc(r.take(4)?) != *b"RIFF" {
        return Err("wav: kein RIFF".into());
    }
    let riff_len = r.u32()? as usize;
    if riff_len.saturating_add(8) > bytes.len() {
        return Err("wav: RIFF-Länge lügt".into());
    }
    if fourcc(r.take(4)?) != *b"WAVE" {
        return Err("wav: kein WAVE".into());
    }
    let mut fmt: Option<(u16, u32, u16)> = None; // (Kanäle, Rate, Bits)
    let mut data: Option<Vec<u8>> = None;
    while r.i < 8 + riff_len {
        let tag = fourcc(r.take(4)?);
        let len = r.u32()? as usize;
        let body = r.take(len)?;
        if len % 2 == 1 {
            r.take(1)?; // Füllbyte bei ungerader Länge
        }
        match &tag {
            b"fmt " => {
                let mut f = Reader { b: body, i: 0 };
                let t = f.u16()?;
                let ch = f.u16()?;
                let rate = f.u32()?;
                f.u32()?; // Byte-Rate (redundant)
                f.u16()?; // Block-Ausrichtung
                let bits = f.u16()?;
                let erlaubt = (t == 1 && bits == 16) || (t == 3 && bits == 32);
                if !erlaubt {
                    return Err(format!(
                        "wav: Format {t} mit {bits} Bit nicht unterstützt (nur PCM16/Float32)"
                    ));
                }
                if ch == 0 || ch > 2 {
                    return Err(format!("wav: {ch} Kanäle nicht unterstützt"));
                }
                fmt = Some((ch, rate, bits));
            }
            b"data" => data = Some(body.to_vec()),
            _ => {} // Fremd-Chunk: überspringen
        }
    }
    let (ch, rate, bits) = fmt.ok_or("wav: fmt-Chunk fehlt")?;
    let roh = data.ok_or("wav: data-Chunk fehlt")?;
    if rate == 0 || rate > 192_000 {
        return Err(format!("wav: Satzrate {rate} unplausibel"));
    }
    let schritt = bits as usize / 8;
    let frames = roh.len() / schritt / ch as usize;
    let mut out = vec![0.0f32; frames];
    for (i, o) in out.iter_mut().enumerate() {
        let mut sum = 0.0f32;
        for k in 0..ch as usize {
            let off = (i * ch as usize + k) * schritt;
            if off + schritt > roh.len() {
                break;
            }
            sum += match bits {
                16 => i16::from_le_bytes([roh[off], roh[off + 1]]) as f32 / 32768.0,
                _ => f32::from_le_bytes(roh[off..off + 4].try_into().unwrap_or([0; 4])),
            };
        }
        *o = sum / ch as f32;
    }
    Ok((rate, out))
}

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

    /// Minimal-WAV-Builder für die Testfälle.
    fn wellen(format: u16, kanale: u16, rate: u32, bits: u16, daten: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        let fmt_len = 16u32;
        let riff_len = 4 + 8 + fmt_len + 8 + daten.len() as u32;
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&riff_len.to_le_bytes());
        b.extend_from_slice(b"WAVE");
        b.extend_from_slice(b"fmt ");
        b.extend_from_slice(&fmt_len.to_le_bytes());
        b.extend_from_slice(&format.to_le_bytes());
        b.extend_from_slice(&kanale.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * kanale as u32 * bits as u32 / 8).to_le_bytes());
        b.extend_from_slice(&(kanale * bits / 8).to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(daten.len() as u32).to_le_bytes());
        b.extend_from_slice(daten);
        b
    }

    #[test]
    fn decode_pcm_nimmt_pcm16_float_und_stereo() {
        // PCM16 mono: eine aufsteigende Treppe.
        let roh: Vec<u8> = [0i16, 16384, -16384, 32767]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let (rate, pcm) = decode_pcm(&wellen(1, 1, 22_050, 16, &roh)).expect("PCM16");
        assert_eq!(rate, 22_050);
        assert_eq!(pcm.len(), 4);
        assert!((pcm[1] - 0.5).abs() < 1e-3, "{}", pcm[1]);
        assert!((pcm[2] + 0.5).abs() < 1e-3);
        // Stereo: beide Kanäle mitteln auf Mono.
        let stereo: Vec<u8> = [1000i16, 3000, -2000, -2000]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let (_, pcm) = decode_pcm(&wellen(1, 2, 48_000, 16, &stereo)).expect("Stereo");
        let mittel = (1000.0 + 3000.0) / 2.0 / 32768.0;
        assert!((pcm[0] - mittel).abs() < 1e-4, "{}", pcm[0]);
        let tiefer = -2000.0 / 32768.0;
        assert!((pcm[1] - tiefer).abs() < 1e-4, "{}", pcm[1]);
        // Float32 (wie der eigene Träger) geht ebenfalls.
        let roh_f: Vec<u8> = [0.0f32, 0.5, -0.25]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let (_, pcm) = decode_pcm(&wellen(3, 1, 48_000, 32, &roh_f)).expect("Float32");
        assert!((pcm[1] - 0.5).abs() < 1e-6);
        assert!((pcm[2] + 0.25).abs() < 1e-6);
    }

    #[test]
    fn decode_pcm_verweigert_fremde_formate_ehrlich() {
        // Acht-Bit-PCM: nicht die TTS-Formatwelt.
        let fehler = decode_pcm(&wellen(1, 1, 48_000, 8, &[0, 1, 2, 3])).unwrap_err();
        assert!(fehler.contains("nicht unterstützt"), "{fehler}");
        // Kein RIFF.
        let fehler = decode_pcm(b"das ist keine wav-Datei ueberhaupt").unwrap_err();
        assert!(
            fehler.contains("RIFF") || fehler.contains("zu kurz"),
            "{fehler}"
        );
        // fmt fehlt — nur ein data-Chunk, Länge ehrlich zum Puffer.
        let daten: &[u8] = &[0, 1, 2, 3];
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(4 + 8 + daten.len() as u32).to_le_bytes());
        b.extend_from_slice(b"WAVE");
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(daten.len() as u32).to_le_bytes());
        b.extend_from_slice(daten);
        let fehler = decode_pcm(&b).unwrap_err();
        assert!(fehler.contains("fmt"), "{fehler}");
    }
}
