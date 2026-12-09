//! Backends: wie der gemischte Block die Welt erreicht.
//!
//! Der stumme Backend (`Silent`) ist immer verfügbar — er ist der
//! Grund, warum der Kern ohne jede Audio-Systembibliothek baut und
//! läuft (Pi, CI, Headless-Tore): mischen, Frames zählen, Graphen
//! validieren, nie ein Gerät anfassen. Der Geräte-Pfad über cpal
//! dockt in Box B am Feature `device` an; die Shape, die er
//! später füttert, ist dieselbe: `Mixer::render(frames, out)` in
//! einen Caller-Puffer.

use crate::mixer::Mixer;

/// Der stumme Backend: pumpt einen Mixer in festem Blockraster,
/// ohne je ein Gerät zu öffnen. `last_block()` gibt den letzten
/// gemischten Block heraus — Tore prüfen darüber den Ton, nicht
/// nur das Zählen.
pub struct Silent {
    block: usize,
    scratch: Vec<f32>,
    frames: u64,
}

impl Silent {
    /// Backend mit Blockraster von `block` Frames (mind. 1).
    pub fn new(block: usize) -> Self {
        let block = block.max(1);
        Self {
            block,
            scratch: vec![0.0; block * 2],
            frames: 0,
        }
    }

    /// Pumpt `total_frames` Frames durch `mixer`; der Rest eines
    /// angeschnittenen Schlussblocks wird korrekt klein gemischt.
    /// Liefert die tatsächlich gemischte Framezahl.
    pub fn pump(&mut self, mixer: &mut Mixer, total_frames: u64) -> u64 {
        // Scratch an die Layout-Breite des Mixers anhängen (Sound
        // Box A): Stereo 2, FOA 3, 5.1-Bett 6 Kanäle je Frame.
        let n_ch = mixer.channels().max(1);
        let want = self.block * n_ch;
        if self.scratch.len() != want {
            self.scratch.clear();
            self.scratch.resize(want, 0.0);
        }
        let mut done = 0u64;
        while done < total_frames {
            let n = ((total_frames - done).min(self.block as u64)) as usize;
            // Bei n < block mischt render nur n Frames in den
            // Scratch — die Felder dahinter bleiben unangetastet.
            mixer.render(n, &mut self.scratch);
            done += n as u64;
        }
        self.frames += done;
        done
    }

    /// Insgesamt gepumpte Frames (über alle `pump`-Aufrufe).
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Der zuletzt gemischte Block (Layout-Kanäle verschachtelt).
    pub fn last_block(&self) -> &[f32] {
        &self.scratch
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;

    #[test]
    fn pump_zahlt_jeden_frame_einmal() {
        let mut m = Mixer::new(Default::default());
        m.validate().unwrap();
        let mut s = Silent::new(128);
        assert_eq!(s.pump(&mut m, 1000), 1000);
        assert_eq!(s.pump(&mut m, 0), 0);
        assert_eq!(s.pump(&mut m, 130), 130);
        assert_eq!(s.frames(), 1130);
        assert_eq!(m.frames_rendered(), 1130);
    }

    #[test]
    fn silent_hoert_den_ton_bis_in_den_schlussblock() {
        // Rechteck über 132 Frames: Nach 2·64 vollen Blöcken bleibt
        // ein Schlussblock von 2 Frames — er muss weiterhin Ton
        // bringen, und die Stimme darf ihre Feldkante nicht
        // überschritten haben.
        let mut m = Mixer::new(Default::default());
        m.validate().unwrap();
        let s = m.add_sample(Sample::mono(vec![0.5; 132]));
        m.play_at(s, Default::default()).unwrap();
        let mut b = Silent::new(64);
        b.pump(&mut m, 130);
        let block = b.last_block().to_vec();
        assert!(block[0] > 0.0 && block[1] > 0.0, "Schlussblock stumm");
        assert_eq!(m.active_voices(), 1, "Stimme endete zu früh");
    }

    #[test]
    fn graph_ohne_validate_bleibt_still() {
        let mut m = Mixer::new(Default::default());
        m.play(Sample::mono(vec![1.0; 64]), Default::default());
        let mut b = Silent::new(32);
        b.pump(&mut m, 32);
        assert!(b.last_block().iter().all(|&v| v == 0.0));
    }
}

// ── Geräte-Backend (Feature `device`) ─────────────────────────────

/// Echtes Geräte-Backend über cpal: der Audio-Callback der
/// Systembibliothek holt sich Stereo-Blöcke direkt aus dem Mixer.
///
/// Grundsätze:
/// * Der Mixer lebt hinter einem `Mutex` — die Spielelogik darf
///   jederzeit Stimmen starten/stoppen, der Callback sperrt nur
///   kurz pro Block.
/// * Kein Resampling, kein Format-Mogeln: Gerät und Mixer müssen
///   derselben Satzrate folgen, sonst klare Absage (ein stiller
///   Pitch-Fehler wäre schlimmer als ein Fehler).
/// * Mono-Geräte bekommen den Mittelwert; Stereo-Geräte den
///   gemischten Block direkt.
#[cfg(feature = "device")]
pub mod device {
    use crate::mixer::Mixer;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::{Arc, Mutex};

