//! Die Streaming-Schiene (M8 KI-Stimmen-Box): ein Ringpuffer, den ein
//! Erzeuger (TTS-Engine, lokal oder an einem vom Menschen konfigurierten
//! Endpunkt — Vertrag [`VoiceEngine`]) mit PCM-Blöcken füllt, während der
//! Mixer sie als Stimme abtastet. Plan: `docs/rendering.md` §6 „AI voices
//! are just another source“.
//!
//! Warum ein eigener Pfad neben [`crate::sample::Sample`]: eine
//! Sample-Stimme ist ein fertiger, geklonte-pro-Block-Vektor fester
//! Länge; eine Stimme aus dem Netz existiert dagegen erst Stück für
//! Stück. Deshalb ist [`VoiceStream`] ein Ring mit monotoner Schreibzahl
//! und ohne Selbst-Ende nach Länge — er endet erst, wenn der Erzeuger
//! [`VoiceStream::end`] ruft UND der Leser die letzte Schreibposition
//! erreicht hat. Läuft der Leser dem Erzeuger davon (noch kein Chunk da),
//! liefert er Stille und die Stimme WAARTET, statt zu sterben; läuft der
//! Erzeuger voraus, verwirft der Ring überzählige Frames (gezählt) statt
//! den Hörer zu überholen.
//!
//! Determinismus: reine Ganzzahl-Ringarithmetik plus dieselbe lineare
//! Interpolation wie [`crate::sample::Sample::read`] — keine
//! Transzendenten, keine Systemaufrufe im Lesezug. Der Leser hält seinen
//! Zeiger am Voice (wie bei der Sample-Stimme), der Ring spiegelt ihn nur
//! als Wasserstand für die Überlaufgrenze.

/// Ein Ringpuffer Mono-PCM mit monotoner Schreibzahl. Kapazität ist eine
/// Zweierpotenz; Slot = absolute Framezahl & Maske.
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceStream {
    rate: u32,
    cap: usize,
    mask: usize,
    buf: Vec<f32>,
    /// Monoton wachsende Zahl gelieferter Frames (Schreibwasserstand).
    write: u64,
    /// Vom Leser gespiegelter Wasserstand — nur für die Überlaufgrenze.
    read: u64,
    /// Der Erzeuger hat kein Material mehr; der Ring endet, wenn der
    /// Leser `write` erreicht.
    end: bool,
    /// Überzählige, verworfene Frames (Latenz zu groß) — Diagnose.
    dropped: u64,
}

impl VoiceStream {
    /// Ring mit Satzrate `rate` und auf die nächste Zweierpotenz von
    /// `min_cap` gerundeter Kapazität (mind. 16).
    pub fn new(rate: u32, min_cap: usize) -> Self {
        let cap = (min_cap.max(16)).next_power_of_two();
        Self {
            rate,
            cap,
            mask: cap - 1,
            buf: vec![0.0; cap],
            write: 0,
            read: 0,
            end: false,
            dropped: 0,
        }
    }

    /// Satzrate des Stroms (für den Ratio-Abgleich im Mixer).
    #[inline]
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Bereits gelieferte Frames (Schreibwasserstand).
    #[inline]
    pub fn produced(&self) -> u64 {
        self.write
    }

    /// Verworfene überzählige Frames (Diagnose: Erzeuger zu weit voraus).
    #[inline]
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Der Erzeuger hat signalisiert, dass nichts mehr kommt.
    #[inline]
    pub fn ended(&self) -> bool {
        self.end
    }

    /// Mono-Wert am absoluten (fraktionalen) Frame `pos`, linear
    /// interpoliert wie [`crate::sample::Sample::read`]. Unter dem
    /// Lesewasserstand oder über `write` (noch keiner da) gilt Stille —
    /// die Stimme wartet, sie stirbt nicht.
    #[inline]
    pub fn at(&self, pos: f32) -> f32 {
        if pos < 0.0 {
            return 0.0;
        }
        let i = pos as u64; // floor (pos >= 0)
        if i >= self.write {
            return 0.0; // noch kein Chunk hier: Stille
        }
        let a = self.buf[i as usize & self.mask];
        let b = if i + 1 < self.write {
            self.buf[(i + 1) as usize & self.mask]
        } else {
            a // rechter Rand ohne nächsten Frame: keine Interpolation
        };
        a + (b - a) * (pos - i as f32)
    }

    /// Erzeuger-Tür: liefert die Frames, die noch in den Ring passen
    /// (max. `cap` voraus), und zählt Verwürfe. Gibt die angenommene
    /// Zahl zurück.
    pub fn push(&mut self, data: &[f32]) -> usize {
        let free = self.cap.saturating_sub((self.write - self.read) as usize);
        let take = data.len().min(free);
        for &x in &data[..take] {
            self.buf[self.write as usize & self.mask] = x;
            self.write += 1;
        }
        self.dropped += (data.len() - take) as u64;
        take
    }

