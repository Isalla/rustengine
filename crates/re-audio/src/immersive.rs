//! Immersive/proprietäre Ausgabe (Sound Box C): Objekt-Zapfhahn,
//! offenes Objektstrom-Format und fähigkeitsgesteuerte EAX-Weiche.
//!
//! Die Mixer-Layouts (Box A) mischen alles auf ein Bett. Eine
//! Immersive-Ausgabe (Dolby Atmos, DTS:X) will dagegen *Objekte*:
//! trockene Mono-Speisen je Objekt dazu Lagerungs-Metadaten, aus
//! denen der Ziel-Encoder seine eigene Panung macht. Die Encoder
//! selbst sind proprietär und laufen hinter dem privaten
//! NDA-Backend-Muster außerhalb dieses Repos — was hier lebt, ist
//! die Nahtstelle:
//!
//! * [`ObjectTap`] sammelt je Renderblock die Objektspuren (siehe
//!   [`crate::mixer`]) — deterministisch, bitfest, budgetbegrenzt;
//! * [`encode_reof`]/[`decode_reof`] schreiben und lesen REOF, ein
//!   offenes, dokumentiertes Objektstrom-Format: Der private Encoder
//!   konsumiert genau diese Bytes, die offene Software-Route
//!   (z. B. ein ADM/BWF-Schreiber) ebenso. Ein Format, keine Lizenzen.
//! * [`SinkCaps`] + [`route_reverb`] sind die fähigkeitsgesteuerte
//!   Weiche für Hall: meldet das Gerät EAX, geht das Preset als
//!   [`EaxPreset`] nach außen (Hardware-/Treiber-DSP); sonst fährt
//!   die offene Kette (der eigene `reverb`-Kern) mit dem aus dem
//!   Preset abgeleiteten rt60. Der Adapter, der die Kaps feststellt
//!   (OpenAL Soft, Creative-Treiber), bleibt außerhalb — die Engine
//!   erkennt niemals selbst Geräte ab (ADR-0004).
//!
//! Determinismus: Der Zapfhahn schreibt rein additive Züge in
//! fester Stimmen-Reihenfolge; REOF ist eine reine Funktion des
//! Zapfhahn-Inhalts. Die Bett-Ausgabe bleibt von allem unberührt —
//! Objektaufrufe zeichnen nur auf, was der reguläre Mischzug ohnehin
//! rechnet.

use std::collections::VecDeque;

/// Eine Objektspur innerhalb eines Blocks: Kennung, Weltposition
/// (horizontal — Höhe kennt der Engine-Mixer noch nicht), Start-Kommando-Gain
/// und die trockene Mono-Speise des Blocks.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectTrack {
    /// Objekt-Kennung aus `VoiceCmd.object` (> 0).
    pub id: u32,
    /// Weltort der Stimme beim Start; `None` bei 2D-Stimmen ohne
    /// Weltort — deren Pan-Wert steckt nicht in der Spur, die
    /// trockene Speise ist ohnehin pan-frei.
    pub pos: Option<[f32; 2]>,
    /// `cmd.gain` beim Start — reine Kommando-Gain; die
    /// Entfernungs-Dämpfung des Betts ist in die trockene Speise
    /// eingebacken.
    pub gain: f32,
    /// Trockene Mono-Speise: Quellenwert × Hüllkurve × Gain·Dämpfung,
    /// aber *vor* jedem Layout-Gesetz (pan/VBAP/binaural/FOA).
    /// Stimmen gleicher Kennung summieren in Stimmen-Slot-Reihenfolge.
    pub dry: Vec<f32>,
}

/// Ein Renderblock Objektspuren, startend bei globaler Frame-Kante.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectBlock {
    /// Erste Frame-Nummer des Blocks (Mixer-Framezähler beim Start).
    pub start: u64,
    /// Spuren in aufsteigender Objektkennung (stabil sortiert, so
    /// ist die Reihenfolge unabhängig von der Stimmen-Slotlage).
    pub tracks: Vec<ObjectTrack>,
}