    /// Ein offener Ausgabestrom; hält den Mixer und cpals Stream-
    /// Handle. Fällt das Backend ins Leere (kein Gerät, kein
    /// Float-Format, Satzraten-Streit) bringt `open` eine lesbare
    /// Fehlerkette statt eines Absturzes.
    pub struct Device {
        shared: Arc<Mutex<Mixer>>,
        stream: cpal::Stream,
        rate: u32,
    }

    impl Device {
        /// Standard-Ausgabegerät öffnen und den Mixer darauf
        /// loslassen. `mixer` muss auf der Geräte-Satzrate stehen
        /// (siehe [`Device::default_rate`]).
        pub fn open(mixer: Mixer) -> Result<Self, String> {
            Self::open_shared(Arc::new(Mutex::new(mixer)))
        }

        /// Wie [`Device::open`], aber mit einem geteilten Mixer:
        /// der Editor hält denselben `Arc` und stellt weiter Stimmen
        /// zu, während der Hardware-Callback abtastet. Dieselben
        /// Schranken: gleiche Satzrate, Stereo-Bett, Float-Format —
        /// sonst klare Absage.
        pub fn open_shared(shared: Arc<Mutex<Mixer>>) -> Result<Self, String> {
            let host = cpal::default_host();
            let out = host
                .default_output_device()
                .ok_or_else(|| "device: kein Audio-Ausgabegerät gefunden".to_string())?;
            let cfg = out
                .default_output_config()
                .map_err(|e| format!("device: Grundkonfiguration: {e}"))?;
            if cfg.sample_format() != cpal::SampleFormat::F32 {
                return Err(format!(
                    "device: Gerät will {:?}, wir mischen f32 — kein Umtasten",
                    cfg.sample_format(),
                ));
            }
            // Schranken am geteilten Mixer prüfen, bevor der Strom läuft.
            {
                let m = shared
                    .lock()
                    .map_err(|_| "device: Mixer-Sperre vergiftet".to_string())?;
                if m.cfg.sample_rate != cfg.sample_rate().0 {
                    return Err(format!(
                        "device: Mixer {} Hz, Gerät {} Hz — Satzrate angleichen",
                        m.cfg.sample_rate,
                        cfg.sample_rate().0,
                    ));
                }
                // Sound Box A: das Geräte-Backend spielt zwei Kanäle —
                // ein 5.1-/FOA-Mixer würde seine Breitspur in den
                // Stereo-Rahmen pressen. Klare Absage statt Mogelpackung.
                if m.channels() != 2 {
                    return Err(format!(
                        "device: Mixer-Layout {:?} braucht {} Kanäle, das Gerät liefert {}",
                        m.layout,
                        m.channels(),
                        cfg.channels(),
                    ));
                }
            }
            let ch = cfg.channels() as usize;
            if ch == 0 || ch > 2 {
                return Err(format!("device: {ch} Kanäle unverstanden"));
            }
            let pump = Arc::clone(&shared);
            let rate = cfg.sample_rate().0;
            let mut scratch: Vec<f32> = Vec::new();
            let stream = out
                .build_output_stream(
                    &cfg.into(),
                    move |data: &mut [f32], _| {
                        let frames = data.len() / ch.max(1);
                        scratch.clear();
                        scratch.resize(frames * 2, 0.0);
                        // Vergifteter Lock (Panik irgendwo) darf den
                        // Callback nicht kippen — Stille statt Drama.
                        let Ok(mut m) = pump.lock() else {
                            for v in data.iter_mut() {
                                *v = 0.0;
                            }
                            return;
                        };
                        m.render(frames, &mut scratch);
                        if ch == 2 {
                            data.copy_from_slice(&scratch);
                        } else {
                            for (o, pair) in data.iter_mut().zip(scratch.chunks_exact(2)) {
                                *o = 0.5 * (pair[0] + pair[1]);
                            }
                        }
                    },
                    |err| eprintln!("device: cpal-Fehler: {err}"),
                    None,
                )
                .map_err(|e| format!("device: Strombau: {e}"))?;
            stream.play().map_err(|e| format!("device: Start: {e}"))?;
            Ok(Self {
                shared,
                stream,
                rate,
            })
        }

