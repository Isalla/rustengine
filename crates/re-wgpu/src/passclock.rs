//! GPU-Pass-Zeitnehmer (M19 Kiste 4): benannte Millisekunden je Pass.
//!
//! Die Box-AC-Uhr (`GpuClock`) misst Szene und Overlay als Ganzes.
//! Dieser Zeitnehmer stampelt jeden Pass einzeln: ein Query-Set mit
//! festen Zwei-er-Schlitzen je Pass, höchstens eine Messrunde
//! unterwegs, der Heimlauf kommt asynchron per `map_async` — die
//! Werte hängen etwa einen Frame nach (Laufzeit-Telemetrie, nie
//! Geschichte, Parität mit dem Profiler-Kern).
//!
//! Treiber ohne `TIMESTAMP_QUERY` bekommen eine schweigende Uhr:
//! keine Queries, keine Resolves, Rendering bleibt Bit für Bit
//! gleich — dieselbe Ehrlichkeit wie bei Box AC.

use std::sync::{Arc, Mutex};

/// Obergrenze der Zeitnehmer-Schlitze (je Pass zwei Stempel).
/// Der Frame-Debugger-Rahmen nimmt bis so viele benannte Pässe auf;
/// wer darüber hinaus stampeln will, meldet `None` und malt ungestempelt.
pub const MAX_SCHLITZE: usize = 24;

/// Ein zweier-Schlitz-Paar im Query-Set, geliehen für eine Messrunde.
/// Die Griffe bauen die `timestamp_writes` der Pass-Deskriptoren.
pub struct Runde {
    query_set: wgpu::QuerySet,
    paare: usize,
}

impl Runde {
    /// Stempel-Punkt für einen Render-Pass (Schlitz = Registrierungs-
    /// reihenfolge); `None` außerhalb der Schlitze.
    pub fn stempel(&self, schlitz: usize) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        if schlitz >= self.paare {
            return None;
        }
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: Some(2 * schlitz as u32),
            end_of_pass_write_index: Some(2 * schlitz as u32 + 1),
        })
    }

    /// Bruder von [`Runde::stempel`] für Compute-Pässe.
    pub fn stempel_rechnen(&self, schlitz: usize) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
        if schlitz >= self.paare {
            return None;
        }
        Some(wgpu::ComputePassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: Some(2 * schlitz as u32),
            end_of_pass_write_index: Some(2 * schlitz as u32 + 1),
        })
    }
}

/// Ein Heimlauf: (Name, Millisekunden) in Registrierungsreihenfolge.
pub type Bericht = Vec<(String, f64)>;

/// Der Zeitnehmer. Eine Uhr pro Gerät; der Renderer hebt pro Frame
/// eine Runde, stempelt seine Pässe und schickt sie heim.
pub struct PassClock {
    enabled: bool,
    period_ns: f64,
    namen: Vec<String>,
    query_set: Option<wgpu::QuerySet>,
    /// Nur QUERY_RESOLVE | COPY_SRC — MAP_READ verbietet wgpu-core in
    /// dieser Kombination; die Runde kopiert in ein Staging-Bruderchen.
    resolve_buf: Option<wgpu::Buffer>,
    staging_buf: Option<wgpu::Buffer>,
    /// Heim-Klingel: `true`, sobald das Mapping steht; das Abholen
    /// liest dann die Zacken und gibt das Staging frei.
    klingel: Arc<Mutex<bool>>,
    unterwegs: bool,
    letzte: Option<Bericht>,
}

fn ticks_nach_ms(begin: u64, end: u64, period_ns: f64) -> f64 {
    end.saturating_sub(begin) as f64 * period_ns / 1.0e6
}