/// Der Zapfhahn: ein Rahmen-Ringpuffer von Blöcken mit festem
/// Frame-Budget. Voll werden die ältesten Blöcke fallen gelassen
/// und über `dropped` mitgezählt (gleiche Doktrin wie `VoiceStream`).
/// Leere Blöcke (keine aktive Objektstimme) erzeugen keinen Eintrag.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectTap {
    pub blocks: VecDeque<ObjectBlock>,
    /// Frames, die der Ring insgesamt halten darf.
    pub budget_frames: usize,
    /// Verworfene Blöcke wegen Überlauf.
    pub dropped: u64,
    held_frames: usize,
}

impl ObjectTap {
    pub fn new(budget_frames: usize) -> Self {
        Self {
            blocks: VecDeque::new(),
            budget_frames,
            dropped: 0,
            held_frames: 0,
        }
    }

    /// Block aufnehmen (Spuren müssen sortiert sein) und den Ring
    /// aufs Budget stutzen. Ein Block zählt dabei seine
    /// Timeline-Länge (längste Spur), nicht die Spur-Summe.
    pub(crate) fn push(&mut self, block: ObjectBlock) {
        let len = block.tracks.iter().map(|t| t.dry.len()).max().unwrap_or(0);
        self.held_frames += len;
        self.blocks.push_back(block);
        while self.held_frames > self.budget_frames {
            match self.blocks.pop_front() {
                Some(old) => {
                    let old_len = old.tracks.iter().map(|t| t.dry.len()).max().unwrap_or(0);
                    self.held_frames -= old_len;
                    self.dropped += 1;
                }
                None => break,
            }
        }
    }

    /// Frames, die der Ring gerade hält.
    pub fn held_frames(&self) -> usize {
        self.held_frames
    }

    /// Alle Blöcke herausnehmen und den Ring leeren (der
    /// Überlaufzähler bleibt stehen).
    pub fn drain(&mut self) -> Vec<ObjectBlock> {
        self.held_frames = 0;
        self.blocks.drain(..).collect()
    }
}

// ── REOF: Object Stream Format ─────────────────────────────────────────

/// Magic und Version des Formats. Das Format ist bewusst einfach und
/// vollständig hier dokumentiert (little-endian durchgehend):
///
/// ```text
/// REOF := "REOF" u16 version u32 sample_rate u64 dropped u32 blocks
///         block*
/// block := u64 start u32 tracks track*
/// track := u32 id u8 has_pos f32 x f32 y f32 gain
///          u32 frames f32[frames] dry
/// ```
pub const REOF_MAGIC: &[u8; 4] = b"REOF";
pub const REOF_VERSION: u16 = 1;

/// Der dekodierte Objektstrom (Header-Felder + Blöcke).
#[derive(Clone, Debug, PartialEq)]
pub struct ReofStream {
    pub version: u16,
    pub sample_rate: u32,
    /// Überlaufzähler des Zapfhahns beim Schreiben.
    pub dropped: u64,
    pub blocks: Vec<ObjectBlock>,
}

/// Ablehnungsgrund beim Lesen; der Reader ist streng — kein
/// Tolerieren abgeschnittener oder falscher Ströme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReofError(pub String);

impl std::fmt::Display for ReofError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "REOF: {}", self.0)
    }
}
impl std::error::Error for ReofError {}