    /// Der Erzeuger ist fertig: nach dem Abarbeiten von `write` Frames
    /// endet die Stimme.
    pub fn end(&mut self) {
        self.end = true;
    }

    /// Der Mixer spiegelt den Lesefortschritt (nur Überlaufgrenze).
    #[inline]
    pub(crate) fn sync_read(&mut self, pos: f32) {
        self.read = (pos.max(0.0) as u64).min(self.write);
    }

    /// Ende, wenn signalisiert UND der Leser die Schreibkante erreicht.
    #[inline]
    pub(crate) fn drained(&self, pos: f32) -> bool {
        self.end && pos >= self.write as f32
    }
}

/// Was ein Poll der Engine über einen Takt liefert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chunk {
    /// `n` Frames in den Puffer geschrieben (0 = gerade nichts, aber es
    /// kommt noch).
    Data(usize),
    /// Ende — nach diesem Takt kommt nichts mehr.
    Done,
}

/// Der Vertrag einer Stimmen-Engine (Box A/B schulden nur die Schiene,
/// an die sie sich anstöpselt). ADR-0004: Eine Engine, die ein Netz
/// berührt, spricht ausschließlich einen vom Menschen konfigurierten
/// Endpunkt an; der Kern selbst bleibt dependency-frei und ruft keine
/// Engine ohne diesen Vertrag auf.
pub trait VoiceEngine {
    /// Satzrate des gelieferten Mono-PCM.
    fn rate(&self) -> u32;
    /// Füllt bis zu `out` mit den nächsten Mono-Frames.
    fn poll(&mut self, out: &mut [f32]) -> Chunk;
}

/// Die mitgelieferte, rein lokale Referenz-Engine: ein fertiger
/// Mono-Puffer, der in festen Blöcken herausgegeben wird — damit ist
/// die Schiene offline und deterministisch prüfbar, ohne ein Netz zu
/// berühren. Ein Provider (lokal oder Endpunkt) implementiert
/// [`VoiceEngine`] ebenso.
pub struct BufferEngine<'a> {
    data: &'a [f32],
    pos: usize,
    block: usize,
}

impl<'a> BufferEngine<'a> {
    /// Puffer `data` in Blöcken von höchstens `block` Frames ausgeben.
    pub fn new(data: &'a [f32], block: usize) -> Self {
        Self {
            data,
            pos: 0,
            block: block.max(1),
        }
    }
}

impl VoiceEngine for BufferEngine<'_> {
    fn rate(&self) -> u32 {
        // Referenzmaterial fährt mit Mixer-Satzrate (kein Pitch-Shift).
        48000
    }

    fn poll(&mut self, out: &mut [f32]) -> Chunk {
        if self.pos >= self.data.len() {
            return Chunk::Done;
        }
        let n = self.block.min(out.len()).min(self.data.len() - self.pos);
        out[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        Chunk::Data(n)
    }
}

/// Die Referenz-Engine mit Eigentum: ein Provider, der das ganze Material
/// auf einmal liefert (TTS-Antwort, konvertierte Aufnahme), gibt den
/// Besitz hier ab und wird blockweise gelesen — dieselbe Schiene wie
/// [`BufferEngine`], aber mit eigener Satzrate, damit der Mixer den
/// Ratio-Abgleich wie bei jedem Strom fahren kann.
pub struct OwnedEngine {
    data: Vec<f32>,
    pos: usize,
    block: usize,
    rate: u32,
}

impl OwnedEngine {
    /// Material `data` bei Satzrate `rate`, in Blöcken von höchstens
    /// `block` Frames.
    pub fn new(data: Vec<f32>, rate: u32, block: usize) -> Self {
        Self {
            data,
            pos: 0,
            block: block.max(1),
            rate: rate.max(1),
        }
    }
}

impl VoiceEngine for OwnedEngine {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn poll(&mut self, out: &mut [f32]) -> Chunk {
        if self.pos >= self.data.len() {
            return Chunk::Done;
        }
        let n = self.block.min(out.len()).min(self.data.len() - self.pos);
        out[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        Chunk::Data(n)
    }
}

/// Der Läufer über einer Engine: pumpt deren Chunks in einen
/// Mixer-Ringpuffer. Steht unter derselben Sperre wie der Mixer — der
/// Takt (Spiellogik oder ein Worker hinter `device::Device::with_mixer`)
/// ruft [`VoiceFeed::pump`] auf, der Callback tastet den Ring ab.
pub struct VoiceFeed {
    /// Index des Ringpuffers in der Mixer-Tabelle.
    pub stream: usize,
    /// Die Stimme, die den Ring spielt (für Stop/Release des Spiels).
    pub handle: crate::mixer::Handle,
    scratch: Vec<f32>,
}

impl VoiceFeed {
    /// Ring anlegen, Stimme starten und den Läufer darauf setzen.
    pub fn start<E: VoiceEngine + ?Sized>(
        mixer: &mut crate::mixer::Mixer,
        engine: &E,
        cmd: crate::mixer::VoiceCmd,
    ) -> Option<Self> {
        let si = mixer.add_stream(engine.rate(), 4096);
        let handle = mixer.play_stream(si, cmd)?;
        Some(Self {
            stream: si,
            handle,
            scratch: vec![0.0; 512],
        })
    }