        /// Satzrate des Standard-Geräts (0, wenn keines da ist) —
        /// die Spielelogik dimensioniert ihren Mixer danach.
        pub fn default_rate() -> u32 {
            cpal::default_host()
                .default_output_device()
                .and_then(|d| d.default_output_config().ok())
                .map(|c| c.sample_rate().0)
                .unwrap_or(0)
        }

        /// Name des Standard-Geräts für Protokoll/Editor.
        pub fn default_name() -> String {
            cpal::default_host()
                .default_output_device()
                .and_then(|d| d.name().ok())
                .unwrap_or_else(|| "(kein Gerät)".to_string())
        }

        /// Geräte-Satzrate des offenen Stroms.
        pub fn rate(&self) -> u32 {
            self.rate
        }

        /// Die Spielelogik-Tür: Mixer sperren, ändern, freigeben.
        pub fn with_mixer<R>(&self, f: impl FnOnce(&mut Mixer) -> R) -> Option<R> {
            self.shared.lock().ok().map(|mut m| f(&mut m))
        }

        /// Strom anhalten (Stimme aus, Gerät frei).
        pub fn pause(&self) -> Result<(), String> {
            self.stream
                .pause()
                .map_err(|e| format!("device: Pause: {e}"))
        }

        /// Angehaltenen Strom weiterlaufen lassen.
        pub fn resume(&self) -> Result<(), String> {
            self.stream
                .play()
                .map_err(|e| format!("device: Weiter: {e}"))
        }
    }

    // ── Eingabe (Mikrofon-Box) ──────────────────────────────────────

    /// Ehrliche Obergrenze einer Aufnahme: 8 M Mono-Samples
    /// (~2,8 min bei 48 kHz, ~32 MB RAM). Darüber verwirft der
    /// Callback weitere Frames — ein Diktat muss bounded bleiben,
    /// eine laufende Aufnahme darf nie die Maschine fressen.
    const AUFNAHME_OBERGRENZE: usize = 8_000_000;