impl PassClock {
    /// Baut die Uhr aus den Pass-Namen des Rahmens (Reihenfolge =
    /// Schlitze). Ohne `TIMESTAMP_QUERY` oder ohne/überzählige Namen
    /// bleibt sie stumm: `bereit()` meldet `false`, nichts stempelt.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, namen: &[&str]) -> Self {
        let stumm = Self::stumm(namen, false);
        if namen.is_empty()
            || namen.len() > MAX_SCHLITZE
            || !device.features().contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            return stumm;
        }
        let qcount = 2 * namen.len() as u32;
        let byte_len = 8 * qcount as u64;
        let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("re-passclock"),
            ty: wgpu::QueryType::Timestamp,
            count: qcount,
        });
        let resolve_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("re-passclock-resolve"),
            size: byte_len,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("re-passclock-staging"),
            size: byte_len,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            enabled: true,
            period_ns: f64::from(queue.get_timestamp_period()),
            namen: namen.iter().map(|s| s.to_string()).collect(),
            query_set: Some(query_set),
            resolve_buf: Some(resolve_buf),
            staging_buf: Some(staging_buf),
            klingel: Arc::new(Mutex::new(false)),
            unterwegs: false,
            letzte: None,
        }
    }

    fn stumm(namen: &[&str], enabled: bool) -> Self {
        Self {
            enabled,
            period_ns: 1.0,
            namen: namen.iter().map(|s| s.to_string()).collect(),
            query_set: None,
            resolve_buf: None,
            staging_buf: None,
            klingel: Arc::new(Mutex::new(false)),
            unterwegs: false,
            letzte: None,
        }
    }

    /// Bietet diese Uhr Stempel an (Treiber hat `TIMESTAMP_QUERY`)?
    pub fn bereit(&self) -> bool {
        self.enabled
    }

    /// Zahl der registrierten Schlitze (0 bei stummer Uhr).
    pub fn schlitze(&self) -> usize {
        if self.enabled {
            self.namen.len()
        } else {
            0
        }
    }

    /// Hebt eine Messrunde für den Frame — `None`, wenn die Uhr
    /// schweigt oder noch eine Runde unterwegs ist. Unterwegssein ist
    /// ehrlich: der Frame malt dann ungestempelt weiter (kein Bild-
    /// unterschied, die Telemetrie hängt eben nach).
    pub fn heben(&mut self) -> Option<Runde> {
        if !self.enabled {
            return None;
        }
        self.heimholen();
        if self.unterwegs {
            return None;
        }
        Some(Runde {
            query_set: self.query_set.clone()?,
            paare: self.namen.len(),
        })
    }

    /// Schickt die gerundete Runde heim: Resolve, Copy ins Staging,
    /// `map_async` verprechen — die Klingel ertönt beim nächsten Poll.
    /// Ohne `heben`-Runde oder doppelt geschickt: spurlos verpufft.
    pub fn senden(&mut self, runde: &Runde, device: &wgpu::Device, queue: &wgpu::Queue) {
        if !self.enabled || self.unterwegs {
            return;
        }
        let (Some(resolve), Some(staging)) = (self.resolve_buf.as_ref(), self.staging_buf.as_ref())
        else {
            return;
        };
        let byte_len = 8 * runde.paare as u64 * 2;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("re-passclock-resolve"),
        });
        enc.resolve_query_set(&runde.query_set, 0..(2 * runde.paare as u32), resolve, 0);
        enc.copy_buffer_to_buffer(resolve, 0, staging, 0, byte_len);
        queue.submit(Some(enc.finish()));
        let klingel = self.klingel.clone();
        staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            if r.is_ok() {
                if let Ok(mut k) = klingel.lock() {
                    *k = true;
                }
            }
        });
        self.unterwegs = true;
    }

    /// Der Renderer ruft nach jedem `device.poll` diese Tür: sie fischt
    /// ein heimgekommenes Mapping (bei `Maintain::Wait` im selben Frame,
    /// sonst spätestens beim nächsten Poll) und legt den Bericht ab.
    pub fn heimholen(&mut self) {
        if !self.unterwegs {
            return;
        }
        let geklingelt = self
            .klingel
            .lock()
            .map(|mut k| std::mem::replace(&mut *k, false))
            .unwrap_or(false);
        if !geklingelt {
            return;
        }
        let mut bericht = Bericht::new();
        if let Some(staging) = self.staging_buf.as_ref() {
            let view = staging
                .slice(..)
                .get_mapped_range()
                .expect("Staging ist gemappt (Klingel)");
            let zaehlen = self.namen.len().min(view.len() / 16);
            for i in 0..zaehlen {
                let li = |f: usize| -> u64 {
                    let c: [u8; 8] = view[16 * i + 8 * f..16 * i + 8 * f + 8]
                        .try_into()
                        .unwrap_or([0; 8]);
                    u64::from_le_bytes(c)
                };
                bericht.push((
                    self.namen[i].clone(),
                    ticks_nach_ms(li(0), li(1), self.period_ns),
                ));
            }
            drop(view);
            staging.unmap();
        }
        self.unterwegs = false;
        if !bericht.is_empty() {
            self.letzte = Some(bericht);
        }
    }

    /// Der letzte heimgekommene Bericht (Laufzeit-Telemetrie: er kann
    /// etwa einen Frame nachhängen und fehlt, bis die erste Runde heim ist).
    pub fn letzte(&self) -> Option<&Bericht> {
        self.letzte.as_ref()
    }
}
