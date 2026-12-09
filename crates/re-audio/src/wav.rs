//! WAV-Import/Export über hound — der reine Rust-Codec (Box B).
//!
//! hound ist Systembibliothek-frei, darum bleibt der Kern headless
//! baubar. Verstanden werden 16-Bit-Integer (Mono/Stereo) und
//! 32-Bit-Float (Mono/Stereo); alles andere ist ein Fehler, denn
//! halb verstandene Container sind schlimmer als klare Absagen.
//! Die Satzrate wandert mit in das Sample (`Sample::at`) — der
//! Mixer stimmt die Wiedergabe darüber selbst ab.

/// WAV-Bytes dekodieren: Samples in `f32` (Int16 auf ±1.0
/// normalisiert), Kanalanzahl (1 oder 2) und Satzrate.
pub fn decode(bytes: &[u8]) -> Result<(crate::sample::Sample, u32), String> {
    let mut reader =
        hound::WavReader::new(std::io::Cursor::new(bytes)).map_err(|e| format!("wav: {e}"))?;
    let spec = reader.spec();
    if spec.channels == 0 || spec.channels > 2 {
        return Err(format!("wav: {} Kanäle nicht unterstützt", spec.channels));
    }
    let rate = spec.sample_rate;
    let data: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int => {
            if spec.bits_per_sample != 16 {
                return Err(format!(
                    "wav: {}-Bit-Int nicht unterstützt",
                    spec.bits_per_sample
                ));
            }
            reader
                .samples::<i16>()
                .map(|s| s.map_err(|e| format!("wav: {e}")))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .map(|s| s as f32 / 32768.0)
                .collect()
        }
        hound::SampleFormat::Float => {
            if spec.bits_per_sample != 32 {
                return Err(format!(
                    "wav: {}-Bit-Float nicht unterstützt",
                    spec.bits_per_sample
                ));
            }
            reader
                .samples::<f32>()
                .map(|s| s.map_err(|e| format!("wav: {e}")))
                .collect::<Result<Vec<_>, _>>()?
        }
    };
    if data.is_empty() {
        return Err("wav: Feld ohne Samples".into());
    }
    let sample = crate::sample::Sample::new(data, spec.channels as usize)
        .ok_or("wav: Samplezahl passt nicht zu den Kanälen")?
        .at(rate);
    Ok((sample, rate))
}

/// Samples als 32-Bit-Float-WAV kodieren (verlustfrei für den
/// Kernel-eigenen `f32`-Pfad; Offline-Render schreiben so ihre
/// Tonspur).
pub fn encode(sample: &crate::sample::Sample, out: &mut Vec<u8>) -> Result<(), String> {
    let spec = hound::WavSpec {
        channels: sample.channels() as u16,
        sample_rate: sample.rate(),
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let frames = sample.frames();
    let mut cur = std::io::Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cur, spec).map_err(|e| format!("wav: {e}"))?;
        // Der Kern speichert Stereo verschachtelt (L,R) — genau die
        // Reihenfolge, die hound schreibt.
        for i in 0..frames * sample.channels() {
            writer
                .write_sample(sample.frame_value(i))
                .map_err(|e| format!("wav: {e}"))?;
        }
        writer.finalize().map_err(|e| format!("wav: {e}"))?;
    }
    out.extend_from_slice(&cur.into_inner());
    Ok(())
}

/// Mono-PCM direkt als 16-Bit-WAV-Bytes — der Weg der Mikrofon-Box:
/// Aufnahme (f32-Mono) und Kern-Wandlung (f32-Mono) landen so ohne
/// `Sample`-Umweg in der Workspace-Datei oder beim Endpunkt.
pub fn pcm16_wav(pcm: &[f32], rate: u32) -> Result<Vec<u8>, String> {
    let mut cur = std::io::Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    {
        let mut writer = hound::WavWriter::new(&mut cur, spec).map_err(|e| format!("wav: {e}"))?;
        for &v in pcm {
            let v = v.clamp(-1.0, 1.0);
            writer
                .write_sample((v * 32767.0).round() as i16)
                .map_err(|e| format!("wav: {e}"))?;
        }
        writer.finalize().map_err(|e| format!("wav: {e}"))?;
    }
    Ok(cur.into_inner())
}

