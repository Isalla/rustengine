//! Deferred-Pipeline V2 (M5, Box 1 + HDR-Aufsatz + Box 2 + Box 3 +
//! Box 5): MRT-G-Buffer + Compute-Licht-Culling + Lighting-Pass
//! (HDR-Float) + Tone-Mapping + FSR1-Upscale. Der Ablauf kommt aus dem
//! Render-Graphen (`re_render::graph`) — der Executor folgt dem
//! kompilierten Plan, der Code schreibt die Reihenfolge nicht mehr vor.
//!
//! Beweis-Strecke für ADR-0003: der Geometrie-Pass schreibt das Layout
//! `GBufferLayout::deferred_v1()` (Albedo+Metallic, Oktaeder-Normalen+
//! Roughness+Material-ID, Velocity RG16F, Tiefe), der Lighting-Pass
//! liest durch die abstrakte `surface_at`-Schnittstelle (hier: Lambert
//! als erster Beleg). Die CPU-Referenz `pack()/unpack()` aus
//! `re-render::gbuffer` ist dieselbe Mathematik — der Pixel-Diff-Test
//! (`tests/deferred.rs`) vergleicht GPU-Ausgabe gegen sie, und
//! [`WgpuBackend::export_deferred_png`](crate::WgpuBackend::export_deferred_png)
//! liefert das PNG als Sichtbeleg.

use re_core::mesh::Mesh;
use re_render::sdf::{GatherCfg, SdfScene};
use re_render::{
    fit_cascade, AccessKind, Camera, CascadeSetup, ClusterGrid, CompiledGraph, GdrArgsRow,
    GfxError, JitterPattern, Layout, PointShadowFit, RenderGraph, ToneCurve, PS_MAX_SLOTS,
};

// Genaeht aus deferred.wgsl + sdf_common.wgsl (build.rs) — der
// GI-Sammelkern der Live-Stufe ist derselbe Text wie im Parity-Kernel.
const DEFERRED_SHADER: &str = include_str!(concat!(env!("OUT_DIR"), "/deferred_stitched.wgsl"));

use crate::{pod_bytes, pod_vec_bytes, CamUni, Inner, MeshGpu, Vtx};

/// Vertex-Eingang des Sichtpuffers: ein u32-Schluessel je Stelle
/// (Stride 4, Lage 0) — Zug um Zug zu `struct VsKeyIn`.
const VIS_KEY_ATTRS: [wgpu::VertexAttribute; 1] = [wgpu::VertexAttribute {
    format: wgpu::VertexFormat::Uint32,
    offset: 0,
    shader_location: 0,
}];

/// Shader-Marken des austauschbaren Graph-Blocks (dieselben wie im
/// Vorwaertspfad, eigene Kopie: der Deferred-Text ist ein eigenes Modul).
const VIS_GRAPH_VON: &str = "// graph:von\n";
const VIS_GRAPH_BIS: &str = "// graph:bis";

/// Setzt das kompilierte Materialprogramm des Dokuments zwischen die
/// Graph-Marken des Deferred-Texts (M19, Box 2) — dieselbe Naht wie
/// `crate::graph_quelle` im Vorwaertspfad, nur am anderen Modul: der
/// Generator aus re-editor liefert struct und Funktion als ein Stueck,
/// cs_vis ruehrt ansonsten Bit fuer Bit dasselbe Material.
pub(crate) fn deferred_graph_quelle(text: &str) -> String {
    let von = DEFERRED_SHADER
        .find(VIS_GRAPH_VON)
        .expect("Shader-Marke graph:von");
    let bis = DEFERRED_SHADER
        .find(VIS_GRAPH_BIS)
        .expect("Shader-Marke graph:bis");
    let mut out = String::with_capacity(DEFERRED_SHADER.len() + text.len() + 2);
    out.push_str(&DEFERRED_SHADER[..von + VIS_GRAPH_VON.len()]);
    out.push('\n');
    out.push_str(text);
    if !text.ends_with('\n') {
        out.push('\n');
    }
    out.push('\n');
    out.push_str(&DEFERRED_SHADER[bis..]);
    out
}

/// Stempel des Sichtpuffer-Shader Texts — der Vergleichswert des
/// Backend-Neubaus: ohne Bindung der neutrale Text, mit Bindung das
/// Kompilat in der Naht.
pub(crate) fn deferred_graph_hash(text: Option<&str>) -> u64 {
    match text {
        Some(t) => crate::fnv64(&deferred_graph_quelle(t)),
        None => crate::fnv64(DEFERRED_SHADER),
    }
}

/// Geometrie-Zeichnung des Sichtpuffer-Pfads: ein u32-Schluessel je
/// Stelle als Vertex-Eingang, Depth-Test Less auf Depth32Float, ein
/// R32Uint-Ziel fuer das Sicht-Wort. Aus demselben Text gebaut wie
/// `cs_vis` — nach Graph-Bindung aus dem Kompilat.
fn make_pipe_geometry_vis(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    m: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("d-geometry-vis"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: m,
            entry_point: Some("vs_geometry_vis"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 4,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &VIS_KEY_ATTRS,
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: m,
            entry_point: Some("fs_geometry_vis"),
            compilation_options: Default::default(),
            targets: &[
                Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::R32Uint,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                }),
                Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rg16Float,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                }),
            ],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Materialisierungs-Kern als Pipeline — derselbe Shader-Text wie die
/// Geometrie-Zeichnung, damit ein Graph-Kompilat beide trifft.
fn make_csm_vis(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    m: &wgpu::ShaderModule,
) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("d-vis"),
        layout: Some(layout),
        module: m,
        entry_point: Some("cs_vis"),
        compilation_options: Default::default(),
        cache: None,
    })
}

/// IEEE-754-Half (16 Bit) → f32-Bits. Bewusst von Hand statt `f16` —
/// das ist im aktuellen Toolchain noch instabil, und der Readback-Pfad
/// muss auf jeder Rust-Version bauen, auf der die Engine laeuft.
pub(crate) fn half_to_f32_bits(h: u16) -> u32 {
    let sign = ((h >> 15) & 1) as u32;
    let exp = ((h >> 10) & 0x1F) as u32;
    let man = (h & 0x3FF) as u32;
    match (exp, man) {
        (0, 0) => sign << 31,
        (0, _) => {
            // Subnormal: Mantisse normalisieren (fuehrende 1 herausschieben).
            let mut e = 127 - 15 - 10;
            let mut m = man;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            (sign << 31) | (e << 23) | ((m & 0x3FF) << 13)
        }
        (31, _) => (sign << 31) | (0xFF << 23) | (man << 13), // Inf/NaN
        _ => (sign << 31) | ((exp + 112) << 23) | (man << 13),
    }
}

/// Uniform des Geometrie-Passes: Layout bewusst 16-Byte-orientiert wie
/// in WGSL (vec3-align=16-Falle, siehe BatchUni im Forward-Pfad).
#[repr(C)]
#[derive(Clone, Copy)]
struct DeferredBatchUni {
    world: [[f32; 4]; 4],
    /// rgb = Albedo (linear), a = Metallic.
    albedo: [f32; 4],
    /// x = Roughness, y = Material-ID/255.
    params: [f32; 4],
}

/// Ein Geometrie-Beitrag zum G-Buffer: Mesh + Weltmatrix + Oberfläche.
/// Die Felder sind bewusst keine `re_core::Material`-Felder — der
/// Deferred-Pfad speist die G-Buffer-Kanäle direkt, damit die
/// Pixel-Diff-Referenz exakt dieselben Werte sieht.
pub struct DeferredBatch<'a> {
    pub mesh: &'a Mesh,
    pub world: glam::Mat4,
    pub albedo: [f32; 3],
    pub metallic: f32,
    pub roughness: f32,
    pub material_id: u8,
    /// Bone-Space-Matrizen (Animation Box-C-Folge): `Some` häutet das
    /// Mesh im Geometrie- *und* in beiden Schatten-Pässen — derselbe
    /// Vertexshader, dieselbe Haut-Mathematik wie im Vorwärtspfad
    /// (`re_world::pose::blend_bone` Zug um Zug). `None` = Bind-Pose,
    /// Bild bitgleich zum Stand vor der Häutung. Im Getrieben-Modus
    /// (GDR) gibt es noch keine Bone-Slots: Haut-Batches erzwingen
    /// darum den klassischen Zeichenzweig.
    pub bones: Option<&'a [glam::Mat4]>,
}

/// Wie viele Mesh-Schubladen ein Getrieben-Frame haben darf — die Liste
/// der Listenanfaenge lebt im Culling-Uniform mit fester Laenge
/// (WGSL-Seite `GdrCmd::bases`).
pub const GDR_MAX_MESHES: usize = 16;

/// Eine Instanz des GPU-getriebenen Pfads (M5, Box 3). Welt-Matrix und
/// Material entsprechen dem klassischen `DeferredBatch` (albedo.a =
/// Metallic, params.x = Roughness, params.y = Material-ID/255) —
/// identische Bytes, damit beide Pfade dieselben Pixel malen. `mesh`
/// indexiert in `GdrFrame::meshes`.
#[derive(Clone, Copy, Debug)]
pub struct GdrInstance {
    pub world: glam::Mat4,
    pub albedo: [f32; 4],
    pub params: [f32; 4],
    pub mesh: usize,
}

/// Ein Frame des Getrieben-Pfads: die Mesh-Menge (alle muessen
/// indiziert sein — Indirect-Draw zeichet indexed) und ihre Instanzen.
/// Sichtbar-Test und Indirect-Argumente rechnet die GPU
/// (`cs_gdr` + Multi-Draw); der Okklusions-Margin `hiz_epsilon` ist
/// ueblicherweise negativ (Selbst-Okklusion gegen die Pyramide des
/// Vorschaubilds aushebeln), 0.0 ist die scharfe Kante.
///
/// Mit `meshlets` (M19, Box 1) rutscht die Schubladengroesse eine
/// Feinstufe tiefer: die Drawer-Schicht entscheidet je Meshlet
/// (`cs_msl`), gezeichnet wird aus Meshlet-Argumenten. Dafuer muss die
/// Kette mit Meshlet-Konfiguration gebaut sein (`Deferred::new` mit
/// `msl`); die Konfigurationen `gdr` und `msl` schliessen sich aus.
pub struct GdrFrame<'a> {
    pub meshes: &'a [&'a Mesh],
    pub instances: &'a [GdrInstance],
    pub hiz_epsilon: f32,
    /// Meshlet-Geometrie zu `meshes` (Pools, Bereiche, Kugeln) —
    /// `Some` stellt den Meshlet-Pfad ein (Desktop-Stufe des M16-
    /// Baukastens), `None` haelt den Maschen-Pfad.
    pub meshlets: Option<&'a re_render::meshlet::MeshletGeometry>,
    /// Sichtpuffer-Betrieb (M19, Box 2): die Geometrie-Zeichnung
    /// schreibt nur Sicht-Wort plus Tiefe, `d-vis` materialisiert
    /// danach den G-Buffer. Bestellbar nur zusammen mit `meshlets`.
    pub visibility: bool,
    /// Material-Platte je Instanz (Zug um Zug zu
    /// `re_render::sichtpuffer::VisMaterial`); `None` spiegelt das
    /// Inline-Material der Tabelle — Kanal-Paritaet zum Maschen-Pfad.
    pub vis_materials: Option<&'a [re_render::sichtpuffer::VisMaterial]>,
    /// Bindless-artige Palette (gleich grosse RGBA8-Ebenen); `None`
    /// laesst alle Records auf Konstanten.
    pub vis_palette: Option<&'a re_render::sichtpuffer::TextureArray>,
    /// Byte-Budget des Seiten-Palasts (M19, Kiste 5); `None` =
    /// Vollvorrat — alle Seiten der Grundebene synchron resident,
    /// Zug um Zug zum alten Weg.
    pub vis_budget: Option<u64>,
}

impl<'a> GdrFrame<'a> {
    pub fn new(meshes: &'a [&'a Mesh], instances: &'a [GdrInstance]) -> Self {
        Self {
            meshes,
            instances,
            hiz_epsilon: -0.01,
            meshlets: None,
            visibility: false,
            vis_materials: None,
            vis_palette: None,
            vis_budget: None,
        }
    }

    /// Bestellung des Meshlet-Pfads fuer diesen Frame.
    pub fn with_meshlets(mut self, geo: &'a re_render::meshlet::MeshletGeometry) -> Self {
        self.meshlets = Some(geo);
        self
    }

    /// Bestellung des Sichtpuffer-Betriebs (benoetigt `with_meshlets`).
    pub fn with_vis(mut self) -> Self {
        self.visibility = true;
        self
    }

    /// Material-Platte je Instanz fuer den Materialisierungs-Schritt.
    pub fn with_vis_materials(mut self, mats: &'a [re_render::sichtpuffer::VisMaterial]) -> Self {
        self.vis_materials = Some(mats);
        self
    }

    /// Palette fuer die bindless-artige Material-Suche.
    pub fn with_vis_palette(mut self, pal: &'a re_render::sichtpuffer::TextureArray) -> Self {
        self.vis_palette = Some(pal);
        self
    }

    /// Byte-Budget des Seiten-Palasts (M19, Kiste 5): der Kachelstrom
    /// haelt hochstens so viele Bytes Texurseiten resident; Bedarf
    /// wandert rahmenweise ein und wird bei Druck verdraengt. Ohne
    /// Bestellung gilt der Vollvorrat — alles synchron, wie eh und je.
    pub fn with_vis_budget(mut self, bytes: u64) -> Self {
        self.vis_budget = Some(bytes);
        self
    }
}

/// HDR-Einstellungen der Deferred-Kette (M5-HDR-Aufsatz). Der
/// Lighting-Pass schreibt ein Float-Target (Werte > 1 ueberleben),
/// der Tone-Mapping-Pass staucht mit derselben Kurve wie die
/// CPU-Referenz `re_render::hdr`.
#[derive(Clone, Copy, Debug)]
pub struct DeferredHdr {
    /// Belichtungs-Multiplikator (siehe `hdr::exposure_from_ev100`).
    pub exposure: f32,
    /// Intensitaet der Umgebungslicht-Formel — > 1 erzeugt echtes HDR.
    pub light_intensity: f32,
    /// Tone-Mapping-Kurve. AgX ist in WGSL noch nicht gespiegelt und
    /// wird mit einem Fehler abgewiesen (ehrlich statt ACES-Fallback).
    pub curve: ToneCurve,
}

impl Default for DeferredHdr {
    fn default() -> Self {
        Self {
            exposure: 1.0,
            light_intensity: 1.0,
            curve: ToneCurve::default(),
        }
    }
}

/// WGSL-Seite des Post-Uniforms (Reihenfolge = `struct Post` im Shader).
#[repr(C)]
#[derive(Clone, Copy)]
struct PostUni {
    exposure: f32,
    light_intensity: f32,
    /// 0 = Reinhard, 1 = ReinhardExtended, 2 = ACES — identisch zur
    /// Kurvenauswahl im Shader.
    curve: f32,
    white: f32,
}

impl DeferredHdr {
    fn to_uni(self) -> Result<PostUni, GfxError> {
        let (curve, white) = match self.curve {
            ToneCurve::Reinhard => (0.0, 0.0),
            ToneCurve::ReinhardExtended { white } => (1.0, white),
            ToneCurve::Aces => (2.0, 0.0),
            ToneCurve::Agx => {
                return Err(GfxError::Device(
                    "AgX-Kurve in WGSL noch nicht gespiegelt (CPU-Referenz existiert)".into(),
                ))
            }
        };
        Ok(PostUni {
            exposure: self.exposure,
            light_intensity: self.light_intensity,
            curve,
            white,
        })
    }
}

/// Ein Punktlicht der geclusterten Beleuchtung (M5, Box 2). Position in
/// Weltkoordinaten; `range` ist die Reichweite der Culling-Kugel und
/// zugleich die Grenze des Distanz-Falloffs (quadratisch, hart bei
/// `range`). Farbe linear, Intensitaet multipliziert — Werte ueber 1
/// sind ausdruecklich erlaubt (HDR).
#[derive(Clone, Copy, Debug, Default)]
pub struct DeferredLight {
    pub position: [f32; 3],
    pub range: f32,
    pub color: [f32; 3],
    pub intensity: f32,
    /// Wirft dieses Licht einen Punktlicht-Schatten (Shadow 2.0
    /// clustered)? Die Slot-Vergabe erfolgt Frame-fuer-Frame in
    /// Lichtreihenfolge durch `DeferredPointShadow::lights_max`.
    pub cast_shadow: bool,
}

/// Kachelgroesse in Pixeln, Tiefenscheiben und Cluster-Kapazitaet —
/// dieselben Werte wie in `deferred.wgsl` (CLUSTER_CAP) und im Test.
pub const CLUSTER_TILE: u32 = 16;
pub const CLUSTER_SLICES: u32 = 4;
pub const CLUSTER_CAP: u32 = 8;

/// Die GI-Stufe der Deferred-Kette (M6, Box 2, Live): der Compute-Pass
/// `d-sdfgi` sammelt pro Texel eines Rasters mit 1/`scale` der
/// internen Auflösung ein Streuungs-Ergebnis aus der analytischen
/// SDF-Szene und `d-light` mischt es bilinear als diffuses
/// Zusatzlicht ein. `scene`/`cfg` sind die Kern-Typen — dieselben,
/// gegen die das Parity-Tor (tests/sdf.rs) den WGSL-Spiegel beweist;
/// der marchende Code im Frame ist byte-identisch (build.rs-Naht).
///
/// Abweichungen vom Punkt-Kernel (bewusst, dokumentiert):
/// * kein Selbsttreffer-Index pro Pixel — der Ursprung wird um
///   `origin_offset` entlang der Normalen von der Flaeche abgesetzt;
/// * die Einfallstrahlung wird diffus weitergereicht als
///   `albedo · (1 − metallic) · strength · mittlere Einfallstrahlung`
///   (strength 1/π ≈ 0,3183 entspricht der Lambert-Normierung).
#[derive(Clone, Copy, Debug)]
pub struct DeferredSdfGi<'a> {
    /// Die Distanzszene (Primitive werden pro Frame gepackt und
    /// hochgeladen — Positionsänderung ist ausdruecklich erlaubt).
    pub scene: &'a SdfScene,
    /// Sammel-Parameter aus dem Kern: Suchkonditionen, Richtungen,
    /// Ambient für Fehlschläge.
    pub cfg: &'a GatherCfg,
    /// Raster-Nenner: GI-Texel je internen Pixel (2 = halbe Auflösung).
    pub scale: u32,
    /// Ursprungssprung von der Flaeche entlang der Normalen.
    pub origin_offset: f32,
    /// Staerke des eingemischten Terms.
    pub strength: f32,
}

/// Bestellung des Hardware-RT-Zweigs (M6, hw-RT-Auftrag, Phase 2): das
/// Strahlungs-Raster, das der native Zweig (`re_native::rt`) per
/// Ray-Query gesammelt hat, als Reinkopie in die Deferred-Kette. Die
/// Kette selbst bleibt frei von Vulkan: sie sieht nur RGBA32F-Werte.
///
/// Ehrlichkeit wie bei den Vendor-Upscalern: ohne diese Bestellung
/// sammelt `d-sdfgi` unveraendert selbst (Bit für Bit wie zuvor); mit
/// Bestellung uebernimmt der Upload das Raster und der Compute-Pass
/// bleibt ohne Store (`rt_on`). Die Stufe reitet auf der bestellten
/// `d-sdfgi`-Geometrie (gleiches Rastermaß) — die Szene des
/// Hardware-Zweigs lebt in dessen eigenen Beschleunigungsstrukturen.
#[derive(Clone, Copy)]
pub struct DeferredRtGi<'a> {
    /// RGBA32F-Werte des Rasters (Zeile 0 oben, 4 Kanal je Texel).
    pub rgba: &'a [f32],
    pub gw: u32,
    pub gh: u32,
}

/// WGSL-Seite von `struct GiParams` (Reihenfolge = Shader): words
/// 0..3 Raster, 4..7 Suche, 8..11 Richtungen/Vollmaße/Schalter,
/// 12..14 Ambient (16-Ausrichtung), 15 Staerke, 16 Ursprungssprung.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct GiUniPod {
    n_prims: u32,
    gw: u32,
    gh: u32,
    scale: u32,
    eps_hit: f32,
    eps_step: f32,
    tmax: f32,
    max_steps: u32,
    n_dirs: u32,
    full_w: u32,
    full_h: u32,
    enabled: f32,
    ambient: [f32; 3],
    strength: f32,
    origin_offset: f32,
    /// d-rthw-Schalter (Wort 17): 1 = das Strahlungs-Raster kommt als
    /// Upload vom Hardware-Zweig, `cs_sdfgi` bleibt ohne Store.
    rt_on: f32,
    // Auffuellen auf 80: das vec3 zwingt der WGSL-Struktur Ende-
    // Ausrichtung 16 auf — das Rust-Polster muss dieselbe Groesse
    // erzeugen, sonst ist das Uniform-Binding zu kurz.
    _pad0: [f32; 2],
}

// Spiegel-Pflicht: 80 Bytes, Ambient bei Wort 12, Staerke bei Wort 15,
// rt_on bei Wort 17.
const _: () = assert!(std::mem::size_of::<GiUniPod>() == 80);
const _: () = assert!(std::mem::offset_of!(GiUniPod, ambient) == 48);
const _: () = assert!(std::mem::offset_of!(GiUniPod, strength) == 60);
const _: () = assert!(std::mem::offset_of!(GiUniPod, rt_on) == 68);
const _: () = assert!(std::mem::offset_of!(GiUniPod, origin_offset) == 64);

/// Bestellung des Foxel-Nebels (M6, Box 3): Nebelfeld, Welt-Punktlichter
/// fuer die Injektion und die Raster-Achsen. Der Compute-Pass `d-froxel`
/// fuellt das Raster pro Frame, `d-light` marschiert hindurch — die
/// Mathematik ist die Zug-fuer-Zug-Spiegelung des CPU-Kerns
/// `re_render::froxel` (Tap-fuer-Tap-Tor in tests/froxel.rs).
///
/// Die Lichter sind die NEBEL-Lichter (Welt-Position, gleiche
/// Abklingformel `t = 1 − d/r, att = t²` wie die geclusterten
/// Ketten-Lichter, aber weltraumfest — die Ketten-Liste lebt im
/// View-Raum und darf hier nicht wiederverwertet werden).
#[derive(Clone, Copy, Debug)]
pub struct DeferredFroxel<'a> {
    /// Das Nebelfeld (Dichte, Falloff, Albedo, Ambient, Sonne, Phase).
    pub fog: &'a re_render::froxel::FogField,
    /// Punktlichter der Injektion (Welt-Position, Reichweite, Farbe,
    /// Intensitaet) — identisch zum Input des CPU-Kerns.
    pub lights: &'a [re_render::froxel::FogLight],
    /// Kegel-Produzenten der Injektion (Lichtschaechte) — identisch zum
    /// Input von `inject_with_spots` des CPU-Kerns.
    pub spots: &'a [re_render::froxel::FogSpot],
    /// Wolken-Produzent (globale Hülle) — identisch zum Input von
    /// `inject_with_clouds` des CPU-Kerns; `None` laesst den
    /// Wolkenzweig ruhen.
    pub cloud: Option<&'a re_render::clouds::CloudLayer>,
    /// Wolkenwind (Wolkenkasten, zweiter Schlag): bei `Some` liest der
    /// Wolkenzweig die Dichte verformt — identisch zum Wind-Input von
    /// `inject_with_cloud_wind` des CPU-Kerns; wirkt nur zusammen mit
    /// `cloud`.
    pub wind: Option<&'a re_render::wolkenform::Wolkenwind>,
    /// Temporaler Accumulator: frische Zellen mischen sich mit Gewicht
    /// `alpha` in das Raster des Vorframes (`FroxelGrid::accumulate`).
    pub temporal: bool,
    /// Mischungsgewicht der neuen Injektion (0..1, wird geklemmt).
    pub alpha: f32,
    /// Raster-Achsen (X, Y, Z-Schichten); Z bestimmt die Marsch-Schritte.
    pub grid: [u32; 3],
}

/// WGSL-Seite von `struct FogUni` (Reihenfolge = Shader, alles
/// Skalarfelder — keine vec3-Ausrichtungsüberraschung).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FogUniPod {
    enabled: f32,
    fx: u32,
    fy: u32,
    fz: u32,
    near: f32,
    far: f32,
    plane_y: f32,
    base_density: f32,
    falloff: f32,
    extinction: f32,
    phase_g: f32,
    sun_intensity: f32,
    albedo: [f32; 4],
    ambient: [f32; 4],
    light_count: u32,
    fog_start: f32,
    fog_end: f32,
    /// Anzahl der Kegel-Produzenten (Lichtschaechte) im Spot-Storage.
    spot_count: u32,
    /// Mischung des temporalen Accumulators in die Vergangenheit (0..1).
    acc_alpha: f32,
    /// 1 = temporaler Accumulator an, 0 = hart schreiben.
    acc_on: f32,
    /// 1 = keine gueltige Vergangenheit — hart uebernehmen.
    acc_reset: f32,
    pad27: f32,
    /// 1 = Wolken-Produzent an, 0 = Wolkenzweig ruht.
    cloud_on: f32,
    cloud_base: f32,
    cloud_top: f32,
    cloud_band: f32,
    cloud_cover: f32,
    cloud_dens: f32,
    cloud_scale: f32,
    cloud_g: f32,
    cloud_ms: f32,
    pad37: f32,
    pad38: f32,
    pad39: f32,
    cloud_albedo: [f32; 4],
    cloud_seed: u32,
    /// 1 = der Wolkenzweig liest die Wind-Verformung (nur mit Wolke).
    wind_on: f32,
    wind_x: f32,
    wind_z: f32,
    /// Weltzeit (s) — vorgefaerbt (f64 → f32) wie im Wolkenform-Spiegel.
    wind_zeit: f32,
    wind_zieh: f32,
    wind_streck: f32,
    wind_risse: f32,
    /// 1 = Wirbelkern setzt ein.
    wirbel_on: u32,
    kernx: f32,
    kernz: f32,
    staerke: f32,
    radius: f32,
    auge_l: f32,
    trichter_l: f32,
    pad59: f32,
}

// Spiegel-Pflicht: 60 Woerter = 240 Bytes, Albedo bei Wort 12,
// Ambient bei Wort 16, Zaehler bei Wort 20, Accumulator bei Wort 24,
// Wolke bei Wort 28, Wolken-Albedo bei Wort 40, Wind bei Wort 45.
const _: () = assert!(std::mem::size_of::<FogUniPod>() == 240);
const _: () = assert!(std::mem::offset_of!(FogUniPod, cloud_albedo) == 160);
const _: () = assert!(std::mem::offset_of!(FogUniPod, albedo) == 48);
const _: () = assert!(std::mem::offset_of!(FogUniPod, ambient) == 64);
const _: () = assert!(std::mem::offset_of!(FogUniPod, light_count) == 80);
const _: () = assert!(std::mem::offset_of!(FogUniPod, acc_alpha) == 96);
const _: () = assert!(std::mem::offset_of!(FogUniPod, wind_on) == 180);
const _: () = assert!(std::mem::offset_of!(FogUniPod, wirbel_on) == 208);

/// WGSL-Seite von `struct FogLightGpu` — Welt-Position + Reichweite,
/// Farbe + Intensitaet (32 Bytes, zwei vec4).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FogLightPod {
    pos_range: [f32; 4],
    color_intensity: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<FogLightPod>() == 32);

/// WGSL-Seite von `struct FogSpotGpu` — Kegel-Produzent eines
/// Lichtschachts: Position + Reichweite, Achse + Innenrand-Cosinus,
/// Farbe + Intensitaet, Außenrand-Cosinus (64 Bytes, vier vec4).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FogSpotPod {
    pos_range: [f32; 4],
    dir_inner: [f32; 4],
    color_intensity: [f32; 4],
    outer_pad: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<FogSpotPod>() == 64);

/// WGSL-Seite von `struct ClusterInfo` (Reihenfolge = Shader).
#[repr(C)]
#[derive(Clone, Copy)]
struct ClusterUni {
    tiles_x: u32,
    tiles_y: u32,
    slices: u32,
    light_count: u32,
    near: f32,
    far: f32,
    proj_a: f32,
    proj_b: f32,
    width: u32,
    height: u32,
    tile_size: u32,
    n_bounds: u32,
    /// Scheibengrenzen, 4 pro vec4 (Uniform-Stride-Regel im Shader):
    /// bound i = bounds[i/4][i%4], belegt bis n_bounds <= 12.
    bounds: [[f32; 4]; 3],
}

/// WGSL-Seite von `struct LightGpu`: Position im View-Raum (die
/// CPU rechnet sie um — dieselbe Transformation wie im Culling).
/// `shadow` = [Slot+1, Welt-x, Welt-y, Welt-z]; Slot 0 (Rohwert 0.0)
/// bedeutet „unbeschattet“ — die Welt-Position braucht der Shader fuer
/// die Gesichtswahl, weil die Atlas-Matrizen weltfest hochgeladen sind.
#[repr(C)]
#[derive(Clone, Copy)]
struct LightGpu {
    pos_range: [f32; 4],
    color_intensity: [f32; 4],
    shadow: [f32; 4],
}

/// Upscale-Stufe hinter dem Tone-Mapping (M5, Box 3 / schwache Stufe):
/// intern mit 1/`scale` rendern, dann FSR1 (EASU + RCAS) aufs Display.
/// `scale` ist ganzzahlig (2 = halbe interne Auflösung), wie es die
/// Herunterskalierungs-Regel vorsieht.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeferredUpscale {
    /// Ganzzahliger Skala-Faktor interner Render-Pixel pro Display-Pixel.
    pub scale: u32,
    /// RCAS-Schärfe in AMD-Blenden (0 = schärfste, 2 = typisch weich).
    pub sharpness_stops: f32,
}

