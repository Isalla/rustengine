//! GPU-Pass-Zeitnehmer (M19 Kiste 4): benannte Millisekunden je Pass.
//!
//! Die Box-AC-Uhr (`GpuClock`) misst Szene und Overlay als Ganzes.
//! Dieser Zeitnehmer stampelt jede Stufe der Deferred-Kette einzeln:
//! ein Query-Set mit festen Zwei-er-Schlitzen je Pass, höchstens eine
//! Messrunde unterwegs, der Heimlauf kommt asynchron per `map_async` —
//! die Werte hängen etwa einen Frame nach (Laufzeit-Telemetrie, nie
//! Geschichte, Parität mit dem Profiler-Kern).
//!
//! Einzelpässe bekommen ihre Stempel in den Pass-Deskriptor
//! ([`Runde::stempel`], [`Runde::stempel_rechnen`]); wer mehrere Pässe
//! für eine Stufe baut (die Hi-Z-Level, die Schatten-Kaskaden, die
//! Punktlicht-Würfel) umschließt sie mit Encoder-Stempeln
//! ([`Runde::aufschliessen`], [`Runde::zuschliessen`]) — die Stufe
//! misst als Ganzes, auch wenn ihr Ast in diesem Frame leer läuft.
//!
//! Treiber ohne `TIMESTAMP_QUERY` bekommen eine schweigende Uhr:
//! keine Queries, keine Resolves, Rendering bleibt Bit für Bit
//! gleich — dieselbe Ehrlichkeit wie bei Box AC.

use std::sync::{Arc, Mutex};

/// Obergrenze der Zeitnehmer-Schlitze (je Pass zwei Stempel).
/// Der Frame-Debugger-Rahmen nimmt bis so viele benannte Pässe auf;
/// wer darüber hinaus stampeln will, meldet `None` und malt ungestempelt.
pub const MAX_SCHLITZE: usize = 24;

/// Die Stampfschlitze der Deferred-Kette — Graphknoten-Namen aus
/// `deferred.rs`, Schlitz = Tabellenplatz. Der Bericht eines Frames
/// folgt der GRAPH-AUSFÜHRUNGSREIHENFOLGE, nicht dieser Tabelle;
/// sie ist nur das Stammbuch der Namen.
pub const KETTEN_NAMEN: [&str; 15] = [
    "d-cull",
    "d-gdr",
    "d-msl",
    "d-geometry",
    "d-hiz",
    "d-vis",
    "d-shadow",
    "d-pshadow",
    "d-sdfgi",
    "d-froxel",
    "d-light",
    "d-temporal",
    "d-tonemap",
    "d-easu",
    "d-rcas",
];

/// Eine zweier-Schlitz-Paar-Runde: geliehen für einen Frame.
/// Die Griffe bauen die `timestamp_writes` der Pass-Deskriptoren und
/// die Encoder-Stempel um Mehrfach-Pass-Stufen.
pub struct Runde {
    query_set: wgpu::QuerySet,
    paare: usize,
    namen: Arc<Vec<String>>,
}

impl Runde {
    /// Der Schlitz eines Pass-Namens — `None` außerhalb des Stammbuchs.
    pub fn schlitz(&self, name: &str) -> Option<usize> {
        if name.is_empty() {
            return None;
        }
        self.namen.iter().position(|n| n == name)
    }

    /// Stempel-Punkt für einen Render-Pass; `None` außerhalb der Schlitze.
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

    /// Encoder-Stempel vor einer Mehrfach-Pass-Stufe (Beginnzacke).
    /// Nach ihr darf kein Pass desselben Query-Typs offen sein — die
    /// Stufe wird also zwischen zwei Pässen umschlossen, nie mitten
    /// drin.
    pub fn aufschliessen(&self, enc: &mut wgpu::CommandEncoder, schlitz: usize) {
        if schlitz < self.paare {
            enc.write_timestamp(&self.query_set, 2 * schlitz as u32);
        }
    }

    /// Encoder-Stempel nach einer Mehrfach-Pass-Stufe (Endezacke).
    pub fn zuschliessen(&self, enc: &mut wgpu::CommandEncoder, schlitz: usize) {
        if schlitz < self.paare {
            enc.write_timestamp(&self.query_set, 2 * schlitz as u32 + 1);
        }
    }
}