/// Zapfhahn-Inhalt als REOF-Bytes; reine Funktion, bitstabil.
pub fn encode_reof(tap: &ObjectTap, sample_rate: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(REOF_MAGIC);
    out.extend_from_slice(&REOF_VERSION.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&tap.dropped.to_le_bytes());
    out.extend_from_slice(&(tap.blocks.len() as u32).to_le_bytes());
    for b in &tap.blocks {
        out.extend_from_slice(&b.start.to_le_bytes());
        out.extend_from_slice(&(b.tracks.len() as u32).to_le_bytes());
        for t in &b.tracks {
            out.extend_from_slice(&t.id.to_le_bytes());
            // Feste Breite: Flag + zwei Koordinaten (bei `None` zwei
            // Nullen) — der Reader muss nie raten, wie lang eine Spur ist.
            match t.pos {
                Some([x, y]) => {
                    out.push(1);
                    out.extend_from_slice(&x.to_le_bytes());
                    out.extend_from_slice(&y.to_le_bytes());
                }
                None => {
                    out.push(0);
                    out.extend_from_slice(&[0u8; 8]);
                }
            }
            out.extend_from_slice(&t.gain.to_le_bytes());
            out.extend_from_slice(&(t.dry.len() as u32).to_le_bytes());
            for s in &t.dry {
                out.extend_from_slice(&s.to_le_bytes());
            }
        }
    }
    out
}

/// REOF-Bytes lesen; streng gegen Magic, Version und Abschneiden.
pub fn decode_reof(bytes: &[u8]) -> Result<ReofStream, ReofError> {
    let mut r = Reader { b: bytes, i: 0 };
    if r.b.len() < 22 || &r.b[0..4] != REOF_MAGIC {
        return Err(ReofError("magic fehlt".into()));
    }
    r.i = 4;
    let version = r.u16()?;
    if version != REOF_VERSION {
        return Err(ReofError(format!("unbekannte Version {version}")));
    }
    let sample_rate = r.u32()?;
    let dropped = r.u64()?;
    let nblocks = r.u32()? as usize;
    let mut blocks = Vec::with_capacity(nblocks.min(4096));
    for _ in 0..nblocks {
        let start = r.u64()?;
        let ntracks = r.u32()? as usize;
        let mut tracks = Vec::with_capacity(ntracks.min(4096));
        for _ in 0..ntracks {
            let id = r.u32()?;
            let flag = r.u8()?;
            let x = r.f32()?;
            let y = r.f32()?;
            let gain = r.f32()?;
            let frames = r.u32()? as usize;
            if r.i + frames * 4 > r.b.len() {
                return Err(ReofError("Spur abgeschnitten".into()));
            }
            let dry = r.f32s(frames)?;
            let pos = match flag {
                0 => None,
                1 => Some([x, y]),
                k => return Err(ReofError(format!("unbekanntes pos-Flag {k}"))),
            };
            tracks.push(ObjectTrack { id, pos, gain, dry });
        }
        blocks.push(ObjectBlock { start, tracks });
    }
    if r.i != r.b.len() {
        return Err(ReofError("Schweif nach dem letzten Block".into()));
    }
    Ok(ReofStream {
        version,
        sample_rate,
        dropped,
        blocks,
    })
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, k: usize) -> Result<&'a [u8], ReofError> {
        if self.i + k > self.b.len() {
            return Err(ReofError("Strom abgeschnitten".into()));
        }
        let s = &self.b[self.i..self.i + k];
        self.i += k;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, ReofError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, ReofError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, ReofError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, ReofError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, ReofError> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32s(&mut self, n: usize) -> Result<Vec<f32>, ReofError> {
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(self.f32()?);
        }
        Ok(v)
    }
}

// ── fähigkeitsgesteuerte Weiche: EAX ───────────────────────────────────

/// Was das Ausgabe-Gerät an Immersive-Fähigkeiten meldet. Der
/// Geräte-Adapter (out-of-tree: OpenAL Soft, Creative-Treiber,
/// HDMI-Through-Encoder) stellt die Flags fest und füttert sie ein —
/// der Engine-Kern selbst erkennt niemals Geräte ab (ADR-0004).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SinkCaps {
    /// Atmos-Konsumer (object stream passthrough or encoder).
    pub atmos: bool,
    /// DTS:X-Konsumer.
    pub dtsx: bool,
    /// EAX/EFX-Hall-Senke (Hardware-RDSP oder Treiber-Emulation).
    pub eax: bool,
}