/// Kleiner Helfer für Tore: fertige WAV-Bytes aus Kanälen,
/// Abtastformat vorgebbar.
#[cfg(test)]
fn wav_bytes(
    channels: u16,
    rate: u32,
    spec_fmt: (u16, hound::SampleFormat),
    data: &[f32],
) -> Vec<u8> {
    let mut cur = std::io::Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: spec_fmt.0,
        sample_format: spec_fmt.1,
    };
    let mut writer = hound::WavWriter::new(&mut cur, spec).unwrap();
    match spec_fmt.1 {
        hound::SampleFormat::Float => {
            for &v in data {
                writer.write_sample(v).unwrap();
            }
        }
        hound::SampleFormat::Int => {
            for &v in data {
                writer.write_sample((v * 32767.0).round() as i16).unwrap();
            }
        }
    }
    writer.finalize().unwrap();
    cur.into_inner()
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;

    #[test]
    fn float_roundtrip_ist_bitgenau() {
        // 32-Bit-Float-Container verändern keine Werte — der
        // Kernel-Roundtrip muss exakt auf dieselben Bits kommen.
        let original = Sample::stereo(vec![0.0, 0.25, -0.5, 1.0, 0.125, -0.0625]).at(44100);
        let mut bytes = Vec::new();
        encode(&original, &mut bytes).expect("kodiert");
        let (back, rate) = decode(&bytes).expect("dekodiert");
        assert_eq!(rate, 44100, "Satzrate verloren");
        assert_eq!(back, original, "Float-Roundtrip nicht bitgenau");
    }

    #[test]
    fn int16_rundtrip_klemmt_in_toleranz() {
        let bytes = wav_bytes(
            1,
            48000,
            (16, hound::SampleFormat::Int),
            &[0.0, 0.5, -0.75, 0.99],
        );
        let (back, rate) = decode(&bytes).expect("dekodiert");
        assert_eq!(rate, 48000);
        assert_eq!(back.frames(), 4);
        for (i, want) in [0.0f32, 0.5, -0.75, 0.99].iter().enumerate() {
            let got = back.frame_value(i);
            // Int16-Quantisierung lässt höchstens eine volle Stufe
            // übrig (1/32768 ≈ 3.05e-5) — mit Luft nach oben prüfen.
            assert!(
                (got - want).abs() <= 2.0 / 32768.0,
                "Stufe {i}: {got} vs {want}"
            );
        }
    }

    #[test]
    fn muell_und_unpassendes_sagen_ab() {
        assert!(decode(b"nicht wirklich wav").is_err());
        // 5-Kanal-Absage: erst kodieren (hound kann das), dann muss
        // der Decoder ablehnen.
        let bytes = wav_bytes(
            5,
            48000,
            (32, hound::SampleFormat::Float),
            &(0..10).map(|i| i as f32 * 0.01).collect::<Vec<_>>(),
        );
        let e = decode(&bytes).unwrap_err();
        assert!(e.contains("Kanäle"), "Falschgrund: {e}");
    }

    #[test]
    fn leeres_feld_sagt_ab() {
        let bytes = wav_bytes(1, 48000, (32, hound::SampleFormat::Float), &[]);
        assert!(decode(&bytes).is_err());
    }

    #[test]
    fn pcm16_hin_und_zurueck() {
        // Der Mikrofon-Pfad: f32-Mono raus, 16-Bit-WAV rein — Werte
        // kehren innerhalb der i16-Rundungsnauigkeit zurück.
        let pcm: Vec<f32> = (0..300).map(|i| (i as f32 * 0.1).sin() * 0.9).collect();
        let bytes = pcm16_wav(&pcm, 48_000).unwrap();
        assert!(&bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE");
        let (sample, rate) = decode(&bytes).unwrap();
        assert_eq!(rate, 48_000);
        assert_eq!(sample.channels(), 1);
        assert_eq!(sample.frames(), 300);
        for (i, &erwartet) in pcm.iter().enumerate() {
            let geerntet = sample.frame_value(i);
            let (e, g) = (erwartet * 32767.0, geerntet * 32768.0);
            assert!((e - g).abs() <= 1.5, "Sample {i}: {e} vs {g}");
        }
    }
}