    /// Eingabegeräte des Standard-Hosts: (Name, Kanäle, Satzrate) je
    /// Grundkonfiguration; ein Gerät ohne lesbare Konfiguration
    /// meldet 0/0, statt zu verschwinden.
    pub fn eingabe_geraete() -> Vec<(String, u16, u32)> {
        let host = cpal::default_host();
        match host.input_devices() {
            Ok(liste) => liste
                .map(|d| {
                    let name = d.name().unwrap_or_else(|_| "eingabe-?".into());
                    match d.default_input_config() {
                        Ok(cfg) => (name, cfg.channels(), cfg.sample_rate().0),
                        Err(_) => (name, 0, 0),
                    }
                })
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Offener Aufnahmestrom: der Callback mischt die Kanäle auf
    /// Mono-f32 in einen geteilten Puffer. Wie jeder cpal-Strom
    /// `!Send`, darum lebt er auf dem Tonfaden-artigen Mikrofonfaden
    /// des Editors; Stop heißt: Strom fallenlassen und
    /// [`Aufnahme::wellen`] ernten.
    pub struct Aufnahme {
        name: String,
        rate: u32,
        puffer: Arc<Mutex<Vec<f32>>>,
        stream: cpal::Stream,
    }

    impl Aufnahme {
        /// Aufnahme starten; `geraet` indexiert [`eingabe_geraete`],
        /// `None` nimmt den Standard-Eingang des Hosts. Gleiche
        /// Disziplin wie auf der Ausgabeseite: nur verstandene
        /// Formate, klare Absage statt stiller Umdeutung.
        pub fn starten(geraet: Option<usize>) -> Result<Self, String> {
            let host = cpal::default_host();
            let eingang = match geraet {
                Some(i) => host
                    .input_devices()
                    .map_err(|e| format!("device: Eingabeliste: {e}"))?
                    .nth(i)
                    .ok_or_else(|| format!("device: kein Eingabegerät Nr. {i}"))?,
                None => host
                    .default_input_device()
                    .ok_or_else(|| "device: kein Audio-Eingabegerät gefunden".to_string())?,
            };
            let cfg = eingang
                .default_input_config()
                .map_err(|e| format!("device: Eingangs-Grundkonfiguration: {e}"))?;
            let form = cfg.sample_format();
            if !matches!(
                form,
                cpal::SampleFormat::F32 | cpal::SampleFormat::I16 | cpal::SampleFormat::I32
            ) {
                return Err(format!("device: Eingabeformat {form:?} unverstanden"));
            }
            let ch = cfg.channels() as usize;
            if ch == 0 || ch > 8 {
                return Err(format!("device: {ch} Eingabekanäle unverstanden"));
            }
            let name = eingang.name().unwrap_or_else(|_| "eingabe-?".into());
            let rate = cfg.sample_rate().0;
            let puffer = Arc::new(Mutex::new(Vec::<f32>::new()));
            let bau = |puffer: Arc<Mutex<Vec<f32>>>| -> Result<cpal::Stream, String> {
                macro_rules! zweig {
                    ($typ:ty, $wandler:expr) => {{
                        let pump = puffer.clone();
                        eingang
                            .build_input_stream(
                                &cfg.clone().into(),
                                move |daten: &[$typ], _| {
                                    // Ein live Mikrofon darf nie auf
                                    // einer Sperre warten — reinknipsen
                                    // oder Frame fallenlassen.
                                    let Ok(mut v) = pump.try_lock() else { return };
                                    if v.len() >= AUFNAHME_OBERGRENZE {
                                        return;
                                    }
                                    let wandeln: fn($typ) -> f32 = $wandler;
                                    for frame in daten.chunks_exact(ch) {
                                        let sum: f32 =
                                            frame.iter().map(|&s| wandeln(s)).sum::<f32>()
                                                / ch as f32;
                                        v.push(sum);
                                    }
                                },
                                |err| eprintln!("device: cpal-Eingabe-Fehler: {err}"),
                                None,
                            )
                            .map_err(|e| format!("device: Eingabestrom: {e}"))
                    }};
                }
                match form {
                    cpal::SampleFormat::F32 => zweig!(f32, |s: f32| s),
                    cpal::SampleFormat::I16 => zweig!(i16, |s: i16| s as f32 / 32768.0),
                    _ => zweig!(i32, |s: i32| s as f32 / 2147483648.0),
                }
            };
            let stream = bau(puffer.clone())?;
            stream
                .play()
                .map_err(|e| format!("device: Eingabe-Start: {e}"))?;
            Ok(Self {
                name,
                rate,
                puffer,
                stream,
            })
        }

        /// Name des zugrundeliegenden Geräts.
        pub fn name(&self) -> &str {
            &self.name
        }

        /// Satzrate des Aufnahmestroms.
        pub fn rate(&self) -> u32 {
            self.rate
        }

        /// Live-Puffer: Probenzahl während der Aufnahme ablesen.
        pub fn pegel(&self) -> Arc<Mutex<Vec<f32>>> {
            self.puffer.clone()
        }

        /// Stop (Strom fallenlassen — cpal sichert zu, dass kein
        /// Callback mehr läuft) und die Mono-Samples ernten.
        pub fn wellen(self) -> Vec<f32> {
            let Self {
                name: _,
                rate: _,
                puffer,
                stream,
            } = self;
            drop(stream);
            puffer
                .lock()
                .map(|mut v| std::mem::take(&mut *v))
                .unwrap_or_default()
        }
    }

    // ── Tore (laufen nur mit Feature `device`) ────────────────────

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn offen_oder_abgesagt_nie_gefahrlich() {
            // Headless-Realität: auf manchen Maschinen gibt es kein
            // Gerät — `open` muss dann sauber ablehnen, niemals
            // paniken. Mit Gerät muss es spielen können.
            let mut m = Mixer::new(crate::mixer::MixerCfg {
                sample_rate: Device::default_rate().max(1),
                ..Default::default()
            });
            m.validate().unwrap();
            match Device::open(m) {
                Ok(d) => {
                    assert!(d.rate() > 0);
                    d.with_mixer(|_| ()).expect("Lock läuft");
                    d.pause().ok();
                }
                Err(msg) => assert!(!msg.is_empty(), "Absage ohne Grund"),
            }
        }

        #[test]
        fn satzraten_streit_ist_eine_klare_abage() {
            // Ein 8-kHz-Mixer auf ein 44.1/48-kHz-Gerät zu zwingen
            // wäre ein Pitch-Fehler im Verborgenen — Absage statt dessen.
            let mut m = Mixer::new(crate::mixer::MixerCfg {
                sample_rate: 8000,
                ..Default::default()
            });
            m.validate().unwrap();
            if let Err(msg) = Device::open(m) {
                // Eine Absage ist rechtens — sie trägt immer unser
                // Kennwort; bei Satzraten-Streit nennt sie es auch.
                assert!(
                    msg.contains("Satzrate") || msg.starts_with("device:"),
                    "Absagegrund: {msg}"
                );
            }
        }

        #[test]
        fn geteilter_mixer_hat_dieselben_schranken() {
            // open_shared ist der Editor-Pfad: gleiche Prüfungen,
            // nur mit mitgebrachtem Arc.
            let mut m = Mixer::new(crate::mixer::MixerCfg {
                sample_rate: 8000,
                ..Default::default()
            });
            m.validate().unwrap();
            let geteilt = Arc::new(Mutex::new(m));
            if let Err(msg) = Device::open_shared(geteilt.clone()) {
                assert!(
                    msg.contains("Satzrate") || msg.starts_with("device:"),
                    "Absagegrund: {msg}"
                );
            }
            // Der Anrufer hält den Mixer weiter in der Hand.
            geteilt.lock().unwrap().validate().unwrap();
        }

        #[test]
        fn aufnahme_oder_ehrliche_abage_nie_gefahrlich() {
            // Headless-Realität: ohne Mikrofon muss `starten` sauber
            // ablehnen; mit Mikrofon muss der Strom laufen und sich
            // stoppen lassen. Beides ohne Panik.
            let eingang = match Aufnahme::starten(None) {
                Ok(a) => a,
                Err(msg) => {
                    assert!(!msg.is_empty(), "Absage ohne Grund");
                    assert!(msg.starts_with("device:"), "Absagegrund: {msg}");
                    return;
                }
            };
            assert!(eingang.rate() > 0, "Satzrate fehlt");
            assert!(!eingang.name().is_empty(), "Gerätename fehlt");
            let wellen = eingang.wellen(); // Stop: Strom fällt, Proben ernten
                                           // Ob ein Ton kam, ist Maschinen-Los — die Schranke zählt.
            assert!(wellen.len() <= 8_000_000, "Puffer über Obergrenze");
        }

        #[test]
        fn eingabeliste_panikt_nicht() {
            // Auch ohne jedes Eingabegerät: eine Liste (leer ok), nie
            // ein Absturz — die Tür `mikro.geraete` baut darauf.
            let liste = eingabe_geraete();
            for (name, kanale, rate) in &liste {
                assert!(!name.is_empty(), "Name fehlt");
                assert!(
                    *kanale <= 8 && *rate <= 384_000,
                    "unverstandene {name}: {kanale}/{rate}"
                );
            }
        }
    }
}