/// Ein Heimlauf: (Name, Millisekunden) in Ausfuehrungsreihenfolge
/// der Runde.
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
    /// Die Resolve-Befehle sind auf den Frame-Encoder geladen, der
    /// Submit und das `map_async` stehen noch aus ([`PassClock::heimmelden`]).
    geruestet: bool,
    /// Namensfolge der Runde unterwegs — der Bericht folgt ihr, nicht
    /// dem Stammbuch; so zeigt keine Stufe einen Wert, der in diesem
    /// Frame gar nicht gestempelt wurde.
    ordnung: Option<Vec<String>>,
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
            geruestet: false,
            ordnung: None,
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
            geruestet: false,
            ordnung: None,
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
            namen: Arc::new(self.namen.clone()),
        })
    }

    /// Legt Resolve und Staging-Copy AUF DEN ENCODER des Frames, der
    /// auch die Kette malt — kein eigener Submit, kein eigener Befehls-
    /// puffer. Der Aufrufer submitet den Encoder und ruft danach
    /// [`PassClock::heimmelden`]. `ordnung` nennt die Stufen, die in
    /// diesem Frame gestempelt wurden (Ausführungsreihenfolge).
    pub fn einloesen(&mut self, runde: &Runde, enc: &mut wgpu::CommandEncoder, ordnung: &[String]) {
        if !self.enabled || self.unterwegs {
            return;
        }
        let (Some(resolve), Some(staging)) = (self.resolve_buf.as_ref(), self.staging_buf.as_ref())
        else {
            return;
        };
        let byte_len = 8 * runde.paare as u64 * 2;
        enc.resolve_query_set(&runde.query_set, 0..(2 * runde.paare as u32), resolve, 0);
        enc.copy_buffer_to_buffer(resolve, 0, staging, 0, byte_len);
        self.unterwegs = true;
        self.geruestet = true;
        self.ordnung = Some(ordnung.to_vec());
    }

    /// Nach dem Submit des Frames, dessen Encoder [`PassClock::einloesen`]
    /// sah: verspricht das `map_async` — die Klingel ertönt beim
    /// nächsten Poll (der Submit desselben Frames holt ihn meist schon).
    pub fn heimmelden(&mut self) {
        if !self.enabled || !self.geruestet {
            return;
        }
        let Some(staging) = self.staging_buf.as_ref() else {
            return;
        };
        let klingel = self.klingel.clone();
        staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            if r.is_ok() {
                if let Ok(mut k) = klingel.lock() {
                    *k = true;
                }
            }
        });
        self.geruestet = false;
    }

    /// Eigenständiger Heimweg (Testrahmen, Sonderwege): eigener
    /// Encoder, eigener Submit, eigenes `map_async`. Die Kette nutzt
    /// stattdessen [`PassClock::einloesen`] + [`PassClock::heimmelden`]
    /// auf ihrem Frame-Encoder.
    pub fn senden(&mut self, runde: &Runde, device: &wgpu::Device, queue: &wgpu::Queue) {
        if !self.enabled || self.unterwegs {
            return;
        }
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("re-passclock-resolve"),
        });
        let ordnung: Vec<String> = self.namen.clone();
        self.einloesen(runde, &mut enc, &ordnung);
        queue.submit(Some(enc.finish()));
        self.heimmelden();
    }

    /// Holte ein earlierer Submit die Klingel? Liest die Zacken der
    /// Runde unterwegs (in ihrer Ausführungsreihenfolge), gibt das
    /// Staging frei und legt den Bericht als `letzte` ab.
    pub fn heimholen(&mut self) {
        if !self.unterwegs || self.geruestet {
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
            let ordnung = self.ordnung.take().unwrap_or_default();
            for name in &ordnung {
                let Some(i) = self.namen.iter().position(|n| n == name) else {
                    continue;
                };
                if 16 * i + 16 > view.len() {
                    continue;
                }
                let li = |f: usize| -> u64 {
                    let c: [u8; 8] = view[16 * i + 8 * f..16 * i + 8 * f + 8]
                        .try_into()
                        .unwrap_or([0; 8]);
                    u64::from_le_bytes(c)
                };
                bericht.push((name.clone(), ticks_nach_ms(li(0), li(1), self.period_ns)));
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
