//! FLAC-Lieferpfad (Immersive Box B): verlustfreie Liefer-Spuren für
//! mehrsprachige Auslieferung — das dicke Ende (Bett-Spuren) wird um
//! die Hälfte bis zwei Drittel kleiner, ohne ein Bit zu werfen.
//!
//! Die Route ist **optional** und wird beim Bauen entschieden, nicht
//! beim Start: `cargo build --features flac` verlinkt die System-
//! bibliothek libFLAC (Debian/Ubuntu: `libflac-dev`) über einen
//! winzigen C-Helfer; ohne Feature bleibt der Kern völlig
//! systembibliothek-frei, exakt wie bei `device`/cpal. Ein
//! Laufzeit-Check "ist die Bibliothek irgendwo da?" wäre brüchig
//! (SONAME-Wechsel, ABI-Drift) und würde die Bau-Reproduzierbarkeit
//! der Engine unterlaufen.
//!
//! Rollenverteilung in der Kette:
//!
//! * [`crate::bwf`]/[`crate::wav`] — bitgenaue Meister (f32, BWF).
//! * **FLAC (hier)** — verlustfreie Liefer-Spur: 16 Bit (Konserve,
//!   Sprachversionen) oder 24 Bit (hochauflösende Master-Kopie).
//! * Vorbis/Opus — End-Mix-Auslieferung; verlustbehaftet und darum
//!   nie in der Enkodier-Kette.
//!
//! Der Leser prüft das Format (Kanäle, Satzrate, Tiefe) und verwirft
//! die Samples — bei FLAC gilt Bitgleichheit per Formatverheißung.

#![cfg(feature = "flac")]

extern "C" {
    fn re_flac_encode(
        f32: *const f32,
        samples: u32,
        channels: u32,
        rate: u32,
        bits: u32,
        out: *mut u8,
        cap: usize,
        written: *mut usize,
    ) -> i32;
    fn re_flac_decode(
        input: *const u8,
        len: usize,
        channels: *mut u32,
        rate: *mut u32,
        bits: *mut u32,
    ) -> i32;
}

/// Erlaubte Liefer-Tiefen: 16 Bit Konserve, 24 Bit Hochton. Alles
/// andere (8 Bit grob, 32 Bit verschwendung) sagt bewusst ab.
pub fn check_bits(bits: u8) -> Result<(), String> {
    match bits {
        16 | 24 => Ok(()),
        b => Err(format!("flac: Bittiefe {b} nicht erlaubt (16 oder 24)")),
    }
}

/// Sample als FLAC-Strom kodieren. Die Werte (±1.0-Domäne des Kerns)
/// werden auf den Integer-Ausschlag der Tiefe gemappt und begrenzt;
/// Werte jenseits der Tiefe werfen ein Bit — das ist die Grenze der
/// Lieferqualität, nicht des Containers.
pub fn encode(sample: &crate::sample::Sample, bits: u8) -> Result<Vec<u8>, String> {
    check_bits(bits)?;
    let frames = sample.frames();
    let ch = sample.channels();
    if frames == 0 || frames > u32::MAX as usize {
        return Err("flac: Feldgröße unzulässig".into());
    }
    if !matches!(ch, 1..=2) {
        return Err(format!("flac: {ch} Kanäle nicht unterstützt"));
    }
    let rate = sample.rate();
    if rate == 0 {
        return Err("flac: Satzrate 0".into());
    }
    // Pufferobergrenze: FLAC wirft nie mehr als 64 B/Abtastung —
    // selbst ein widriger Notfall-Strom bleibt darin.
    let cap = frames * ch * 64 + 1024;
    let mut out = vec![0u8; cap];
    let mut written: usize = 0;
    // Interleaved-Kette (Sample::frame_value gibt schon interleaved
    // heraus) — der Helfer will zusammenhängende f32.
    let planar: Vec<f32> = (0..frames * ch).map(|i| sample.frame_value(i)).collect();
    let rc = unsafe {
        re_flac_encode(
            planar.as_ptr(),
            frames as u32,
            ch as u32,
            rate,
            bits as u32,
            out.as_mut_ptr(),
            cap,
            &mut written,
        )
    };
    match rc {
        0 => {
            out.truncate(written);
            Ok(out)
        }
        1 => Err("flac: Encoder-Anlage abgelehnt".into()),
        _ => Err("flac: Kodierung des Stroms abgelehnt".into()),
    }
}