/// Kaskadierte Schatten (M5, Shadow 2.0): der `d-shadow`-Pass rendert
/// die Geometrie tiefenbezogen in eine Depth-Array-Map je Kaskade,
/// der Lighting-Pass vergleicht mit PCF — dieselbe Mathematik wie der
/// CPU-Kern `re_render::shadow` (Kaskaden-Aufteilung, Sphere-Fit mit
/// Texel-Snapping, Neigungs-Bias, 3x3-Box).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeferredShadow {
    /// Edge-Laenge der Shadow-Map in Texel (je Kaskade, quadratisch).
    pub map_size: u32,
    /// Anzahl Kaskaden (1..=4, die Grenze klemmt der CPU-Kern).
    pub cascades: usize,
    /// Log↔Uniform-Mischung der Kaskaden-Grenzen, 0..=1.
    pub lambda: f32,
    /// Reichweite der Schatten in Welt-Einheiten — die Kamera-Ferngrenze
    /// (4000) ist dafuer viel zu gross; der Kern klemmt sie an die
    /// Kamera-Spanne.
    pub range: f32,
    /// konstanter Tiefen-Bias (Map-Einheiten 0..1).
    pub bias_constant: f32,
    /// Neigungsanteil des Bias — streifende Flaechen brauchen mehr.
    pub bias_slope: f32,
}

impl Default for DeferredShadow {
    fn default() -> Self {
        Self {
            map_size: 1024,
            cascades: 4,
            lambda: 0.5,
            range: 60.0,
            bias_constant: 0.0015,
            bias_slope: 0.006,
        }
    }
}

/// Punktlicht-Schatten (M5, Shadow 2.0 clustered): der `d-pshadow`-
/// Pass rendert die Werfer-Meshes je schattendem Punktlicht in sechs
/// Gesichter einer Depth-Array-Map (Schicht = Slot · 6 + Gesicht),
/// der Lighting-Pass multipliziert die Cluster-Beitraege mit PCF —
/// dieselbe Mathematik wie der CPU-Kern `re_render::pointshadow`
/// (Gesichtswahl, 90°-Perspektive, Neigungs-Bias, 3x3-Box).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeferredPointShadow {
    /// Edge-Laenge eines Gesichts in Texel (quadratisch, >= 16).
    pub face_size: u32,
    /// Wie viele Lichter mit `cast_shadow` bekommen einen Atlas-Slot
    /// (1..=4, in Lichtreihenfolge — CPU-seitige Vergabe, deterministisch).
    pub lights_max: usize,
    /// Nahegrenze aller Gesichter; die Ferne ist je Licht dessen
    /// `range` (jenseits der Reichweite attenuiert der Falloff ohnehin).
    pub near: f32,
    /// konstanter Tiefen-Bias (Map-Einheiten 0..1).
    pub bias_constant: f32,
    /// Neigungsanteil des Bias — streifende Flaechen brauchen mehr.
    pub bias_slope: f32,
}

impl Default for DeferredPointShadow {
    fn default() -> Self {
        Self {
            face_size: 256,
            lights_max: 4,
            near: 0.25,
            bias_constant: 0.004,
            bias_slope: 0.01,
        }
    }
}

/// WGSL-Seite von `struct PointShadowUni` — Zahl der belegten Slots
/// (0 deaktiviert den Term im Shader) und die beiden Bias-Parameter.
#[repr(C)]
#[derive(Clone, Copy)]
struct PointShadowUni {
    params: [f32; 4],
}

/// Temporaler Upscaler (M5, Desktop-Stufe): der `d-temporal`-Pass
/// akkumuliert jitterte interne HDR-Frames in Display-Auflösung —
/// FSR2-art, gespiegelt am CPU-Kern `re_render::tupscale` (Box-Clamp in
/// YCoCg, Phasenkorrektur des aktuellen Taps + Velocity-Reprojektion,
/// exponentielle Mischung). Ersetzt das EASU der raum-stationären
/// FSR1-Kette — die RCAS-Schaerfe teilt sich der Pfad mit ihr —, nicht
/// das Tone-Mapping: das Lighting endet intern, die Kette ist
/// d-light → d-temporal → d-tonemap (display) → d-rcas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeferredTemporal {
    /// Ganzzahliger Skala-Faktor (2 = halbe interne Auflösung, wie bei
    /// `DeferredUpscale` — die Display-Kante bleibt die innere).
    pub scale: u32,
    /// Anteil des aktuellen Frames bei gültiger History (Kern-Default 0.1).
    pub blend: f32,
    /// Standardabweichungs-Vielfaches der YCoCg-Varianzbox (Kern-Default 1.25).
    pub box_k: f32,
    /// Box-Dehnung zur History, Jimenez-Trick (Kern-Default 0.6).
    pub box_extend: f32,
    /// Jitter-Zyklus in Frames (Halton-Muster aus `re_render::jitter`).
    pub jitter_frames: u32,
    /// RCAS-Schaerfe hinter der Akkumulation in AMD-Blenden
    /// (0 = schärfste, 2 = typisch weich — wie bei `DeferredUpscale`).
    pub sharpness_stops: f32,
}

impl Default for DeferredTemporal {
    fn default() -> Self {
        Self {
            scale: 2,
            blend: 0.1,
            box_k: 1.25,
            box_extend: 0.6,
            jitter_frames: 16,
            sharpness_stops: 2.0,
        }
    }
}

/// WGSL-Seite von `struct TemporalUni` — Skala und Gültigkeit,
/// Filter-Gewichte und die absolute Jitter-Phase des Frames in
/// internen Pixeln (y-NDC-Sicht; der Shader kippt sie gegen das
/// Framebuffer-Raster).
#[repr(C)]
#[derive(Clone, Copy)]
struct TemporalUni {
    dims: [f32; 4],
    filt: [f32; 4],
    jp: [f32; 4],
}

/// WGSL-Seite von `struct GdrCmd` — Culling-Kamera, Zielgroesse,
/// Okklusions-Marge und Zahlen; die Listenanfaenge je Schublade liegen
/// im separaten Storage-Puffer (Uniform-Arrays verlagen 16-Byte-Takt).
#[repr(C)]
#[derive(Clone, Copy)]
struct GdrCmdUni {
    view_proj: [[f32; 4]; 4],
    size: [f32; 2],
    hiz_eps: f32,
    n_instances: u32,
    n_mesh: u32,
    hiz_max_mip: u32,
    _pa: [u32; 2],
}

/// WGSL-Seite von `struct GdrInst` — eine Zeile der Instanz-Tabelle
/// (144 Byte, 16-justiert).
#[repr(C)]
#[derive(Clone, Copy)]
struct GdrInstPod {
    world: [[f32; 4]; 4],
    aabb_c: [f32; 4],
    aabb_h: [f32; 4],
    albedo: [f32; 4],
    params: [f32; 4],
    mesh: u32,
    _p: [u32; 3],
}

/// WGSL-Seite von `struct GdrArgW` — 20 Byte je Mesh, exakt das
/// `wgpu::util::DrawIndexedIndirectArgs`-Layout (dichte Records liest
/// die API beim Multi-Draw).
#[repr(C)]
#[derive(Clone, Copy)]
struct GdrArgPod {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

/// WGSL-Seite von `struct MslCmd` — wie [`GdrCmdUni`], fuehrt statt
/// `n_mesh` die Zahl der Meshlets (112 Byte).
#[repr(C)]
#[derive(Clone, Copy)]
struct MslCmdUni {
    view_proj: [[f32; 4]; 4],
    size: [f32; 2],
    hiz_eps: f32,
    n_instances: u32,
    n_msl: u32,
    hiz_max_mip: u32,
    _pa: [u32; 2],
}

/// WGSL-Seite von `struct MslDesc` — 32 Byte je Meshlet: Indexbereich
/// in den Pool und die umschliessende Kugel (mesh-lokal).
#[repr(C)]
#[derive(Clone, Copy)]
struct MslDescPod {
    index_offset: u32,
    tri_count: u32,
    _p: [u32; 2],
    sphere: [f32; 4],
}

/// WGSL-Seite von `struct MslMesh` — 16 Byte je Mesh: Meshlet-Bereich,
/// Listen-Praefix und Instanz-Kapazitaet.
#[repr(C)]
#[derive(Clone, Copy)]
struct MslMeshPod {
    first_msl: u32,
    n_msl: u32,
    list_first: u32,
    count: u32,
}

/// WGSL-Seite von `struct PoolVtx` — 48 Byte je Pool-Vertex
/// (pos/nrm/uv, je auf vec4-Justierung erweitert); der Sichtpuffer-Pfad
/// liest die Oberflaeche aus diesem Raster, nicht aus Vertex-Attributen.
#[repr(C)]
#[derive(Clone, Copy)]
struct VtxVisPod {
    pos: [f32; 4],
    nrm: [f32; 4],
    uv: [f32; 2],
    _pad: [f32; 2],
}

/// WGSL-Seite von `struct VisMat` — 64 Byte je Instanz, Zug um Zug zu
/// `re_render::sichtpuffer::VisMaterial` (inklusive Fuellmaterial).
#[repr(C)]
#[derive(Clone, Copy)]
struct VisMatPod {
    albedo: [f32; 4],
    params: [f32; 4],
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    base_layer: u32,
    graph_mix: f32,
    _pad: [f32; 2],
}

impl VisMatPod {
    /// Neutraler Spiegel des Inline-Materials einer Instanz — Zug um
    /// Zug zu `VisMaterial::from_instance` (Palette aus, Graph aus).
    fn from_gdr(inst: &GdrInstance) -> Self {
        Self {
            albedo: inst.albedo,
            params: inst.params,
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            base_layer: u32::MAX,
            graph_mix: 0.0,
            _pad: [0.0; 2],
        }
    }
}

/// WGSL-Seite von `struct VisUni` — Rastermass, die beiden
/// Hintergrund-Farben des Materialisierungs-Schritts und das
/// Seitenraster der Palette (80 Byte).
#[repr(C)]
#[derive(Clone, Copy)]
struct VisUniPod {
    size: [f32; 2],
    _pa: [f32; 2],
    clear0: [f32; 4],
    clear1: [f32; 4],
    has_graph: u32,
    pal_w: u32,
    pal_h: u32,
    pal_gx: u32,
    pal_gy: u32,
    _pb: [u32; 3],
}

/// Der Seiten-Palast (M19, Kiste 5): seitenvermittelte Palette auf
/// dem Kachelstrom. Slot k liegt in Ebenen-Schicht `k/4`, Unterzelle
/// `(k%4)%2 × (k%4)/2` des 128er-Arrangements; die Tabelle maps
/// Seitenindex `(lage·gy + sy)·gx + sx` auf Slot. Der Strom fuehrt
/// die Residency — der Palast ist ihr reiner Vollstrecker.
struct Palast {
    strom: re_render::kachelstrom::Strom,
    width: u32,
    height: u32,
    gx: u32,
    gy: u32,
    /// Slot-Belegung; Laenge = Kapazitaet (Seitenzahl-Decke).
    slot_belegt: Vec<Option<re_render::kachelstrom::Seite>>,
    /// CPU-Seite der GPU-Tabelle (u32 je Seite, MAX = fehlend).
    table: Vec<u32>,
    /// Zahl der Rahmen seit Palastgeburt (des Stroms Zaehler).
    rahmen: u32,
}

/// Schluessel des Palasts: Palette (Zeiger, Ebenen, Breite, Hoehe)
/// und bestelltes Budget — aendert er sich, wird der Palast neu gebaut.
type PalastSchluessel = (usize, usize, u32, u32, Option<u64>);

/// UV-Spannen-Cache je Quell-Mesh: (Geo-Stempel, Meshzahl, je Mesh
/// [min, max] in UV). Konservativer Bedarf des Palasts.
type UvSpannen = (u64, usize, Vec<([f32; 2], [f32; 2])>);

impl Palast {
    fn seiten_index(&self, s: &re_render::kachelstrom::Seite) -> usize {
        ((s.lage * self.gy + s.sy) * self.gx + s.sx) as usize
    }
}

/// Laedt den Inhalt einer Seite in ihren Slot (Unterzelle des
/// 128er-Arrangements) — Zug um Zug zur Slot-Rechnung in `cs_vis`.
fn lade_palast_seite(
    inner: &Inner,
    tex: &wgpu::Texture,
    pal: &Palast,
    s: re_render::kachelstrom::Seite,
    slot: u32,
) {
    use re_render::kachelstrom as ks;
    let inhalt = pal.strom.quelle().inhalt(&s);
    let k = ks::KACHELKANTE;
    let bw = k.min(pal.width - s.sx * k);
    let bh = k.min(pal.height - s.sy * k);
    let sub = slot % 4;
    inner.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: (sub % 2) * k,
                y: (sub / 2) * k,
                z: slot / 4,
            },
            aspect: wgpu::TextureAspect::All,
        },
        &inhalt,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(bw * 4),
            rows_per_image: Some(bh),
        },
        wgpu::Extent3d {
            width: bw,
            height: bh,
            depth_or_array_layers: 1,
        },
    );
}

/// Naechster Byte-Wert einer Clear-Farbe, zurueck als f32 (x/255) —
/// damit schreibt `cs_vis` exakt denselben Wert ins Unorm8-Target wie
/// der Render-Pass-Clear (Runde-auf-1/255-Regel, M16-Doktrin).
fn q_clear(v: f32) -> f32 {
    (v.clamp(0.0, 1.0) * 255.0).round() / 255.0
}

/// WGSL-Seite von `struct HizUni` — Level-0-Kanten und das zu
/// schreibende Pyramidenlevel (1..); je Level ein eigenes, einmal
/// beschriebenes Uniform (framekonstant).
#[repr(C)]
#[derive(Clone, Copy)]
struct HizUniPod {
    dims: [f32; 2],
    level: u32,
    _p: [u32; 3],
}

/// WGSL-Seite von `struct ShadowUni` — je Kaskade die kombinierte
/// Light-Space-Matrix aus `fit_cascade`, die Kaskaden-Grenzen gepackt
/// (wie beim Cluster-Uniform) und Zahl + Bias-Parameter.
#[repr(C)]
#[derive(Clone, Copy)]
struct ShadowUni {
    light_view_proj: [[[f32; 4]; 4]; 4],
    bounds: [[f32; 4]; 2],
    params: [f32; 4],
}

/// Licht-Matrix mit negierter y-Zeile für den Upload: der Rasterizer
/// schreibt NDC y = +1 in Textur-Zeile 0, der CPU-Kern (`project_shadow`,
/// `pcf_box3x3`) indiziert Zeilen mit v = (y + 1) / 2. Die Spiegelung
/// überführt die GPU-Speicherung in die Kern-Konvention — Readback und
/// Compare-Sampler lesen dann denselben Texel wie der Kern. Der Shader
/// kompensiert sie beim UV-Bezug (uv.y = 0.5 − ndc.y · 0.5).
fn flip_y(mut m: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    for col in m.iter_mut() {
        col[1] = -col[1];
    }
    m
}

/// WGSL-Seite von `struct FsrCon` (EASU-Konstanten + RCAS-Blende,
/// FsrEasuCon/FsrRcasCon in einem Upload): sk = interne/display Größe,
/// ofs = 0.5*sk − 0.5 (`ofs`, weil `of` in WGSL reserviert ist),
/// sharp = 2^-stops. Dieselben Werte nutzt die CPU-Referenz in
/// `re_render::fsr` — bitidentisch.
#[repr(C)]
#[derive(Clone, Copy)]
struct FsrCon {
    sk: [f32; 2],
    ofs: [f32; 2],
    sharp: f32,
    _pad: f32,
}

/// Roh-Inhalt des HDR-Float-Targets (RGBA32F) nach einem Frame.
/// 16 Byte/Pixel; der Beweis, dass Werte ueber 1.0 die Kette
/// durchlaufen — ein 8-Bit-Ziel koennte das nicht.
pub struct HdrReadback {
    pub width: u32,
    pub height: u32,
    data: Vec<u8>,
}

impl HdrReadback {
    /// Pixel als RGBA-f32 (Rohwert des Float-Targets, ungetoont).
    pub fn pixel(&self, x: u32, y: u32) -> [f32; 4] {
        let i = ((y * self.width + x) * 16) as usize;
        let f = |k: usize| {
            f32::from_bits(u32::from_le_bytes([
                self.data[i + k * 4],
                self.data[i + k * 4 + 1],
                self.data[i + k * 4 + 2],
                self.data[i + k * 4 + 3],
            ]))
        };
        [f(0), f(1), f(2), f(3)]
    }
}

/// Roh-Inhalt der G-Buffer-Targets nach einem Frame (Readback).
pub struct GBufferReadback {
    pub width: u32,
    pub height: u32,
    /// Target 0: RGBA8-Bytes (Albedo rgb + Metallic a).
    pub t0: Vec<u8>,
    /// Target 1: RGBA8-Bytes (Oktaeder xy + Roughness + Material-ID).
    pub t1: Vec<u8>,
    /// Target 2: RG16F-Rohbytes (Velocity) — 4 Byte/Pixel.
    pub t2: Vec<u8>,
}

impl GBufferReadback {
    /// Target 0 als normierte Kanalwerte (Byte / 255).
    pub fn t0_f32(&self, x: u32, y: u32) -> [f32; 4] {
        Self::rgba8(&self.t0, self.width, x, y)
    }

    /// Target 1 als normierte Kanalwerte (Byte / 255).
    pub fn t1_f32(&self, x: u32, y: u32) -> [f32; 4] {
        Self::rgba8(&self.t1, self.width, x, y)
    }

    /// Velocity-Kanal (RG16F) als f32.
    pub fn velocity(&self, x: u32, y: u32) -> [f32; 2] {
        let i = ((y * self.width + x) * 4) as usize;
        [
            f32::from_bits(half_to_f32_bits(u16::from_le_bytes([
                self.t2[i],
                self.t2[i + 1],
            ]))),
            f32::from_bits(half_to_f32_bits(u16::from_le_bytes([
                self.t2[i + 2],
                self.t2[i + 3],
            ]))),
        ]
    }

    fn rgba8(buf: &[u8], width: u32, x: u32, y: u32) -> [f32; 4] {
        let i = ((y * width + x) * 4) as usize;
        [
            buf[i] as f32 / 255.0,
            buf[i + 1] as f32 / 255.0,
            buf[i + 2] as f32 / 255.0,
            buf[i + 3] as f32 / 255.0,
        ]
    }
}

// ── Render-Graph (M5, Box 5): die Pass-Kette als Daten ───────────────
// Die Indizes verweisen auf die Deklaration in [`build_graph`]; der
// Executor in `Deferred::render` folgt dem kompilierten Ablauf statt
// einem Code-Zettel. Ein neuer Pass (Shadow 2.0) ist ein Knoten mehr:
// Ressource registrieren, Zugriffe deklarieren, Match-Arm ergänzen.
/// Die Deferred-Kette als Graph deklariert — dieselbe Deklaration in
/// zwei Konfigurationen: mit Upscale hängen EASU und RCAS hinter dem
/// Tone-Mapping, sonst endet die Kette dort. Der Schatten-Pass ist ein
/// eigener Knoten: er schreibt die Shadow-Map, die das Lighting liest —
/// ohne ihn (Konfiguration `None`) fehlt der Knoten im Plan. Mit
/// Getrieben-Frame (`gdr`) kommen die Knoten `d-gdr` (Compute-Culling
/// schreibt Listen und Indirect-Argumente) und `d-hiz` (Pyramide aus
/// dem Frame-Depth) hinzu; der Geometrie-Knot zeichnet dann indirekt.
/// Meshlet-Geometrie (`msl`) tritt an die Stelle von `d-gdr` mit dem
/// Knoten `d-msl` — dieselbe Feinstufe tiefer, gleiche Kanten.
/// Der kompilierte Ablauf entscheidet die Reihenfolge (deterministisch,
/// alphabetischer Tie-Break — deshalb läuft `d-cull` vor `d-geometry`,
/// obwohl beide unabhängig sind); der Executor führt nur noch aus und
/// adressiert die Pässe über ihre Namen, nicht über feste Indizes.
///
/// Was der Graph hier wirklich steuert: die Reihenfolge und die
/// Lese-/Schreib-Rechte je Pass. Die Layout-Übergänge berechnet er
/// mit — auf wgpu sind sie implizit (das Backend stellt sie aus
/// Attachment- und Bind-Nutzung selbst her), für spätere explizite
/// Backends liegen sie im [`CompiledGraph`] bereit. Speicher-Aliasing
/// folgt mit einem eigenen Target-Pool: die Lebensspannen (`spans`)
/// sind berechnet, wgpu allokiert die Targets noch selbst.
// Ein Argument je Feature-Stufe — ein Params-Struct ersparte Clippy
// eine Zeile, kostete aber jede Neubau-Stelle einen Literal-Block.
#[allow(clippy::too_many_arguments)]
fn build_graph(
    upscale: bool,
    shadow: bool,
    pshadow: bool,
    temporal: bool,
    gdr: bool,
    msl: bool,
    vis: bool,
    sdfgi: bool,
    froxel: bool,
) -> (RenderGraph, CompiledGraph) {
    let mut g = RenderGraph::new();
    let gb0 = g.add_resource("gb0", Layout::Undefined);
    let gb1 = g.add_resource("gb1", Layout::Undefined);
    let gb2 = g.add_resource("gb2", Layout::Undefined);
    let depth = g.add_resource("depth", Layout::Undefined);
    let lists = g.add_resource("cluster_lights", Layout::Undefined);
    let shadow_map = g.add_resource("shadow_map", Layout::Undefined);
    let ps_map = g.add_resource("point_shadow_map", Layout::Undefined);
    let hdr = g.add_resource("hdr", Layout::Undefined);
    let tup = g.add_resource("tup", Layout::Undefined);
    let gi_r = g.add_resource("gi", Layout::Undefined);
    let fog_r = g.add_resource("fog_grid", Layout::Undefined);
    let final_img = g.add_resource("final", Layout::Undefined);
    let easu = g.add_resource("easu", Layout::Undefined);
    let rcas = g.add_resource("rcas", Layout::Undefined);
    // Getrieben-Pfad (Box 3): Indirect-Argumente + sichtbare Listen und
    // die Hi-Z-Pyramide. Die Pyramide wird frameuebergreifend gelesen
    // (`d-gdr` sieht die des Vorschaubilds) — derselbe Trick wie bei der
    // Temporal-History: Quer-Frame-Kanten haengen absichtlich nicht im
    // Graphen, sonst entstuende ein Zyklus ueber `d-geometry`.
    let gdr_args_r = g.add_resource("gdr_args", Layout::Undefined);
    let gdr_list_r = g.add_resource("gdr_list", Layout::Undefined);
    let msl_args_r = g.add_resource("msl_args", Layout::Undefined);
    let msl_list_r = g.add_resource("msl_list", Layout::Undefined);
    let hiz_r = g.add_resource("hiz", Layout::Undefined);
    let vis_r = g.add_resource("vis", Layout::Undefined);
    // Kamera-, Post- und Licht-Buffer sind Frame-Eingaben der CPU —
    // kein Pass-zu-Pass-Fluss, sie gehören nicht in den Graphen.
    g.add_pass(
        "d-cull",
        vec![RenderGraph::access(lists, AccessKind::Write)],
    );
    if gdr {
        g.add_pass(
            "d-gdr",
            vec![
                RenderGraph::access(gdr_args_r, AccessKind::Write),
                RenderGraph::access(gdr_list_r, AccessKind::Write),
            ],
        );
    }
    if msl {
        // Maschen-Culling eine Feinstufe tiefer: Fuellt Meshlet-
        // Argumente und Meshlet-Listen (analog zu `d-gdr`).
        g.add_pass(
            "d-msl",
            vec![
                RenderGraph::access(msl_args_r, AccessKind::Write),
                RenderGraph::access(msl_list_r, AccessKind::Write),
            ],
        );
    }
    let mut geo_access = if vis {
        // Sichtpuffer-Betrieb: die Geometrie zeichnet nur Wort + Tiefe;
        // den G-Buffer fuellt danach `d-vis` (ADR-0003 — derselbe
        // Beleuchtungs-Pass, andereFetch-Stufe).
        vec![
            RenderGraph::access(vis_r, AccessKind::Write),
            RenderGraph::access(gb2, AccessKind::Write),
            RenderGraph::access(depth, AccessKind::Write),
        ]
    } else {
        vec![
            RenderGraph::access(gb0, AccessKind::Write),
            RenderGraph::access(gb1, AccessKind::Write),
            RenderGraph::access(gb2, AccessKind::Write),
            RenderGraph::access(depth, AccessKind::Write),
        ]
    };
    if gdr {
        // Der Getrieben-Pfad zeichnet aus den von `d-gdr` gefuellten
        // Indirect-Argumenten und Listen — der Graph verankert die
        // Reihenfolge, nicht der Code.
        geo_access.push(RenderGraph::access(gdr_args_r, AccessKind::Read));
        geo_access.push(RenderGraph::access(gdr_list_r, AccessKind::Read));
    }
    if msl {
        geo_access.push(RenderGraph::access(msl_args_r, AccessKind::Read));
        geo_access.push(RenderGraph::access(msl_list_r, AccessKind::Read));
    }
    g.add_pass("d-geometry", geo_access);
    if vis {
        // Materialisierung: zerlegt die Sicht-Woerter, holt die
        // Oberflaeche aus Pool, Tabelle, Platte und Palette und schreibt
        // den G-Buffer, den `d-light` danach unveraendert liest.
        g.add_pass(
            "d-vis",
            vec![
                RenderGraph::access(vis_r, AccessKind::Read),
                RenderGraph::access(msl_args_r, AccessKind::Read),
                RenderGraph::access(msl_list_r, AccessKind::Read),
                RenderGraph::access(gb0, AccessKind::Write),
                RenderGraph::access(gb1, AccessKind::Write),
                RenderGraph::access(gb2, AccessKind::Write),
            ],
        );
    }
    if gdr || msl {
        // Hi-Z am Frameende: liest das gerade geschriebene Depth,
        // schreibt die Pyramide des Naechstframes (Leser `d-gdr` oder
        // `d-msl` ist keine same-frame-Kante — siehe oben).
        g.add_pass(
            "d-hiz",
            vec![
                RenderGraph::access(depth, AccessKind::Read),
                RenderGraph::access(hiz_r, AccessKind::Write),
            ],
        );
    }
    if shadow {
        // Tiefen-Pass der Sonne — schreibt die Map, die `d-light`
        // vergleicht. Eigene Target-Größe (unabhängig vom Display),
        // darum hier nur als Fluss-Knoten, nicht als Resize-Target.
        g.add_pass(
            "d-shadow",
            vec![RenderGraph::access(shadow_map, AccessKind::Write)],
        );
    }
    if pshadow {
        // Tiefen-Pass der Punktlicht-Atlas-Gesichter — analog zum
        // Sonnen-Knoten: eigener Target, nur bei Aktivierung im Plan.
        g.add_pass(
            "d-pshadow",
            vec![RenderGraph::access(ps_map, AccessKind::Write)],
        );
    }
    if sdfgi {
        // GI-Sammlung (M6, Box 2 Live): liest Depth und G-Buffer
        // (surface_at), schreibt das Niederauflösungs-Strahlungs-Raster,
        // das `d-light` bilinear einmischt.
        g.add_pass(
            "d-sdfgi",
            vec![
                RenderGraph::access(depth, AccessKind::Read),
                RenderGraph::access(gb0, AccessKind::Read),
                RenderGraph::access(gb1, AccessKind::Read),
                RenderGraph::access(gb2, AccessKind::Read),
                RenderGraph::access(gi_r, AccessKind::Write),
            ],
        );
    }
    if froxel {
        // Foxel-Injektion (M6, Box 3): reine Uniform-/Storage-Arbeit —
        // der Raster hangt nur an Kamera und Lichtern, nicht am Depth.
        // schreibt das 3D-Raster, das `d-light` durchmarschiert.
        g.add_pass(
            "d-froxel",
            vec![RenderGraph::access(fog_r, AccessKind::Write)],
        );
    }
    let mut light_access = vec![
        RenderGraph::access(gb0, AccessKind::Read),
        RenderGraph::access(gb1, AccessKind::Read),
        RenderGraph::access(gb2, AccessKind::Read),
        RenderGraph::access(depth, AccessKind::Read),
        RenderGraph::access(lists, AccessKind::Read),
        RenderGraph::access(hdr, AccessKind::Write),
    ];
    if shadow {
        // Der Lese-Zugriff nur mit Schatten-Pass: ohne Schreiber waere
        // es ein uninitialisierter Lesefall im Plan (das Uniform zaehlt
        // dann Kaskaden = 0, der Shader frueh aus — kein Datenfluss).
        light_access.push(RenderGraph::access(shadow_map, AccessKind::Read));
    }
    if pshadow {
        light_access.push(RenderGraph::access(ps_map, AccessKind::Read));
    }
    if sdfgi {
        light_access.push(RenderGraph::access(gi_r, AccessKind::Read));
    }
    if froxel {
        light_access.push(RenderGraph::access(fog_r, AccessKind::Read));
    }
    g.add_pass("d-light", light_access);
    if temporal {
        // Zeitliche Akkumulation: liest das interne HDR-Ziel, schreibt
        // das Display-groesse Ziel, das `d-tonemap` danach sieht.
        g.add_pass(
            "d-temporal",
            vec![
                RenderGraph::access(hdr, AccessKind::Read),
                RenderGraph::access(tup, AccessKind::Write),
            ],
        );
    }
    let mut tone_access = vec![RenderGraph::access(final_img, AccessKind::Write)];
    tone_access.push(if temporal {
        RenderGraph::access(tup, AccessKind::Read)
    } else {
        RenderGraph::access(hdr, AccessKind::Read)
    });
    g.add_pass("d-tonemap", tone_access);
    if upscale && !temporal {
        g.add_pass(
            "d-easu",
            vec![
                RenderGraph::access(final_img, AccessKind::Read),
                RenderGraph::access(easu, AccessKind::Write),
            ],
        );
        g.add_pass(
            "d-rcas",
            vec![
                RenderGraph::access(easu, AccessKind::Read),
                RenderGraph::access(rcas, AccessKind::Write),
            ],
        );
    } else if temporal {
        // Ende der temporalen Kette: RCAS schaerft den display-grossen
        // tone-gemappten Frame — ohne EASU, denn raumlich hochskaliert
        // hat schon die Akkumulation. Die schaerfe Stufe entspricht der
        // Ausgabe-Stufe des FSR2-Rezepts.
        g.add_pass(
            "d-rcas",
            vec![
                RenderGraph::access(final_img, AccessKind::Read),
                RenderGraph::access(rcas, AccessKind::Write),
            ],
        );
    }
    // Die Deklaration ist statisch und bewusst fehlerfrei gebaut —
    // ein Compile-Fehler hier ist ein Programmierfehler, kein Szenario.
    let compiled = g
        .compile()
        .expect("Deferred-Deklaration kompiliert fehlerfrei");
    (g, compiled)
}