    /// Ein Takt: eine Engine-Abfrage in den Ring pumpen. `false`, wenn
    /// die Engine fertig ist UND der Ring abgearbeitet wurde (die Stimme
    /// endet). Ein laufender Ring trotz fertigem Erzeuger bleibt `true`.
    pub fn pump<E: VoiceEngine + ?Sized>(
        &mut self,
        mixer: &mut crate::mixer::Mixer,
        engine: &mut E,
    ) -> bool {
        match engine.poll(&mut self.scratch) {
            Chunk::Data(n) => {
                mixer.push_stream(self.stream, &self.scratch[..n]);
            }
            Chunk::Done => mixer.end_stream(self.stream),
        }
        mixer.stream_active(self.handle)
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_interpoliert_wie_sample_und_haelt_stille_aus() {
        let mut r = VoiceStream::new(48000, 8); // Kapazität 16 (Minimum)
                                                // Rampen-Material 0..8.
        let ramp: Vec<f32> = (0..8).map(|i| i as f32).collect();
        assert_eq!(r.push(&ramp), 8);
        // Exakte Frame-Positionen treffen den Wert.
        assert_eq!(r.at(0.0), 0.0);
        assert_eq!(r.at(3.0), 3.0);
        // Dazwischen linear.
        assert!((r.at(2.5) - 2.5).abs() < 1e-6);
        // Über der Schreibkante: Stille (Warten, nicht Sterben).
        assert_eq!(r.at(8.0), 0.0);
        assert_eq!(r.at(100.0), 0.0);
        assert_eq!(r.at(-1.0), 0.0);
    }

    #[test]
    fn ring_wirft_ueberhang_und_zaehlt_ihn() {
        let mut r = VoiceStream::new(48000, 8); // Kapazität 16 (Minimum)
        let big: Vec<f32> = (0..24).map(|i| i as f32).collect();
        // Leser bei 0 → nur 16 passen, 8 verworfen.
        assert_eq!(r.push(&big), 16);
        assert_eq!(r.dropped(), 8);
        assert_eq!(r.produced(), 16);
    }

    #[test]
    fn ring_endet_nur_wenn_signalisiert_und_abgearbeitet() {
        let mut r = VoiceStream::new(48000, 8);
        r.push(&[1.0; 4]);
        assert!(!r.drained(3.9));
        r.end();
        assert!(!r.drained(3.9), "noch nicht an der Schreibkante");
        assert!(r.drained(4.0), "signalisiert + Kante erreicht");
        assert!(r.drained(9.0), "überschossen zählt als Ende");
    }

    #[test]
    fn puffer_engine_gibt_bloecke_und_sagt_dann_ende() {
        let data: Vec<f32> = (0..10).map(|i| i as f32).collect();
        let mut e = BufferEngine::new(&data, 4);
        assert_eq!(e.rate(), 48000);
        let mut out = [0.0f32; 4];
        assert_eq!(e.poll(&mut out), Chunk::Data(4));
        assert_eq!(out, [0.0, 1.0, 2.0, 3.0]);
        assert_eq!(e.poll(&mut out), Chunk::Data(4));
        assert_eq!(e.poll(&mut out), Chunk::Data(2)); // Rest
        assert_eq!(e.poll(&mut out), Chunk::Done);
    }

    #[test]
    fn eigene_engine_streamt_mit_eigener_satzrate() {
        let data: Vec<f32> = (0..5).map(|i| i as f32).collect();
        let mut e = OwnedEngine::new(data.clone(), 22_050, 2);
        assert_eq!(e.rate(), 22_050);
        let mut out = [0.0f32; 3];
        assert_eq!(e.poll(&mut out), Chunk::Data(2));
        assert_eq!(&out[..2], &[0.0, 1.0]);
        assert_eq!(e.poll(&mut out), Chunk::Data(2));
        assert_eq!(e.poll(&mut out), Chunk::Data(1));
        assert_eq!(e.poll(&mut out), Chunk::Done);
        // Leerer Puffer: ehrliches Ende, kein Block.
        let mut leer = OwnedEngine::new(Vec::new(), 48_000, 4);
        assert_eq!(leer.poll(&mut out), Chunk::Done);
    }
}