/// FLAC-Kopf lesen: (Kanäle, Satzrate, Bittiefe). Ein Müll-Strom ist
/// ein Fehler, keine Stille.
pub fn decode_format(bytes: &[u8]) -> Result<(u32, u32, u8), String> {
    let mut ch: u32 = 0;
    let mut rate: u32 = 0;
    let mut bits: u32 = 0;
    let rc = unsafe { re_flac_decode(bytes.as_ptr(), bytes.len(), &mut ch, &mut rate, &mut bits) };
    if rc != 0 {
        return Err("flac: Strom unlesbar oder unvollständig".into());
    }
    if bits > u8::MAX as u32 {
        return Err("flac: unmögliche Bittiefe".into());
    }
    Ok((ch, rate, bits as u8))
}

// ── Tore ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;

    fn wellmuster(seconds: usize, rate: u32) -> Sample {
        let n = seconds * rate as usize;
        let mut v = Vec::with_capacity(n * 2);
        for i in 0..n {
            // Glattes, deterministisches Muster aus Rationalen (kein
            // libm-Zug, keine Fließkomma-Laune): Zwei Sägezähne mit
            // verschiedenen Perioden, sauber begrenzt.
            let a = ((i % 97) as f32 / 97.0 - 0.5) * 1.2;
            let b = ((i % 61) as f32 / 61.0 - 0.5) * 0.9;
            v.push(a);
            v.push(b);
        }
        Sample::stereo(v).at(rate)
    }

    #[test]
    fn lieferung_ist_kleiner_und_kopf_stimmt() {
        let s = wellmuster(1, 48000);
        let flac = encode(&s, 16).expect("16 Bit kodiert");
        let (ch, rate, bits) = decode_format(&flac).expect("Kopf lesbar");
        assert_eq!((ch, rate, bits), (2, 48000, 16));
        assert_eq!(&flac[..4], b"fLaC", "kein FLAC-Strom");
        let mut wav = Vec::new();
        crate::wav::encode(&s, &mut wav).expect("wav kodiert");
        assert!(
            flac.len() * 2 < wav.len(),
            "FLAC {} spart nicht gegen WAV {}",
            flac.len(),
            wav.len()
        );
    }

    #[test]
    fn tiefe_8_und_32_sagen_ab_auch_muell() {
        let s = Sample::mono(vec![0.25, -0.5, 0.125]).at(44100);
        assert!(encode(&s, 8).is_err());
        assert!(encode(&s, 32).is_err());
        assert!(decode_format(b"NICHTFLAC").is_err());
        let good = encode(&s, 24).expect("24 kodiert");
        assert_eq!(decode_format(&good).unwrap().2, 24);
    }

    #[test]
    fn flac_in_bwf_haengt_als_liefer_anhang() {
        // Die Handoffs-Naht: ein privater Encoder kann die FLAC-Spur
        // als Fremd-Chunk im Träger mitführen, während hound das Bett
        // unkomprimiert sieht.
        let bed = Sample::stereo(vec![0.0, 0.25, -0.5, 0.75, 0.5, -0.25]).at(48000);
        let flac = encode(&bed, 16).expect("FLAC-Spur");
        let mut carrier = Vec::new();
        crate::bwf::encode(
            &bed,
            Some(&flac),
            &crate::bwf::BwfMeta::default(),
            &mut carrier,
        )
        .expect("Traeger kodiert");
        let got = crate::bwf::decode(&carrier).expect("Traeger lesbar");
        let anhang = got.reof.expect("FLAC-Anhang verloren");
        assert_eq!(anhang, flac, "Anhang verlust?");
        assert_eq!(got.sample, bed, "Bett verlust?");
        assert_eq!(decode_format(&anhang).unwrap().0, bed.channels() as u32);
    }
}