/// Die Deferred-Zustände des Backends: eigene Targets, eigene Pipelines.
/// Entsteht lazy beim ersten `render_deferred` in der aktuellen Größe.
pub(crate) struct Deferred {
    cam_buf: wgpu::Buffer,
    cam_bind: wgpu::BindGroup,
    g1_geo: wgpu::BindGroupLayout,
    gb0: wgpu::Texture,
    gb0_view: wgpu::TextureView,
    gb1: wgpu::Texture,
    gb1_view: wgpu::TextureView,
    gb2: wgpu::Texture,
    gb2_view: wgpu::TextureView,
    depth: wgpu::Texture,
    depth_view: wgpu::TextureView,
    #[allow(dead_code)] // dito: final_tex naehrt final_view
    final_tex: wgpu::Texture,
    final_view: wgpu::TextureView,
    /// HDR-Ziel des Lighting-Passes (RGBA32F, linear, Werte > 1).
    #[allow(dead_code)] // bleibt alive, solange hdr_view referenziert wird
    hdr: wgpu::Texture,
    hdr_view: wgpu::TextureView,
    post_buf: wgpu::Buffer,
    post_bind: wgpu::BindGroup,
    /// Layout des Lighting-Passes — der Bind-Group-Wechsel (Lichtzahl
    /// aendert die Buffer-Groesse) passiert pro Frame in `render`.
    g1_light: wgpu::BindGroupLayout,
    /// Point-Sampler fuer die G-Buffer-Reads des Lighting-Passes.
    sampler: wgpu::Sampler,
    cluster_uni_buf: wgpu::Buffer,
    cluster_lights_buf: wgpu::Buffer,
    lights_buf: wgpu::Buffer,
    /// Kapazitaet von `lights_buf` in Lichtern (wächst bei Bedarf).
    lights_cap: usize,
    /// GI-Stufe (M6, Box 2 Live): Some(scale) = aktiv; die Buffer und
    /// das Raster existieren immer — ohne Pass zählt das Uniform
    /// enabled = 0 und `d-light` früh aus (Layout pro Pipeline, wie bei
    /// den Schatten).
    sdfgi: Option<u32>,
    gi_tex: wgpu::Texture,
    gi_view: wgpu::TextureView,
    gi_uni_buf: wgpu::Buffer,
    gi_prims_buf: wgpu::Buffer,
    /// Kapazitaet von `gi_prims_buf` in Worten (wächst bei Bedarf).
    gi_prims_cap: usize,
    g0_gi: wgpu::BindGroupLayout,
    g1_gi: wgpu::BindGroupLayout,
    pipe_sdfgi: wgpu::ComputePipeline,
    /// Foxel-Nebel (M6, Box 3): Some(achsen) = im Plan gebaut; Raster
    /// (2D-Array, eine Schicht je Tiefenlage), Uniform und Licht-Buffer
    /// existieren immer — ohne Bestellung zählt enabled = 0 und
    /// `d-light` lässt den Marsch weg (dasselbe Muster wie bei GI).
    froxel: Option<[u32; 3]>,
    #[allow(dead_code)] // fog_tex naehrt fog_view und das Readback
    fog_tex: wgpu::Texture,
    fog_view: wgpu::TextureView,
    /// Ping-Pong-Haelfte B des temporalen Accumulators (Injektion
    /// schreibt abwechselnd in A/B und mischt die jeweils andere
    /// Haelfte hinein — ein zweiter Pass waere dafuer nicht noetig).
    #[allow(dead_code)] // fog_tex_b naehrt fog_view_b
    fog_tex_b: wgpu::Texture,
    fog_view_b: wgpu::TextureView,
    /// Ping-Pong-Zaehler (0 = A, 1 = B) und ob der Vorframe zaehlt.
    fog_par: usize,
    fog_hist: bool,
    /// Haelfte des letzten Schreibs — Readback und Groessenfragen
    /// beziehen sich immer auf diese.
    fog_slot: usize,
    fog_uni_buf: wgpu::Buffer,
    fog_lights_buf: wgpu::Buffer,
    /// Kapazitaet von `fog_lights_buf` in Lichtern (wächst bei Bedarf).
    fog_lights_cap: usize,
    /// Kegel-Produzenten (Lichtschaechte) der Injektion.
    fog_spots_buf: wgpu::Buffer,
    /// Kapazitaet von `fog_spots_buf` in Kegeln (wächst bei Bedarf).
    fog_spots_cap: usize,
    g0_froxel: wgpu::BindGroupLayout,
    g1_froxel: wgpu::BindGroupLayout,
    pipe_froxel: wgpu::ComputePipeline,
    g_cull: wgpu::BindGroupLayout,
    pipe_cull: wgpu::ComputePipeline,
    pipe_geometry: wgpu::RenderPipeline,
    /// Layout der Knochen-Bindung (g2) — Prep baut darin die
    /// Batch-Bind-Gruppen, unhäutete teilen den Identitäts-Bind.
    g2_bones: wgpu::BindGroupLayout,
    /// Gemeinsame n=0-Knochen-Bindung für unhäutete Batches (g2).
    bone_identity_bind: wgpu::BindGroup,
    pipe_light: wgpu::RenderPipeline,
    pipe_tonemap: wgpu::RenderPipeline,
    /// FSR1 (Box 3): Layout, Pipelines und — nur bei Upscale — die
    /// Display-Ziele (EASU-Zwischenablage, RCAS-Endbild) samt Bindings.
    /// Das Layout hält die Bind-Groups nicht lesbar, aber wgpu
    /// verlangt ihr Weiterleben bis zum letzten Submit — Halter unten.
    #[allow(dead_code)] // naehrt fsr_bind und rcas_bind
    g_fsr: wgpu::BindGroupLayout,
    pipe_fsr: wgpu::RenderPipeline,
    pipe_rcas: wgpu::RenderPipeline,
    #[allow(dead_code)] // dito: easu_tex naehrt easu_view
    easu_tex: Option<wgpu::Texture>,
    #[allow(dead_code)] // naehrt rcas_bind
    easu_view: Option<wgpu::TextureView>,
    #[allow(dead_code)] // rcas_view ist das Display-Endergebnis
    rcas_tex: Option<wgpu::Texture>,
    rcas_view: Option<wgpu::TextureView>,
    fsr_bind: Option<wgpu::BindGroup>,
    rcas_bind: Option<wgpu::BindGroup>,
    /// Shadow 2.0: Depth-Array-Map (eine Schicht je Kaskade) +
    /// Compare-Sampler fuer den PCF-Vergleich + Schicht-Views fuer den
    /// Tiefen-Pass + Licht-Matrix-Uniform je Kaskade (CamUni-Form, der
    /// Geometrie-Vertexshader bleibt unangetastet) + Shadow-Uniform
    /// fuer das Lighting + die tiefe-only Pipeline.
    #[allow(dead_code)] // shadow_tex naehrt shadow_view und shadow_layers
    shadow_tex: wgpu::Texture,
    shadow_view: wgpu::TextureView,
    shadow_layers: Vec<wgpu::TextureView>,
    shadow_cmp: wgpu::Sampler,
    shadow_cams: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    shadow_uni_buf: wgpu::Buffer,
    pipe_shadow: wgpu::RenderPipeline,
    /// Schatten-Einstellung, fuer die diese Zustaende gebaut wurden —
    /// `None` laesst den `d-shadow`-Knoten aus dem Plan fallen.
    shadow: Option<DeferredShadow>,
    /// Shadow 2.0 clustered: Atlas-Textur (naehrt View und Schichten),
    /// D2Array-View fuer das Lighting, Gesichts-Views fuer den Tiefen-
    /// Pass, Gesichtsmatrizen, Uniform, CamUni je Gesichts-Schicht —
    /// plus die Konfiguration, fuer die alles gebaut wurde.
    #[allow(dead_code)] // ps_tex naehrt ps_view und ps_layers
    ps_tex: wgpu::Texture,
    ps_view: wgpu::TextureView,
    ps_layers: Vec<wgpu::TextureView>,
    ps_mats_buf: wgpu::Buffer,
    ps_uni_buf: wgpu::Buffer,
    ps_cams: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    pshadow: Option<DeferredPointShadow>,
    /// Temporaler Upscaler: zwei History-Ziele in Display-Groesse im
    /// Ping-Pong (Paritaet von `tup_frame` = zuletzt geschrieben),
    /// Uniform, Pipeline und beide Bind-Saetze (Pass und Tone-Mapping)
    /// — plus die Konfiguration, fuer die alles gebaut wurde.
    #[allow(dead_code)] // tup_tex naehrt tup_view
    tup_tex: [wgpu::Texture; 2],
    tup_view: [wgpu::TextureView; 2],
    tup_uni_buf: wgpu::Buffer,
    pipe_temporal: wgpu::RenderPipeline,
    tup_bind: [wgpu::BindGroup; 2],
    post_bind_t: [wgpu::BindGroup; 2],
    temporal: Option<DeferredTemporal>,
    /// Gezaehlte Temporal-Frames (Jitter-Phase, History-Gueltigkeit).
    tup_frame: u32,
    /// GPU-getriebener Draw-Pfad (Box 3): Konfigurations-Schalter, die
    /// Storage-Buffer (Culling-Uniform, Indirect-Argumente je Mesh,
    /// Instanz-Tabelle, sichtbare Listen, gepackte Vertex-/Index-Buffer)
    /// samt Kapazitaeten und Mesh-Schluesseln, das Geometrie-Layout mit
    /// Instanz-Tabelle, beide Compute-Layouts und -Pipelines, die
    /// Hi-Z-Pyramide (Textur, Level-Views, Uniforme, Bind-Groups) und
    /// der Multi-Draw-Schalter des Adapters.
    gdr_enabled: bool,
    gdr_multi: bool,
    gdr_cmd_buf: wgpu::Buffer,
    /// Listenanfaenge je Schublade (16 × u32) — Storage statt Uniform,
    /// weil Uniform-Arrays 16-Byte-Schrittweite verlangen.
    gdr_bases_buf: wgpu::Buffer,
    gdr_args_buf: wgpu::Buffer,
    gdr_table_buf: wgpu::Buffer,
    gdr_list_buf: wgpu::Buffer,
    /// Schluessel der gepackten Mesh-Menge ((Zeiger, Stamp) je Mesh);
    /// aendert er sich, werden Vertex-/Index-Buffer neu gefuellt.
    gdr_mesh_key: Vec<(usize, u64)>,
    /// Je Mesh (first_index, n_indices, base_vertex) in den gepackten
    /// Buffern, dazu die lokale Positionshuelle (min, max).
    gdr_ranges: Vec<(u32, u32, u32, glam::Vec3, glam::Vec3)>,
    gdr_vbuf: wgpu::Buffer,
    gdr_ibuf: wgpu::Buffer,
    #[allow(dead_code)] // naehrt gdr_geo_bind
    g1_geo_gdr: wgpu::BindGroupLayout,
    pipe_geometry_gdr: wgpu::RenderPipeline,
    #[allow(dead_code)] // naehrt gdr_bind
    g_gdr: wgpu::BindGroupLayout,
    pipe_gdr: wgpu::ComputePipeline,
    #[allow(dead_code)] // naehrt hiz_binds
    g_hiz: wgpu::BindGroupLayout,
    pipe_hiz: wgpu::ComputePipeline,
    /// Hi-Z: R32Float-Textur mit Mip-Kette (Level 0 unbenutzt — nur
    /// Träger der lesbaren Views), Level-Views zum Beschreiben, eine
    /// lesbare Gesamt-View, je Level ein Uniform und eine Bind-Group.
    #[allow(dead_code)] // hiz_tex naehrt alle Views
    hiz_tex: wgpu::Texture,
    /// Maximal nutzbares Pyramidenlevel (count-1 der Kette, gedeckelt
    /// auf die 13 Speicher-Bindings des Hi-Z-Shaders).
    hiz_max_mip: u32,
    hiz_binds: Vec<wgpu::BindGroup>,
    /// Bind-Group fuer die Geometrie-Pipeline mit Instanz-Tabelle
    /// (pro Frame, da Tabellen-Buffer bei Wachstum neu entsteht).
    gdr_geo_bind: Option<wgpu::BindGroup>,
    /// Pyramiden-Gesamt-View (Level 0..max) fuer Culling-Lesezugriffe.
    hiz_src_view: wgpu::TextureView,
    /// Groessen des zuletzt hochgeladenen Getrieben-Frames (Readback).
    gdr_last_meshes: usize,
    gdr_last_instances: usize,
    // ── Meshlet-Pfad (M19, Box 1): Schublade = Meshlet ──────────────
    /// true, wenn diese Konfiguration die Meshlet-Kette baut
    /// (Graph-Knoten `d-msl`); schliesst `gdr_enabled` aus.
    msl_enabled: bool,
    msl_cmd_buf: wgpu::Buffer,
    msl_desc_buf: wgpu::Buffer,
    msl_mesh_buf: wgpu::Buffer,
    msl_args_buf: wgpu::Buffer,
    msl_list_buf: wgpu::Buffer,
    msl_vbuf: wgpu::Buffer,
    msl_ibuf: wgpu::Buffer,
    /// Schluessel der gepackten Meshlet-Pools: (Zeiger, Stamp) der
    /// Geometrie plus Pool-Groessen; aendert er sich, werden Desc-,
    /// Vertex- und Index-Buffer neu gefuellt.
    msl_geo_key: (usize, u64, usize, usize),
    #[allow(dead_code)] // naehrt die Culling-Bind-Group im Frame
    g_msl: wgpu::BindGroupLayout,
    pipe_msl: wgpu::ComputePipeline,
    /// Groessen des zuletzt hochgeladenen Meshlet-Frames (Readback):
    /// Meshlets, Listenplaetze, Instanzen.
    msl_last_msls: usize,
    msl_last_list: usize,
    msl_last_instances: usize,
    // ── Sichtpuffer-Pfad (M19, Box 2): Fetch-Stufe vor dem Licht ─────
    /// true, wenn diese Konfiguration die Sichtpuffer-Kette baut
    /// (Graph-Knoten `d-vis`); setzt die Meshlet-Kette voraus.
    vis_enabled: bool,
    /// FNV-Stempel des Sichtpuffer-Shader Texts (neutral oder mit
    /// Graph-Programm gespleisst); aendert er sich, baut neu.
    vis_graph_hash: u64,
    /// Gebundener Graph-Text (fuer den Neubau in `resize` noetig).
    vis_graph: Option<String>,
    /// Schluessel-Puffer (ein u32-Wort je Index-Stelle) — Zug um Zug zu
    /// `sichtpuffer::build_keys`; naehrt VS (Vertex-Attribut) und
    /// `cs_vis` (Storage-Leser).
    vis_key_buf: wgpu::Buffer,
    /// `vertex_offset` je Meshlet (4 Byte) — die Schluessel adressieren
    /// den Pool relativ, die Basis liegt hier.
    vis_voff_buf: wgpu::Buffer,
    /// Identitaeter Index-Puffer (0..n): damit trägt der Vertex die
    /// Index-Stelle als Attribut — der Schluessel-Puffer ist
    /// index-major, nicht vertex-major.
    vis_ibuf: wgpu::Buffer,
    /// Vertex-Pool im 48-Byte-Layout `VtxVisPod` (pos/nrm/uv).
    vis_pool_buf: wgpu::Buffer,
    /// Material-Platte `VisMatPod` je Instanz.
    vis_mat_buf: wgpu::Buffer,
    /// Rastermass + Hintergrundfarben des Materialisierungs-Schritts.
    vis_uni_buf: wgpu::Buffer,
    /// R32Uint-Sichtpuffer (Ziel der Geometrie-Zeichnung, Leser `cs_vis`).
    vis_tex: wgpu::Texture,
    vis_view: wgpu::TextureView,
    /// Storage-Ansichten der beiden G-Buffer-Ziele von `cs_vis`
    /// (gb2 haelt die Fragment-Shader — Storage ist auf Rg16Float
    /// verboten).
    vis_gb0_w: wgpu::TextureView,
    vis_gb1_w: wgpu::TextureView,
    /// Seiten-Palast (M19, Kiste 5): Slot-Arrangement 128×128 mit je
    /// vier 64er-Seiten als Ebenen; die 1×1-Ebene ist die
    /// Weiß-Attrappe ohne Bestellung. `vis_pal_tab_buf` haelt die
    /// Tabelle Seite→Slot (u32, `0xFFFFFFFF` = fehlende Seite).
    vis_pal_tex: wgpu::Texture,
    vis_pal_view: wgpu::TextureView,
    vis_pal_tab_buf: wgpu::Buffer,
    /// Der Buchhalter ueber der Palette; `None` = keine Bestellung.
    palast: Option<Palast>,
    /// Schluessel des Palasts — aendert er sich, wird neu gebaut.
    palast_key: Option<PalastSchluessel>,
    /// UV-Spannen je Quell-Mesh (konservativer Bedarf); gecacht.
    pal_uv_cache: UvSpannen,
    g1_geo_vis: wgpu::BindGroupLayout,
    pipe_geometry_vis: Option<wgpu::RenderPipeline>,
    g_vis0: wgpu::BindGroupLayout,
    g_vis1: wgpu::BindGroupLayout,
    csm_vis: Option<wgpu::ComputePipeline>,
    /// Die beiden Pipeline-Layouts des Sichtpuffer-Pfads — sie naehern
    /// `set_vis_graph`, das bei Graph-Bindung nur Modul und Pipelines
    /// neu baut (die Bind-Layouts bleiben gueltig).
    layout_geo_vis: wgpu::PipelineLayout,
    layout_vis_cs: wgpu::PipelineLayout,
    /// Schluessel des zuletzt geladenen Sichtpuffer-Geometrie-Satzes
    /// (Zeiger, Stamp, Vertex- und Indexzahl) — aendert er sich, werden
    /// Schluessel-, Offset-, Identitaets- und Pool-Puffer neu gefuellt.
    vis_geo_key: (usize, u64, usize, usize),
    /// Schluessel der zuletzt geladenen Material-Platte (Zeiger, Zahl).
    vis_mat_key: (usize, usize),
    /// Pass-Indizes aus der Graph-Deklaration, per Name aufgeloest —
    /// der Schatten-Knoten existiert nur bei Aktivierung, feste
    /// Konstanten wuerden bei Abschaltung umnummerieren.
    idx_cull: usize,
    idx_geometry: usize,
    idx_shadow: Option<usize>,
    idx_pshadow: Option<usize>,
    idx_temporal: Option<usize>,
    idx_gdr: usize,
    idx_msl: usize,
    idx_vis: usize,
    idx_hiz: usize,
    idx_light: usize,
    idx_tone: usize,
    idx_sdfgi: Option<usize>,
    idx_froxel: Option<usize>,
    idx_easu: Option<usize>,
    idx_rcas: Option<usize>,
    /// Upscale-Einstellung, fuer die diese Zustaende gebaut wurden.
    upscale: Option<DeferredUpscale>,
    /// Render-Graph (Box 5): die Deklaration der Kette und ihr
    /// kompilierter Ablauf — der Executor in `render` folgt ihm.
    graph: RenderGraph,
    compiled: CompiledGraph,
    /// Die Pass-Namen des zuletzt ausgefuehrten Ablaufs — Beweiskanal
    /// fuer den Graph-Test: der Executor folgt dem Plan, nicht dem Code.
    last_order: Vec<String>,
    /// Display-Groesse (RCAS-Ziel); `size` ist die interne Groesse.
    display: (u32, u32),
    /// Interne Ziel-Groesse (bei Upscale = display / scale).
    size: (u32, u32),
}