/// Ein EAX-artiges Hall-Preset als reine Daten. Die Feldnamen folgen
/// den offenen EFX-/EAXReverb-Parameterbegriffen (Khronos OpenAL
/// Extensions); die Werte sind eigene Kompositionen dieses Projekts,
/// keine kopierten Hersteller-Tabellen. Ein EAX-fähiges Gerät bekommt
/// das Preset als Ganzes über die Sink-Schnittstelle (out-of-tree),
/// die offene Kette leitet daraus nur das nachvollziehbarste Erbe ab
/// (see [`open_rt60`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EaxPreset {
    /// Grundraum-Dämpfung in mdB (negativ = bedämpft), HF-Band.
    pub room_hf: f32,
    /// Nachhallzeit in Sekunden (EAX `decay_time`).
    pub decay_time: f32,
    /// HF-zerfalls-Verhältnis zu decay_time (0..1).
    pub decay_hf_ratio: f32,
    /// Frühe Reflexion Gain in mB.
    pub reflections_gain: f32,
    /// Verzögerung der frühen Reflexion in ms.
    pub reflections_delay_ms: f32,
    /// Pre-Delay des diffusen Hall in ms.
    pub reverb_delay_ms: f32,
    /// Diffuse Hall-Leistung in mB.
    pub reverb_gain: f32,
    /// Diffusionsgrad (0..1).
    pub diffusion: f32,
    /// Modulations-Dichte (0..1).
    pub density: f32,
}

impl EaxPreset {
    /// Kammer: kurz, hell, dicht.
    pub const KAMMER: EaxPreset = EaxPreset {
        room_hf: -200.0,
        decay_time: 0.6,
        decay_hf_ratio: 0.5,
        reflections_gain: -1200.0,
        reflections_delay_ms: 8.0,
        reverb_delay_ms: 15.0,
        reverb_gain: -800.0,
        diffusion: 0.9,
        density: 0.7,
    };
    /// Halle: lang, dunkel, großer Vorlauf.
    pub const HALLE: EaxPreset = EaxPreset {
        room_hf: -800.0,
        decay_time: 3.2,
        decay_hf_ratio: 0.82,
        reflections_gain: -2600.0,
        reflections_delay_ms: 40.0,
        reverb_delay_ms: 90.0,
        reverb_gain: -1200.0,
        diffusion: 1.0,
        density: 0.9,
    };
    /// Kabine: sehr kurz, trocken, HF-arm (blechige Enge).
    pub const KABINE: EaxPreset = EaxPreset {
        room_hf: -1400.0,
        decay_time: 0.25,
        decay_hf_ratio: 0.3,
        reflections_gain: -600.0,
        reflections_delay_ms: 4.0,
        reverb_delay_ms: 8.0,
        reverb_gain: -1800.0,
        diffusion: 0.6,
        density: 0.4,
    };
}

/// Die offene Kette kennt nur eine Nachhallzeit: `decay_time`,
/// sinnvoll gequetscht auf den für `reverb::Reverb` tragbaren Rahmen.
pub fn open_rt60(preset: &EaxPreset) -> f32 {
    preset.decay_time.clamp(0.05, 12.0)
}

/// Entscheidung der Hall-Weiche: EAX-fähige Senke → Preset geht nach
/// außen (der Adapter legt es auf die Karte oder den Treiber-DSP);
/// ohne Fähigkeit → offene Kette mit [`open_rt60`]. Die Roadmap-
/// Begründung: aktuelle SoundBlaster-Modelle emulieren EAX als
/// Treiber-DSP, die offene Kette ist dort gleichwertig — deshalb ist
/// die Ablehnung kein Qualitätsverlust, nur ein anderer Rechner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReverbRoute {
    /// Preset an die EAX-Senke (out-of-tree-Adapter).
    EaxSink(EaxPreset),
    /// Engine-eigener offener Hall-Kern mit abgeleiteter Nachhallzeit.
    OpenChain { rt60: f32 },
}