impl Deferred {
    // Das Konfigurations-Schaltbrett der Kette: ein Argument je
    // Feature-Stufe — ein Params-Struct ersparte Clippy eine Zeile,
    // kostete aber jede Neubau-Stelle einen Literal-Block.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        inner: &Inner,
        upscale: Option<DeferredUpscale>,
        shadow: Option<DeferredShadow>,
        pshadow: Option<DeferredPointShadow>,
        temporal: Option<DeferredTemporal>,
        gdr: bool,
        msl: bool,
        vis: bool,
        vis_graph: Option<&str>,
        sdfgi: Option<u32>,
        froxel: Option<[u32; 3]>,
    ) -> Self {
        let device = &inner.device;
        // Der Graph haengt an Upscale-, Schatten-, Punktlicht-Schatten-,
        // Temporal-, Getrieben-, Meshlet-, Sichtpuffer-, GI- und
        // Nebel-Entscheidung: gleiche Deklaration => gleicher
        // kompilierter Ablauf (Box 5).
        let (graph, compiled) = build_graph(
            upscale.is_some(),
            shadow.is_some(),
            pshadow.is_some(),
            temporal.is_some(),
            gdr,
            msl,
            vis,
            sdfgi.is_some(),
            froxel.is_some(),
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("re-deferred"),
            source: wgpu::ShaderSource::Wgsl(DEFERRED_SHADER.into()),
        });

        // g0: Kamera-Uniform (beide Passes teilen sich das Layout).
        let g0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g0-cam"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        // g1 (Geometrie): Batch-Uniform.
        let g1_geo = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g1-batch"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        // g2 (Geometrie-Haut): Bone-Block wie im Vorwärtspfad, aber in
        // einer eigenen Bind-Gruppe — im geteilten Modul belegt
        // @group(1) @binding(3) schon den Lighting-Sampler, und
        // Modul-Deklarationen sind gruppenweit eindeutig.
        let g2_bones = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g2-bones"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        // unhäutete Batches zeigen auf den gemeinsamen n=0-Block —
        // identisch zum Vorwärts-Präzedenzfall, Bild bitgleich.
        let bone_identity_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("d-bones-identity-bind"),
            layout: &g2_bones,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: inner.bone_identity.as_entire_binding(),
            }],
        });
        // g1 (Lighting): drei G-Buffer-Textures (textureLoad, nicht
        // gefiltert) + Sampler-Platzhalter.
        let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let g1_light = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g1-light"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // Cluster-Lichter: Depth-Textur, Cluster-Uniform,
                // Licht-Listen und Licht-Daten (Storage, nur lesend).
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // Shadow 2.0: Depth-Array-Map, Compare-Sampler und
                // Shadow-Uniform. Die Eintraege existieren immer — ohne
                // Schatten-Pass zaehlt das Uniform die Kaskaden auf null
                // und der Shader frueh aus (ein Layout pro Pipeline,
                // nicht eines pro Konfiguration).
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 11,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // Shadow 2.0 clustered: Atlas-Matrizen (storage), Depth-
                // Array-Map, Compare-Sampler und Punktlicht-Uniform. Wie
                // bei der Sonne existieren die Eintraege immer — ohne
                // Konfiguration zaehlt das Uniform Slots = 0.
                wgpu::BindGroupLayoutEntry {
                    binding: 12,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 13,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 14,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 15,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // SDF-GI (M6, Box 2 Live): Sammel-Raster und GI-Uniform.
                // Die Eintraege existieren immer — ohne GI-Pass steht
                // enabled = 0 im Uniform und der Shader frueh aus; das
                // Raster bleibt ein 1×1-Schwarz-Platzhalter.
                wgpu::BindGroupLayoutEntry {
                    binding: 16,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 17,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // Foxel-Nebel (M6, Box 3): Nebel-Uniform und das
                // Injektions-Raster als Array-Textur. Wie bei GI und
                // Schatten: Eintraege existieren immer — ohne Bestellung
                // steht enabled = 0 im Uniform und der Marsch frueh aus.
                wgpu::BindGroupLayoutEntry {
                    binding: 20,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 23,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        // g0 (Tonemap): HDR-Textur + Post-Uniform (eigene Pipeline-Layout-
        // Gruppe, der Pass braucht keine Kamera).
        let g_post = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g0-post"),
            entries: &[
                tex_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        // g_cull (Compute): Cluster-Uniform + Licht-Daten + Listen-Ziel.
        let g_cull = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g-cull"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let cam_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-cam-uni"),
            size: std::mem::size_of::<CamUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cam_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("d-cam-bind"),
            layout: &g0,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: cam_buf.as_entire_binding(),
            }],
        });
        let post_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-post-uni"),
            size: std::mem::size_of::<PostUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("d-point"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let (w, h) = inner.size;
        // Formel der schwachen Stufe: intern mit 1/scale rendern, FSR1 füllt danach
        // das Display-Ziel. Ohne Upscale sind beide Größen gleich. Der
        // temporale Upscaler (M5, Desktop-Stufe) nutzt denselben
        // temporale Upscaler (M5, Desktop-Stufe) nutzt denselben
        // Internal-Reflex — seine Akkumulation schreibt direkt in
        // Display-Größe, darum gewinnt temporal vor upscale.
        let factor = match (temporal, upscale) {
            (Some(t), _) => t.scale.max(1),
            (None, Some(u)) => u.scale.max(1),
            (None, None) => 1,
        };
        let (iw, ih) = ((w / factor).max(1), (h / factor).max(1));
        // Das Tone-Mapping-Ausgangsziel: bei temporal ist es die
        // Display-Groesse (d-tonemap liest das Display-grosse Tup-Ziel),
        // sonst die interne Groesse (bei FSR1 schaelt EASU sie hoch).
        let (fw, fh) = if temporal.is_some() { (w, h) } else { (iw, ih) };
        // Im Sichtpuffer-Betrieb schreibt `cs_vis` gb0/gb1 als Storage —
        // die Nutzung kommt nur dann dazu (die Kette ohne vis bleibt bei
        // ihren bisherigen Ausgaben). gb2 ausgenommen: Storage ist auf
        // Rg16Float verboten, die Velocity malt der Fragment-Shader.
        let gb_x = if vis {
            wgpu::TextureUsages::STORAGE_BINDING
        } else {
            wgpu::TextureUsages::empty()
        };
        let gb0 = Self::tex(device, iw, ih, "gb0", wgpu::TextureFormat::Rgba8Unorm, gb_x);
        let gb1 = Self::tex(device, iw, ih, "gb1", wgpu::TextureFormat::Rgba8Unorm, gb_x);
        let gb2 = Self::tex(
            device,
            iw,
            ih,
            "gb2",
            wgpu::TextureFormat::Rg16Float,
            wgpu::TextureUsages::empty(),
        );
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("d-depth"),
            size: wgpu::Extent3d {
                width: iw.max(1),
                height: ih.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            // RENDER_ATTACHMENT (Geometrie-Pass) + TEXTURE_BINDING
            // (Lighting-Pass rekonstruiert die Sichttiefe) + COPY_SRC
            // (Readback fuer den Pixel-Diff-Test).
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        // Ziel des Tone-Mapping-Passes: sRGB wie der Forward-Offscreen-
        // Pfad, damit read_deferred_rgba() das Endergebnis liefert. Bei
        // Upscale naehrt es zusaetzlich den EASU-Pass — AMD verlangt
        // display-kodierte Eingabe, also die rohen (sRGB-dekodierten)
        // Bytes ueber eine Rgba8Unorm-Rohansicht (view_formats).
        let final_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("d-final"),
            size: wgpu::Extent3d {
                width: fw.max(1),
                height: fh.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
        });
        // HDR-Ziel des Lighting-Passes: RGBA32F statt RGBA16F, weil
        // wgpu das Sampeln von 16F-Targets die instabile f16-Feature
        // abverlangt — 32F laeuft ueberall (auch Software-Adapter/CI)
        // und die Testgroesse ist Speicher-egal. Desktop-Tier darf spaeter
        // auf 16F wechseln (Format ist eine Profil-Entscheidung, M13).
        let hdr = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("d-hdr"),
            size: wgpu::Extent3d {
                width: iw.max(1),
                height: ih.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let gb0_view = gb0.create_view(&wgpu::TextureViewDescriptor::default());
        let gb1_view = gb1.create_view(&wgpu::TextureViewDescriptor::default());
        let gb2_view = gb2.create_view(&wgpu::TextureViewDescriptor::default());
        let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
        let final_view = final_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let hdr_view = hdr.create_view(&wgpu::TextureViewDescriptor::default());

        // ── Temporaler Upscaler (M5, Desktop-Stufe) ────────────────────
        // Zwei History-Ziele in Display-Groesse im Ping-Pong: der Pass
        // schreibt das eine und liest das andere; das Tone-Mapping
        // bindet zyklisch das frisch beschriebene. Rgba32Float, weil
        // die Akkumulation im linearen HDR Raum passiert (Kern-Semantik
        // aus re_render::tupscale). Ohne Konfiguration bleibt ein
        // 1×1-Duo als Bind-Attrappe — das Layout haengt nicht an der
        // Entscheidung, der Graph der Pass sehr wohl.
        let (tw, th) = if temporal.is_some() {
            (w.max(1), h.max(1))
        } else {
            (1, 1)
        };
        let mk_tup = || {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("d-tup-hist"),
                size: wgpu::Extent3d {
                    width: tw,
                    height: th,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let tup_tex = [mk_tup(), mk_tup()];
        let tup_view = [
            tup_tex[0].create_view(&wgpu::TextureViewDescriptor::default()),
            tup_tex[1].create_view(&wgpu::TextureViewDescriptor::default()),
        ];
        let tup_uni_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-tup-uni"),
            size: std::mem::size_of::<TemporalUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // g_tup: Quelle (internes HDR), History, Uniform, Velocity-
        // Kanal — alle per textureLoad (nicht gefiltert), damit die
        // manuelle Bilinearkette des Kerns Zug-fuer-Zug gilt.
        let tup_tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let g_tup = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g-tup"),
            entries: &[
                tup_tex_entry(0),
                tup_tex_entry(1),
                tup_tex_entry(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        // Ping-Pong-Bindings: tup_bind[i] liest die History [i^1] und
        // das aktuelle interne HDR; geschrieben wird Ziel [i].
        let tup_bind: [wgpu::BindGroup; 2] = [0, 1].map(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("d-tup-bind"),
                layout: &g_tup,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&hdr_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&tup_view[i ^ 1]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: tup_uni_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&gb2_view),
                    },
                ],
            })
        });

        // Cluster-Buffer fuer die Lighting-Pipeline (M5, Box 2). Die
        // Licht-Listen haben Fixed-Stride je Cluster; die Licht-Daten
        // wachsen bei Bedarf ( lights_cap ). Groessen hier minimal —
        // render() schreibt nur so viel, wie die Frame-Lichter fuellen.
        let cluster_count =
            iw.max(1).div_ceil(CLUSTER_TILE) * ih.max(1).div_ceil(CLUSTER_TILE) * CLUSTER_SLICES;
        let cluster_uni_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-cluster-uni"),
            size: std::mem::size_of::<ClusterUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cluster_lights_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-cluster-lights"),
            size: (cluster_count * CLUSTER_CAP * 4) as u64,
            // Der Compute-Pass schreibt die Listen, der Test liest sie.
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let lights_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-lights"),
            size: std::mem::size_of::<LightGpu>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let post_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("d-post-bind"),
            layout: &g_post,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&hdr_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: post_buf.as_entire_binding(),
                },
            ],
        });
        // Temporal-Varianten des Tone-Mapping-Bindings: sie lesen statt
        // des internen HDR das frisch beschriebene History-Ziel [i].
        let post_bind_t: [wgpu::BindGroup; 2] = [0, 1].map(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("d-post-bind-tup"),
                layout: &g_post,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&tup_view[i]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: post_buf.as_entire_binding(),
                    },
                ],
            })
        });

        // ── FSR1 (M5, Box 3) ───────────────────────────────────────────
        // EASU und RCAS hängen hinters Tone-Mapping; beide lesen per
        // textureLoad (nicht gefiltert) und brauchen je ein Uniform.
        let fsr_tex_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let fsr_uni_entry = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let g_fsr = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g-fsr"),
            entries: &[fsr_tex_entry, fsr_uni_entry],
        });
        // Die Display-Ziele und Bindings entstehen nur bei Upscale —
        // ohne Skala gibt es keine Kette (final_tex ist das Endergebnis).
        // EASU und RCAS teilen sich Layout und Uniform (max_bind_groups=4):
        // die Bind-Groups unterscheiden sich nur in der Quelle an binding 0.
        let (easu_tex, easu_view, rcas_tex, rcas_view, fsr_bind, rcas_bind) =
            if let Some(u) = upscale {
                let con = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-fsr-con"),
                    size: std::mem::size_of::<FsrCon>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let sk = [iw as f32 / w.max(1) as f32, ih as f32 / h.max(1) as f32];
                // FsrEasuCon + FsrRcasCon in einem Upload — die Blende
                // -> linear-Zahl ist dieselbe wie in der CPU-Referenz.
                inner.queue.write_buffer(
                    &con,
                    0,
                    pod_bytes(&FsrCon {
                        sk,
                        ofs: [0.5 * sk[0] - 0.5, 0.5 * sk[1] - 0.5],
                        sharp: (-u.sharpness_stops).exp2(),
                        _pad: 0.0,
                    }),
                );
                let mk = |label: &str| {
                    let t = device.create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width: w.max(1),
                            height: h.max(1),
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING
                            | wgpu::TextureUsages::COPY_SRC,
                        view_formats: &[],
                    });
                    let v = t.create_view(&wgpu::TextureViewDescriptor::default());
                    (t, v)
                };
                let (easu_tex, easu_view) = mk("d-easu");
                let (rcas_tex, rcas_view) = mk("d-rcas");
                // EASU liest das interne Ziel als ROH-Bytes-Ansicht: die
                // sRGB-Kurve bleibt stehen, die AMD-Kette verlangt sie.
                let final_raw = final_tex.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(wgpu::TextureFormat::Rgba8Unorm),
                    ..Default::default()
                });
                let fsr_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("d-fsr-bind"),
                    layout: &g_fsr,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&final_raw),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: con.as_entire_binding(),
                        },
                    ],
                });
                let rcas_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("d-rcas-bind"),
                    layout: &g_fsr,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&easu_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: con.as_entire_binding(),
                        },
                    ],
                });
                (
                    Some(easu_tex),
                    Some(easu_view),
                    Some(rcas_tex),
                    Some(rcas_view),
                    Some(fsr_bind),
                    Some(rcas_bind),
                )
            } else if let Some(t) = temporal {
                // Temporalpfad: nur RCAS — es schärft den display-grossen
                // Tone-Mapping-Frames hinter der Akkumulation. EASU entfällt
                // (die Akkumulation hat bereits hochskaliert), das
                // Uniform carries nur die Blende, sk/ofs sind ohne Träger.
                let con = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-fsr-con"),
                    size: std::mem::size_of::<FsrCon>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                inner.queue.write_buffer(
                    &con,
                    0,
                    pod_bytes(&FsrCon {
                        sk: [1.0, 1.0],
                        ofs: [0.0, 0.0],
                        sharp: (-t.sharpness_stops).exp2(),
                        _pad: 0.0,
                    }),
                );
                let rcas_tex = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("d-rcas"),
                    size: wgpu::Extent3d {
                        width: w.max(1),
                        height: h.max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                let rcas_view = rcas_tex.create_view(&wgpu::TextureViewDescriptor::default());
                // Quelle ist das Tone-Mapping-Ergebnis in Display-Groesse,
                // als ROH-Bytes-Ansicht — dieselbe display-kodierte
                // Anlieferung wie der EASU-Eingang der FSR1-Kette.
                let final_raw = final_tex.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(wgpu::TextureFormat::Rgba8Unorm),
                    ..Default::default()
                });
                let rcas_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("d-rcas-bind-tup"),
                    layout: &g_fsr,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&final_raw),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: con.as_entire_binding(),
                        },
                    ],
                });
                (
                    None,
                    None,
                    Some(rcas_tex),
                    Some(rcas_view),
                    None,
                    Some(rcas_bind),
                )
            } else {
                (None, None, None, None, None, None)
            };

        // ── Shadow 2.0 (M5) ────────────────────────────────────────────
        // Die Map ist display-unabhaengig (eigene feste Kantenlaenge) —
        // ohne Schatten-Konfiguration genuegt eine Mini-Dummy-Map: das
        // Lighting-Layout bindet die Eintraege immer, der Shader liest
        // sie nur, wenn das Uniform Kaskaden zaehlt.
        let smap = shadow.map(|s| s.map_size.max(16)).unwrap_or(16);
        let ncasc = shadow.map(|s| s.cascades.clamp(1, 4)).unwrap_or(1);
        let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("d-shadow-map"),
            size: wgpu::Extent3d {
                width: smap,
                height: smap,
                depth_or_array_layers: ncasc as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        // Das View immer als Array ausweisen: eine 1-Schicht-Textur hätte
        // sonst automatisch D2 — das Lighting-Layout verlangt D2Array.
        let shadow_view = shadow_tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let shadow_layers: Vec<wgpu::TextureView> = (0..ncasc as u32)
            .map(|i| {
                shadow_tex.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: i,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        // Compare-Sampler: wgpu vergleicht `Referenz COMPARE Texel` —
        // LessEqual heißt `Referenz <= Texel` und ist damit exakt die
        // Richtung von compare_bilinear im CPU-Kern (beleuchtet, wer
        // näher am Licht liegt als der nächste Blocker); Klemmung wie
        // dessen Rand.
        let shadow_cmp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("d-shadow-cmp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        // Je Kaskade ein CamUni-Uniform: der Geometrie-Vertexshader
        // bleibt, was er ist — der Tiefen-Pass schiebt ihm einfach die
        // Licht-Matrix als view_proj unter.
        let shadow_cams: Vec<(wgpu::Buffer, wgpu::BindGroup)> = (0..ncasc)
            .map(|_| {
                let buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-shadow-cam"),
                    size: std::mem::size_of::<CamUni>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("d-shadow-cam-bind"),
                    layout: &g0,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buf.as_entire_binding(),
                    }],
                });
                (buf, bind)
            })
            .collect();
        let shadow_uni_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-shadow-uni"),
            size: std::mem::size_of::<ShadowUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // Shadow 2.0 clustered: das Punktlicht-Atlas — sechs Gesichter je
        // Slot in einer Depth-Array-Textur (Schicht = Slot · 6 + Gesicht),
        // dazu die Gesichtsmatrizen als Storage, ein Uniform und je
        // Gesichts-Schicht eine CamUni-Kamera (der Tiefen-Pass bleibt
        // unangetastet — er bekommt nur eine andere view_proj). Ohne
        // Konfiguration existieren Mini-Dummys; das Lighting-Layout
        // bindet die Eintraege immer, das Uniform zaehlt dann Slots = 0.
        let ps_slots = pshadow.map(|p| p.lights_max.clamp(1, 4)).unwrap_or(1);
        let ps_face = pshadow.map(|p| p.face_size.max(16)).unwrap_or(16);
        let ps_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("d-pshadow-map"),
            size: wgpu::Extent3d {
                width: ps_face,
                height: ps_face,
                depth_or_array_layers: (ps_slots * 6) as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let ps_view = ps_tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let ps_layers: Vec<wgpu::TextureView> = (0..(ps_slots * 6) as u32)
            .map(|i| {
                ps_tex.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: i,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let ps_mats_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-pshadow-mats"),
            size: (ps_slots * 6 * std::mem::size_of::<[[f32; 4]; 4]>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ps_uni_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-pshadow-uni"),
            size: std::mem::size_of::<PointShadowUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ps_cams: Vec<(wgpu::Buffer, wgpu::BindGroup)> = (0..ps_slots * 6)
            .map(|_| {
                let buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-pshadow-cam"),
                    size: std::mem::size_of::<CamUni>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("d-pshadow-cam-bind"),
                    layout: &g0,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buf.as_entire_binding(),
                    }],
                });
                (buf, bind)
            })
            .collect();

        let layout_geo = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-geo"),
            bind_group_layouts: &[Some(&g0), Some(&g1_geo), Some(&g2_bones)],
            immediate_size: 0,
        });
        let layout_light = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-light"),
            bind_group_layouts: &[Some(&g0), Some(&g1_light)],
            immediate_size: 0,
        });
        let layout_tonemap = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-tonemap"),
            bind_group_layouts: &[Some(&g_post)],
            immediate_size: 0,
        });

        let pipe_geometry = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("d-geometry"),
            layout: Some(&layout_geo),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_geometry"),
                compilation_options: Default::default(),
                // Haut-Slots dazu: vs_geometry consumes joints/weights
                // (n=0-Block = Bind-Pose, Bild bitgleich zu vorher).
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vtx>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &crate::FORWARD_ATTRS,
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_geometry"),
                compilation_options: Default::default(),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rg16Float,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
            }),
            multiview_mask: None,
            cache: None,
        });

        // Schatten-Tiefen-Pass: derselbe Geometrie-Vertexshader, keine
        // Farbziele, nur Depth-Write — die Licht-Matrix kommt als
        // view_proj aus dem Kaskaden-Uniform (Layout wie der
        // Geometrie-Pass, beide Bind-Groups passen unveraendert).
        let pipe_shadow = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("d-shadow"),
            layout: Some(&layout_geo),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_geometry"),
                compilation_options: Default::default(),
                // Der Schatten-Werfer teilt den Vertexshader — damit
                // folgt der Schatten der Häutung automatisch.
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vtx>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &crate::FORWARD_ATTRS,
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });

        let pipe_light = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("d-light"),
            layout: Some(&layout_light),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_light"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba32Float,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let pipe_tonemap = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("d-tonemap"),
            layout: Some(&layout_tonemap),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_tonemap"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        // Temporaler Upscaler-Pass (nur im Plan, wenn temporal an ist):
        // fullscreen-Dreieck, ein Display-Pixel pro Fragment, Ziel ist
        // das jeweilige History-Ziel in Rgba32Float.
        let layout_temporal = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-tup"),
            bind_group_layouts: &[Some(&g_tup)],
            immediate_size: 0,
        });
        let pipe_temporal = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("d-temporal"),
            layout: Some(&layout_temporal),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_tup"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba32Float,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let layout_cull = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-cull"),
            bind_group_layouts: &[Some(&g_cull)],
            immediate_size: 0,
        });
        let pipe_cull = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("d-cull"),
            layout: Some(&layout_cull),
            module: &module,
            entry_point: Some("cs_cull"),
            compilation_options: Default::default(),
            cache: None,
        });

        // FSR1-Pipelines: Vollbild-Dreiecke, ein Ziel, kein Blend —
        // dieselbe Bauform wie der Tone-Mapping-Pass.
        let layout_fsr = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-fsr"),
            bind_group_layouts: &[Some(&g_fsr)],
            immediate_size: 0,
        });
        let pipe_fsr = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("d-easu"),
            layout: Some(&layout_fsr),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_easu"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let layout_rcas = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-rcas"),
            bind_group_layouts: &[Some(&g_fsr)],
            immediate_size: 0,
        });
        let pipe_rcas = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("d-rcas"),
            layout: Some(&layout_rcas),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_rcas"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        // ── GPU-getriebener Draw-Pfad (Box 3) ──────────────────────────
        // Pipelines und Puffer werden immer gebaut (billig); Graph-Knoten
        // und Executor-Zweige laufen nur im Getrieben-Modus. Der
        // Adapter-Daumen: ein Multi-Draw-Indirect-Aufruf fuer alle
        // Mesh-Schubladen braucht MULTI_DRAW_INDIRECT_COUNT (nativ);
        // ohne ihn zaehlt der Executor die indirecten Aufrufe einzeln
        // ab — gleiche GPU-seitige Argumente, nur mehr API-Rufs.
        let gdr_multi = device
            .features()
            .contains(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT);
        let uni_dst = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let st_dst = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let gdr_cmd_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-gdr-cmd"),
            size: std::mem::size_of::<GdrCmdUni>() as u64,
            usage: uni_dst,
            mapped_at_creation: false,
        });
        let gdr_bases_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-gdr-bases"),
            size: (GDR_MAX_MESHES * std::mem::size_of::<u32>()) as u64,
            usage: st_dst,
            mapped_at_creation: false,
        });
        // Arg-Puffer fixed auf GDR_MAX_MESHES Schubladen (16 × 20 Byte,
        // API-Layout); STORAGE fuer die Compute-Atomik, INDIRECT fuer
        // den Draw, COPY_SRC fuer den Spiegel-Readback des Tests.
        let gdr_args_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-gdr-args"),
            size: (GDR_MAX_MESHES * std::mem::size_of::<GdrArgPod>()) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::INDIRECT
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let gdr_table_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-gdr-table"),
            size: std::mem::size_of::<GdrInstPod>() as u64,
            usage: st_dst,
            mapped_at_creation: false,
        });
        let gdr_list_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-gdr-list"),
            size: (64 * std::mem::size_of::<u32>()) as u64,
            usage: st_dst | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let gdr_vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-gdr-verts"),
            size: std::mem::size_of::<Vtx>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let gdr_ibuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-gdr-indices"),
            size: 4,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Layouts und Pipelines: die Geometrie-Pipeline des Getrieben-
        // Pfads tauscht das Batch-Uniform gegen Instanz-Tabelle und
        // sichtbare Liste (beide Vertex; das Material laeuft als
        // Interpolator mit) — Ziel- und Depth-Formate sind dieselben wie
        // beim klassischen Pass, damit beide Pfade kanalgleich schreiben.
        let g1_geo_gdr = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g1-gdr"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout_geo_gdr = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-geo-gdr"),
            bind_group_layouts: &[Some(&g0), Some(&g1_geo_gdr)],
            immediate_size: 0,
        });
        let pipe_geometry_gdr = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("d-geometry-gdr"),
            layout: Some(&layout_geo_gdr),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_geometry_gdr"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vtx>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &crate::VERTEX_ATTRS,
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_geometry_gdr"),
                compilation_options: Default::default(),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rg16Float,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
            }),
            multiview_mask: None,
            cache: None,
        });
        let st_ro = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let st_rw = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: false },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let u_buf = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let tex_f = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let g_gdr = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g-gdr"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: u_buf,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: st_rw,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: st_ro,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: st_rw,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: tex_f,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: st_ro,
                    count: None,
                },
            ],
        });
        let layout_gdr = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-gdr"),
            bind_group_layouts: &[Some(&g_gdr)],
            immediate_size: 0,
        });
        let pipe_gdr = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("d-gdr"),
            layout: Some(&layout_gdr),
            module: &module,
            entry_point: Some("cs_gdr"),
            compilation_options: Default::default(),
            cache: None,
        });
        // ── Meshlet-Pfad (M19, Box 1) ────────────────────────────────
        // Dieselbe Bauart eine Feinstufe tiefer: cs_msl entscheidet je
        // (Instanz, Meshlet)-Paar, die Argument-Puffer wachsen mit der
        // Meshlet-Zahl (kein festes Schubladen-Kontingent wie beim
        // Maschen-Pfad). Instanz-Tabelle und Geometrie-Pipeline werden
        // geteilt: cs_msl liest dieselbe Tabelle, der Geometrie-Pass
        // dieselben Shader — Kanal-Paritaet aus der Bauart.
        let g_msl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g-msl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: u_buf,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: st_rw,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: st_ro,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: st_rw,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: tex_f,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: st_ro,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: st_ro,
                    count: None,
                },
            ],
        });
        let layout_msl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-msl"),
            bind_group_layouts: &[Some(&g_msl)],
            immediate_size: 0,
        });
        let pipe_msl = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("d-msl"),
            layout: Some(&layout_msl),
            module: &module,
            entry_point: Some("cs_msl"),
            compilation_options: Default::default(),
            cache: None,
        });
        let msl_cmd_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-msl-cmd"),
            size: std::mem::size_of::<MslCmdUni>() as u64,
            usage: uni_dst,
            mapped_at_creation: false,
        });
        // Desc- und Mesh-Tabelle: statisch je Geoemetrie-Schluessel,
        // wachsen bei Bedarf; Initiale Groessen = ein Datensatz.
        let msl_desc_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-msl-desc"),
            size: std::mem::size_of::<MslDescPod>() as u64,
            usage: st_dst,
            mapped_at_creation: false,
        });
        let msl_mesh_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-msl-mesh"),
            size: std::mem::size_of::<MslMeshPod>() as u64,
            usage: st_dst,
            mapped_at_creation: false,
        });
        // Arg-Puffer: 20-Byte-Records je Meshlet (API-Layout), STORAGE
        // fuer die Compute-Atomik, INDIRECT fuer den Draw, COPY_SRC fuer
        // den Spiegel-Readback des Tests.
        let msl_args_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-msl-args"),
            size: std::mem::size_of::<GdrArgPod>() as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::INDIRECT
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let msl_list_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-msl-list"),
            size: 4,
            usage: st_dst | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let msl_vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-msl-verts"),
            size: std::mem::size_of::<Vtx>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let msl_ibuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-msl-indices"),
            size: 4,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // ── Sichtpuffer-Pfad (M19, Box 2) ──────────────────────────────
        // Geometrie-Zeichnung ins R32Uint-Wort plus Tiefe (`vis_vs`/
        // `vis_fs`) und Materialisierung per `cs_vis`. Der Shader-Text
        // ist der genaehte Deferred-Text — mit dem gebundenen
        // Materialprogramm zwischen den Graph-Marken gespleisst,
        // sonst der ehrliche Neutralwert. Die Pipelines entstehen nur
        // bei bestellter Konfiguration; ohne sie bleiben die Puffer 4
        // Byte grosse Bind-Attrappen (wie beim Tup-Ping-Pong).
        let vis_text = match vis_graph {
            Some(t) => deferred_graph_quelle(t),
            None => DEFERRED_SHADER.to_string(),
        };
        let vis_graph_hash = crate::fnv64(&vis_text);
        let vis_module = vis.then(|| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("re-deferred-vis"),
                source: wgpu::ShaderSource::Wgsl(vis_text.clone().into()),
            })
        });
        let vis_tex = Self::tex(
            device,
            iw,
            ih,
            "d-vis",
            wgpu::TextureFormat::R32Uint,
            wgpu::TextureUsages::empty(),
        );
        let vis_view = vis_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let vis_gb0_w = gb0.create_view(&wgpu::TextureViewDescriptor::default());
        let vis_gb1_w = gb1.create_view(&wgpu::TextureViewDescriptor::default());
        // Seiten-Palast (M19, Kiste 5): zunachst die 128×128×1-Weiss-
        // Attrappe ein Slot-Gruppe — ein Frame mit Bestellung ersetzt
        // Arrangement und Tabelle (Schluessel prueft mit). Die
        // Tabelle beginnt als einzelner Fehlseiten-Eintrag.
        let vis_pal_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("d-vis-pal"),
            size: wgpu::Extent3d {
                width: 128,
                height: 128,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        inner.queue.write_texture(
            vis_pal_tex.as_image_copy(),
            &[255u8; 128 * 128 * 4],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(128 * 4),
                rows_per_image: Some(128),
            },
            wgpu::Extent3d {
                width: 128,
                height: 128,
                depth_or_array_layers: 1,
            },
        );
        let vis_pal_view = vis_pal_tex.create_view(&wgpu::TextureViewDescriptor {
            label: Some("d-vis-pal-view"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let vis_pal_tab_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-vis-pal-tab"),
            size: 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let vis_key_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-vis-keys"),
            size: 4,
            usage: wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let vis_voff_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-vis-voff"),
            size: 4,
            usage: st_dst,
            mapped_at_creation: false,
        });
        let vis_ibuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-vis-ident"),
            size: 4,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let vis_pool_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-vis-pool"),
            size: std::mem::size_of::<VtxVisPod>() as u64,
            usage: st_dst,
            mapped_at_creation: false,
        });
        let vis_mat_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-vis-mats"),
            size: std::mem::size_of::<VisMatPod>() as u64,
            usage: st_dst,
            mapped_at_creation: false,
        });
        let vis_uni_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-vis-uni"),
            size: std::mem::size_of::<VisUniPod>() as u64,
            usage: uni_dst,
            mapped_at_creation: false,
        });
        // Geometrie-Bindung des Sicht-Pfads: Tabelle und Liste des
        // Getrieben-Asts (0,1) plus Offset-Tabelle und Pool (3,4) —
        // dieselben Slots wie die Storage-Seite, nur im Vertex-Stadium.
        let vtx_ro = |count: u32| wgpu::BindGroupLayoutEntry {
            binding: count,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let g1_geo_vis = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g1-vis"),
            entries: &[vtx_ro(0), vtx_ro(1), vtx_ro(2), vtx_ro(3), vtx_ro(4)],
        });
        let layout_geo_vis = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-geo-vis"),
            bind_group_layouts: &[Some(&g0), Some(&g1_geo_vis)],
            immediate_size: 0,
        });
        let pipe_geometry_vis = vis_module
            .as_ref()
            .map(|m| make_pipe_geometry_vis(device, &layout_geo_vis, m));
        // Compute-Bindung von `cs_vis`: Kamera, Arg-Saetze, Tabelle,
        // Liste und Desk (geteilte Slots mit `cs_msl`) plus Uniform,
        // Schluessel, Platte, Sichtpuffer, drei Storage-Ziele, Palette
        // und Nichtfilter-Sampler.
        let st_ro_c = |b: u32| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let g_vis0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g-vis0"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: u_buf,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: st_rw,
                    count: None,
                },
                st_ro_c(2),
                // Die Liste ist als Modulglobales read_write (cs_msl
                // beschreibt sie) — `cs_vis` liest sie nur, das Layout
                // muss trotzdem die Schreib-Klasse des Globalen tragen.
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: st_rw,
                    count: None,
                },
                st_ro_c(5),
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: u_buf,
                    count: None,
                },
                st_ro_c(8),
                st_ro_c(9),
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 11,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 12,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 14,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        // RGBA8 ist nicht-filterbares Float — getastet
                        // wird ohnehin nur per textureLoad (naechster
                        // Texel in Ganzzahl-Rechnerei), kein
                        // Hardware-Filter-Versprechen.
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                st_ro_c(16),
            ],
        });
        let g_vis1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g-vis1"),
            entries: &[st_ro_c(3), st_ro_c(4)],
        });
        let layout_vis_cs = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-vis"),
            bind_group_layouts: &[Some(&g_vis0), Some(&g_vis1)],
            immediate_size: 0,
        });
        let csm_vis = vis_module
            .as_ref()
            .map(|m| make_csm_vis(device, &layout_vis_cs, m));
        // Hi-Z-Layout: Depth-Quelle (Level 1) und Pyramiden-Quelle
        // (Level >= 2) sind getrennte Bindings; geschrieben wird ueber
        // EINE Storage-Binding, deren View je Level auf das Ziel-Mip
        // zeigt — dreizehn Storage-Texturen je Stage waeren gegen die
        // downlevel-Limits des Adapters.
        let g_hiz = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g-hiz"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: u_buf,
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::R32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: tex_f,
                    count: None,
                },
            ],
        });
        let layout_hiz = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-hiz"),
            bind_group_layouts: &[Some(&g_hiz)],
            immediate_size: 0,
        });
        let pipe_hiz = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("d-hiz"),
            layout: Some(&layout_hiz),
            module: &module,
            entry_point: Some("cs_hiz"),
            compilation_options: Default::default(),
            cache: None,
        });
        // Hi-Z-Pyramide: Kette nach wgpu-Mip-Treue — Level l ist dort
        // `max(1, basis >> l)` (FLOOR-Halbierung, höchstens
        // floor(log2(max(w,h)))+1 Stufen). Die ceil-Kette ließ 640×360
        // mit „mip level count 11 is invalid" abbrechen und schob bei
        // 512×288 die Sentinel-Kopie über eine Mip-Kante (BUG-001).
        // Level 0 nur Träger der Lesbarkeit; Beschrieben werden
        // 1..=hiz_max_mip. Der CPU-Spiegel `HiZPyramid` halbiert ceil —
        // bei Potenzen fallen beide Regeln zusammen; bei Nicht-Potenzen
        // verliert die GPU-Stufe höchstens eine Randzeile, was das
        // Cull konservativ hält (unerreichbare Texel ⇒ sichtbar).
        let (mut hw, mut hh) = (iw.max(1), ih.max(1));
        let mut hz_levels = 1u32;
        while !(hw == 1 && hh == 1) && hz_levels < 14 {
            hw = (hw >> 1).max(1);
            hh = (hh >> 1).max(1);
            hz_levels += 1;
        }
        let hiz_max_mip = (hz_levels - 1).min(13);
        let hiz_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("d-hiz"),
            size: wgpu::Extent3d {
                width: iw.max(1),
                height: ih.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: hz_levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // Initial 1.0 (= fern): die erste Frame-Occlusion prüft gegen
        // eine durchlässige Pyramide — konservativ nichts verdeckt.
        for l in 0..hz_levels {
            let lw = (iw.max(1) >> l).max(1);
            let lh = (ih.max(1) >> l).max(1);
            let ones = vec![1.0f32; (lw * lh) as usize];
            inner.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &hiz_tex,
                    mip_level: l,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                pod_vec_bytes(&ones),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(lw * 4),
                    rows_per_image: Some(lh),
                },
                wgpu::Extent3d {
                    width: lw,
                    height: lh,
                    depth_or_array_layers: 1,
                },
            );
        }
        let hiz_out_views: Vec<wgpu::TextureView> = (0..hz_levels)
            .map(|l| {
                hiz_tex.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: l,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let hiz_src_view = hiz_tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2),
            ..Default::default()
        });
        // Je Level ein Uniform (framekonstant) und eine Bind-Group,
        // Level 0 abwaerts als Tiefen-Kopie. Die Source-View reicht nur
        // bis Level l-1: der Validator faendelt Storage-Schreibziel und
        // Lese-View nach Mip-Bereichen — eine Voll-View am Schreiblevel
        // selbst waere ein Konflikt. Fuer Level 0 (Schreibziel mip 0)
        // zeigt die Source darum auf das tiefste Level — der Shader
        // liest sie dort nie.
        let mut hiz_binds: Vec<wgpu::BindGroup> = Vec::new();
        for l in 0..=hiz_max_mip {
            let uni = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("d-hiz-uni"),
                size: std::mem::size_of::<HizUniPod>() as u64,
                usage: uni_dst,
                mapped_at_creation: false,
            });
            inner.queue.write_buffer(
                &uni,
                0,
                pod_bytes(&HizUniPod {
                    dims: [iw.max(1) as f32, ih.max(1) as f32],
                    level: l,
                    _p: [0; 3],
                }),
            );
            let out = &hiz_out_views[l as usize];
            let src_base = if l == 0 {
                // Schreibziel mip 0 — Source-View aufs tiefste Level legen
                // (wird im Level-0-Zweig des Shaders nicht gelesen).
                hiz_max_mip.max(1).min(hz_levels - 1)
            } else {
                0
            };
            let src_count = if l == 0 { 1 } else { l };
            let src_view = hiz_tex.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: src_base,
                mip_level_count: Some(src_count),
                dimension: Some(wgpu::TextureViewDimension::D2),
                ..Default::default()
            });
            let entries = vec![
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uni.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(out),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                },
            ];
            hiz_binds.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("d-hiz-bind"),
                layout: &g_hiz,
                entries: &entries,
            }));
        }

        // ── SDF-GI-Stufe (M6, Box 2 Live) ──────────────────────────────
        // Niederauflösungs-Strahlungs-Raster (1/gi_scale der internen
        // Größe) plus Uniform und Primitive-Storage. Die Pipeline
        // existiert immer; ohne GI-Konfiguration steht enabled = 0 im
        // Uniform und `d-light` überspringt den Term — dasselbe Muster
        // wie bei den Schatten-Layouts.
        let gi_scale = sdfgi.unwrap_or(1).max(1);
        let giw = (iw.max(1).div_ceil(gi_scale)).max(1);
        let gih = (ih.max(1).div_ceil(gi_scale)).max(1);
        let gi_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("d-gi"),
            size: wgpu::Extent3d {
                width: giw,
                height: gih,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                // d-rthw: der Hardware-Zweig liefert das Raster per
                // Queue-Upload (Aenderung nur an der Usage, nie am Bild).
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let gi_view = gi_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let gi_uni_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-gi-uni"),
            size: std::mem::size_of::<GiUniPod>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Anfangs aus: enabled = 0, Raster schwarz — die Kette verhält
        // sich wie vor der GI-Stufe, bis ein Frame die Stufe bestellt.
        inner
            .queue
            .write_buffer(&gi_uni_buf, 0, pod_bytes(&GiUniPod::default()));
        let gi_prims_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-gi-prims"),
            size: 64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let g_eintrag = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let g_tex = || wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let g_uni = || wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let g0_gi = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g0-gi"),
            entries: &[g_eintrag(0, g_uni())],
        });
        let g1_gi = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g1-gi"),
            entries: &[
                // dieselben G-Buffer-Reads wie fs_light (surface_at) …
                g_eintrag(0, g_tex()),
                g_eintrag(1, g_tex()),
                g_eintrag(2, g_tex()),
                g_eintrag(
                    5,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                // … plus cinfo für die Rekonstruktion, das Sammel-Raster
                // als Storage-Schreibziel (b19 — b16 waere der Lesetextur
                // der Light-Pipeline vorbehalten), GI-Uniform und
                // Primitive.
                g_eintrag(6, g_uni()),
                g_eintrag(
                    19,
                    wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                ),
                g_eintrag(17, g_uni()),
                g_eintrag(
                    18,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let layout_gi = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-gi"),
            bind_group_layouts: &[Some(&g0_gi), Some(&g1_gi)],
            immediate_size: 0,
        });
        let pipe_sdfgi = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("d-sdfgi"),
            layout: Some(&layout_gi),
            module: &module,
            entry_point: Some("cs_sdfgi"),
            compilation_options: Default::default(),
            cache: None,
        });

        // ── Foxel-Nebel-Stufe (M6, Box 3) ──────────────────────────────
        // 2D-Array-Raster (X·Y je Schicht, eine Schicht je Tiefenlage —
        // Kopien und Readback laufen über den bewährten Schicht-Kanal),
        // Uniform und Licht-Storage. Die Pipeline existiert immer; ohne
        // Bestellung steht enabled = 0 im Uniform und `d-light`
        // überspringt den Marsch — dasselbe Muster wie bei der GI-Stufe.
        let [gfx, gfy, gfz] = froxel.unwrap_or([1, 1, 2]);
        let [gfx, gfy, gfz] = [gfx.max(1), gfy.max(1), gfz.max(2)];
        let fog_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("d-froxel"),
            size: wgpu::Extent3d {
                width: gfx,
                height: gfy,
                depth_or_array_layers: gfz,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        // Der Default-View einer D2-Textur wäre 2D — der Shader (b23)
        // und das schichtweise Readback brauchen die Array-Ansicht.
        let fog_view = fog_tex.create_view(&wgpu::TextureViewDescriptor {
            label: Some("d-froxel-view"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        // Haelfte B des Ping-Pongs — dieselbe Groesse, dieselbe Nutzung.
        let fog_tex_b = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("d-froxel-tex-b"),
            size: wgpu::Extent3d {
                width: gfx,
                height: gfy,
                depth_or_array_layers: gfz,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let fog_view_b = fog_tex_b.create_view(&wgpu::TextureViewDescriptor {
            label: Some("d-froxel-view-b"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let fog_uni_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-fog-uni"),
            size: std::mem::size_of::<FogUniPod>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let fog_lights_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-fog-lights"),
            size: (std::mem::size_of::<FogLightPod>() * 16) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let fog_spots_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-fog-spots"),
            size: (std::mem::size_of::<FogSpotPod>() * 8) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Anfangs aus: enabled = 0, Raster schwarz — die Kette verhält
        // sich wie vor der Nebelstufe, bis ein Frame die Stufe bestellt.
        inner
            .queue
            .write_buffer(&fog_uni_buf, 0, pod_bytes(&FogUniPod::default()));
        let g0_froxel = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g0-froxel"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let g1_froxel = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("d-g1-froxel"),
            entries: &[
                // die Nebel-Lichter wohnen auf b21 (Welt-Raum — die
                // Ketten-Lichter auf b8 leben im View-Raum und dürfen
                // hier nicht wiederverwendet werden), das
                // Foxel-Uniform auf b20 (trägt auch near/far — cinfo
                // wird im Injektions-Kernel nicht gebraucht).
                g_eintrag(20, g_uni()),
                g_eintrag(
                    21,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                g_eintrag(
                    22,
                    wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba32Float,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                    },
                ),
                // Kegel-Produzenten (Lichtschaechte) wohnen auf b24.
                g_eintrag(
                    24,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                // Vergangenheit des temporalen Accumulators auf b25 —
                // die Injektion laedt sie und mischt in b22 hinein.
                wgpu::BindGroupLayoutEntry {
                    binding: 25,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let layout_froxel = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("d-layout-froxel"),
            bind_group_layouts: &[Some(&g0_froxel), Some(&g1_froxel)],
            immediate_size: 0,
        });
        let pipe_froxel = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("d-froxel"),
            layout: Some(&layout_froxel),
            module: &module,
            entry_point: Some("cs_froxel"),
            compilation_options: Default::default(),
            cache: None,
        });

        // Pass-Indizes aus der Deklaration, per Name aufgeloest — mit
        // Schatten-Knoten verschieben sich die Indizes der Folge-Pässe,
        // feste Konstanten haetten dafuer umnummerieren muessen.
        let pass_idx = |name: &str| graph.passes().iter().position(|p| p.name == name);
        let idx_cull = pass_idx("d-cull").expect("d-cull ist deklariert");
        let idx_geometry = pass_idx("d-geometry").expect("d-geometry ist deklariert");
        let idx_shadow = pass_idx("d-shadow");
        let idx_pshadow = pass_idx("d-pshadow");
        let idx_temporal = pass_idx("d-temporal");
        let idx_light = pass_idx("d-light").expect("d-light ist deklariert");
        let idx_tone = pass_idx("d-tonemap").expect("d-tonemap ist deklariert");
        let idx_easu = pass_idx("d-easu");
        let idx_rcas = pass_idx("d-rcas");
        let idx_sdfgi = pass_idx("d-sdfgi");
        let idx_froxel = pass_idx("d-froxel");
        let idx_gdr = pass_idx("d-gdr").unwrap_or(usize::MAX);
        let idx_msl = pass_idx("d-msl").unwrap_or(usize::MAX);
        let idx_vis = pass_idx("d-vis").unwrap_or(usize::MAX);
        let idx_hiz = pass_idx("d-hiz").unwrap_or(usize::MAX);

        Self {
            cam_buf,
            cam_bind,
            g1_geo,
            gb0,
            gb0_view,
            gb1,
            gb1_view,
            gb2,
            gb2_view,
            depth,
            depth_view,
            final_tex,
            final_view,
            hdr,
            hdr_view,
            post_buf,
            post_bind,
            g1_light,
            sampler,
            cluster_uni_buf,
            cluster_lights_buf,
            lights_buf,
            lights_cap: 1,
            sdfgi: sdfgi.map(|s| s.max(1)),
            gi_tex,
            gi_view,
            gi_uni_buf,
            gi_prims_buf,
            gi_prims_cap: 16,
            g0_gi,
            g1_gi,
            pipe_sdfgi,
            froxel: froxel.map(|g| [g[0].max(1), g[1].max(1), g[2].max(2)]),
            fog_tex,
            fog_view,
            fog_tex_b,
            fog_view_b,
            fog_par: 0,
            fog_hist: false,
            fog_slot: 0,
            fog_uni_buf,
            fog_lights_buf,
            fog_lights_cap: 16,
            fog_spots_buf,
            fog_spots_cap: 8,
            g0_froxel,
            g1_froxel,
            pipe_froxel,
            g_cull,
            pipe_cull,
            pipe_geometry,
            g2_bones,
            bone_identity_bind,
            pipe_light,
            pipe_tonemap,
            g_fsr,
            pipe_fsr,
            pipe_rcas,
            easu_tex,
            easu_view,
            rcas_tex,
            rcas_view,
            fsr_bind,
            rcas_bind,
            shadow_tex,
            shadow_view,
            shadow_layers,
            shadow_cmp,
            shadow_cams,
            shadow_uni_buf,
            pipe_shadow,
            shadow,
            ps_tex,
            ps_view,
            ps_layers,
            ps_mats_buf,
            ps_uni_buf,
            ps_cams,
            pshadow,
            tup_tex,
            tup_view,
            tup_uni_buf,
            pipe_temporal,
            tup_bind,
            post_bind_t,
            temporal,
            tup_frame: 0,
            gdr_enabled: gdr,
            gdr_multi,
            gdr_cmd_buf,
            gdr_bases_buf,
            gdr_args_buf,
            gdr_table_buf,
            gdr_list_buf,
            gdr_mesh_key: Vec::new(),
            gdr_ranges: Vec::new(),
            gdr_vbuf,
            gdr_ibuf,
            g1_geo_gdr,
            pipe_geometry_gdr,
            g_gdr,
            pipe_gdr,
            g_hiz,
            pipe_hiz,
            hiz_tex,
            hiz_src_view,
            hiz_max_mip,
            hiz_binds,
            gdr_geo_bind: None,
            gdr_last_meshes: 0,
            gdr_last_instances: 0,
            msl_enabled: msl,
            msl_cmd_buf,
            msl_desc_buf,
            msl_mesh_buf,
            msl_args_buf,
            msl_list_buf,
            msl_vbuf,
            msl_ibuf,
            msl_geo_key: (0, 0, 0, 0),
            g_msl,
            pipe_msl,
            msl_last_msls: 0,
            msl_last_list: 0,
            msl_last_instances: 0,
            vis_enabled: vis,
            vis_graph_hash,
            vis_graph: vis_graph.map(|s| s.to_string()),
            vis_key_buf,
            vis_voff_buf,
            vis_ibuf,
            vis_pool_buf,
            vis_mat_buf,
            vis_uni_buf,
            vis_tex,
            vis_view,
            vis_gb0_w,
            vis_gb1_w,
            vis_pal_tex,
            vis_pal_view,
            vis_pal_tab_buf,
            palast: None,
            palast_key: None,
            pal_uv_cache: (0, 0, Vec::new()),
            g1_geo_vis,
            pipe_geometry_vis,
            g_vis0,
            g_vis1,
            csm_vis,
            layout_geo_vis,
            layout_vis_cs,
            vis_geo_key: (0, 0, 0, 0),
            vis_mat_key: (0, 0),
            idx_cull,
            idx_geometry,
            idx_shadow,
            idx_pshadow,
            idx_temporal,
            idx_gdr,
            idx_msl,
            idx_vis,
            idx_hiz,
            idx_light,
            idx_tone,
            idx_sdfgi,
            idx_froxel,
            idx_easu,
            idx_rcas,
            upscale,
            graph,
            compiled,
            last_order: Vec::new(),
            display: (w.max(1), h.max(1)),
            size: (iw.max(1), ih.max(1)),
        }
    }

    fn tex(
        device: &wgpu::Device,
        w: u32,
        h: u32,
        label: &str,
        format: wgpu::TextureFormat,
        extra: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w.max(1),
                height: h.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | extra,
            view_formats: &[],
        })
    }

    /// Ein Frame: der kompilierte Graph plant die Pässe (Cull,
    /// Geometrie, Lighting, Tone-Mapping, FSR1 bei Upscale), der
    /// Executor baut sie in genau dieser Reihenfolge auf dem Encoder.
    /// Ruft vorher `resize` auf, wenn die Display-Größe wechselt.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render(
        &mut self,
        inner: &mut Inner,
        camera: &Camera,
        batches: &[DeferredBatch],
        hdr: DeferredHdr,
        lights: &[DeferredLight],
        gdr: Option<&GdrFrame>,
        sdfgi: Option<DeferredSdfGi<'_>>,
        froxel: Option<DeferredFroxel<'_>>,
        rthw: Option<DeferredRtGi<'_>>,
    ) -> Result<(), GfxError> {
        if self.display != inner.size {
            self.resize(inner);
        }
        // Kiste 4: Messrunde der Pass-Zeitnehmer stempeln (None = Uhr
        // schweigt oder eine Runde ist noch unterwegs — dann malt die
        // Kette diesen Frame ehrlich ungestempelt, Bit für Bit gleich).
        let runde = inner.passclock.heben();
        let post = hdr.to_uni()?;
        let vp = camera.view_proj();
        let mut cam = CamUni {
            view_proj: crate::mat4(vp),
            light_dir_time: [
                inner.licht_dir[0],
                inner.licht_dir[1],
                inner.licht_dir[2],
                inner.licht_phase,
            ],
            inv_view_proj: crate::mat4(vp.inverse()),
            eye: CamUni::eye_of(camera),
            relief: [0.0, 0.0, 1.0, 0.0],
            feuchte: [0.0, 0.0, 1.0, 0.0],
            schaum: [0.0, 0.0, 1.0, 0.0],
        };
        // ── Temporaler Upscaler: Jitter in die Kamera, Uniform in den ──
        // Pass. Der Subpixel-Versatz des Halton-Musters (Kern
        // `re_render::jitter`) wird NDC-post-multipliziert — Geometrie-,
        // Lighting- und Culling-Pass sehen dieselbe gejitterte Kamera,
        // und die Inverse folgt konsistent. `ping` ist die Paritaet des
        // History-Ziels, das dieser Frame beschreibt.
        let ping = match self.temporal {
            Some(t) => {
                let pattern = JitterPattern::new(t.jitter_frames.max(1));
                let frame = self.tup_frame;
                let (iw, ih) = self.size;
                let (dw, _) = self.display;
                let [jx, jy] = pattern.offset_ndc(frame, [iw, ih]);
                let shift = glam::Mat4::from_translation(glam::Vec3::new(jx, jy, 0.0));
                cam.view_proj = crate::mat4(shift * vp);
                cam.inv_view_proj = crate::mat4(vp.inverse() * shift.inverse());
                let off = pattern.offset(frame);
                // Absolute Jitter-Phase in internen Pixeln (NDC-Sicht,
                // y hoch) — der Shader zieht den aktuellen Tap damit auf
                // die unjitterte Akkumulations-Rasterung und kippt fuer
                // das Framebuffer-Raster (y runter) die y-Komponente.
                // Reprojektion der History traegt nur noch die Velocity.
                let tuni = TemporalUni {
                    dims: [
                        iw as f32 / dw.max(1) as f32,
                        if frame > 0 { 1.0 } else { 0.0 },
                        0.0,
                        0.0,
                    ],
                    filt: [t.blend, t.box_k, t.box_extend, 0.0],
                    jp: [off[0], off[1], 0.0, 0.0],
                };
                inner
                    .queue
                    .write_buffer(&self.tup_uni_buf, 0, pod_bytes(&tuni));
                (frame % 2) as usize
            }
            None => 0,
        };
        inner.queue.write_buffer(&self.cam_buf, 0, pod_bytes(&cam));
        inner
            .queue
            .write_buffer(&self.post_buf, 0, pod_bytes(&post));
        // Sichtpuffer (M19, Box 2): Rastermass und Hintergrundfarben —
        // `cs_vis` schreibt in die drei Ziele genau die Werte, die im
        // Maschen-Pfad der Clear stellte (1/255-quantisiert, M16-
        // Doktrin: Kanal-Paritaet statt Naeherung).
        if self.vis_enabled {
            let (vw, vh) = self.size;
            let c = camera.clear_color;
            let (pw, ph, pgx, pgy) = match &self.palast {
                Some(p) => (p.width, p.height, p.gx, p.gy),
                None => (1, 1, 1, 1),
            };
            let uni = VisUniPod {
                size: [vw as f32, vh as f32],
                _pa: [0.0; 2],
                clear0: [q_clear(c[0]), q_clear(c[1]), q_clear(c[2]), q_clear(c[3])],
                clear1: [q_clear(c[0]), q_clear(c[1]), q_clear(c[2]), q_clear(c[3])],
                has_graph: u32::from(self.vis_graph.is_some()),
                pal_w: pw,
                pal_h: ph,
                pal_gx: pgx,
                pal_gy: pgy,
                _pb: [0; 3],
            };
            inner
                .queue
                .write_buffer(&self.vis_uni_buf, 0, pod_bytes(&uni));
        }

        // ── Shadow 2.0: Kaskaden-Aufteilung und Light-Space-Fits laufen ──
        // pro Frame auf der CPU (dieselben Kern-Aufrufe wie im Test —
        // `CascadeSetup` + `fit_cascade` mit Texel-Snapping). Der
        // Schatten-Werfer-Pass bekommt je Kaskade die Licht-Matrix als
        // view_proj, die Lighting-Matrix-Tabelle, Grenzen und Bias.
        let dr = camera.depth_range();
        if self.shadow.is_some() && dr.is_none() {
            return Err(GfxError::Device(
                "kaskadierte Schatten brauchen eine Perspektiv-Kamera".into(),
            ));
        }
        let mut suni = ShadowUni {
            light_view_proj: [[[0.0; 4]; 4]; 4],
            bounds: [[0.0; 4]; 2],
            params: [0.0; 4],
        };
        if let Some(s) = self.shadow {
            let (near, far_cam) = dr.unwrap_or((0.1, 4000.0));
            let setup = CascadeSetup::new(s.cascades, near, far_cam.min(s.range), s.lambda);
            // Die Lichtrichtung zeigt zum Licht — der Kern will die
            // Fallrichtung (M18 Kiste 1: zur Laufzeit die Sonne der
            // Weltuhr, Vorgabe bleibt LIGHT_DIR).
            let fall = -glam::Vec3::new(inner.licht_dir[0], inner.licht_dir[1], inner.licht_dir[2])
                .normalize();
            let bounds = setup.boundaries();
            for (i, &v) in bounds.iter().enumerate().take(5) {
                suni.bounds[i / 4][i % 4] = v;
            }
            for (ci, range) in setup.cascade_ranges().iter().enumerate() {
                let fit = fit_cascade(*range, &camera.view, &camera.proj, fall, s.map_size, true);
                // Hochkant gespiegelt hochladen: der Rasterizer schreibt
                // NDC y = +1 in Zeile 0 der Textur, der CPU-Kern indiziert
                // Zeilen aber mit v = (y + 1) / 2. Mit negierter y-Zeile
                // liegt die Map in der Kern-Konvention vor (Zeile 0 = v 0)
                // — Readback und Compare-Sampler treffen denselben Texel.
                let lvp = flip_y(crate::mat4(fit.light_view_proj));
                suni.light_view_proj[ci] = lvp;
                let scu = CamUni {
                    view_proj: lvp,
                    light_dir_time: [0.0; 4],
                    inv_view_proj: [[0.0; 4]; 4],
                    eye: [0.0; 4],
                    relief: [0.0, 0.0, 1.0, 0.0],
                    feuchte: [0.0, 0.0, 1.0, 0.0],
                    schaum: [0.0, 0.0, 1.0, 0.0],
                };
                inner
                    .queue
                    .write_buffer(&self.shadow_cams[ci].0, 0, pod_bytes(&scu));
            }
            suni.params = [setup.count as f32, s.bias_constant, s.bias_slope, 0.0];
        }
        inner
            .queue
            .write_buffer(&self.shadow_uni_buf, 0, pod_bytes(&suni));

        // ── Shadow 2.0 clustered: Atlas-Slot-Vergabe und Gesichts-Matrizen ──
        // laufen pro Frame auf der CPU — dieselben Kern-Aufrufe wie im
        // Test (`PointShadowFit::face_view_proj`). Vergabe in
        // Lichtreihenfolge: die ersten `lights_max` Lichter mit
        // `cast_shadow` bekommen Slot 0.., alle anderen bleiben
        // unbeschattet (Slot-Rohwert 0).
        let mut ps_slots_used = 0usize;
        let mut light_shadows: Vec<[f32; 4]> = lights.iter().map(|_| [0.0; 4]).collect();
        let mut puni = PointShadowUni { params: [0.0; 4] };
        if let Some(p) = self.pshadow {
            let max = p.lights_max.clamp(1, PS_MAX_SLOTS);
            let mut mats: Vec<[[f32; 4]; 4]> = Vec::with_capacity(max * 6);
            let mut cam_writes: Vec<(usize, CamUni)> = Vec::with_capacity(max * 6);
            for (i, l) in lights.iter().enumerate() {
                if !l.cast_shadow || ps_slots_used >= max {
                    continue;
                }
                let pos = glam::Vec3::from_array(l.position);
                let fit = PointShadowFit::new(pos, p.near, l.range);
                for f in 0..6 {
                    // Hochkant gespiegelt hochladen — dieselbe
                    // Zeilen-Konvention wie im Kaskaden-Pass (flip_y):
                    // Readback und Compare-Sampler treffen den Texel des
                    // Kerns, der Shader-UV-Bezug spiegelt zurueck.
                    let m = flip_y(crate::mat4(fit.face_view_proj(f)));
                    mats.push(m);
                    cam_writes.push((
                        ps_slots_used * 6 + f,
                        CamUni {
                            view_proj: m,
                            light_dir_time: [0.0; 4],
                            inv_view_proj: [[0.0; 4]; 4],
                            eye: [0.0; 4],
                            relief: [0.0, 0.0, 1.0, 0.0],
                            feuchte: [0.0, 0.0, 1.0, 0.0],
                            schaum: [0.0, 0.0, 1.0, 0.0],
                        },
                    ));
                }
                light_shadows[i] = [
                    ps_slots_used as f32 + 1.0,
                    l.position[0],
                    l.position[1],
                    l.position[2],
                ];
                ps_slots_used += 1;
            }
            if !mats.is_empty() {
                inner
                    .queue
                    .write_buffer(&self.ps_mats_buf, 0, pod_vec_bytes(&mats));
            }
            for (idx, cu) in cam_writes {
                inner
                    .queue
                    .write_buffer(&self.ps_cams[idx].0, 0, pod_bytes(&cu));
            }
            puni.params = [ps_slots_used as f32, p.bias_constant, p.bias_slope, 0.0];
        }
        inner
            .queue
            .write_buffer(&self.ps_uni_buf, 0, pod_bytes(&puni));

        // ── Geclusterte Lichter: Das Culling uebernimmt der GPU-Compute-
        // Pass `cs_cull` (gespiegeltes cluster_view_aabb +
        // sphere_intersects_aabb aus re_render::cluster). Der CPU-Kern
        // `cull_lights` bleibt als Referenz im Test — der
        // Listen-Vergleich beweist die Gleichheit Index-fuer-Index. ──────
        let (w, h) = self.size;
        if !lights.is_empty() && dr.is_none() {
            return Err(GfxError::Device(
                "geclusterte Lichter brauchen eine Perspektiv-Kamera".into(),
            ));
        }
        let (near, far) = dr.unwrap_or((0.1, 4000.0));
        let grid = ClusterGrid::for_render_size([w, h], CLUSTER_TILE, CLUSTER_SLICES, near, far);
        let mut bounds = [[0.0f32; 4]; 3];
        for s in 0..grid.slice_count() {
            let (a, b) = grid.slice_bounds(s).unwrap_or((near, far));
            bounds[s as usize / 4][s as usize % 4] = a;
            bounds[(s as usize + 1) / 4][(s as usize + 1) % 4] = b;
        }
        let cuni = ClusterUni {
            tiles_x: grid.tiles_x,
            tiles_y: grid.tiles_y,
            slices: grid.slice_count(),
            light_count: lights.len() as u32,
            near,
            far,
            proj_a: camera.proj.x_axis.x,
            proj_b: camera.proj.y_axis.y,
            width: w,
            height: h,
            tile_size: CLUSTER_TILE,
            n_bounds: grid.slice_count() + 1,
            bounds,
        };
        // Licht-Daten in den View-Raum — dieselbe Transformation wie im
        // CPU-Referenzculling, die GPU prueft nur noch Kugel gegen Zelle.
        // Das Schatten-Feld (Welt-Position + Slot) bleibt weltfest —
        // die Atlas-Matrizen sind es auch.
        let lgs: Vec<LightGpu> = lights
            .iter()
            .zip(light_shadows.iter())
            .map(|(l, sh)| {
                let vp = camera.view.transform_point3(glam::Vec3::new(
                    l.position[0],
                    l.position[1],
                    l.position[2],
                ));
                LightGpu {
                    pos_range: [vp.x, vp.y, vp.z, l.range],
                    color_intensity: [l.color[0], l.color[1], l.color[2], l.intensity],
                    shadow: *sh,
                }
            })
            .collect();
        if lights.len() > self.lights_cap {
            self.lights_cap = lights.len();
            self.lights_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("d-lights"),
                size: (self.lights_cap * std::mem::size_of::<LightGpu>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        inner
            .queue
            .write_buffer(&self.cluster_uni_buf, 0, pod_bytes(&cuni));
        if !lgs.is_empty() {
            inner
                .queue
                .write_buffer(&self.lights_buf, 0, pod_vec_bytes(&lgs));
        }

        // ── SDF-GI (M6, Box 2 Live): Uniform und Primitive pro Frame ────────
        // Dieselben Kern-Typen wie im Parity-Tor (tests/sdf.rs) — der
        // marchende Code im Frame ist der genaehte sdf_common.wgsl,
        // keine zweite Implementierung. Ohne bestellte Stufe zaehlt das
        // Uniform enabled = 0 und `d-light` laesst den Term weg.
        let gi_scale_u = self.sdfgi.unwrap_or(1).max(1);
        let giw = (w.div_ceil(gi_scale_u)).max(1);
        let gih = (h.div_ceil(gi_scale_u)).max(1);
        let guni = match sdfgi {
            Some(g) => {
                let t = g.cfg.trace;
                GiUniPod {
                    n_prims: g.scene.prims.len() as u32,
                    gw: giw,
                    gh: gih,
                    scale: gi_scale_u,
                    eps_hit: t.eps_hit,
                    eps_step: t.eps_step,
                    tmax: t.tmax,
                    max_steps: t.max_steps,
                    n_dirs: g.cfg.n_dirs,
                    full_w: w,
                    full_h: h,
                    enabled: 1.0,
                    ambient: g.cfg.ambient,
                    strength: g.strength,
                    origin_offset: g.origin_offset,
                    // Hardware-Bestellung: cs_sdfgi tritt zurueck, das
                    // Raster kommt als Upload (weiter unten im Encoder).
                    rt_on: if rthw.is_some() { 1.0 } else { 0.0 },
                    _pad0: [0.0; 2],
                }
            }
            None => GiUniPod {
                gw: giw,
                gh: gih,
                scale: gi_scale_u,
                full_w: w,
                full_h: h,
                ..Default::default()
            },
        };
        if let Some(g) = sdfgi {
            let words = crate::sdf::pack_prims(g.scene);
            if words.len() > self.gi_prims_cap {
                let cap = words.len().max(16);
                self.gi_prims_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-gi-prims"),
                    size: (cap * 4) as u64,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.gi_prims_cap = cap;
            }
            inner
                .queue
                .write_buffer(&self.gi_prims_buf, 0, pod_vec_bytes(&words));
        }
        inner
            .queue
            .write_buffer(&self.gi_uni_buf, 0, pod_bytes(&guni));
        let gi_bind0 = inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("d-sdfgi-cam"),
            layout: &self.g0_gi,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: self.cam_buf.as_entire_binding(),
            }],
        });
        let gi_bind = inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("d-sdfgi-bind"),
            layout: &self.g1_gi,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&self.gb0_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&self.gb1_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.gb2_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&self.depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: self.cluster_uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 19,
                    resource: wgpu::BindingResource::TextureView(&self.gi_view),
                },
                wgpu::BindGroupEntry {
                    binding: 17,
                    resource: self.gi_uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 18,
                    resource: self.gi_prims_buf.as_entire_binding(),
                },
            ],
        });

        // ── Foxel-Nebel (M6, Box 3): Uniform und Nebel-Lichter pro Frame ───
        // Dieselben Typen wie im Kern (re_render::froxel) — der
        // Injektions-Kernel im Frame ist die Zug-fuer-Zug-Spiegelung,
        // das Parity-Tor (tests/froxel.rs) beweist sie an denselben
        // Werten. Ohne bestellte Stufe zaehlt das Uniform enabled = 0
        // und `d-light` laesst den Marsch weg.
        let [ffx, ffy, ffz] = self.froxel.unwrap_or([1, 1, 2]);
        // Temporaler Accumulator: Ping-Pong-Slot dieses Frames; ohne
        // gueltige Vergangenheit (erster Frame oder Pause) wird hart
        // uebernommen — dieselbe Regel wie `acc_reset` im Shader.
        let temporal = froxel.map(|f| f.temporal).unwrap_or(false);
        let acc_reset = if temporal && !self.fog_hist { 1.0 } else { 0.0 };
        let cur_b = temporal && self.fog_par == 1;
        let (fog_cur, fog_prev) = if cur_b {
            (&self.fog_view_b, &self.fog_view)
        } else {
            (&self.fog_view, &self.fog_view_b)
        };
        let funi = match froxel {
            Some(f) => FogUniPod {
                enabled: 1.0,
                fx: f.grid[0].max(1),
                fy: f.grid[1].max(1),
                fz: f.grid[2].max(2),
                near,
                far,
                plane_y: f.fog.plane_y,
                base_density: f.fog.base_density,
                falloff: f.fog.falloff,
                extinction: f.fog.extinction,
                phase_g: f.fog.phase_g,
                sun_intensity: f.fog.sun_intensity,
                albedo: [f.fog.albedo[0], f.fog.albedo[1], f.fog.albedo[2], 0.0],
                ambient: [f.fog.ambient[0], f.fog.ambient[1], f.fog.ambient[2], 0.0],
                light_count: f.lights.len() as u32,
                fog_start: f.fog.fog_start,
                fog_end: f.fog.fog_end,
                spot_count: f.spots.len() as u32,
                acc_alpha: f.alpha.clamp(0.0, 1.0),
                acc_on: if f.temporal { 1.0 } else { 0.0 },
                acc_reset,
                pad27: 0.0,
                // Wolken-Produzent: Parameterwort fuer Wort — die
                // Spiegelung des Kernblocks in `cs_froxel` liest genau
                // diese Werte (bei `None` ruht der Zweig).
                cloud_on: if f.cloud.is_some() { 1.0 } else { 0.0 },
                cloud_base: f.cloud.map_or(0.0, |c| c.base_y),
                cloud_top: f.cloud.map_or(0.0, |c| c.top_y),
                cloud_band: f.cloud.map_or(1.0, |c| c.band),
                cloud_cover: f.cloud.map_or(0.0, |c| c.coverage),
                cloud_dens: f.cloud.map_or(0.0, |c| c.density),
                cloud_scale: f.cloud.map_or(1.0, |c| c.scale),
                cloud_g: f.cloud.map_or(0.0, |c| c.g),
                cloud_ms: f.cloud.map_or(0.0, |c| c.ms),
                pad37: 0.0,
                pad38: 0.0,
                pad39: 0.0,
                cloud_albedo: f
                    .cloud
                    .map(|c| [c.albedo[0], c.albedo[1], c.albedo[2], 0.0])
                    .unwrap_or([0.0; 4]),
                cloud_seed: f.cloud.map_or(0, |c| c.seed),
                // Wolkenwind: Wort fuer Wort aus dem Wind — wirkt nur
                // zusammen mit der Huelle (ohne Wolke schlaeft der
                // Zweig, ob mit oder ohne Wind).
                wind_on: if f.cloud.is_some() && f.wind.is_some() {
                    1.0
                } else {
                    0.0
                },
                wind_x: f.wind.map_or(0.0, |w| w.wx),
                wind_z: f.wind.map_or(0.0, |w| w.wz),
                wind_zeit: f.wind.map_or(0.0, |w| w.zeit as f32),
                wind_zieh: f.wind.map_or(0.0, |w| w.zieh),
                wind_streck: f.wind.map_or(0.0, |w| w.streckung),
                wind_risse: f.wind.map_or(0.0, |w| w.risse),
                wirbel_on: u32::from(f.wind.is_some_and(|w| w.wirbel.is_some())),
                kernx: f.wind.and_then(|w| w.wirbel).map_or(0.0, |v| v.x),
                kernz: f.wind.and_then(|w| w.wirbel).map_or(0.0, |v| v.z),
                staerke: f.wind.and_then(|w| w.wirbel).map_or(0.0, |v| v.staerke),
                radius: f.wind.and_then(|w| w.wirbel).map_or(0.0, |v| v.radius),
                auge_l: f.wind.and_then(|w| w.wirbel).map_or(0.0, |v| v.auge),
                trichter_l: f.wind.and_then(|w| w.wirbel).map_or(0.0, |v| v.trichter),
                pad59: 0.0,
            },
            None => FogUniPod {
                fx: ffx,
                fy: ffy,
                fz: ffz,
                near,
                far,
                ..Default::default()
            },
        };
        let fps: Vec<FogLightPod> = match froxel {
            Some(f) => f
                .lights
                .iter()
                .map(|l| FogLightPod {
                    pos_range: [l.pos[0], l.pos[1], l.pos[2], l.range],
                    color_intensity: [l.color[0], l.color[1], l.color[2], l.intensity],
                })
                .collect(),
            None => Vec::new(),
        };
        if fps.len() > self.fog_lights_cap {
            let cap = fps.len().max(16);
            self.fog_lights_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("d-fog-lights"),
                size: (cap * std::mem::size_of::<FogLightPod>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.fog_lights_cap = cap;
        }
        if !fps.is_empty() {
            inner
                .queue
                .write_buffer(&self.fog_lights_buf, 0, pod_vec_bytes(&fps));
        }
        // Kegel-Produzenten (Lichtschaechte): dieselbe Wachstums- und
        // Upload-Spur wie die Lichter; die Achse normiert die Shader-
        // Seite mit demselben `normalize` wie der Kern.
        let fspots: Vec<FogSpotPod> = match froxel {
            Some(f) => f
                .spots
                .iter()
                .map(|s| FogSpotPod {
                    pos_range: [s.pos[0], s.pos[1], s.pos[2], s.range],
                    dir_inner: [s.dir[0], s.dir[1], s.dir[2], s.cos_inner],
                    color_intensity: [s.color[0], s.color[1], s.color[2], s.intensity],
                    outer_pad: [s.cos_outer, 0.0, 0.0, 0.0],
                })
                .collect(),
            None => Vec::new(),
        };
        if fspots.len() > self.fog_spots_cap {
            let cap = fspots.len().max(8);
            self.fog_spots_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("d-fog-spots"),
                size: (cap * std::mem::size_of::<FogSpotPod>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.fog_spots_cap = cap;
        }
        if !fspots.is_empty() {
            inner
                .queue
                .write_buffer(&self.fog_spots_buf, 0, pod_vec_bytes(&fspots));
        }
        inner
            .queue
            .write_buffer(&self.fog_uni_buf, 0, pod_bytes(&funi));
        let fog_bind0 = inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("d-froxel-cam"),
            layout: &self.g0_froxel,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: self.cam_buf.as_entire_binding(),
            }],
        });
        let fog_bind = inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("d-froxel-bind"),
            layout: &self.g1_froxel,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 20,
                    resource: self.fog_uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 21,
                    resource: self.fog_lights_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 22,
                    resource: wgpu::BindingResource::TextureView(fog_cur),
                },
                wgpu::BindGroupEntry {
                    binding: 24,
                    resource: self.fog_spots_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 25,
                    resource: wgpu::BindingResource::TextureView(fog_prev),
                },
            ],
        });
        let cull_bind = inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("d-cull-bind"),
            layout: &self.g_cull,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.cluster_uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.lights_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.cluster_lights_buf.as_entire_binding(),
                },
            ],
        });
        let cluster_count = grid.cluster_count();
        // Bind-Group pro Frame: Groessen der Licht-Buffer wechseln mit
        // der Szenen-Lichtzahl; das Anlegen kostet Mikrosekunden.
        let light_bind = inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("d-light-bind"),
            layout: &self.g1_light,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&self.gb0_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&self.gb1_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.gb2_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.post_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&self.depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: self.cluster_uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: self.cluster_lights_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: self.lights_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(&self.shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::Sampler(&self.shadow_cmp),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: self.shadow_uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: self.ps_mats_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 13,
                    resource: wgpu::BindingResource::TextureView(&self.ps_view),
                },
                wgpu::BindGroupEntry {
                    binding: 14,
                    resource: wgpu::BindingResource::Sampler(&self.shadow_cmp),
                },
                wgpu::BindGroupEntry {
                    binding: 15,
                    resource: self.ps_uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 16,
                    resource: wgpu::BindingResource::TextureView(&self.gi_view),
                },
                wgpu::BindGroupEntry {
                    binding: 17,
                    resource: self.gi_uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 20,
                    resource: self.fog_uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 23,
                    resource: wgpu::BindingResource::TextureView(fog_cur),
                },
            ],
        });
        // Ping-Pong fortschreiben — nach dem letzten Lesen der Ansichten:
        // der naechste Frame mischt in die andere Haelfte und liest
        // diese hier als Vergangenheit. Ohne Accumulator gilt Slot 0.
        if temporal {
            self.fog_slot = self.fog_par;
            self.fog_par ^= 1;
            self.fog_hist = true;
        } else {
            self.fog_hist = false;
            self.fog_slot = 0;
        }

        // ── GPU-getriebener Draw-Pfad: Mesh-Packung, Instanz-Tabelle, ──
        // Indirect-Argumente und Culling-Uniform. Die Entscheidungen
        // selbst faellt die GPU (`cs_gdr`); dieser Block liefert nur die
        // Eingaben — die Welt-Huellen computes der CPU-Kern
        // `re_render::gdr::mesh_bounds`, damit Spiegel-Tests dieselbe
        // Mathematik beweisen, die im Adapter laeuft.
        // Getriebener Modus nur ohne Haut-Batches: die Instanz-Tabelle
        // hat (noch) keine Bone-Slots, also zeichnet der klassische
        // Ast — ehrliche Häutung statt stiller Bind-Pose. Der
        // Meshlet-Pfad (M19) ist die Feinstufe des Getrieben-Pfads:
        // gleiche Tabelle, gleicher Wache, eigene Schubladen.
        let bony = batches.iter().any(|b| b.bones.is_some());
        let gdr_active = gdr.is_some() && !self.msl_enabled && !bony;
        let msl_active = gdr.is_some() && self.msl_enabled && !bony;
        let mut gdr_bind: Option<wgpu::BindGroup> = None;
        let mut gdr_n_instances = 0u32;
        let mut gdr_n_mesh = 0u32;
        if let Some(g) = gdr.filter(|_| !self.msl_enabled) {
            if !self.gdr_enabled {
                return Err(GfxError::Device(
                    "Getriebener Frame, aber Deferred ohne GDR-Konfiguration".into(),
                ));
            }
            if g.meshlets.is_some() {
                return Err(GfxError::Device(
                    "Meshlets bestellt, aber Deferred ohne Meshlet-Konfiguration".into(),
                ));
            }
            let n_mesh = g.meshes.len();
            if n_mesh == 0 || n_mesh > GDR_MAX_MESHES {
                return Err(GfxError::Device(format!(
                    "Getriebener Frame braucht 1..{GDR_MAX_MESHES} Meshes, {n_mesh} gegeben"
                )));
            }
            let mut key: Vec<(usize, u64)> = Vec::with_capacity(n_mesh);
            for &m in g.meshes {
                if m.positions.is_empty() || m.indices.is_none() {
                    return Err(GfxError::Device(
                        "Getriebene Meshes muessen Positionen und Indizes haben".into(),
                    ));
                }
                key.push((m as *const Mesh as usize, m.stamp));
            }
            // Mesh-Menge geaendert? Dann neu in EINEN Vertex- und einen
            // Index-Buffer packen — Indirect-Draw teilte sich anders als
            // der per-Batch-Pfad je Aufruf genau ein Gebundenes Paar.
            if key != self.gdr_mesh_key {
                let mut verts: Vec<Vtx> = Vec::new();
                let mut idxs: Vec<u32> = Vec::new();
                let mut ranges: Vec<(u32, u32, u32, glam::Vec3, glam::Vec3)> = Vec::new();
                for &m in g.meshes {
                    let first_index = idxs.len() as u32;
                    let base_vertex = verts.len() as u32;
                    let mut mn = glam::Vec3::splat(f32::MAX);
                    let mut mx = glam::Vec3::splat(f32::MIN);
                    for i in 0..m.positions.len() {
                        let p = glam::Vec3::from(m.positions[i]);
                        mn = mn.min(p);
                        mx = mx.max(p);
                        verts.push(Vtx {
                            pos: m.positions[i],
                            nrm: m
                                .normals
                                .as_ref()
                                .and_then(|ns| ns.get(i).copied())
                                .unwrap_or([0.0, 1.0, 0.0]),
                            uv: m
                                .uvs
                                .as_ref()
                                .and_then(|us| us.get(i).copied())
                                .unwrap_or([0.0, 0.0]),
                            // Deferred-Geometrie haeutet nicht (Box B
                            // haengt am Vorwaertspfad): Gewichte 0.
                            joints: [0; 4],
                            weights: [0.0; 4],
                        });
                    }
                    let indices = m.indices.as_ref().expect("oben geprueft");
                    idxs.extend_from_slice(indices);
                    ranges.push((first_index, indices.len() as u32, base_vertex, mn, mx));
                }
                let vbytes = (verts.len() * std::mem::size_of::<Vtx>()) as u64;
                let ibytes = (idxs.len() * std::mem::size_of::<u32>()) as u64;
                if vbytes > self.gdr_vbuf.size() {
                    self.gdr_vbuf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("d-gdr-verts"),
                        size: vbytes,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                }
                if ibytes > self.gdr_ibuf.size() {
                    self.gdr_ibuf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("d-gdr-indices"),
                        size: ibytes,
                        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                }
                inner
                    .queue
                    .write_buffer(&self.gdr_vbuf, 0, pod_vec_bytes(&verts));
                inner
                    .queue
                    .write_buffer(&self.gdr_ibuf, 0, pod_vec_bytes(&idxs));
                self.gdr_mesh_key = key;
                self.gdr_ranges = ranges;
            }
            // Grundzahlen je Schublade und Listenanfaenge (Prefix-Summe).
            let mut counts = vec![0u32; n_mesh];
            for inst in g.instances {
                if inst.mesh >= n_mesh {
                    return Err(GfxError::Device(
                        "Getriebene Instanz zeigt aus der Mesh-Menge".into(),
                    ));
                }
                counts[inst.mesh] += 1;
            }
            let mut bases = [0u32; GDR_MAX_MESHES];
            let mut total = 0u32;
            for m in 0..n_mesh {
                bases[m] = total;
                total += counts[m];
            }
            // Instanz-Tabelle: Welt-Huelle je Instanz aus dem Kern-Kommando
            // (identische Eckpunkt-Mathematik wie im Spiegel-Test).
            let n_inst = g.instances.len();
            let mut table: Vec<GdrInstPod> = Vec::with_capacity(n_inst);
            for inst in g.instances {
                let (_fi, _ni, _bv, mn, mx) = self.gdr_ranges[inst.mesh];
                let (center, half) = re_render::gdr::mesh_bounds(&inst.world, mn, mx);
                table.push(GdrInstPod {
                    world: crate::mat4(inst.world),
                    aabb_c: [center.x, center.y, center.z, 0.0],
                    aabb_h: [half.x, half.y, half.z, 0.0],
                    albedo: inst.albedo,
                    params: inst.params,
                    mesh: inst.mesh as u32,
                    _p: [0; 3],
                });
            }
            let tbytes = (n_inst * std::mem::size_of::<GdrInstPod>()) as u64;
            if tbytes > self.gdr_table_buf.size() {
                self.gdr_table_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-gdr-table"),
                    size: tbytes,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            // Liste: hochstens eine Stelle je Instanz.
            let lbytes = (n_inst.max(1) * std::mem::size_of::<u32>()) as u64;
            if lbytes > self.gdr_list_buf.size() {
                self.gdr_list_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-gdr-list"),
                    size: lbytes,
                    usage: wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::COPY_DST
                        | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                });
            }
            if n_inst > 0 {
                inner
                    .queue
                    .write_buffer(&self.gdr_table_buf, 0, pod_vec_bytes(&table));
            }
            // Frame-Initial der Indirect-Argumente: API-seitige Laengen
            // und Basen, Sichtbaren-Zaehler null — die Compute-Stage
            // erhoht ihn per atomicAdd auf die Zahl der Sichtbaren.
            let args: Vec<GdrArgPod> = (0..n_mesh)
                .map(|m| {
                    let (fi, ni, bv, _, _) = self.gdr_ranges[m];
                    GdrArgPod {
                        index_count: ni,
                        instance_count: 0,
                        first_index: fi,
                        base_vertex: bv as i32,
                        first_instance: bases[m],
                    }
                })
                .collect();
            inner
                .queue
                .write_buffer(&self.gdr_args_buf, 0, pod_vec_bytes(&args));
            let (iw, ih) = self.size;
            let cmd = GdrCmdUni {
                view_proj: cam.view_proj,
                size: [iw.max(1) as f32, ih.max(1) as f32],
                hiz_eps: g.hiz_epsilon,
                n_instances: n_inst as u32,
                n_mesh: n_mesh as u32,
                hiz_max_mip: self.hiz_max_mip,
                _pa: [0; 2],
            };
            inner
                .queue
                .write_buffer(&self.gdr_cmd_buf, 0, pod_bytes(&cmd));
            inner
                .queue
                .write_buffer(&self.gdr_bases_buf, 0, pod_bytes(&bases));
            gdr_bind = Some(inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("d-gdr-bind"),
                layout: &self.g_gdr,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.gdr_cmd_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.gdr_args_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.gdr_table_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.gdr_list_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&self.hiz_src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: self.gdr_bases_buf.as_entire_binding(),
                    },
                ],
            }));
            self.gdr_geo_bind = Some(inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("d-gdr-geo-bind"),
                layout: &self.g1_geo_gdr,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.gdr_table_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.gdr_list_buf.as_entire_binding(),
                    },
                ],
            }));
            gdr_n_instances = n_inst as u32;
            gdr_n_mesh = n_mesh as u32;
            self.gdr_last_meshes = n_mesh;
            self.gdr_last_instances = n_inst;
        }

        // ── Meshlet-Pfad (M19, Box 1): Pool, Tabellen, Indirect- ──────
        // Initial und Culling-Uniform. Die Entscheidungen faellt die
        // GPU (`cs_msl`); dieser Block liefert die Eingaben — dieselbe
        // Bauart wie der Getrieben-Block eine Feinstufe tiefer. Die
        // Welt-Huelle je Instanz kommt aus `gdr::mesh_bounds` auf der
        // lokalen Mesh-Huelle der Meshlet-Geometrie, damit der
        // Spiegel-Test dieselbe Mathematik beweist.
        let mut msl_bind: Option<wgpu::BindGroup> = None;
        let mut msl_geo_bind: Option<wgpu::BindGroup> = None;
        let mut msl_n_instances = 0u32;
        let mut msl_n = 0u32;
        // Sichtpuffer-Zustand (M19, Box 2): Bindings fuer `cs_vis` und
        // das Rastermass; die Geometrie-Zeichnung benutzt denselben
        // Indirect-Satz wie der Meshlet-Pfad.
        let mut vis_bind0: Option<wgpu::BindGroup> = None;
        let mut vis_bind1: Option<wgpu::BindGroup> = None;
        let mut vis_w = 0u32;
        let mut vis_h = 0u32;
        if let Some(g) = gdr.filter(|_| self.msl_enabled) {
            let Some(geo) = g.meshlets else {
                return Err(GfxError::Device(
                    "Meshlet-Kette ohne Meshlet-Geometrie im Frame".into(),
                ));
            };
            let n_mesh = g.meshes.len();
            if n_mesh == 0 || n_mesh > GDR_MAX_MESHES {
                return Err(GfxError::Device(format!(
                    "Meshlet-Frame braucht 1..{GDR_MAX_MESHES} Meshes, {n_mesh} gegeben"
                )));
            }
            if geo.ranges.len() != n_mesh {
                return Err(GfxError::Device(format!(
                    "Meshlet-Geometrie deckt {} Meshes, Frame nennt {n_mesh}",
                    geo.ranges.len()
                )));
            }
            if geo.descs.is_empty() {
                return Err(GfxError::Device(
                    "Meshlet-Geometrie fuehrt keine Ballen".into(),
                ));
            }
            // Bereiche mustern die Desk-Tabelle maschenmajor in Ordnung:
            // erste Meshlet-ID aufsteigend, lueckenlos bis zur Gesamtzahl.
            let mut expect_first = 0u32;
            for (m, range) in geo.ranges.iter().enumerate() {
                if range.first_msl != expect_first
                    || range
                        .first_msl
                        .checked_add(range.n_msl)
                        .is_none_or(|end| end > geo.descs.len() as u32)
                {
                    return Err(GfxError::Device(format!(
                        "Meshlet-Bereich {m} zeigt ueber die Desk-Tabelle"
                    )));
                }
                expect_first += range.n_msl;
            }
            if expect_first != geo.descs.len() as u32 {
                return Err(GfxError::Device(format!(
                    "Meshlet-Bereiche lassen {} Ballen ohne Mesh",
                    geo.descs.len() as u32 - expect_first
                )));
            }
            // Grundzahlen je Mesh und Listen-Praefix: Kapazitaet je
            // Meshlet = Instanzzahl seines Meshes, list_first = Laufsumme
            // uerber n_msl * count (desk-static, aendert nur die Tabelle).
            let mut counts = vec![0u32; n_mesh];
            for inst in g.instances {
                if inst.mesh >= n_mesh {
                    return Err(GfxError::Device(
                        "Meshlet-Instanz zeigt aus der Mesh-Menge".into(),
                    ));
                }
                counts[inst.mesh] += 1;
            }
            let mut mesh_pods: Vec<MslMeshPod> = Vec::with_capacity(n_mesh);
            let mut list_first = 0u32;
            for (m, range) in geo.ranges.iter().enumerate() {
                mesh_pods.push(MslMeshPod {
                    first_msl: range.first_msl,
                    n_msl: range.n_msl,
                    list_first,
                    count: counts[m],
                });
                list_first = list_first.saturating_add(range.n_msl.saturating_mul(counts[m]));
            }
            let mb = (n_mesh * std::mem::size_of::<MslMeshPod>()) as u64;
            if mb > self.msl_mesh_buf.size() {
                self.msl_mesh_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-msl-mesh"),
                    size: mb,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            inner
                .queue
                .write_buffer(&self.msl_mesh_buf, 0, pod_vec_bytes(&mesh_pods));
            // Pools: aendert sich die Geometrie (Zeiger, Stamp) oder
            // eines ihrer Massen, neu verpacken — Desk-Tabelle,
            // Vertex- und Index-Pool.
            let key = (
                geo as *const re_render::meshlet::MeshletGeometry as usize,
                geo.stamp,
                geo.vertices.len(),
                geo.indices.len(),
            );
            if key != self.msl_geo_key {
                let verts: Vec<Vtx> = geo
                    .vertices
                    .iter()
                    .map(|v| Vtx {
                        pos: v.pos,
                        nrm: v.nrm,
                        uv: v.uv,
                        // Deferred-Geometrie haeutet nicht — Gewichte 0.
                        joints: [0; 4],
                        weights: [0.0; 4],
                    })
                    .collect();
                let descs: Vec<MslDescPod> = geo
                    .descs
                    .iter()
                    .map(|d| MslDescPod {
                        index_offset: d.index_offset,
                        tri_count: d.tri_count,
                        _p: [0; 2],
                        sphere: [d.center.x, d.center.y, d.center.z, d.radius],
                    })
                    .collect();
                let vbytes = (verts.len() * std::mem::size_of::<Vtx>()) as u64;
                let ibytes = (geo.indices.len() * std::mem::size_of::<u32>()) as u64;
                let dbytes = (descs.len() * std::mem::size_of::<MslDescPod>()) as u64;
                if vbytes > self.msl_vbuf.size() {
                    self.msl_vbuf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("d-msl-verts"),
                        size: vbytes,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                }
                if ibytes > self.msl_ibuf.size() {
                    self.msl_ibuf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("d-msl-indices"),
                        size: ibytes,
                        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                }
                if dbytes > self.msl_desc_buf.size() {
                    self.msl_desc_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("d-msl-desc"),
                        size: dbytes,
                        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                }
                inner
                    .queue
                    .write_buffer(&self.msl_vbuf, 0, pod_vec_bytes(&verts));
                inner
                    .queue
                    .write_buffer(&self.msl_ibuf, 0, pod_vec_bytes(&geo.indices));
                inner
                    .queue
                    .write_buffer(&self.msl_desc_buf, 0, pod_vec_bytes(&descs));
                self.msl_geo_key = key;
            }
            // Instanz-Tabelle in dasselbe Pufferfeld wie der
            // Getrieben-Pfad — gleiches Layout, gleiche Huellen-Mathematik.
            let n_inst = g.instances.len();
            let mut table: Vec<GdrInstPod> = Vec::with_capacity(n_inst);
            for inst in g.instances {
                let range = &geo.ranges[inst.mesh];
                let (center, half) =
                    re_render::gdr::mesh_bounds(&inst.world, range.local_min, range.local_max);
                table.push(GdrInstPod {
                    world: crate::mat4(inst.world),
                    aabb_c: [center.x, center.y, center.z, 0.0],
                    aabb_h: [half.x, half.y, half.z, 0.0],
                    albedo: inst.albedo,
                    params: inst.params,
                    mesh: inst.mesh as u32,
                    _p: [0; 3],
                });
            }
            let tbytes = (n_inst * std::mem::size_of::<GdrInstPod>()) as u64;
            if tbytes > self.gdr_table_buf.size() {
                self.gdr_table_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-gdr-table"),
                    size: tbytes,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            if n_inst > 0 {
                inner
                    .queue
                    .write_buffer(&self.gdr_table_buf, 0, pod_vec_bytes(&table));
            }
            // Frame-Initial der Indirect-Argumente je Meshlet:
            // API-seitige Laengen und absolute Offsets in den Pool
            // (base_vertex 0), first_instance = eigene Listenbasis.
            let n_msl = geo.descs.len();
            let args: Vec<GdrArgPod> = geo
                .descs
                .iter()
                .enumerate()
                .map(|(k, d)| {
                    let mp = mesh_pods[d.mesh as usize];
                    GdrArgPod {
                        index_count: 3 * d.tri_count,
                        instance_count: 0,
                        first_index: d.index_offset,
                        base_vertex: 0,
                        first_instance: mp.list_first + (k as u32 - mp.first_msl) * mp.count,
                    }
                })
                .collect();
            let abytes = (n_msl * std::mem::size_of::<GdrArgPod>()) as u64;
            if abytes > self.msl_args_buf.size() {
                self.msl_args_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-msl-args"),
                    size: abytes,
                    usage: wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::INDIRECT
                        | wgpu::BufferUsages::COPY_DST
                        | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                });
            }
            inner
                .queue
                .write_buffer(&self.msl_args_buf, 0, pod_vec_bytes(&args));
            // Liste: hochstens n_msl * count Stellen (Praefix-Summe).
            let lbytes = (list_first.max(1) as usize * std::mem::size_of::<u32>()) as u64;
            if lbytes > self.msl_list_buf.size() {
                self.msl_list_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-msl-list"),
                    size: lbytes,
                    usage: wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::COPY_DST
                        | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                });
            }
            let (iw, ih) = self.size;
            let cmd = MslCmdUni {
                view_proj: cam.view_proj,
                size: [iw.max(1) as f32, ih.max(1) as f32],
                hiz_eps: g.hiz_epsilon,
                n_instances: n_inst as u32,
                n_msl: n_msl as u32,
                hiz_max_mip: self.hiz_max_mip,
                _pa: [0; 2],
            };
            inner
                .queue
                .write_buffer(&self.msl_cmd_buf, 0, pod_bytes(&cmd));
            msl_bind = Some(inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("d-msl-bind"),
                layout: &self.g_msl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.msl_cmd_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.msl_args_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.gdr_table_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.msl_list_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&self.hiz_src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: self.msl_desc_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: self.msl_mesh_buf.as_entire_binding(),
                    },
                ],
            }));
            // Geometrie-Bind: dieselbe Layout-Spur wie der Getrieben-
            // Pfad, nur haengt an binding 1 die Meshlet-Liste. Im
            // Sichtpuffer-Betrieb gilt die eigene Geometrie-Spur des
            // Schluessel-Shaders (Tabelle, Liste, Offset, Pool).
            // Der Upload muss VOR den Bind-Groups laufen: er kann die
            // Puffer neu anlegen, und eine Bind-Gruppe haelt den
            // Buffer, den sie beim Anlegen vorfindet.
            if self.vis_enabled {
                self.upload_vis_state(inner, geo, g)?;
            }
            if self.vis_enabled {
                msl_geo_bind = Some(inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("d-msl-geo-bind-vis"),
                    layout: &self.g1_geo_vis,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.gdr_table_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: self.msl_list_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: self.msl_args_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: self.vis_voff_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: self.vis_pool_buf.as_entire_binding(),
                        },
                    ],
                }));
            } else {
                msl_geo_bind = Some(inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("d-msl-geo-bind"),
                    layout: &self.g1_geo_gdr,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.gdr_table_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: self.msl_list_buf.as_entire_binding(),
                        },
                    ],
                }));
            }
            msl_n_instances = n_inst as u32;
            msl_n = n_msl as u32;
            self.msl_last_msls = n_msl;
            self.msl_last_list = list_first as usize;
            self.msl_last_instances = n_inst;
            // Sichtpuffer-Zustaende: Schluessel, Offsets, Pool, Platte,
            // Palette — der Upload lief schon vor der Geometrie-Bind;
            // hier folgen nur die Bind-Groups der Materialisierung.
            if self.vis_enabled {
                vis_bind0 = Some(inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("d-vis-bind"),
                    layout: &self.g_vis0,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.cam_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: self.msl_args_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: self.gdr_table_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: self.msl_list_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: self.msl_desc_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 7,
                            resource: self.vis_uni_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 8,
                            resource: self.vis_key_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 9,
                            resource: self.vis_mat_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 10,
                            resource: wgpu::BindingResource::TextureView(&self.vis_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 11,
                            resource: wgpu::BindingResource::TextureView(&self.vis_gb0_w),
                        },
                        wgpu::BindGroupEntry {
                            binding: 12,
                            resource: wgpu::BindingResource::TextureView(&self.vis_gb1_w),
                        },
                        wgpu::BindGroupEntry {
                            binding: 14,
                            resource: wgpu::BindingResource::TextureView(&self.vis_pal_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 16,
                            resource: self.vis_pal_tab_buf.as_entire_binding(),
                        },
                    ],
                }));
                vis_bind1 = Some(inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("d-vis-bind1"),
                    layout: &self.g_vis1,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: self.vis_voff_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: self.vis_pool_buf.as_entire_binding(),
                        },
                    ],
                }));
                let (vw, vh) = self.size;
                vis_w = vw;
                vis_h = vh;
            }
        }

        // Batches vorbereiten (Mesh-Upload + Uniform + Bind-Group).
        struct Prep {
            vbuf: wgpu::Buffer,
            ibuf: wgpu::Buffer,
            n_indices: u32,
            bind: wgpu::BindGroup,
            bone_bind: wgpu::BindGroup,
        }
        // Im Getriebemodus zeichnet die Geometrie nicht die Batch-Liste,
        // sondern die von der GPU gefuellte Instanz-Tabelle (Meshlet-Modus:
        // eine Feinstufe tiefer, gleiches Spiel). Die Schatten-Werfer sind
        // davon ausgenommen (M19, Box 3): sie Schleifen ueber diesem Prep,
        // und ohne Werfer aus der Tabelle maute der schwere Pfad
        // schweigend leere Schattenkarten — Paritaet zum klassischen Pfad
        // sieht anders aus. Also: Werfer-Prep je Instanz, dieselben
        // Meshes, dieselben Materialien, dieselbe Reihenfolge.
        let mut prep: Vec<Prep>;
        if gdr_active || msl_active {
            let Some(g) = gdr else {
                unreachable!("Getriebemodus => Frame")
            };
            prep = Vec::with_capacity(g.instances.len());
            for inst in g.instances {
                let mesh = g.meshes[inst.mesh];
                if mesh.positions.is_empty() {
                    continue;
                }
                let gpu = self.upload_mesh(inner, mesh);
                let (Some(vbuf), Some(ibuf)) = (gpu.vertex.clone(), gpu.index.clone()) else {
                    continue;
                };
                let uni = DeferredBatchUni {
                    world: crate::mat4(inst.world),
                    albedo: inst.albedo,
                    params: inst.params,
                };
                let uni_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-caster-uni"),
                    size: std::mem::size_of::<DeferredBatchUni>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                inner.queue.write_buffer(&uni_buf, 0, pod_bytes(&uni));
                let bind = inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("d-caster-bind"),
                    layout: &self.g1_geo,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uni_buf.as_entire_binding(),
                    }],
                });
                // Der getriebene Pfad hat keine Haut (`bony` zwingt die
                // Batch-Liste) — Werfer zeigen immer auf den n=0-Block.
                prep.push(Prep {
                    vbuf,
                    ibuf,
                    n_indices: gpu.n_indices,
                    bind,
                    bone_bind: self.bone_identity_bind.clone(),
                });
            }
        } else {
            prep = Vec::with_capacity(batches.len());
            for b in batches {
                if b.mesh.positions.is_empty() {
                    continue;
                }
                let gpu = self.upload_mesh(inner, b.mesh);
                let (Some(vbuf), Some(ibuf)) = (gpu.vertex.clone(), gpu.index.clone()) else {
                    continue;
                };
                let uni = DeferredBatchUni {
                    world: crate::mat4(b.world),
                    albedo: [b.albedo[0], b.albedo[1], b.albedo[2], b.metallic],
                    params: [b.roughness, b.material_id as f32 / 255.0, 0.0, 0.0],
                };
                let uni_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-batch-uni"),
                    size: std::mem::size_of::<DeferredBatchUni>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                inner.queue.write_buffer(&uni_buf, 0, pod_bytes(&uni));
                let bind = inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("d-batch-bind"),
                    layout: &self.g1_geo,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uni_buf.as_entire_binding(),
                    }],
                });
                // Knochen-Block (Haut-Folge): Some + Mesh-Haut wie im
                // Vorwärtspfad — gleicher BoneUni, gleicher n-Filter;
                // alles andere zeigt auf den gemeinsamen n=0-Block.
                let bone_bind = match (b.bones, b.mesh.skin.as_ref()) {
                    (Some(list), Some(_)) => {
                        let n = list.len().min(crate::MAX_BONES);
                        let mut bun = crate::BoneUni {
                            n: n as u32,
                            _pad: [0; 3],
                            mats: [[[0.0; 4]; 4]; crate::MAX_BONES],
                        };
                        for (slot, m) in bun.mats[..n].iter_mut().zip(list) {
                            *slot = m.to_cols_array_2d();
                        }
                        let bone_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("d-bones-uni"),
                            size: std::mem::size_of::<crate::BoneUni>() as u64,
                            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        inner.queue.write_buffer(&bone_buf, 0, pod_bytes(&bun));
                        inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("d-bones-bind"),
                            layout: &self.g2_bones,
                            entries: &[wgpu::BindGroupEntry {
                                binding: 0,
                                resource: bone_buf.as_entire_binding(),
                            }],
                        })
                    }
                    _ => self.bone_identity_bind.clone(),
                };
                prep.push(Prep {
                    vbuf,
                    ibuf,
                    n_indices: gpu.n_indices,
                    bind,
                    bone_bind,
                });
            }
        }

        let device = inner.device.clone();
        let queue = inner.queue.clone();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("d-frame"),
        });
        // ── d-rthw: Strahlungs-Raster des Hardware-Zweigs hochladen ───────
        // Ehrliche Stufe des Qualitätsschalters (Arbeitsauftrag M6,
        // Phase 2): der native Zweig sammelt auf seinem eigenen Gerät
        // und liefert RGBA32F über CPU-Staging — hier wandert es ins
        // d-gi-Raster, das `cs_sdfgi` bei rt_on = 1 unangetastet lässt.
        // Ohne Bestellung (rthw = None) geschieht nichts: die Kette
        // läuft bitgenau wie vorher.
        if let Some(r) = rthw {
            if sdfgi.is_none() {
                return Err(GfxError::Device(
                    "d-rthw braucht die bestellte d-sdfgi-Stufe (Rastermaß)".into(),
                ));
            }
            if r.gw != giw || r.gh != gih || r.rgba.len() != (r.gw * r.gh * 4) as usize {
                return Err(GfxError::Device(format!(
                    "d-rthw-Raster {}x{} ({} Werte) passt nicht zur Kette {}x{}",
                    r.gw,
                    r.gh,
                    r.rgba.len(),
                    giw,
                    gih
                )));
            }
            // RGBA32F-Zeilen brauchen 256-Byte-Schrittweite im Staging.
            let bpr = (r.gw * 16).next_multiple_of(256);
            let mut padded = vec![0u8; (bpr * r.gh) as usize];
            let src = unsafe {
                std::slice::from_raw_parts(r.rgba.as_ptr().cast::<u8>(), r.rgba.len() * 4)
            };
            for (y, row) in src.chunks_exact(r.gw as usize * 16).enumerate() {
                padded[y * bpr as usize..y * bpr as usize + row.len()].copy_from_slice(row);
            }
            let stage = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("d-rthw-stage"),
                size: padded.len() as u64,
                usage: wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            });
            {
                let mut view = stage
                    .slice(..)
                    .get_mapped_range_mut()
                    .map_err(|e| GfxError::Device(format!("d-rthw staging: {e}")))?;
                view.copy_from_slice(&padded);
            }
            stage.unmap();
            enc.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &stage,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bpr),
                        rows_per_image: Some(r.gh),
                    },
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &self.gi_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: r.gw,
                    height: r.gh,
                    depth_or_array_layers: 1,
                },
            );
        }
        // Der Graph plant, der Executor baut (Box 5): jeder kompilierte
        // Pass bekommt seinen Befehl auf dem Encoder — die Reihenfolge
        // kommt aus dem CompiledGraph, nicht aus dem Code. Dass `d-cull`
        // vor `d-geometry` laeuft, entscheidet der Sortierer (beide
        // unabhaengig, alphabetischer Tie-Break), nicht die Schreibweise.
        let mut order = Vec::with_capacity(self.compiled.order.len());
        for &pi in &self.compiled.order {
            // Kiste 4: Stempel-Schlitz dieses Knotens. Einzelpässe
            // tragen ihren Stempel im Deskriptor (`st_rechnen` /
            // `st_render`); Stufen, die mehrere Pässe bauen (Hi-Z-
            // Level, Schatten-Kaskaden, Punktlicht-Würfel, optional
            // gebundene Äste), umschließt der Encoder-Stempel — so
            // misst die Stufe als Ganzes, auch wenn ihr Ast leer läuft.
            let knoten = self.graph.passes()[pi].name.as_str();
            let sch = runde.as_ref().and_then(|r| r.schlitz(knoten));
            let st_rechnen = sch.and_then(|s| runde.as_ref().and_then(|r| r.stempel_rechnen(s)));
            let st_render = sch.and_then(|s| runde.as_ref().and_then(|r| r.stempel(s)));
            if pi == self.idx_cull {
                // Licht-Culling auf der GPU — die Listen liest erst
                // `d-light`; die Ordnung sichert der Graph.
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("d-cull"),
                    timestamp_writes: st_rechnen,
                });
                pass.set_pipeline(&self.pipe_cull);
                pass.set_bind_group(0, &cull_bind, &[]);
                pass.dispatch_workgroups(cluster_count.div_ceil(64), 1, 1);
            } else if pi == self.idx_gdr {
                // Instanz-Culling der GPU: Frustum + Hi-Z gegen die
                // Pyramide des VORSCHAUbilds (eine Frame spaeter,
                // frameuebergreifende Kante — darum nicht im Graphen).
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("d-gdr"),
                    timestamp_writes: st_rechnen,
                });
                pass.set_pipeline(&self.pipe_gdr);
                pass.set_bind_group(
                    0,
                    gdr_bind.as_ref().expect("GDR-Knoten im Plan => Bind"),
                    &[],
                );
                pass.dispatch_workgroups(gdr_n_instances.div_ceil(64), 1, 1);
            } else if pi == self.idx_msl {
                // Meshlet-Culling der GPU: je (Instanz, Meshlet)-Paar
                // Frustum und Hi-Z gegen die Pyramide des VORSCHAUbilds
                // (frameuebergreifende Kante wie beim Vorbild). Ohne
                // Frame-Bindung (Haut-Batches haben den Ast uebernommen)
                // bleibt der Knot eine leere Stufe.
                if let (Some(r), Some(schlitz)) = (&runde, sch) {
                    r.aufschliessen(&mut enc, schlitz);
                }
                if let Some(bind) = msl_bind.as_ref() {
                    let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("d-msl"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(&self.pipe_msl);
                    pass.set_bind_group(0, bind, &[]);
                    pass.dispatch_workgroups(msl_n_instances.div_ceil(64), 1, 1);
                }
                if let (Some(r), Some(schlitz)) = (&runde, sch) {
                    r.zuschliessen(&mut enc, schlitz);
                }
            } else if pi == self.idx_hiz {
                // Pyramide aus dem gerade geschriebenen Depth: je Level
                // ein eigener Compute-Pass (2×2-Min im Shader — wgpu
                // baut die Mip-Kette nicht selbst). Der Pass-Schnitt ist
                // doppelt noetig: Er trennt die Nutzungsscopes (dasselbe
                // Mip als Storage-Schreibziel und Ressource zu lesen
                // verweigert der Validator), und er haelt die Level
                // auseinander — ohne Barriere laesest du Level L teils
                // das Ergebnis von Level L-1 aus DIESEM Frame, teils
                // vom letzten.
                let (iw, ih) = self.size;
                if let (Some(r), Some(schlitz)) = (&runde, sch) {
                    r.aufschliessen(&mut enc, schlitz);
                }
                for (li, bind) in self.hiz_binds.iter().enumerate() {
                    let l = li as u32;
                    let lw = (iw.max(1) >> l).max(1);
                    let lh = (ih.max(1) >> l).max(1);
                    let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("d-hiz"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(&self.pipe_hiz);
                    pass.set_bind_group(0, bind, &[]);
                    pass.dispatch_workgroups(lw.div_ceil(8), lh.div_ceil(8), 1);
                }
                if let (Some(r), Some(schlitz)) = (&runde, sch) {
                    r.zuschliessen(&mut enc, schlitz);
                }
            } else if pi == self.idx_geometry {
                let c = camera.clear_color;
                let clear = wgpu::Color {
                    r: c[0] as f64,
                    g: c[1] as f64,
                    b: c[2] as f64,
                    a: c[3] as f64,
                };
                if self.vis_enabled && msl_active {
                    // Sichtpuffer-Betrieb (ADR-0003): die Zeichnung wirft
                    // nur das gepackte Wort ins R32Uint-Ziel und die Tiefe
                    // ins Depth — den G-Buffer materialisiert danach
                    // `d-vis`. Dieselben Indirect-Saetze wie der
                    // Meshlet-Pfad; Vertex-Attribut ist der Schluessel.
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("d-geometry-vis"),
                        color_attachments: &[
                            Some(wgpu::RenderPassColorAttachment {
                                view: &self.vis_view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    // Leer = 0xFFFFFFFF: der Clear
                                    // laeuft ueber den Color-Wert
                                    // (exakt darstellbar, hal-seitige
                                    // Kuerzung exakt).
                                    load: wgpu::LoadOp::Clear(wgpu::Color {
                                        r: u32::MAX as f64,
                                        g: 0.0,
                                        b: 0.0,
                                        a: 0.0,
                                    }),
                                    store: wgpu::StoreOp::Store,
                                },
                            }),
                            Some(wgpu::RenderPassColorAttachment {
                                view: &self.gb2_view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                    store: wgpu::StoreOp::Store,
                                },
                            }),
                        ],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &self.depth_view,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(1.0),
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: st_render,
                        ..Default::default()
                    });
                    pass.set_pipeline(
                        self.pipe_geometry_vis
                            .as_ref()
                            .expect("vis bestellte => Geometrie-Vis-Pipeline"),
                    );
                    pass.set_bind_group(0, &self.cam_bind, &[]);
                    pass.set_bind_group(
                        1,
                        msl_geo_bind.as_ref().expect("MSL-Geo-Bind (Sicht)"),
                        &[],
                    );
                    pass.set_vertex_buffer(0, self.vis_key_buf.slice(..));
                    pass.set_index_buffer(self.vis_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    let stride = std::mem::size_of::<GdrArgPod>() as u64;
                    if self.gdr_multi {
                        pass.multi_draw_indexed_indirect(&self.msl_args_buf, 0, msl_n);
                    } else {
                        for k in 0..msl_n {
                            pass.draw_indexed_indirect(&self.msl_args_buf, u64::from(k) * stride);
                        }
                    }
                } else {
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("d-geometry"),
                        color_attachments: &[
                            Some(wgpu::RenderPassColorAttachment {
                                view: &self.gb0_view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(clear),
                                    store: wgpu::StoreOp::Store,
                                },
                            }),
                            Some(wgpu::RenderPassColorAttachment {
                                view: &self.gb1_view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(clear),
                                    store: wgpu::StoreOp::Store,
                                },
                            }),
                            Some(wgpu::RenderPassColorAttachment {
                                view: &self.gb2_view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                    store: wgpu::StoreOp::Store,
                                },
                            }),
                        ],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &self.depth_view,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(1.0),
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: st_render,
                        ..Default::default()
                    });
                    pass.set_pipeline(&self.pipe_geometry);
                    pass.set_bind_group(0, &self.cam_bind, &[]);
                    if gdr_active {
                        // Getriebener Modus: eine Pipeline, eine Bind-Group,
                        // ein indirecter Aufruf je Mesh-Schublade — oder ein
                        // einziger Multi-Draw, wenn der Adapter
                        // MULTI_DRAW_INDIRECT_COUNT kann. Die Argumente
                        // (Menge, Firsts, Basen) kommen aus dem von `cs_gdr`
                        // gefuellten Buffer, nicht aus dem Code.
                        pass.set_pipeline(&self.pipe_geometry_gdr);
                        pass.set_bind_group(1, self.gdr_geo_bind.as_ref().expect("GDR-Bind"), &[]);
                        pass.set_vertex_buffer(0, self.gdr_vbuf.slice(..));
                        pass.set_index_buffer(self.gdr_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                        let stride = std::mem::size_of::<GdrArgPod>() as u64;
                        if self.gdr_multi {
                            pass.multi_draw_indexed_indirect(&self.gdr_args_buf, 0, gdr_n_mesh);
                        } else {
                            for m in 0..gdr_n_mesh {
                                pass.draw_indexed_indirect(
                                    &self.gdr_args_buf,
                                    u64::from(m) * stride,
                                );
                            }
                        }
                    } else if msl_active {
                        // Meshlet-Modus: unveraendert dieselbe Geometrie-
                        // Pipeline — nur kommen Liste, Arg-Puffer und
                        // Vertex-/Index-Pool aus der Meshlet-Schicht.
                        pass.set_pipeline(&self.pipe_geometry_gdr);
                        pass.set_bind_group(1, msl_geo_bind.as_ref().expect("MSL-Bind"), &[]);
                        pass.set_vertex_buffer(0, self.msl_vbuf.slice(..));
                        pass.set_index_buffer(self.msl_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                        let stride = std::mem::size_of::<GdrArgPod>() as u64;
                        if self.gdr_multi {
                            pass.multi_draw_indexed_indirect(&self.msl_args_buf, 0, msl_n);
                        } else {
                            for k in 0..msl_n {
                                pass.draw_indexed_indirect(
                                    &self.msl_args_buf,
                                    u64::from(k) * stride,
                                );
                            }
                        }
                    } else {
                        for p in &prep {
                            pass.set_bind_group(1, &p.bind, &[]);
                            pass.set_bind_group(2, &p.bone_bind, &[]);
                            pass.set_vertex_buffer(0, p.vbuf.slice(..));
                            pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                            pass.draw_indexed(0..p.n_indices, 0, 0..1);
                        }
                    }
                }
            } else if pi == self.idx_vis {
                // Materialisierung (M19, Box 2): zerlegt die Sicht-Woerter,
                // holt die Oberflaeche aus Pool, Tabelle, Platte und Palette
                // und schreibt den G-Buffer — Vollbild in 8×8-Gruppen. Ohne
                // Bind (Haut-Batches hat den Ast nicht uebernommen) bleibt
                // der Knot eine leere Stufe.
                if let (Some(r), Some(schlitz)) = (&runde, sch) {
                    r.aufschliessen(&mut enc, schlitz);
                }
                if let (Some(b0), Some(b1)) = (vis_bind0.as_ref(), vis_bind1.as_ref()) {
                    let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("d-vis"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(
                        self.csm_vis
                            .as_ref()
                            .expect("vis bestellte => cs_vis-Pipeline"),
                    );
                    pass.set_bind_group(0, b0, &[]);
                    pass.set_bind_group(1, b1, &[]);
                    pass.dispatch_workgroups(vis_w.div_ceil(8), vis_h.div_ceil(8), 1);
                }
                if let (Some(r), Some(schlitz)) = (&runde, sch) {
                    r.zuschliessen(&mut enc, schlitz);
                }
            } else if Some(pi) == self.idx_shadow {
                // Schatten-Werfer: Geometrie tiefenbezogen je Kaskade in
                // ihre Map-Schicht — dieselben Meshes, dieselben Batch-
                // Bindings, nur die Licht-Matrix als view_proj. Der
                // Graph sichert, dass `d-light` die Schichten danach liest.
                let Some(s) = self.shadow else {
                    unreachable!("Schatten-Knoten im Plan => Schatten-Konfiguration")
                };
                if let (Some(r), Some(schlitz)) = (&runde, sch) {
                    r.aufschliessen(&mut enc, schlitz);
                }
                for (ci, layer) in self
                    .shadow_layers
                    .iter()
                    .enumerate()
                    .take(s.cascades.clamp(1, 4))
                {
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("d-shadow"),
                        color_attachments: &[],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: layer,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(1.0),
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        ..Default::default()
                    });
                    pass.set_pipeline(&self.pipe_shadow);
                    pass.set_bind_group(0, &self.shadow_cams[ci].1, &[]);
                    for p in &prep {
                        pass.set_bind_group(1, &p.bind, &[]);
                        pass.set_bind_group(2, &p.bone_bind, &[]);
                        pass.set_vertex_buffer(0, p.vbuf.slice(..));
                        pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..p.n_indices, 0, 0..1);
                    }
                }
                if let (Some(r), Some(schlitz)) = (&runde, sch) {
                    r.zuschliessen(&mut enc, schlitz);
                }
            } else if Some(pi) == self.idx_pshadow {
                // Punktlicht-Werfer: dieselben Meshes, dieselben
                // Batch-Bindings — je Slot und Gesicht eine eigene
                // Licht-Matrix. Der Graph sichert, dass `d-light` die
                // Atlas-Schichten danach liest.
                let Some(_p) = self.pshadow else {
                    unreachable!("Punktlicht-Schatten-Knoten im Plan => Konfiguration")
                };
                if let (Some(r), Some(s)) = (&runde, sch) {
                    r.aufschliessen(&mut enc, s);
                }
                for (si, cams) in self.ps_cams.chunks(6).enumerate().take(ps_slots_used) {
                    for (fi, (_buf, bind)) in cams.iter().enumerate() {
                        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("d-pshadow"),
                            color_attachments: &[],
                            depth_stencil_attachment: Some(
                                wgpu::RenderPassDepthStencilAttachment {
                                    view: &self.ps_layers[si * 6 + fi],
                                    depth_ops: Some(wgpu::Operations {
                                        load: wgpu::LoadOp::Clear(1.0),
                                        store: wgpu::StoreOp::Store,
                                    }),
                                    stencil_ops: None,
                                },
                            ),
                            ..Default::default()
                        });
                        pass.set_pipeline(&self.pipe_shadow);
                        pass.set_bind_group(0, bind, &[]);
                        for p in &prep {
                            pass.set_bind_group(1, &p.bind, &[]);
                            pass.set_bind_group(2, &p.bone_bind, &[]);
                            pass.set_vertex_buffer(0, p.vbuf.slice(..));
                            pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                            pass.draw_indexed(0..p.n_indices, 0, 0..1);
                        }
                    }
                }
                if let (Some(r), Some(s)) = (&runde, sch) {
                    r.zuschliessen(&mut enc, s);
                }
            } else if Some(pi) == self.idx_sdfgi {
                // GI-Sammlung: je Texel des Niederauflösungs-Rasters
                // eine Hemisphäre gegen die SDF-Szene. Der Graph stellt
                // sicher, dass `d-light` das Raster danach liest.
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("d-sdfgi"),
                    timestamp_writes: st_rechnen,
                });
                pass.set_pipeline(&self.pipe_sdfgi);
                pass.set_bind_group(0, &gi_bind0, &[]);
                pass.set_bind_group(1, &gi_bind, &[]);
                pass.dispatch_workgroups(giw.div_ceil(8), gih.div_ceil(8), 1);
            } else if Some(pi) == self.idx_froxel {
                // Foxel-Injektion: je Zelle eine Sonne-Licht-Dichte-
                // Abfrage. Der Graph stellt sicher, dass `d-light` das
                // Raster danach durchmarschiert.
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("d-froxel"),
                    timestamp_writes: st_rechnen,
                });
                pass.set_pipeline(&self.pipe_froxel);
                pass.set_bind_group(0, &fog_bind0, &[]);
                pass.set_bind_group(1, &fog_bind, &[]);
                pass.dispatch_workgroups(funi.fx.div_ceil(4), funi.fy.div_ceil(4), funi.fz);
            } else if pi == self.idx_light {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("d-light"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.hdr_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: st_render,
                    ..Default::default()
                });
                pass.set_pipeline(&self.pipe_light);
                pass.set_bind_group(0, &self.cam_bind, &[]);
                pass.set_bind_group(1, &light_bind, &[]);
                pass.draw(0..3, 0..1);
            } else if Some(pi) == self.idx_temporal {
                // Zeitliche Akkumulation: internes HDR + History [i^1]
                // -> Ziel [i]. Der Graph sichert, dass `d-light` vorher
                // geschrieben und `d-tonemap` danach liest.
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("d-temporal"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.tup_view[ping],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: st_render,
                    ..Default::default()
                });
                pass.set_pipeline(&self.pipe_temporal);
                pass.set_bind_group(0, &self.tup_bind[ping], &[]);
                pass.draw(0..3, 0..1);
            } else if pi == self.idx_tone {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("d-tonemap"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.final_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: st_render,
                    ..Default::default()
                });
                pass.set_pipeline(&self.pipe_tonemap);
                pass.set_bind_group(
                    0,
                    if self.temporal.is_some() {
                        &self.post_bind_t[ping]
                    } else {
                        &self.post_bind
                    },
                    &[],
                );
                pass.draw(0..3, 0..1);
                // FSR1-Kette (nur im Plan, wenn Upscale an ist): EASU
                // skaliert das interne Ziel aufs Display, RCAS schaerft
                // nach — der Weg der schwachen Stufe. Beide Passes lesen
                // display-kodierte 8-Bit-Werte, wie AMD es verlangt.
            } else if Some(pi) == self.idx_easu {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("d-easu"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: self.easu_view.as_ref().expect("Pass im Plan => easu_view"),
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: st_render,
                    ..Default::default()
                });
                pass.set_pipeline(&self.pipe_fsr);
                pass.set_bind_group(
                    0,
                    self.fsr_bind.as_ref().expect("Pass im Plan => fsr_bind"),
                    &[],
                );
                pass.draw(0..3, 0..1);
            } else if Some(pi) == self.idx_rcas {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("d-rcas"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: self.rcas_view.as_ref().expect("Pass im Plan => rcas_view"),
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: st_render,
                    ..Default::default()
                });
                pass.set_pipeline(&self.pipe_rcas);
                pass.set_bind_group(
                    0,
                    self.rcas_bind.as_ref().expect("Pass im Plan => rcas_bind"),
                    &[],
                );
                pass.draw(0..3, 0..1);
            } else {
                unreachable!("Pass {pi} ist nicht deklariert");
            }
            order.push(self.graph.passes()[pi].name.clone());
        }
        // Kiste 4: die Messrunde loest auf demselben Encoder auf wie
        // die Kette — kein eigener Submit. Der Bericht der Runde
        // folgt dieser Ausfuehrungsordnung, nicht dem Stammbuch.
        if let Some(r) = &runde {
            inner.passclock.einloesen(r, &mut enc, &order);
        }
        self.last_order = order;
        queue.submit([enc.finish()]);
        if runde.is_some() {
            inner.passclock.heimmelden();
        }
        // Der Temporal-Zaehler zaehlt nur, wenn der Pass im Plan lag:
        // er fuehrt die Jitter-Phase, die History-Gueltigkeit und die
        // Ping-Pong-Paritaet.
        if self.temporal.is_some() {
            self.tup_frame = self.tup_frame.wrapping_add(1);
        }
        Ok(())
    }

    /// Die Pass-Folge des letzten Frames, so wie der Graph sie geplant
    /// und der Executor ausgefuehrt hat (Beweiskanal fuer Box 5).
    pub(crate) fn pass_order(&self) -> &[String] {
        &self.last_order
    }

    /// Das beleuchtete Endergebnis als RGBA8-Bytes — bei Upscale der
    /// RCAS-Ausgang in Display-Groesse, sonst `final_tex`. Der
    /// Deferred-Seitenarm zum Forward-`readback_rgba`.
    pub(crate) fn read_final(&self, inner: &Inner) -> Result<Vec<u8>, GfxError> {
        // Das RCAS-Ziel ist das Endergebnis, wenn es im Plan lag — bei
        // der FSR1-Kette (nach EASU) ebenso wie beim temporalen Pfad
        // (nach der Akkumulation).
        if let Some(tex) = &self.rcas_tex {
            let (w, h) = self.display;
            return crate::readback_texture(&inner.device, &inner.queue, tex, w, h, 4);
        }
        if self.temporal.is_some() {
            // Nur ohne RCAS gebaut (nicht vorkommend, da temporal immer
            // seine RCAS-Stufe bekommt) — Defensive für Konfigurationen
            // ohne Schärfestufe.
            let (w, h) = self.display;
            return crate::readback_texture(&inner.device, &inner.queue, &self.final_tex, w, h, 4);
        }
        let (w, h) = self.size;
        crate::readback_texture(&inner.device, &inner.queue, &self.final_tex, w, h, 4)
    }

    /// Das tone-gemappte interne Ziel (`final_tex`) in interner Groesse —
    /// bei Upscale die display-kodierte Eingabe der FSR1-Kette, gegen
    /// die der CPU-Referenztest antritt.
    pub(crate) fn read_internal(&self, inner: &Inner) -> Result<Vec<u8>, GfxError> {
        let (w, h) = self.size;
        crate::readback_texture(&inner.device, &inner.queue, &self.final_tex, w, h, 4)
    }

    /// Roh-Inhalt des HDR-Float-Targets vor dem Tone-Mapping — der
    /// Beweis-Kanal fuer Werte ueber 1.0.
    pub(crate) fn read_hdr(&self, inner: &Inner) -> Result<HdrReadback, GfxError> {
        let (w, h) = self.size;
        Ok(HdrReadback {
            width: w,
            height: h,
            data: crate::readback_texture(&inner.device, &inner.queue, &self.hdr, w, h, 16)?,
        })
    }

    /// Die Depth-Buffer des Geometrie-Passes als f32 — der Test
    /// rekonstruiert damit dieselbe Sichttiefe wie der Shader, ohne
    /// dass Rundungsunterschiede die Cluster-Wahl verschieben.
    pub(crate) fn read_depth(&self, inner: &Inner) -> Result<Vec<f32>, GfxError> {
        let (w, h) = self.size;
        let raw = crate::readback_texture(&inner.device, &inner.queue, &self.depth, w, h, 4)?;
        Ok(raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_bits(u32::from_le_bytes([c[0], c[1], c[2], c[3]])))
            .collect())
    }

    /// Inhalt des GI-Sammel-Rasters (M6, Box 2 Live) als RGBA-f32 —
    /// (Breite, Hoehe, 4 Words je Texel, Zeilen-major). Der Beweiskanal
    /// des GI-Tests: CPU-seitig stellt der Kern `re_render::sdf::gather`
    /// dieselbe Einfallstrahlung an rekonstruierten Punkten bereit.
    pub(crate) fn read_sdfgi(&self, inner: &Inner) -> Result<(u32, u32, Vec<f32>), GfxError> {
        let gw = self.gi_tex.width();
        let gh = self.gi_tex.height();
        let raw = crate::readback_texture(&inner.device, &inner.queue, &self.gi_tex, gw, gh, 16)?;
        Ok((
            gw,
            gh,
            raw.as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect(),
        ))
    }

    /// Inhalt des Foxel-Nebel-Rasters (M6, Box 3) als RGBA-f32 —
    /// (X, Y, Z, 4 Words je Zelle; Schicht-major: z aussen, dann y,
    /// dann x). Gelesen wird der Slot des letzten Schreibs — bei
    /// temporaler Accumulation also das gemischte Endergebnis, das
    /// auch `d-light` abtastet. CPU-seitig stellt der Kern
    /// `re_render::froxel::FroxelGrid` (inject/accumulate) dieselben
    /// Zellwerte bereit.
    pub(crate) fn read_froxel_grid(
        &self,
        inner: &Inner,
    ) -> Result<(u32, u32, u32, Vec<f32>), GfxError> {
        let tex = if self.fog_slot == 1 {
            &self.fog_tex_b
        } else {
            &self.fog_tex
        };
        let (fx, fy, fz) = (tex.width(), tex.height(), tex.depth_or_array_layers());
        let mut out: Vec<f32> = Vec::with_capacity((fx * fy * fz * 4) as usize);
        for layer in 0..fz {
            let raw =
                crate::readback_texture_layer(&inner.device, &inner.queue, tex, fx, fy, 16, layer)?;
            out.extend(
                raw.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_le_bytes(*c)),
            );
        }
        Ok((fx, fy, fz, out))
    }

    /// Die Licht-Listen des Compute-Cullings, roh (CLUSTER_CAP Eintraege
    /// je Cluster: Slot 0 = Anzahl, Slot 1.. = Indizes) — fuer den
    /// Listen-Vergleich gegen die CPU-Referenz.
    pub(crate) fn read_cluster_lights(&self, inner: &Inner) -> Result<Vec<u32>, GfxError> {
        let (w, h) = self.size;
        let clusters = w.div_ceil(CLUSTER_TILE) * h.div_ceil(CLUSTER_TILE) * CLUSTER_SLICES;
        let bytes = crate::readback_buffer(
            &inner.device,
            &inner.queue,
            &self.cluster_lights_buf,
            u64::from(clusters * CLUSTER_CAP * 4),
        )?;
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect())
    }

    /// Die Shadow-Map einer Kaskade als f32-Tiefen (Zeilen ohne Padding)
    /// — der Beweis-Kanal des Schatten-Tests: CPU-Seite vergleicht sie
    /// gegen analytisch projizierte Geometrie und rechnet PCF damit.
    pub(crate) fn read_shadow_map(
        &self,
        inner: &Inner,
        cascade: usize,
    ) -> Result<(u32, Vec<f32>), GfxError> {
        let size = match self.shadow {
            Some(s) => s.map_size.max(16),
            None => return Err(GfxError::Device("kein Schatten konfiguriert".into())),
        };
        if cascade >= self.shadow_layers.len() {
            return Err(GfxError::Device(format!(
                "Kaskade {cascade} ueber die konfigurierten {} hinaus",
                self.shadow_layers.len()
            )));
        }
        let raw = crate::readback_texture_layer(
            &inner.device,
            &inner.queue,
            &self.shadow_tex,
            size,
            size,
            4,
            cascade as u32,
        )?;
        Ok((
            size,
            raw.as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_bits(u32::from_le_bytes([c[0], c[1], c[2], c[3]])))
                .collect(),
        ))
    }

    /// Inhalt einer Atlas-Schicht des Punktlicht-Atlas (Schicht =
    /// Slot · 6 + Gesicht) als f32-Tiefen (Zeilen-major, Kantenlaenge
    /// zurueckgegeben) — Beweiskanal fuer den Schatten-Test.
    pub(crate) fn read_point_shadow_map(
        &self,
        inner: &Inner,
        layer: usize,
    ) -> Result<(u32, Vec<f32>), GfxError> {
        let Some(p) = self.pshadow else {
            return Err(GfxError::Device(
                "kein Punktlicht-Schatten konfiguriert".into(),
            ));
        };
        let size = p.face_size.max(16);
        if layer >= self.ps_layers.len() {
            return Err(GfxError::Device(format!(
                "Atlas-Schicht {layer} ueber die konfigurierten {} hinaus",
                self.ps_layers.len()
            )));
        }
        let raw = crate::readback_texture_layer(
            &inner.device,
            &inner.queue,
            &self.ps_tex,
            size,
            size,
            4,
            layer as u32,
        )?;
        Ok((
            size,
            raw.as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_bits(u32::from_le_bytes([c[0], c[1], c[2], c[3]])))
                .collect(),
        ))
    }

    /// G-Buffer-Targets auslesen (für den Pixel-Diff gegen die
    /// CPU-Referenz). Nur headless — dasselbe wie `readback_rgba`.
    pub(crate) fn read_gbuffer(&self, inner: &Inner) -> Result<GBufferReadback, GfxError> {
        let (w, h) = self.size;
        Ok(GBufferReadback {
            width: w,
            height: h,
            t0: crate::readback_texture(&inner.device, &inner.queue, &self.gb0, w, h, 4)?,
            t1: crate::readback_texture(&inner.device, &inner.queue, &self.gb1, w, h, 4)?,
            t2: crate::readback_texture(&inner.device, &inner.queue, &self.gb2, w, h, 4)?,
        })
    }

    /// M19, Box 2: Roh-Inhalt des Sichtpuffers — ein u32-Wort je Pixel
    /// (Meshlet 15 | Schiene 12 | Dreieck 5; freie Pixel 0xFFFFFFFF).
    pub(crate) fn read_vis(&self, inner: &Inner) -> Result<Vec<u32>, GfxError> {
        if !self.vis_enabled {
            return Err(GfxError::Device("Sichtpuffer-Pfad nicht bestellt".into()));
        }
        let (w, h) = self.size;
        let raw = crate::readback_texture(&inner.device, &inner.queue, &self.vis_tex, w, h, 4)?;
        Ok(raw
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect())
    }

    /// Mesh in die GPU-Residenz legen (gleicher Cache wie der Forward-Pfad;
    /// Zeiger-Key + Inhalts-Stamp, damit In-Place-Edits neu hochladen).
    fn upload_mesh(&mut self, inner: &mut Inner, mesh: &Mesh) -> MeshGpu {
        let key = (mesh as *const Mesh) as usize;
        if let Some(gpu) = inner.mesh_cache.get(&key).filter(|g| g.stamp == mesh.stamp) {
            return MeshGpu {
                vertex: gpu.vertex.clone(),
                index: gpu.index.clone(),
                n_vertices: gpu.n_vertices,
                n_indices: gpu.n_indices,
                stamp: gpu.stamp,
            };
        }
        let mut verts = Vec::with_capacity(mesh.positions.len());
        // Haut wie im Vorwärtspfad: echte JOINTS/WEIGHTS, sonst Nullen
        // (der n=0-Block macht daraus Bind-Position, Bild bitgleich).
        let skin = mesh.skin.as_ref().filter(|sk| {
            sk.joints.len() >= mesh.positions.len() && sk.weights.len() >= mesh.positions.len()
        });
        for i in 0..mesh.positions.len() {
            let (joints, weights) = match skin {
                Some(sk) => (sk.joints[i], sk.weights[i]),
                None => ([0u16; 4], [0.0f32; 4]),
            };
            verts.push(Vtx {
                pos: mesh.positions[i],
                nrm: mesh
                    .normals
                    .as_ref()
                    .and_then(|ns| ns.get(i).copied())
                    .unwrap_or([0.0, 1.0, 0.0]),
                uv: mesh
                    .uvs
                    .as_ref()
                    .and_then(|us| us.get(i).copied())
                    .unwrap_or([0.0, 0.0]),
                joints,
                weights,
            });
        }
        let vertex = inner.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-mesh-vert"),
            size: (verts.len() * std::mem::size_of::<Vtx>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        inner.queue.write_buffer(&vertex, 0, pod_vec_bytes(&verts));
        let mut gpu = MeshGpu {
            vertex: Some(vertex),
            index: None,
            n_vertices: mesh.positions.len() as u32,
            n_indices: 0,
            stamp: mesh.stamp,
        };
        if let Some(idx) = mesh.indices.as_ref().filter(|v| !v.is_empty()) {
            let b = inner.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("d-mesh-idx"),
                size: (idx.len() * 4) as u64,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            inner.queue.write_buffer(&b, 0, pod_vec_bytes(idx));
            gpu.n_indices = idx.len() as u32;
            gpu.index = Some(b);
        }
        inner.mesh_cache.insert(
            key,
            MeshGpu {
                vertex: gpu.vertex.clone(),
                index: gpu.index.clone(),
                n_vertices: gpu.n_vertices,
                n_indices: gpu.n_indices,
                stamp: gpu.stamp,
            },
        );
        gpu
    }

    /// Groessenwechsel: alle Targets und abgeleiteten Views/Bind-Groups
    /// neu anlegen. Die neue Größe kommt aus `inner.size`.
    /// M19, Box 2: bindet (oder loest) das Materialprogramm der
    /// Materialisierung — dasselbe Spiel wie der Programm-Topf des
    /// Vorwaertspfads: aendert sich der Stempel, werden Modul und die
    /// beiden Sicht-Pipelines aus dem gespleisten Text neu gebaut.
    /// Bind-Layouts, Puffer und Texturen bleiben; Bind-Groups baut der
    /// Frame ohnehin je Durchlauf neu.
    pub(crate) fn set_vis_graph(&mut self, device: &wgpu::Device, text: Option<&str>) {
        if !self.vis_enabled {
            return;
        }
        let hash = deferred_graph_hash(text);
        if hash == self.vis_graph_hash {
            return;
        }
        let source = match text {
            Some(t) => deferred_graph_quelle(t),
            None => DEFERRED_SHADER.to_string(),
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("re-deferred-vis"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        self.pipe_geometry_vis = Some(make_pipe_geometry_vis(
            device,
            &self.layout_geo_vis,
            &module,
        ));
        self.csm_vis = Some(make_csm_vis(device, &self.layout_vis_cs, &module));
        self.vis_graph_hash = hash;
        self.vis_graph = text.map(|s| s.to_string());
    }

    /// Sichtpuffer-Zustaende auf den Stand des Frames bringen:
    /// Schluessel-, Offset-, Identitaets- und Pool-Puffer (aendert sich
    /// die Geometrie), die Material-Platte je Instanz und die Palette.
    /// Zug um Zug zu `re_render::sichtpuffer` — der CPU-Spiegel liest
    /// dieselben Werte, die hier in die Puffer wandern.
    fn upload_vis_state(
        &mut self,
        inner: &Inner,
        geo: &re_render::meshlet::MeshletGeometry,
        g: &GdrFrame<'_>,
    ) -> Result<(), GfxError> {
        use re_render::sichtpuffer as sp;
        let st_dst = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        // ── Geometrie-Satz: Schluessel, Vertex-Offsets, Pool, Identitaet ──
        let key = (
            geo as *const re_render::meshlet::MeshletGeometry as usize,
            geo.stamp,
            geo.vertices.len(),
            geo.indices.len(),
        );
        if key != self.vis_geo_key {
            let keys = sp::build_keys(geo).map_err(GfxError::Device)?;
            let voff: Vec<u32> = geo.descs.iter().map(|d| d.vertex_offset).collect();
            let pool: Vec<VtxVisPod> = geo
                .vertices
                .iter()
                .map(|v| VtxVisPod {
                    pos: [v.pos[0], v.pos[1], v.pos[2], 0.0],
                    nrm: [v.nrm[0], v.nrm[1], v.nrm[2], 0.0],
                    uv: [v.uv[0], v.uv[1]],
                    _pad: [0.0; 2],
                })
                .collect();
            let idents: Vec<u32> = (0..geo.indices.len() as u32).collect();
            debug_assert_eq!(std::mem::size_of::<VtxVisPod>(), 48);
            let kb = (keys.len() * 4).max(4) as u64;
            if kb > self.vis_key_buf.size() {
                self.vis_key_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-vis-keys"),
                    size: kb,
                    usage: wgpu::BufferUsages::VERTEX
                        | wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            let vb = (voff.len() * 4).max(4) as u64;
            if vb > self.vis_voff_buf.size() {
                self.vis_voff_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-vis-voff"),
                    size: vb,
                    usage: st_dst,
                    mapped_at_creation: false,
                });
            }
            let pb = (pool.len() * std::mem::size_of::<VtxVisPod>()).max(4) as u64;
            if pb > self.vis_pool_buf.size() {
                self.vis_pool_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-vis-pool"),
                    size: pb,
                    usage: st_dst,
                    mapped_at_creation: false,
                });
            }
            let ib = (idents.len() * 4).max(4) as u64;
            if ib > self.vis_ibuf.size() {
                self.vis_ibuf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-vis-ident"),
                    size: ib,
                    usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            inner
                .queue
                .write_buffer(&self.vis_key_buf, 0, pod_vec_bytes(&keys));
            inner
                .queue
                .write_buffer(&self.vis_voff_buf, 0, pod_vec_bytes(&voff));
            inner
                .queue
                .write_buffer(&self.vis_pool_buf, 0, pod_vec_bytes(&pool));
            inner
                .queue
                .write_buffer(&self.vis_ibuf, 0, pod_vec_bytes(&idents));
            self.vis_geo_key = key;
        }
        // ── Material-Platte: je Instanz ein 64-Byte-Record ──────────────
        let n_inst = g.instances.len();
        let mkey = match g.vis_materials {
            Some(m) => (m.as_ptr() as usize, m.len()),
            None => (g.instances.as_ptr() as usize, n_inst),
        };
        if mkey != self.vis_mat_key {
            let mats: Vec<VisMatPod> = match g.vis_materials {
                Some(list) => {
                    if list.len() != n_inst {
                        return Err(GfxError::Device(format!(
                            "Sichtpuffer-Platte hat {} Records, Frame nennt {n_inst} Instanzen",
                            list.len()
                        )));
                    }
                    list.iter()
                        .map(|m| {
                            debug_assert_eq!(m.bytes().len(), std::mem::size_of::<VisMatPod>());
                            VisMatPod {
                                albedo: m.albedo,
                                params: m.params,
                                uv_scale: m.uv_scale,
                                uv_offset: m.uv_offset,
                                base_layer: m.base_layer,
                                graph_mix: m.graph_mix,
                                _pad: [0.0; 2],
                            }
                        })
                        .collect()
                }
                None => g.instances.iter().map(VisMatPod::from_gdr).collect(),
            };
            debug_assert_eq!(std::mem::size_of::<VisMatPod>(), 64);
            let mb = (mats.len() * std::mem::size_of::<VisMatPod>()).max(4) as u64;
            if mb > self.vis_mat_buf.size() {
                self.vis_mat_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("d-vis-mats"),
                    size: mb,
                    usage: st_dst,
                    mapped_at_creation: false,
                });
            }
            inner
                .queue
                .write_buffer(&self.vis_mat_buf, 0, pod_vec_bytes(&mats));
            self.vis_mat_key = mkey;
        }
        // ── Seiten-Palast (M19, Kiste 5): die Palette wohnt in 64er-
        // Seiten auf Slots; der Kachelstrom fuehrt die Residency. Der
        // Vollvorrat (Budget None) bucht alles synchron — Zug um Zug
        // zum alten Weg; ein Byte-Budget laesst den Strom walten.
        let pal_key = g.vis_palette.map(|p| {
            (
                p as *const sp::TextureArray as usize,
                p.layers.len(),
                p.width,
                p.height,
                g.vis_budget,
            )
        });
        if pal_key != self.palast_key {
            self.bau_palast(inner, g, pal_key)?;
        }
        self.palast_service(inner, g)?;
        Ok(())
    }

    /// Baut den Palast neu: Quelle (Pyramiden in RAM), Strom (Budget
    /// und Slot-Decke), Slot-Arrangement und Tabelle. Ohne Bestellung
    /// fuehrt die Weiß-Attrappe zurueck; mit Budget `None` gilt der
    /// Vollvorrat — alle Seiten der Grundebene synchron hochgeladen.
    fn bau_palast(
        &mut self,
        inner: &Inner,
        g: &GdrFrame<'_>,
        pal_key: Option<PalastSchluessel>,
    ) -> Result<(), GfxError> {
        use re_render::kachelstrom as ks;
        debug_assert_eq!(
            ks::KACHELKANTE,
            64,
            "das Arrangement rechnet mit 64er-Seiten"
        );
        let Some(p) = g.vis_palette else {
            // Attribe: eine weisse Slot-Gruppe, Tabelle ein Fehlseiten-
            // Eintrag — unbestellte Records treffen ohnehin den
            // Konstanten-Pfad, die View muss nur gueltig sein.
            let tex = inner.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("d-vis-pal"),
                size: wgpu::Extent3d {
                    width: 128,
                    height: 128,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            inner.queue.write_texture(
                tex.as_image_copy(),
                &[255u8; 128 * 128 * 4],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(128 * 4),
                    rows_per_image: Some(128),
                },
                wgpu::Extent3d {
                    width: 128,
                    height: 128,
                    depth_or_array_layers: 1,
                },
            );
            let view = tex.create_view(&wgpu::TextureViewDescriptor {
                label: Some("d-vis-pal-view"),
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });
            let tab = inner.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("d-vis-pal-tab"),
                size: 4,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            inner.queue.write_buffer(&tab, 0, &[0xFFu8; 4]);
            self.vis_pal_tex = tex;
            self.vis_pal_view = view;
            self.vis_pal_tab_buf = tab;
            self.palast = None;
            self.palast_key = None;
            return Ok(());
        };
        let key = pal_key.expect("Palette bestellt");
        let (pw, ph) = (p.width, p.height);
        if pw == 0 || ph == 0 {
            return Err(GfxError::Device("Palast: Palette ohne Masse".into()));
        }
        for (li, bytes) in p.layers.iter().enumerate() {
            if bytes.len() != (pw * ph * 4) as usize {
                return Err(GfxError::Device(format!(
                    "Palette-Schicht {li}: {} Bytes, erwartet {}",
                    bytes.len(),
                    pw * ph * 4
                )));
            }
        }
        if p.layers.is_empty() {
            return Err(GfxError::Device("Palast ohne Schichten".into()));
        }
        let quelle = ks::Quelle::aus_palette(p).map_err(GfxError::Device)?;
        let (gx, gy) = quelle.karten[0].seitenraster(0);
        let total = (p.layers.len() as u32 * gx * gy) as usize;
        let slot_bytes = (ks::KACHELKANTE * ks::KACHELKANTE * 4) as u64;
        let (slots, strom) = match g.vis_budget {
            None => (
                total,
                ks::Strom::neu(quelle, u64::MAX, total.max(1)).mit_kapazitaet(total),
            ),
            Some(b) => {
                let s = (b / slot_bytes).max(1).min(total as u64) as usize;
                (s, ks::Strom::neu(quelle, b, s).mit_kapazitaet(s))
            }
        };
        let lager = slots.div_ceil(4).max(1) as u32;
        let grenze = inner.device.limits().max_texture_array_layers;
        if lager > grenze {
            return Err(GfxError::Device(format!(
                "Palast: {slots} Slots brauchen {lager} Ebenen ueber dem Limit {grenze}"
            )));
        }
        let tex = inner.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("d-vis-pal"),
            size: wgpu::Extent3d {
                width: 128,
                height: 128,
                depth_or_array_layers: lager,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut pal = Palast {
            strom,
            width: pw,
            height: ph,
            gx,
            gy,
            slot_belegt: vec![None; slots],
            table: vec![u32::MAX; total],
            rahmen: 0,
        };
        if g.vis_budget.is_none() {
            // Vollvorrat: der Strom bucht alles sofort, der Upload
            // geschieht synchron — kein Rahmenverzug, wie eh und je.
            let alle = pal.strom.vorbelegung_voll(0);
            for (k, s) in alle.iter().enumerate() {
                pal.slot_belegt[k] = Some(*s);
                let idx = pal.seiten_index(s);
                pal.table[idx] = k as u32;
                lade_palast_seite(inner, &tex, &pal, *s, k as u32);
            }
        }
        let view = tex.create_view(&wgpu::TextureViewDescriptor {
            label: Some("d-vis-pal-view"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let tab = inner.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("d-vis-pal-tab"),
            size: (pal.table.len() * 4).max(4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        inner.queue.write_buffer(&tab, 0, pod_vec_bytes(&pal.table));
        self.vis_pal_tex = tex;
        self.vis_pal_view = view;
        self.vis_pal_tab_buf = tab;
        self.palast = Some(pal);
        self.palast_key = Some(key);
        Ok(())
    }

    /// Ein Rahmen des Palasts: Bedarf melden (UV-Spannen je Quell-Mesh,
    /// gewandelt durch die Record-Transform), den Strom sorgen lassen,
    /// die Beschluesse ausfuehren — Slots fuellen, Tabelle schreiben.
    /// Mehr nicht: der Strom waehlt, der Palast gehorcht.
    fn palast_service(&mut self, inner: &Inner, g: &GdrFrame<'_>) -> Result<(), GfxError> {
        use re_render::kachelstrom as ks;
        let Some(pal) = self.palast.as_mut() else {
            return Ok(());
        };
        // Bedarf: konservative UV-Spanne je Quell-Mesh (gecacht am
        // Geo-Stempel), mal der Record-Transform der Instanzen.
        let mut bedarf: Vec<ks::Seite> = Vec::new();
        if let (Some(geo), Some(mats)) = (g.meshlets, g.vis_materials) {
            let spans = &mut self.pal_uv_cache;
            if spans.0 != geo.stamp || spans.1 != geo.descs.len() {
                let n = geo
                    .descs
                    .iter()
                    .map(|d| d.mesh as usize + 1)
                    .max()
                    .unwrap_or(0);
                let mut v = vec![([f32::MAX, f32::MAX], [f32::MIN, f32::MIN]); n];
                for d in &geo.descs {
                    let r = &mut v[d.mesh as usize];
                    let a = d.vertex_offset as usize;
                    let b = (d.vertex_offset + d.vertex_count) as usize;
                    for vtx in &geo.vertices[a..b] {
                        r.0 = [r.0[0].min(vtx.uv[0]), r.0[1].min(vtx.uv[1])];
                        r.1 = [r.1[0].max(vtx.uv[0]), r.1[1].max(vtx.uv[1])];
                    }
                }
                // Meshes ohne Vertexe: Punkt bei Null — leerer Bedarf.
                for r in v.iter_mut() {
                    if r.0[0] > r.1[0] {
                        r.0 = [0.0; 2];
                        r.1 = [0.0; 2];
                    }
                }
                *spans = (geo.stamp, geo.descs.len(), v);
            }
            let spans = &self.pal_uv_cache.2;
            for (ii, inst) in g.instances.iter().enumerate() {
                let Some(m) = mats.get(ii) else { continue };
                if m.base_layer == re_render::sichtpuffer::VIS_NO_TEXTURE {
                    continue;
                }
                let Some(&(lo, hi)) = spans.get(inst.mesh) else {
                    continue;
                };
                // Rechteck-Ecken durch die Transform — bei negativer
                // Streckung kippen die Raender, also beide Enden pruefen.
                let mut loq = [
                    lo[0] * m.uv_scale[0] + m.uv_offset[0],
                    lo[1] * m.uv_scale[1] + m.uv_offset[1],
                ];
                let mut hiq = [
                    hi[0] * m.uv_scale[0] + m.uv_offset[0],
                    hi[1] * m.uv_scale[1] + m.uv_offset[1],
                ];
                for a in 0..2 {
                    if hiq[a] < loq[a] {
                        std::mem::swap(&mut loq[a], &mut hiq[a]);
                    }
                }
                bedarf.extend(
                    pal.strom
                        .quelle()
                        .bedarf_rechteck(m.base_layer, 0, loq, hiq),
                );
            }
        }
        pal.strom.melde_all(&bedarf);
        pal.rahmen += 1;
        let lauf = pal.strom.sorge(pal.rahmen);
        // Entlassungen zuerst: sie machen Slots fuer die Ankunft frei.
        for s in &lauf.entlassen {
            if let Some(k) = pal.slot_belegt.iter().position(|x| *x == Some(*s)) {
                pal.slot_belegt[k] = None;
                let idx = pal.seiten_index(s);
                pal.table[idx] = u32::MAX;
            }
        }
        for s in &lauf.laden {
            let k = pal
                .slot_belegt
                .iter()
                .position(|x| x.is_none())
                .expect("Slot-Decke haelt: der Strom bestellt nie ueber die Kapazitaet");
            pal.slot_belegt[k] = Some(*s);
            let idx = pal.seiten_index(s);
            pal.table[idx] = k as u32;
            lade_palast_seite(inner, &self.vis_pal_tex, pal, *s, k as u32);
        }
        inner
            .queue
            .write_buffer(&self.vis_pal_tab_buf, 0, pod_vec_bytes(&pal.table));
        Ok(())
    }

    fn resize(&mut self, inner: &mut Inner) {
        let upscale = self.upscale;
        let shadow = self.shadow;
        let pshadow = self.pshadow;
        let temporal = self.temporal;
        let gdr = self.gdr_enabled;
        let msl = self.msl_enabled;
        let vis = self.vis_enabled;
        let vis_graph = self.vis_graph.clone();
        let sdfgi = self.sdfgi;
        let froxel = self.froxel;
        *self = Self::new(
            inner,
            upscale,
            shadow,
            pshadow,
            temporal,
            gdr,
            msl,
            vis,
            vis_graph.as_deref(),
            sdfgi,
            froxel,
        );
    }

    /// Die Upscale-Einstellung, fuer die diese Zustaende gebaut wurden —
    /// das Backend vergleicht sie gegen den Wunsch des Aufrufers.
    pub(crate) fn upscale(&self) -> Option<DeferredUpscale> {
        self.upscale
    }

    /// Die Schatten-Einstellung, fuer die diese Zustaende gebaut wurden
    /// (dieselbe Vergleichslogik wie bei `upscale`).
    pub(crate) fn shadow(&self) -> Option<DeferredShadow> {
        self.shadow
    }

    pub(crate) fn pshadow(&self) -> Option<DeferredPointShadow> {
        self.pshadow
    }

    pub(crate) fn temporal(&self) -> Option<DeferredTemporal> {
        self.temporal
    }

    /// Ob diese Zustände fuer den Getrieben-Pfad gebaut wurden —
    /// dieselbe Vergleichslogik wie bei `upscale`.
    pub(crate) fn gdr_enabled(&self) -> bool {
        self.gdr_enabled
    }

    /// Meshlet-Kette konfiguriert (Graph-Knoten `d-msl`)?
    pub(crate) fn msl_enabled(&self) -> bool {
        self.msl_enabled
    }

    /// Der bestellte Sichtpuffer-Betrieb (M19, Box 2) — ebenfalls ein
    /// Schluessel der Neubau-Entscheidung; setzt `msl_enabled` voraus.
    pub(crate) fn vis_enabled(&self) -> bool {
        self.vis_enabled
    }

    /// Bilanz des Seiten-Palasts (hochgeladen, entlassen, resident) —
    /// Panel und Tore; `None`, solange keine Palette ueber den
    /// Kachelstrom laeuft (M19, Kiste 5).
    pub(crate) fn vis_palast_bilanz(&self) -> Option<(u64, u64, u64)> {
        let p = self.palast.as_ref()?;
        Some((
            p.strom.hochgeladen,
            p.strom.entlassen_gesamt,
            p.strom.resident_seiten(),
        ))
    }

    /// Die bestellte GI-Stufen-Aufloesung (M6, Box 2 Live) — der
    /// Schluessel fuer die Neubau-Entscheidung des Backends.
    pub(crate) fn sdfgi(&self) -> Option<u32> {
        self.sdfgi
    }

    /// Die bestellten Foxel-Raster-Achsen (M6, Box 3) — der Schluessel
    /// fuer die Neubau-Entscheidung des Backends.
    pub(crate) fn froxel(&self) -> Option<[u32; 3]> {
        self.froxel
    }

    /// Die aktuelle Akkumulations-History (Display-Groesse, RGBA-Float,
    /// Zeilen-major) — Beweiskanal des Temporal-Tests gegen den
    /// CPU-Kern `re_render::tupscale`.
    pub(crate) fn read_temporal(
        &self,
        inner: &Inner,
    ) -> Result<(u32, u32, Vec<[f32; 4]>), GfxError> {
        if self.temporal.is_none() {
            return Err(GfxError::Device(
                "kein temporaler Upscaler konfiguriert".into(),
            ));
        }
        if self.tup_frame == 0 {
            return Err(GfxError::Device("noch kein Temporal-Frame gelaufen".into()));
        }
        let (dw, dh) = self.display;
        let last = ((self.tup_frame - 1) % 2) as usize;
        let raw =
            crate::readback_texture(&inner.device, &inner.queue, &self.tup_tex[last], dw, dh, 16)?;
        let px = raw
            .as_chunks::<16>()
            .0
            .iter()
            .map(|c| {
                let mut f = [0.0f32; 4];
                for (k, slot) in f.iter_mut().enumerate() {
                    *slot = f32::from_bits(u32::from_le_bytes([
                        c[k * 4],
                        c[k * 4 + 1],
                        c[k * 4 + 2],
                        c[k * 4 + 3],
                    ]));
                }
                f
            })
            .collect();
        Ok((dw, dh, px))
    }

    /// Die Indirect-Argumente des letzten Getrieben-Frames, zurueckgelesen
    /// vom GPU-Buffer: je Mesh (index_count, instance_count, first_index,
    /// base_vertex, first_instance). Der Beweiskanal des Spiegel-Tests
    /// gegen den CPU-Kern `re_render::gdr::cull`.
    pub(crate) fn read_gdr_args(&self, inner: &Inner) -> Result<Vec<GdrArgsRow>, GfxError> {
        if !self.gdr_enabled || self.gdr_last_meshes == 0 {
            return Err(GfxError::Device("kein Getrieben-Frame gerendert".into()));
        }
        let stride = std::mem::size_of::<GdrArgPod>();
        let raw = crate::readback_buffer(
            &inner.device,
            &inner.queue,
            &self.gdr_args_buf,
            (self.gdr_last_meshes * stride) as u64,
        )?;
        let out = raw
            .chunks_exact(stride)
            .map(|c| {
                // 20-Byte-Record = DrawIndexedIndirectArgs (API-Layout)
                let u = |k: usize| u32::from_le_bytes(c[k * 4..k * 4 + 4].try_into().unwrap());
                (u(0), u(1), u(2), u(3) as i32, u(4))
            })
            .collect();
        Ok(out)
    }

    /// Die sichtbaren Instanz-IDs des letzten Getrieben-Frames (Rohinhalt
    /// des Listen-Buffers; die Fuellung je Schublade ist wegen atomicAdd
    /// nur als Menge deterministisch — wie beim Vorbild).
    pub(crate) fn read_gdr_list(&self, inner: &Inner) -> Result<Vec<u32>, GfxError> {
        if !self.gdr_enabled || self.gdr_last_instances == 0 {
            return Err(GfxError::Device("kein Getrieben-Frame gelaufen".into()));
        }
        let n = self.gdr_last_instances;
        let raw = crate::readback_buffer(
            &inner.device,
            &inner.queue,
            &self.gdr_list_buf,
            (n * std::mem::size_of::<u32>()) as u64,
        )?;
        Ok(raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(c[..].try_into().unwrap()))
            .collect())
    }

    /// Die Indirect-Argumente des letzten Meshlet-Frames, zurueckgelesen
    /// vom GPU-Buffer: je Meshlet (index_count, instance_count,
    /// first_index, base_vertex, first_instance). Beweiskanal des
    /// Spiegel-Tests gegen den CPU-Kern `re_render::meshlet::cull`.
    pub(crate) fn read_msl_args(&self, inner: &Inner) -> Result<Vec<GdrArgsRow>, GfxError> {
        if !self.msl_enabled || self.msl_last_msls == 0 {
            return Err(GfxError::Device("kein Meshlet-Frame gerendert".into()));
        }
        let stride = std::mem::size_of::<GdrArgPod>();
        let raw = crate::readback_buffer(
            &inner.device,
            &inner.queue,
            &self.msl_args_buf,
            (self.msl_last_msls * stride) as u64,
        )?;
        let out = raw
            .chunks_exact(stride)
            .map(|c| {
                // 20-Byte-Record = DrawIndexedIndirectArgs (API-Layout)
                let u = |k: usize| u32::from_le_bytes(c[k * 4..k * 4 + 4].try_into().unwrap());
                (u(0), u(1), u(2), u(3) as i32, u(4))
            })
            .collect();
        Ok(out)
    }

    /// Die sichtbaren Instanz-IDs des letzten Meshlet-Frames (Rohinhalt
    /// des Listen-Buffers, Kapazitaets-Grenze; die Fuellung je Meshlet-
    /// Schublade ist wegen atomicAdd nur als Menge deterministisch —
    /// wie beim Vorbild).
    pub(crate) fn read_msl_list(&self, inner: &Inner) -> Result<Vec<u32>, GfxError> {
        if !self.msl_enabled || self.msl_last_list == 0 {
            return Err(GfxError::Device("kein Meshlet-Frame gelaufen".into()));
        }
        let n = self.msl_last_list;
        let raw = crate::readback_buffer(
            &inner.device,
            &inner.queue,
            &self.msl_list_buf,
            (n * std::mem::size_of::<u32>()) as u64,
        )?;
        Ok(raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(c[..].try_into().unwrap()))
            .collect())
    }

    /// Interne Ziel-Groesse (bei Upscale = Display / Skala).
    pub(crate) fn internal_size(&self) -> (u32, u32) {
        self.size
    }
}