pub fn route_reverb(caps: &SinkCaps, preset: &EaxPreset) -> ReverbRoute {
    if caps.eax {
        ReverbRoute::EaxSink(*preset)
    } else {
        ReverbRoute::OpenChain {
            rt60: open_rt60(preset),
        }
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: u32, n: usize) -> ObjectTrack {
        ObjectTrack {
            id,
            pos: Some([id as f32 * 0.5, -1.0]),
            gain: 0.75,
            dry: (0..n).map(|i| 0.1 * i as f32).collect(),
        }
    }

    fn block(start: u64, ids: &[u32], n: usize) -> ObjectBlock {
        ObjectBlock {
            start,
            tracks: ids.iter().map(|&i| track(i, n)).collect(),
        }
    }

    #[test]
    fn tap_budget_drops_oldest_and_counts() {
        let mut tap = ObjectTap::new(100);
        tap.push(block(0, &[3], 40));
        tap.push(block(40, &[1, 2], 40));
        assert_eq!(tap.blocks.len(), 2);
        assert_eq!(tap.dropped, 0);
        assert_eq!(tap.held_frames(), 80);
        tap.push(block(80, &[5], 40)); // 120 > 100 → ältester Block raus
        assert_eq!(tap.blocks.len(), 2);
        assert_eq!(tap.dropped, 1);
        assert_eq!(tap.blocks.front().unwrap().start, 40);
        assert_eq!(tap.held_frames(), 80);
    }

    #[test]
    fn reof_roundtrip_is_bit_exact() {
        let mut tap = ObjectTap::new(1 << 20);
        tap.push(block(0, &[1, 7], 8));
        tap.push(block(8, &[2], 5));
        tap.push(block(13, &[], 0)); // leerer Block aus anderem Grund: leer bleibt leer
        let bytes = encode_reof(&tap, 48000);
        let back = decode_reof(&bytes).expect("roundtrip");
        assert_eq!(back.sample_rate, 48000);
        assert_eq!(back.dropped, 0);
        assert_eq!(back.blocks.len(), 3);
        assert_eq!(back.blocks, tap.blocks.iter().cloned().collect::<Vec<_>>());
    }

    #[test]
    fn reof_reader_is_strict() {
        let mut tap = ObjectTap::new(1 << 20);
        tap.push(block(0, &[4], 6));
        let bytes = encode_reof(&tap, 44100);
        assert!(decode_reof(&bytes).is_ok());
        // Abgeschnitten: jeder Cut im Rumpf lehnt ab.
        for cut in [0usize, 3, 4, 10, bytes.len() - 1, bytes.len() / 2] {
            assert!(
                decode_reof(&bytes[..cut]).is_err(),
                "cut {cut} wurde durchgewinkt"
            );
        }
        // Falsche Magic.
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert!(decode_reof(&bad).is_err());
        // Schwebender Schweif.
        let mut fat = bytes.clone();
        fat.push(0);
        assert!(decode_reof(&fat).is_err());
        // Unbekannte Version.
        let mut ver = bytes.clone();
        ver[4] = 9;
        assert!(decode_reof(&ver).is_err());
    }

    #[test]
    fn eax_route_switches_on_capability() {
        let p = EaxPreset::HALLE;
        assert_eq!(
            route_reverb(
                &SinkCaps {
                    eax: true,
                    ..Default::default()
                },
                &p
            ),
            ReverbRoute::EaxSink(p)
        );
        assert_eq!(
            route_reverb(&SinkCaps::default(), &p),
            ReverbRoute::OpenChain { rt60: 3.2 }
        );
        // Quetschgrenzen der offenen Kette.
        let kurz = EaxPreset {
            decay_time: 0.0,
            ..EaxPreset::KABINE
        };
        assert_eq!(open_rt60(&kurz), 0.05);
        let lang = EaxPreset {
            decay_time: 99.0,
            ..EaxPreset::KAMMER
        };
        assert_eq!(open_rt60(&lang), 12.0);
    }
}
