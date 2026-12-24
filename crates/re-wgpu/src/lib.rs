//! # re-wgpu — Referenz-Backend für `re_render::GfxBackend`
//!
//! Öffentlicher Standard-Renderer: Vulkan (Linux), DX11/DX12 (Windows),
//! Metal (macOS) und WebGPU (wasm32) laufen über **ein** wgpu-HAL —
//! DX-Versionen werden nie selbst implementiert, naga übersetzt WGSL.
//!
//! M1-Stand: Offscreen-Rendering (Ziel-Textur + Readback zu PNG), damit
//! der Renderer auf dem headless Pi prüfbar ist und in der CI läuft.
//! M2-Stand: mit Feature `window` zusätzlich Fenster-Rendering — die App
//! reicht den winit-Fenster-Handle via [`GfxBackend::set_window_source`]
//! durch, das Backend erzeugt daraus eine Surface und konfiguriert einen
//! Swapchain. Ohne Feature bleibt das Crate headless baubar (Pi/CI).
//!
//! M8 Box B VFX: `fx::FxGpu` sammelt die Teilchen-Charge aus `re-vfx`
//! in ein Float-Ziel — `fx.wgsl` spiegelt `re_vfx::raster::splat` Zug
//! für Zug, das Tor `tests/fx.rs` verifiziert pixelweise gegen die
//! CPU-Referenz. Daneben steht mit `overlay_hw` eine optionale,
//! hardware-blendende Schnellstraße (Instanz-Quads auf `Rgba16Float`),
//! die gegen dieselbe Referenz mit der weiteren Familie „halb“ misst.
//!
//! Shader: `shader.wgsl` — Lambert + Albedo-Textur oder Basisfarbe,
//! Transparenz über eine eigene Blend-Pipeline. Culling bleibt in M1
//! aus (Windings aus glTF/Primitives sind gemischt); M1b aktiviert es
//! wieder, sobald die Windings-Regel dokumentiert ist.

use std::collections::HashMap;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use re_core::mesh::Mesh;
use re_render::{Camera, DrawBatch, GfxBackend, GfxError};

pub mod bake;
pub mod belag;
pub mod brechung;
pub mod clipmap;
pub mod deferred;
pub mod einwecker;
pub mod fieldgpu;
pub mod film;
pub mod fx;
pub mod glanz;
pub mod godrays;
pub mod kaustik;
pub mod kueche;
pub mod meer;
pub mod meshdf;
pub mod offline;
pub mod passclock;
pub mod pt;
pub mod rc;
pub mod rr;
pub mod sdf;
pub mod tiefenlicht;
pub mod ui;
pub mod vorwaerme;
pub mod vsm;
pub mod wolkenform;

pub use bake::BakeGpu;
pub use belag::BelagGpu;
pub use brechung::{BrechungGpu, Sonden};
pub use clipmap::ClipGpu;
pub use fieldgpu::{FieldGpu, FieldInit};
pub use film::FilmGpu;
pub use glanz::GlanzGpu;
pub use godrays::GlowGpu;
pub use kaustik::{KaustikGpu, KaustikSonde};
pub use meer::MeerGpu;
pub use meshdf::MeshDfGpu;
pub use offline::OfflineGpu;
pub use passclock::{PassClock, Runde as PassClockRunde};
pub use pt::PtGpu;
pub use rc::RcGpu;
pub use rr::RrGpu;
pub use sdf::SdfGpu;
pub use tiefenlicht::{TiefenSonde, TiefenlichtGpu};
pub use vsm::VsmGpu;
pub use wolkenform::{WolkenSonde, WolkenformGpu};

use deferred::Deferred;
pub use deferred::{
    DeferredBatch, DeferredFroxel, DeferredHdr, DeferredLight, DeferredPointShadow, DeferredRtGi,
    DeferredSdfGi, DeferredShadow, DeferredTemporal, DeferredUpscale, GBufferReadback, GdrFrame,
    GdrInstance, HdrReadback, CLUSTER_CAP, CLUSTER_SLICES, CLUSTER_TILE, GDR_MAX_MESHES,
};
// Typ-alias aus dem Kern (Zeilenformat des Indirect-Readbacks) — hier
// mitgenommen, damit Test-Aufrfrufer nicht zwei Crate-Pfade brauchen.
pub use re_render::GdrArgsRow;

const SHADER: &str = include_str!("../shader.wgsl");
const COPY_ROW_ALIGN: u32 = 256;
/// Lichtrichtung wie im ISO-Baker (iso.rs), damit Bakes und Echtzeitbild matchen.
/// Sonnenrichtung des Standard-Szenarios — zeigt zum Licht (y positiv
/// nach oben). Der Schatten-Kern will die Fallrichtung: negieren.
/// Tests referenzieren denselben Wert, damit CPU- und GPU-Seite
/// dieselbe Sonne sehen.
pub const LIGHT_DIR: [f32; 3] = [0.45, 0.82, 0.35];

/// M18 Kiste 1: die Lichtrichtung der Weltuhr eichen — auf die
/// Nennrichtung normieren (Grundrechenarten plus `sqrt`) und die
/// Tagesphase auf 0..=1 klemmen. Nicht endliche oder entartete
/// Richtungen sagen ehrlich ab; die Sonne darf nicht verschwinden.
pub fn licht_eichen(dir: [f32; 3], phase: f32) -> Result<([f32; 3], f32), String> {
    let [x, y, z] = dir;
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return Err("licht: Richtung ist nicht endlich".into());
    }
    let norm = (x * x + y * y + z * z).sqrt();
    if !norm.is_finite() || norm <= 0.0 {
        return Err("licht: Richtung ist entartet (Laenge 0)".into());
    }
    let s = 1.0 / norm;
    Ok(([x * s, y * s, z * s], phase.clamp(0.0, 1.0)))
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CamUni {
    view_proj: [[f32; 4]; 4],
    light_dir_time: [f32; 4],
    /// Rueckwaertstransformation fuer die Schatten-Rekonstruktion des
    /// Deferred-Lightings (Clip → Welt). Der Forward-Shader nutzt sie
    /// nicht — das Uniform ist geteilt und darf groesser sein.
    inv_view_proj: [[f32; 4]; 4],
    /// Augenpunkt in Weltkoordinaten (Foxel-Nebel): xyz = Position,
    /// w = 1. Nur der Deferred-Shader liest ihn; der Forward-Shader
    /// laesst das Ende des Uniforms liegen.
    eye: [f32; 4],
    /// Reliefblatt (M16 Kiste 4): (origin.x, origin.z, step, seite-1).
    /// `fs_graph` tastet die Relief-Textur damit nearest; die
    /// Basis-Pipeline `fs` laesst auch diese Zeile liegen. Default:
    /// ein 1×1-Nullblatt mit Schritt 1 — harmless, nie sampeln ohne Grund.
    relief: [f32; 4],
    /// Wertblaetter (M17-B3): Feuchte- und Schaum-Matte, je
    /// (origin.x, origin.z, step, seite-1). Defaults sind
    /// 1×1-Nullblaetter — ohne Bindung lesen die Eingaenge 0.
    feuchte: [f32; 4],
    schaum: [f32; 4],
}

impl CamUni {
    /// Augenpunkt aus der View-Matrix zurueckgeholt (Inverse am
    /// Nullpunkt) — dieselbe Rechnung, die der CPU-Kern
    /// `re_render::froxel` fuer die Streuecke nutzt.
    fn eye_of(camera: &re_render::Camera) -> [f32; 4] {
        let e = camera.view.inverse().transform_point3(glam::Vec3::ZERO);
        [e.x, e.y, e.z, 1.0]
    }
}

/// Wertblatt-Default (M17-B3): ein 1×1-R32Float mit 0 — dasselbe
/// ehrliche Nullblatt-Muster, das der Reliefblatt-Default vorlebte.
fn null_blatt(device: &wgpu::Device, queue: &wgpu::Queue, label: &'static str) -> wgpu::Texture {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        pod_bytes(&0.0f32),
        wgpu::TexelCopyBufferLayout::default(),
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    tex
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BatchUni {
    world: [[f32; 4]; 4],
    base_color: [f32; 4],
    /// .x = 1 → Textur sampeln; .y = 1 → Billboard (unlit, aus Sheet).
    /// Absicht: nur 16-Byte-Felder, damit Rust-Layout und WGSL-Uniform-
    /// Layout (vec3-align=16!) identisch sind.
    has_texture: [u32; 4],
    /// normalisiertes UV-Rechteck (u0, v0, du, dv) für Sheet-Ausschnitte.
    uv_rect: [f32; 4],
}

/// Bone-Matrix-Block für Linear Blend Skinning (Animation Box B):
/// `n` gültige Matrizen (clampiert auf `MAX_BONES`), Rest Identität.
/// Das `n`-Feld spiegelt der Shader — Einflüsse jenseits `n` zählen
/// nicht, exakt wie im CPU-Referenzkern `re_world::pose::blend_bone`.
#[repr(C)]
#[derive(Clone, Copy)]
struct BoneUni {
    n: u32,
    _pad: [u32; 3],
    mats: [[[f32; 4]; 4]; MAX_BONES],
}

const _: () = assert!(std::mem::offset_of!(BoneUni, mats) == 16);

/// Obergrenze gehäuteter Gelenke pro Batch (Uniform-Block, 4 KiB).
/// Häutet ein Skelett mehr, zeichnet der Pfad die ersten 64 Gelenke
/// und lässt die übrigen in Bind-Position — dokumentierte Grenze.
/// Der Szenen-Viewport (`re_editor::scene_view::MAX_BONES`) klemmt auf
/// denselben Wert; ein Tor vergleicht beide Zahlen.
pub const MAX_BONES: usize = 64;

#[repr(C)]
#[derive(Clone, Copy)]
struct Vtx {
    pos: [f32; 3],
    nrm: [f32; 3],
    uv: [f32; 2],
    /// JOINTS_0: Gelenk-Indizes des Skins (Animation Box B); 0 bei
    /// unhäutbaren Vertexen.
    joints: [u16; 4],
    /// WEIGHTS_0: Gewichte zu `joints`, Summe 1 (glTF-Doktrin);
    /// lauter Nullen = Vertex bleibt in Bind-Position.
    weights: [f32; 4],
}

/// Layout-Anker: Rust-Repräsentation und WGSL-Attribut-Offsets müssen
/// bitgleich bleiben (pod_vec_bytes schreibt ohne Padding-Korrektur).
const _: () = {
    assert!(std::mem::size_of::<Vtx>() == 56);
    assert!(std::mem::offset_of!(Vtx, pos) == 0);
    assert!(std::mem::offset_of!(Vtx, nrm) == 12);
    assert!(std::mem::offset_of!(Vtx, uv) == 24);
    assert!(std::mem::offset_of!(Vtx, joints) == 32);
    assert!(std::mem::offset_of!(Vtx, weights) == 40);
};

/// Bytes eines #[repr(C)]-POD-Werts (bewusst ohne bytemuck — hält den
/// Abhängigkeitsbaum klein; alle Structs hier sind Copy + repr(C)).
pub(crate) fn pod_bytes<T>(v: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, std::mem::size_of::<T>()) }
}

/// Bytes eines dichten POD-Vektors (Vtx/u32 — alle repr(C), keine Padding-Lücken).
pub(crate) fn pod_vec_bytes<T: Copy>(v: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

const VERTEX_ATTRS: [wgpu::VertexAttribute; 3] = [
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x3,
        offset: 0,
        shader_location: 0,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x3,
        offset: 12,
        shader_location: 1,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x2,
        offset: 24,
        shader_location: 2,
    },
];

/// Häutende Pfade: Vorwärts-Pipeline, Deferred-Geometrie und beide
/// Schatten-Pfade — dieselben drei Slots plus JOINTS/WEIGHTS. Der
/// Getrieben-Astein (GDR) hält weiterhin [`VERTEX_ATTRS`] (sein
/// Shader kennt die Haut-Slots nicht; wgpu mag Attribute ohne
/// Shader-Eingang nicht) — Haut-Batches erzwingen den klassischen
/// Deferred-Zweig.
const FORWARD_ATTRS: [wgpu::VertexAttribute; 5] = [
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x3,
        offset: 0,
        shader_location: 0,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x3,
        offset: 12,
        shader_location: 1,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x2,
        offset: 24,
        shader_location: 2,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Uint16x4,
        offset: 32,
        shader_location: 3,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: 40,
        shader_location: 4,
    },
];

fn mat4(m: glam::Mat4) -> [[f32; 4]; 4] {
    m.to_cols_array_2d()
}

/// Textur → RGBA-Rohbytes per Copy-Buffer (Zeilen ohne 256er-Padding).
/// `bpp` = Bytes/Pixel des Formats (RGBA8 und RG16F liefern je 4).
pub(crate) fn readback_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    w: u32,
    h: u32,
    bpp: u32,
) -> Result<Vec<u8>, GfxError> {
    readback_texture_layer(device, queue, tex, w, h, bpp, 0)
}

/// Wie `readback_texture`, aber von einer Schicht einer Array-Textur
/// (Shadow-Map je Kaskade) — der Copy-Origin zeigt in die Tiefe.
pub(crate) fn readback_texture_layer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    w: u32,
    h: u32,
    bpp: u32,
    layer: u32,
) -> Result<Vec<u8>, GfxError> {
    let unpadded = w * bpp;
    let padded = unpadded.div_ceil(COPY_ROW_ALIGN) * COPY_ROW_ALIGN;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback-tex"),
        size: u64::from(padded) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("readback-tex-enc"),
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: 0,
                y: 0,
                z: layer,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| GfxError::Device(format!("poll: {e}")))?;
    rx.recv()
        .map_err(|_| GfxError::Device("map-Kanal abgerissen".into()))?
        .map_err(|e| GfxError::Device(format!("map: {e}")))?;
    let view = slice
        .get_mapped_range()
        .map_err(|e| GfxError::Device(format!("mapped range: {e}")))?;
    let mut out = Vec::with_capacity((w * h * bpp) as usize);
    for row in view.chunks_exact(padded as usize) {
        out.extend_from_slice(&row[..unpadded as usize]);
    }
    drop(view);
    staging.unmap();
    Ok(out)
}

/// Bytes eines Storage-Buffers (GPU-Inhalt → CPU) — fuer den
/// Listen-Vergleich des Compute-Cullings. Buffer-zu-Buffer-Kopien
/// kennen keine Zeilen-Ausrichtung, also genügt die exakte Größe.
pub(crate) fn readback_buffer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    src: &wgpu::Buffer,
    size: u64,
) -> Result<Vec<u8>, GfxError> {
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback-buf"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("readback-buf-enc"),
    });
    enc.copy_buffer_to_buffer(src, 0, &staging, 0, size);
    queue.submit([enc.finish()]);
    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| GfxError::Device(format!("poll: {e}")))?;
    rx.recv()
        .map_err(|_| GfxError::Device("map-Kanal abgerissen".into()))?
        .map_err(|e| GfxError::Device(format!("map: {e}")))?;
    let view = slice
        .get_mapped_range()
        .map_err(|e| GfxError::Device(format!("mapped range: {e}")))?;
    let out = view.to_vec();
    drop(view);
    staging.unmap();
    Ok(out)
}

/// wgpu v30 liefert `impl Future` für Adapter/Device-Request. Ohne
/// Async-Runtime im API-Vertrag des Traits: kleiner Spin-poll-Blocker
/// (die Requests sind nach wenigen Polls fertig, kein Langzeit-Blocker).
fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut future = pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// Fenster-Handle, das die Surface-Erzeugung überleben darf: hält das
/// `Arc<Window>` und delegiert die raw-window-handle-Traits darauf.
/// wgpu box't das Ziel in `SurfaceTarget::DisplayAndWindow` und der
/// Surface-Handle bleibt gültig, solange die Surface lebt — deshalb hier
/// ein owned Arc und kein borrowed Referenz-Handle.
#[cfg(feature = "window")]
#[derive(Clone)]
struct WindowSource(std::sync::Arc<winit::window::Window>);

#[cfg(feature = "window")]
impl wgpu::rwh::HasWindowHandle for WindowSource {
    fn window_handle(&self) -> Result<wgpu::rwh::WindowHandle<'_>, wgpu::rwh::HandleError> {
        self.0.window_handle()
    }
}

#[cfg(feature = "window")]
impl wgpu::rwh::HasDisplayHandle for WindowSource {
    fn display_handle(&self) -> Result<wgpu::rwh::DisplayHandle<'_>, wgpu::rwh::HandleError> {
        self.0.display_handle()
    }
}

#[derive(Default)]
struct MeshGpu {
    vertex: Option<wgpu::Buffer>,
    index: Option<wgpu::Buffer>,
    n_vertices: u32,
    n_indices: u32,
    /// Content stamp of the uploaded CPU mesh (see `re_core::mesh::Mesh::stamp`).
    stamp: u64,
}

struct Inner {
    device: wgpu::Device,
    queue: wgpu::Queue,
    size: (u32, u32),
    /// Bleibt alive, damit Surface/Adapter intern gültige Referenzen behalten.
    #[allow(dead_code)]
    instance: wgpu::Instance,
    /// Format des Farbziels: Surface-Format (Fenster) oder Rgba8UnormSrgb (Offscreen).
    format: wgpu::TextureFormat,
    /// Fenster-Surface; None = Offscreen-Ziel-Textur.
    surface: Option<wgpu::Surface<'static>>,
    surface_cfg: Option<wgpu::SurfaceConfiguration>,
    #[allow(dead_code)]
    // bleibt alive, solange color_view referenziert wird (nur Offscreen echtes Ziel)
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    #[allow(dead_code)] // dito für depth_view
    depth: wgpu::Texture,
    depth_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    /// Kachel-Sampler (M16 Kiste 5): Repeat + Mip-Mischung + Anisotropie,
    /// geniest nur vom Material-Pfad (`fs_graph`, `samp_kachel`).
    sampler_kachel: wgpu::Sampler,
    white_view: wgpu::TextureView,
    /// Reliefblatt (M16 Kiste 4): Höhe-Raster als R32Float-Textur;
    /// `relief_params` = (origin.x, origin.z, step, seite-1). Default
    /// ist ein 1×1-Nullblatt — die Basis-Pipeline sampelt es nie.
    relief_tex: wgpu::Texture,
    relief_view: wgpu::TextureView,
    relief_params: [f32; 4],
    /// Wertblaetter (M17-B3): Feuchte- und Schaum-Matte als je eine
    /// R32Float-Textur, Params wie beim Reliefblatt. Defaults sind
    /// 1×1-Nullblaetter; die Basis-Pipeline sampelt sie nie.
    feuchte_tex: wgpu::Texture,
    feuchte_view: wgpu::TextureView,
    feuchte_params: [f32; 4],
    schaum_tex: wgpu::Texture,
    schaum_view: wgpu::TextureView,
    schaum_params: [f32; 4],
    /// M18 Kiste 1: Lichtrichtung zur Laufzeit (zum Licht hin) und die
    /// Tagesphase der Weltuhr in `light_dir_time.w`. Vorgaben sind
    /// `LIGHT_DIR` und 0 — ohne Weltuhr malt der Frame bitgleich weiter.
    licht_dir: [f32; 3],
    licht_phase: f32,
    /// Splat-Karten (M16 Kiste 6): gebundenes 2D-Array kachelnder
    /// Materialkarten am Kamera-Binding; Default ist eine weisse
    /// 1×1-Schicht (`splats_fallback`). Die Basis-Pipeline sampelt
    /// es nie — Bild ohne Set bleibt bitgleich.
    splats_view: wgpu::TextureView,
    splats_fallback: wgpu::Texture,
    /// Geladene Splat-Sets, schluessel: die Pfadliste mit '|' verbunden.
    splat_cache: HashMap<String, (wgpu::Texture, wgpu::TextureView)>,
    cam_buf: wgpu::Buffer,
    g1: wgpu::BindGroupLayout,
    cam_bind: wgpu::BindGroup,
    /// M21 Kiste 10: Reserve-Kamera-Slots für geteilte Fläche — je
    /// Ansicht (k >= 1) ein eigener Uniform-Puffer mit eigener Bindung,
    /// weil alle Kamera-Werte vor dem Submit geschrieben werden und ein
    /// einzelner Puffer nur die letzte Aufnahme behält. Slot 0 ist immer
    /// `cam_buf`/`cam_bind` — der Einkamera-Weg bleibt bitgleich.
    split_cams: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    /// Einmaliger Bone-Block mit `n = 0`: unhäutete Batches binden
    /// ihn — der Shader bleibt dann bitgleich zum Weg vor Box B.
    bone_identity: wgpu::Buffer,
    pipe_opaque: wgpu::RenderPipeline,
    pipe_blend: wgpu::RenderPipeline,
    /// Bindungs-Layout der Kamera — brauchen die Varianten-Pipelines
    /// (Box AD) zum Nachbauen.
    g0: wgpu::BindGroupLayout,
    /// Box AD: Pipeline-Varianten des kompilierten Materialgraphs,
    /// nach FNV-Stempel des Programmtextes.
    pipe_graph: HashMap<u64, MaterialVariant>,
    /// Box AD: aktiv gebundenes Programm (Stempel + Text); `None` =
    /// Basis-Pipeline — Bild bitgleich zur Zeit vor Box AD.
    graph_text: Option<(u64, String)>,
    /// M16 Kiste 7: aktiv gebundenes Terrain-Splattierungs-Programm
    /// (Stempel + Text) — Batches mit `terrain: true` zeichnen durch
    /// es und teilen sich das Varianten-Verzeichnis (`pipe_graph`).
    /// `None` = keine Terrain-Wahl; jene Batches nehmen dann die
    /// naechstbeste Pipeline (Viewport-Programm oder Basis).
    terrain_text: Option<(u64, String)>,
    /// M16 Kiste 8: wirksame Anisotropie-Stufe des Kachel-Samplers —
    /// 8, wenn der Adapter `ANISOTROPIC_FILTERING` meldet, sonst 1.
    /// wgpu-core klemmt die 8-fach-Klausel des `kachel-repeat`-
    /// Samplers hart auf 1 zurueck; dieser Wert sagt, was wirklich
    /// gilt (ehrliche Grenze, kein Treiber-Betrug). 0 = noch kein Geraet.
    aniso_stufe: u8,
    /// TODO(M1c): Key durch stabile Asset-IDs ersetzen; Zeiger-Keys sind
    /// nur für den Offscreen-Demo-Pfad okay.
    mesh_cache: HashMap<usize, MeshGpu>,
    /// Stream-Zellen in GPU-Residenz (M3c-Handoff): explizit vergebene
    /// 64-Bit-Ids → Buffer. `upload_cell` legt an, `release_cell`
    /// nimmt weg; Batches mit `cell`-Id zeichnen nur, was hier liegt.
    cell_cache: HashMap<u64, MeshGpu>,
    tex_cache: HashMap<String, (wgpu::Texture, wgpu::TextureView)>,
    /// Billboard-Sheets unter frei gewählter ID (Upload vom Aufrufer).
    sheet_cache: HashMap<u64, (wgpu::Texture, wgpu::TextureView, u32, u32)>,
    /// UI-Pipelines für den Overlay-Pass aufs Farbziel (M4 P1): Format
    /// ist das des eigentlichen Ziels, Pipeline lazy beim ersten Overlay.
    ui_over: Option<ui::UiGpu>,
    /// Box AC: GPU-Pass-Takt (Timestamp-Abfragen), schweigt ohne
    /// Adapter-Segnung.
    clock: GpuClock,
    /// M19 Kiste 4: Zeitnehmer der Deferred-Kette — Millisekunden je
    /// Pass, schweigt ohne Adapter-Segnung (Parität mit `clock`).
    passclock: crate::passclock::PassClock,
}

/// M16 Kiste 7: Welches Programm einen Batch malt. Gewaehlt wird das
/// in der Vorbereitung; fehlt das Programm im Pass, greift der
/// naechstbeste Fall (Doku bei `DrawBatch::terrain`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Programm {
    Basis,
    Ansicht,
    Gelaende,
}

/// Für den Render-Pass vorbereitete Draw-Ressourcen (alle Handles owned).
struct Prepared {
    blend: bool,
    /// Box AD / M16 Kiste 7: Pipeline-Wahl des Batches —
    /// Basis, Viewport-Programm oder Terrain-Programm
    /// (nie Sprites: die bleiben unlit).
    prog: Programm,
    vbuf: wgpu::Buffer,
    ibuf: Option<wgpu::Buffer>,
    n_vertices: u32,
    n_indices: u32,
    bind: wgpu::BindGroup,
}

/// Zwei Takt-Zacken (Ticks) → Millisekunden, `period_ns` ist die
/// Tick-Länge aus der Queue. `None`, wenn das Ende vor dem Anfang
/// landete — ehrliche Verweigerung statt erfundener Negativzeit.
pub fn ticks_nach_ms(begin: u64, end: u64, period_ns: f32) -> Option<f64> {
    let d = end.checked_sub(begin)?;
    Some(d as f64 * f64::from(period_ns) / 1.0e6)
}

/// GPU-Pass-Uhr (Box AC): Szenen-Pass und UI-Overlay bekommen
/// Timestamp-Stempel, das Ergebnis kommt über ein Resolve-Buffer
/// asynchron heim — die Werte hängen etwa einen Frame nach (Laufzeit-
/// Telemetrie, nie Geschichte). Treiber ohne `TIMESTAMP_QUERY`
/// bekommen eine schweigende Uhr: keine Queries, keine Resolves.
/// Immer ist höchstens eine Messung unterwegs; während eine heim-
/// unterwegs ist, zeichnet die Uhr den Frame ehrlich ungestempelt.
/// Eine geliehene Messrunde: Griffe auf Query-Set, Resolve- und
/// Staging-Buffer (MAP_READ und QUERY_RESOLVE vertragen sich nicht in
/// einem Buffer — zwischen sie gehört ein `copy_buffer_to_buffer`).
struct ClockFrame {
    query_set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    staging: wgpu::Buffer,
    qcount: u32,
    overlay: bool,
}

struct GpuClock {
    enabled: bool,
    query_set: Option<wgpu::QuerySet>,
    resolve_buf: Option<wgpu::Buffer>,
    /// Liest das Mapping heim — MAP_READ | COPY_DST, nie mit
    /// QUERY_RESOLVE kombiniert (wgpu-core: MAP-Usage nur mit dem
    /// Gegenüber-COPY).
    staging_buf: Option<wgpu::Buffer>,
    /// Heimlauf: `None` = nichts unterwegs, `Some(None)` = Mapping
    /// fehlgeschlagen, `Some(Some(zacken))` = vier Ticks (Szene an/aus,
    /// Overlay an/aus).
    done: std::sync::Arc<std::sync::Mutex<Option<Option<[u64; 4]>>>>,
    in_flight: bool,
    period_ns: f32,
    /// Treiber erlaubt Stempel im Encoder (Overlay-Pass gemessen)?
    encoders: bool,
    /// Zacken im Query-Set: 4 mit Overlay, sonst 2 (nur Szene).
    qcount: u32,
    last: Option<(f64, Option<f64>)>,
}

impl GpuClock {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let done = std::sync::Arc::new(std::sync::Mutex::new(None));
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return Self {
                enabled: false,
                query_set: None,
                resolve_buf: None,
                staging_buf: None,
                done,
                in_flight: false,
                period_ns: 1.0,
                encoders: false,
                qcount: 0,
                last: None,
            };
        }
        let encoders = device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
        let qcount: u32 = if encoders { 4 } else { 2 };
        let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("re-clock"),
            ty: wgpu::QueryType::Timestamp,
            count: qcount,
        });
        let resolve_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("re-clock-resolve"),
            size: 32,
            // Nur QUERY_RESOLVE | COPY_SRC — MAP_READ verbietet
            // wgpu-core in Kombination damit; dafür lebt ein zweites
            // Buffer darunter.
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("re-clock-staging"),
            size: 32,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            enabled: true,
            query_set: Some(query_set),
            resolve_buf: Some(resolve_buf),
            staging_buf: Some(staging_buf),
            done,
            in_flight: false,
            period_ns: queue.get_timestamp_period(),
            encoders,
            qcount,
            last: None,
        }
    }

    /// Heimlauf abholen und Griffe für eine neue Messrunde leihen —
    /// `None`, wenn die Uhr schweigt oder noch eine Runde unterwegs ist.
    fn take_frame(&mut self) -> Option<ClockFrame> {
        if !self.enabled {
            return None;
        }
        if let Some(heim) = self.done.lock().ok().and_then(|mut d| d.take()) {
            self.in_flight = false;
            if let Some(z) = heim {
                // Overlay zählt nur, wenn der Treiber Stempel im
                // Encoder erlaubt — sonst ehrlich None statt Nullzeit.
                let overlay = if self.encoders {
                    ticks_nach_ms(z[2], z[3], self.period_ns)
                } else {
                    None
                };
                if let Some(szene) = ticks_nach_ms(z[0], z[1], self.period_ns) {
                    self.last = Some((szene, overlay));
                }
            }
        }
        if self.in_flight {
            return None;
        }
        Some(ClockFrame {
            query_set: self.query_set.clone()?,
            resolve: self.resolve_buf.clone()?,
            staging: self.staging_buf.clone()?,
            qcount: self.qcount,
            overlay: self.encoders,
        })
    }

    /// Mapping beauftragt — die Runde ist jetzt unterwegs.
    fn mark_in_flight(&mut self) {
        self.in_flight = true;
    }
}

/// Pipeline-Variante eines kompilierten Materialgraphs (Box AD):
/// opakes und blendendes Duo aus demselben Varianten-Modul.
#[derive(Clone)]
struct MaterialVariant {
    opaque: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
}

/// Shader-Marken des austauschbaren Graph-Blocks.
const GRAPH_VON: &str = "// graph:von\n";
const GRAPH_BIS: &str = "// graph:bis";

/// Setzt das kompilierte Materialprogramm des Dokuments zwischen die
/// Graph-Marken des Shader-Texts (Box AD). Der Generator aus re-editor
/// liefert struct und Funktion als ein Stück; die Basisfunktion `fs`
/// bleibt dabei Bit für Bit unangetastet.
pub fn graph_quelle(text: &str) -> String {
    let vor = SHADER.find(GRAPH_VON).expect("Shader-Marke graph:von");
    let bis = SHADER.find(GRAPH_BIS).expect("Shader-Marke graph:bis");
    let mut aus = String::with_capacity(SHADER.len() + text.len() + 2);
    aus.push_str(&SHADER[..vor + GRAPH_VON.len()]);
    aus.push('\n');
    aus.push_str(text);
    if !text.ends_with('\n') {
        aus.push('\n');
    }
    aus.push('\n');
    aus.push_str(&SHADER[bis..]);
    aus
}

/// FNV-1a (64 Bit) — Stempel über Programmtexte, Zug um Zug wie der
/// Dokumentstempel der Terrain-Anzeige: gleiche Quelle, gleicher
/// Stempel; jede Änderung kostet genau eine neue Variante.
pub(crate) fn fnv64(text: &str) -> u64 {
    fnv64_bytes(text.as_bytes())
}

/// FNV-1a ueber rohe Bytes — Splat-Cache-Schluessel fuers eingebettete
/// Karten-Set (M16 Kiste 7), Zug um Zug wie der Text-Bruder.
fn fnv64_bytes(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for x in b {
        h ^= u64::from(*x);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// wgpu-Backend — erst `init()`, dann pro Frame `render()`; `readback_rgba`
/// holt das Ergebnis als RGBA8 (PNG-Export/Tests).
#[derive(Default)]
pub struct WgpuBackend {
    inner: Option<Inner>,
    frames: u64,
    /// Box AD: vor `init` gesetztes Materialprogramm (init baut es).
    graph_pending: Option<String>,
    /// M16 Kiste 7: vor `init` gesetztes Terrain-Programm (init baut es).
    terrain_pending: Option<String>,
    /// M18 Kiste 1: vor/seit `init` gesetztes Licht der Weltuhr
    /// (Richtung + Tagesphase); Vorgabe bleibt `LIGHT_DIR`/0.
    licht_pending: Option<([f32; 3], f32)>,
    /// M21 Kiste 6: Schuss-Auftrag — der nächste gerenderte Frame wird
    /// als PNG dorthin gelegt (Fenster wie Offscreen).
    schuss: Option<std::path::PathBuf>,
    /// Ergebnis des letzten Schusses; einmalig abholbar.
    schuss_bericht: Option<Result<std::path::PathBuf, String>>,
    /// Der echte Backend-Pfad nach init (z. B. `webgpu`/`webgl`), als
    /// owneder String fürs Browser-Boot-Log; nativ `None`.
    #[cfg(feature = "web")]
    adapter_name: Option<String>,
    /// Deferred-Zustand (M5): lazy in der aktuellen Zielgröße erzeugt.
    deferred: Option<Deferred>,
    /// UI-Pass-Zustand (M4 P1): Pipelines, lazy für RGBA16F-Ziele.
    ui: Option<ui::UiGpu>,
    /// Vor `init` gesetztes Fenster-Ziel (Feature `window`).
    #[cfg(feature = "window")]
    window_src: Option<std::sync::Arc<winit::window::Window>>,
    /// Vor `init_async` gesetztes Canvas-Ziel (Feature `web`).
    #[cfg(feature = "web")]
    canvas: Option<web_sys::HtmlCanvasElement>,
}

impl WgpuBackend {
    /// M18 Kiste 1: bindet die Lichtrichtung der Weltuhr (zum Licht hin,
    /// wird normiert) und ihre Tagesphase (0..=1, landet im freien `w`
    /// des Kamera-Uniforms). Vor `init` gesetztes Licht baut der init;
    /// ohne jeden Ruf malt der Frame bitgleich mit [`LIGHT_DIR`] weiter.
    pub fn set_light_dir(&mut self, dir: [f32; 3], tag_phase: f32) -> Result<(), String> {
        let (d, p) = licht_eichen(dir, tag_phase)?;
        self.licht_pending = Some((d, p));
        if let Some(inner) = self.inner.as_mut() {
            inner.licht_dir = d;
            inner.licht_phase = p;
        }
        Ok(())
    }

    /// Box AC: Bietet dieser Treiber Pass-Timestamps?
    pub fn gpu_timing_supported(&self) -> bool {
        self.inner.as_ref().is_some_and(|i| i.clock.enabled)
    }

    /// Box AC: Dauer des letzten heimgekommenen GPU-Frames in ms —
    /// (Szenen-Pass, UI-Overlay). Der Overlay-Anteil ist `None`, wo
    /// der Treiber Stempel im Encoder nicht kennt; solang nichts heim
    /// ist, kommt insgesamt `None`. Werte hängen ~1 Frame nach.
    pub fn gpu_pass_ms(&self) -> Option<(f64, Option<f64>)> {
        self.inner.as_ref()?.clock.last
    }

    /// M19 Kiste 4: Millisekunden je Pass der Deferred-Kette — Name
    /// und Zeit in Ausfuehrungsreihenfolge der letzten vermessenen
    /// Runde, etwa einen Frame nachhaengend (Laufzeit-Telemetrie, nie
    /// Geschichte). `None`, solange nichts heimgekommen ist oder die
    /// Uhr schweigt (Treiber ohne `TIMESTAMP_QUERY`, Vorwaertskette).
    pub fn gpu_passbericht(&mut self) -> Option<crate::passclock::Bericht> {
        let inner = self.inner.as_mut()?;
        inner.passclock.heimholen();
        inner.passclock.letzte().cloned()
    }

    /// Box AD: Bindet das kompilierte Materialprogramm als
    /// Viewport-Variante — alle leuchtenden Mesh-Batches (nie
    /// Sprites) zeichnen dann durch `fs_graph`. `None` löst die
    /// Bindung; dann malt alles wieder bitgleich durch die
    /// Basis-Pipeline. Vor `init` gesetzte Programme baut der init.
    pub fn bind_material_graph(&mut self, text: Option<&str>) {
        let Some(inner) = self.inner.as_mut() else {
            self.graph_pending = text.map(|s| s.to_string());
            return;
        };
        inner.set_graph(text);
    }

    /// Box AD: Ist aktuell eine Material-Variante gebunden?
    pub fn material_graph_bound(&self) -> bool {
        self.inner.as_ref().is_some_and(|i| i.graph_text.is_some())
    }

    /// M16 Kiste 7: Bindet das kompilierte Terrain-Splattierungs-
    /// Programm als zweite Viewport-Variante — nur Batches mit
    /// `terrain: true` zeichnen dann durch es (`fs_graph`-Einstieg,
    /// dieselben Bindungen: Reliefblatt und Splat-Array haengen am
    /// Kamera-Binding). `None` loest die Bindung; jene Batches
    /// malen dann wieder durch Viewport-Programm oder Basis-Pipeline.
    /// Vor `init` gesetzte Programme baut der init.
    pub fn bind_terrain_graph(&mut self, text: Option<&str>) {
        let Some(inner) = self.inner.as_mut() else {
            self.terrain_pending = text.map(|s| s.to_string());
            return;
        };
        inner.set_terrain_graph(text);
    }

    /// M16 Kiste 7: Ist aktuell ein Terrain-Programm gebunden?
    pub fn terrain_graph_bound(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|i| i.terrain_text.is_some())
    }

    /// M16 Kiste 8: Welche Anisotropie-Stufe gilt wirklich auf diesem
    /// Geraet? 8 = der Adapter kann anisotropes Filtern (der
    /// Kachel-Sampler tappt mit 8-fach-Klemmung); 1 = wgpu-core klemmt
    /// zurueck, Grabungs-Bilder verwischen isotrop wie vor der Kiste;
    /// 0 = noch kein Geraet (vor `init`). Der Wert ist die ehrliche
    /// Grenze, an der Beweise und Protokolle sich messen lassen.
    pub fn anisotropie_stufe(&self) -> u8 {
        self.inner.as_ref().map_or(0, |i| i.aniso_stufe)
    }

    /// M16 Kiste 4: Bindet das Reliefblatt als Szenen-Eingangs-Quelle —
    /// `origin` = Weltlage des Texels (0,0), `step` = Meter pro Texel,
    /// `werte` = `seite*seite` Höhen in Zeilen-major (Zeile = +z,
    /// Spalte = +x). Naechster Texel mit Randklemme; derselbe Raster
    /// tastet der CPU-Interpreter auf demselben Blatt — bitgleiche Werte.
    /// Formatfehler sagen ehrlich ab, das alte Blatt bleibt gebunden.
    pub fn bind_relief(
        &mut self,
        origin: [f32; 2],
        step: f32,
        seite: u32,
        werte: &[f32],
    ) -> Result<(), String> {
        if !step.is_finite() || step <= 0.0 {
            return Err("step erwartet endliche, positive Meter pro Texel".to_string());
        }
        if !(origin[0].is_finite() && origin[1].is_finite()) {
            return Err("origin erwartet endliche Weltkoordinaten".to_string());
        }
        if seite == 0 || seite > 4096 {
            return Err("seite erwartet 1..=4096".to_string());
        }
        let soll = (seite * seite) as usize;
        if werte.len() != soll {
            return Err(format!(
                "werte erwartet {soll} Hoehen fuer ein Blatt {seite}x{seite} — gebracht sind {}",
                werte.len()
            ));
        }
        if werte.iter().any(|h| !h.is_finite()) {
            return Err("werte traegt eine nicht-endliche Hoehe".to_string());
        }
        let inner = self
            .inner
            .as_mut()
            .ok_or_else(|| "Reliefblatt erst nach init bindbar".to_string())?;
        let tex = inner.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("relief-blatt"),
            size: wgpu::Extent3d {
                width: seite,
                height: seite,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        inner.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pod_vec_bytes(werte),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(seite * 4),
                rows_per_image: Some(seite),
            },
            wgpu::Extent3d {
                width: seite,
                height: seite,
                depth_or_array_layers: 1,
            },
        );
        inner.relief_tex = tex;
        inner.relief_view = inner
            .relief_tex
            .create_view(&wgpu::TextureViewDescriptor::default());
        inner.relief_params = [origin[0], origin[1], step, seite as f32 - 1.0];
        // Die Kamera-Bindung haelt das Blatt — nachbinden (traegt seit
        // M17-B3 auch die Wertblaetter).
        inner.cam_bind_nachbinden();
        Ok(())
    }

    /// M17-B3: Bindet die Feuchte-Matte als Quelle des `feuchte`-
    /// Szenen-Eingangs — dasselbe Raster, dieselbe Randklemme und
    /// dieselben ehrlichen Absagen wie `bind_relief`; der
    /// CPU-Interpreter tastet dieselbe Matte als `Wertblatt` im
    /// `Taster`, bitgleich. Fehler lassen das alte Blatt gebunden.
    pub fn bind_feuchte(
        &mut self,
        origin: [f32; 2],
        step: f32,
        seite: u32,
        werte: &[f32],
    ) -> Result<(), String> {
        let inner = self
            .inner
            .as_mut()
            .ok_or_else(|| "Wertblatt erst nach init bindbar".to_string())?;
        let (tex, params) = inner.blatt_laden("feuchte-blatt", origin, step, seite, werte)?;
        inner.feuchte_tex = tex;
        inner.feuchte_view = inner
            .feuchte_tex
            .create_view(&wgpu::TextureViewDescriptor::default());
        inner.feuchte_params = params;
        inner.cam_bind_nachbinden();
        Ok(())
    }

    /// M17-B3: Bindet die Schaum-Matte als Quelle des `schaum`-
    /// Szenen-Eingangs — wie `bind_feuchte`; die Schaumwerte stammen
    /// aus der M14-Flachwasserkarte (`duenst` traegt sie).
    pub fn bind_schaum(
        &mut self,
        origin: [f32; 2],
        step: f32,
        seite: u32,
        werte: &[f32],
    ) -> Result<(), String> {
        let inner = self
            .inner
            .as_mut()
            .ok_or_else(|| "Wertblatt erst nach init bindbar".to_string())?;
        let (tex, params) = inner.blatt_laden("schaum-blatt", origin, step, seite, werte)?;
        inner.schaum_tex = tex;
        inner.schaum_view = inner
            .schaum_tex
            .create_view(&wgpu::TextureViewDescriptor::default());
        inner.schaum_params = params;
        inner.cam_bind_nachbinden();
        Ok(())
    }

    /// M16 Kiste 6: Bindet ein Set kachelnder Splat-Karten als 2D-Array
    /// am Kamera-Binding — die Quelle des `schicht`-Knotens. Alle
    /// Pfade mussen dieselbe Kantenlaenge haben (ein Array verlangt
    /// gleichformige Schichten) und zwischen 1 und 16 Stuck liegen;
    /// ein leeres Set loest die Bindung auf die weisse Fallback-Schicht.
    /// Formatfehler sagen ehrlich ab, das alte Set bleibt gebunden.
    pub fn bind_splats(&mut self, pfade: &[String]) -> Result<(), String> {
        let inner = self
            .inner
            .as_mut()
            .ok_or_else(|| "Splat-Karten erst nach init bindbar".to_string())?;
        let view = if pfade.is_empty() {
            inner.splats_fallback_view()
        } else {
            inner.ensure_texture_array(pfade)?
        };
        inner.splats_view = view;
        inner.cam_bind_nachbinden();
        Ok(())
    }

    /// M16 Kiste 7: wie `bind_splats`, aber die Karten kommen als rohe
    /// Bildbytes — die eingebetteten Standard-Karten laufen damit ohne
    /// Dateisystem (auch im Browser). Dekode, Kantenregeln und Cache
    /// sind dieselben wie beim Pfad-Bruder; ein leeres Set loest auf
    /// die weisse Fallback-Schicht auf.
    pub fn bind_splats_bytes(&mut self, bilder: &[&[u8]]) -> Result<(), String> {
        let inner = self
            .inner
            .as_mut()
            .ok_or_else(|| "Splat-Karten erst nach init bindbar".to_string())?;
        let view = if bilder.is_empty() {
            inner.splats_fallback_view()
        } else {
            inner.ensure_texture_array_bytes(bilder)?
        };
        inner.splats_view = view;
        inner.cam_bind_nachbinden();
        Ok(())
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// Fenster-Modus: Handle des `re-platform`-Fensters übernehmen
    /// (`desktop::WindowHandleSource`, als `Arc<dyn Any>` durchgereicht).
    /// Muss vor [`GfxBackend::init`] aufgerufen werden.
    #[cfg(feature = "window")]
    pub fn set_window_source(
        &mut self,
        src: std::sync::Arc<dyn std::any::Any + Send + Sync>,
    ) -> Result<(), GfxError> {
        if self.inner.is_some() {
            return Err(GfxError::Surface("set_window_source nur vor init()".into()));
        }
        let window = src
            .downcast::<winit::window::Window>()
            .map_err(|_| GfxError::Surface("fremder Window-Handle-Typ".into()))?;
        self.window_src = Some(window);
        Ok(())
    }

    /// true, wenn im Fenster-Modus gerendert wird (kein Readback möglich).
    pub fn is_windowed(&self) -> bool {
        self.inner.as_ref().is_some_and(|i| i.surface.is_some())
    }

    /// Web-Modus (Feature `web`): die Leinwand der Seite als Zeichenziel
    /// übernehmen. Muss vor [`Self::init_async`] aufgerufen werden.
    /// wgpu holt den WEBGPU-Kontext direkt aus dem Canvas — kein winit,
    /// denn dessen Web-Loop lässt sich nur `spawn`en; die RAF-Schleife
    /// wohnt im Web-Bin selbst.
    #[cfg(feature = "web")]
    pub fn attach_canvas(&mut self, canvas: web_sys::HtmlCanvasElement) -> Result<(), GfxError> {
        if self.inner.is_some() {
            return Err(GfxError::Surface("attach_canvas nur vor init_async".into()));
        }
        self.canvas = Some(canvas);
        Ok(())
    }

    /// Web-Boot: Browser-Promises kommen nur voran, wenn der Event-Loop
    /// den Stab zurückbekommt — Adapter-/Device-Rufschaft darf hier
    /// nicht spin-pollend erzwungen werden, sondern wird erwartet.
    /// Das sync [`GfxBackend::init`] ist auf wasm ein klarer Wächter
    /// (nichts Gefälschtes): es verweist auf diesen Weg.
    #[cfg(feature = "web")]
    pub async fn init_async(&mut self) -> Result<(), GfxError> {
        if self.inner.is_some() {
            return Ok(());
        }
        self.init_inner().await
    }

    /// Der tatsächlich getroffene Backend-Pfad (nach `init_async`):
    /// `webgpu` oder `webgl` (Fallback) — fürs Boot-Log des Demos.
    #[cfg(feature = "web")]
    pub fn adapter_name(&self) -> &str {
        self.adapter_name.as_deref().unwrap_or("webgpu")
    }

    pub fn rendered_frames(&self) -> u64 {
        self.frames
    }

    /// M21 Kiste 6: nächsten gerenderten Frame als PNG dort ablegen.
    /// Der Bericht (Ok = Datei geschrieben) kommt per
    /// [`take_shot_report`](Self::take_shot_report); die Foto-Naht des
    /// Spiels (`re_platform::photo`) plant Namen und HUD-Freiräumen.
    pub fn shoot_png(&mut self, path: impl Into<std::path::PathBuf>) {
        self.schuss = Some(path.into());
    }

    /// Einmaliger Bericht des letzten Schusses.
    pub fn take_shot_report(&mut self) -> Option<Result<std::path::PathBuf, String>> {
        self.schuss_bericht.take()
    }

    /// Hochgeladene Texturen: Albedo-Dateien + Billboard-Sheets.
    pub fn textures_loaded(&self) -> usize {
        self.inner
            .as_ref()
            .map(|i| i.tex_cache.len() + i.sheet_cache.len())
            .unwrap_or(0)
    }

    // ---------- Setup ----------

    async fn init_inner(&mut self) -> Result<(), GfxError> {
        // Backend-Kontext (nur Web-Bau): wgpu 30 entscheidet beim
        // Instance-Bau, ob es über WEBGPU oder WebGL2 fährt. Die bloße
        // navigator.gpu-Prüfung reicht nicht — manche Browser (z. B.
        // Headless-Chrome mit SwiftShader) stellen das Objekt bereit,
        // liefern aber keinen Adapter. wgpus offizielle Sonde
        // `new_instance_with_webgpu_detection` fragt wirklich einen
        // Adapter ab und schaltet das WEBGPU-Tor ab, wenn keiner kommt;
        // danach fährt wgpu-core über WebGL2 (Feature `webgl`).
        #[cfg(all(feature = "web", not(feature = "window")))]
        let instance = wgpu::util::new_instance_with_webgpu_detection(
            wgpu::InstanceDescriptor::new_without_display_handle(),
        )
        .await;
        #[cfg(not(all(feature = "web", not(feature = "window"))))]
        let instance = wgpu::Instance::default();

        // Fenster-Ziel (Feature `window`): Surface aus dem winit-Handle.
        #[cfg(feature = "window")]
        let surface = match &self.window_src {
            Some(window) => Some(
                instance
                    .create_surface(WindowSource(window.clone()))
                    .map_err(|e| GfxError::Surface(e.to_string()))?,
            ),
            None => None,
        };
        // Canvas-Ziel (Feature `web`): Surface direkt aus der Leinwand;
        // winit hat auf wasm nichts zu melden (kein Display-Handle).
        // Auf dem WebGL2-Pfad ist die Surface zwingend kompatibel.
        #[cfg(all(feature = "web", not(feature = "window")))]
        let surface = match &self.canvas {
            Some(canvas) => Some(
                instance
                    .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
                    .map_err(|e| GfxError::Surface(e.to_string()))?,
            ),
            None => None,
        };
        #[cfg(not(any(feature = "window", feature = "web")))]
        let surface: Option<wgpu::Surface<'static>> = None;

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: surface.as_ref(),
                apply_limit_buckets: false,
            })
            .await
            .map_err(|e| GfxError::Device(format!("adapter: {e}")))?;
        // Der Adapter verrät, über welches Tor wir wirklich fahren —
        // im Browser kann das WEBGPU oder der WebGL-Fallback sein.
        #[cfg(feature = "web")]
        {
            self.adapter_name = Some(match adapter.get_info().backend {
                wgpu::Backend::BrowserWebGpu => "webgpu".into(),
                wgpu::Backend::Gl => "webgl".into(),
                other => format!("{other:?}").to_lowercase(),
            });
        }

        // downlevel_defaults = lowest common denominator (Vulkan…WebGPU).
        // Optional erlaubte Extra-Features: der Getrieben-Pfad (Box 3)
        // nutzt MULTI_DRAW_INDIRECT_COUNT (nativ) und INDIRECT_FIRST_
        // INSTANCE als Argument-Basis; beide werden nur verlangt, wenn
        // der Adapter sie auch bietet — ohne sie zahlt der Executor die
        // indirecten Aufrufe einzeln ab (gleiche GPU-Argumente).
        let required_features = adapter.features().intersection(
            wgpu::Features::MULTI_DRAW_INDIRECT_COUNT
                | wgpu::Features::INDIRECT_FIRST_INSTANCE
                // Box AC: Pass-Takt — verlangt nur, wenn der Adapter
                // Timestamp-Abfragen bietet; sonst schweigt die Uhr.
                | wgpu::Features::TIMESTAMP_QUERY
                // Stempeln im Encoder (Overlay-Zacken) ist eine eigene
                // Fähigkeit — ohne sie misst die Uhr nur den Szenen-Pass.
                | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS,
        );
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("re-device"),
                required_features,
                // Limits: der Adapter ist die Decke. downlevel_defaults()
                // wäre der Boden, verlangt aber Compute-Workgroup-Größen
                // (z-B. workgroup_size_z 64), die der WebGL-Backend
                // per Definition mit 0 meldet — Feld-für-Feld-Klemmen
                // wäre Flickwerk. Wir verlangen exakt das, was der
                // Adapter ohnehin gewährt: nativ eine Obermenge von
                // downlevel, im Fallback ein konservatives, gültiges
                // Gesamtbild.
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .map_err(|e| GfxError::Device(e.to_string()))?;

        // Box AC: GPU-Pass-Takt (Timestamp-Abfragen), stumm ohne
        // Adapter-Segnung — Rendering bleibt dann Bit für Bit gleich.
        let clock = GpuClock::new(&device, &queue);
        // M19 Kiste 4: Zeitnehmer der Deferred-Kette — dieselbe
        // Schweigeregel; gestempelt wird nur, wenn die Kette laeuft.
        let passclock =
            crate::passclock::PassClock::new(&device, &queue, &crate::passclock::KETTEN_NAMEN);

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("re-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let g0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("g0-cam"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // Reliefblatt (M16 Kiste 4): R32Float, nearest per
                // textureLoad — kein Filter, darum auch ohne
                // FLOAT32_FILTERABLE segelfrei. Die Basis-Pipeline
                // ruehrt es nie an.
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // Splat-Karten (M16 Kiste 6): 2D-Array kachelnder
                // Karten am Kamera-Binding — der `schicht`-Knoten
                // tappt es durch samp_kachel. Gefiltert (lineare Mips),
                // aber nur vom Material-Pfad beruehrt; ohne Set haelt
                // eine weisse 1×1-Schicht die Bindung.
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                // Wertblaetter (M17-B3): Feuchte- und Schaum-Matte als
                // R32Float, nearest per textureLoad — wie das Reliefblatt
                // ohne Filter, darum ohne FLOAT32_FILTERABLE-Siegel.
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let g1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("g1-batch"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // Kachel-Sampler (M16 Kiste 5): binding(4), siehe
                // `samp_kachel` im Shader. Nur der Material-Pfad
                // ruehrt ihn an — die Basis-Pipeline laeuft ungeroehrt
                // weiter, obwohl jede Bindung vorhanden sein muss.
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // Bone-Block (Animation Box B): jeder Batch bindet
                // einen — der Identitäts-Puffer mit n=0 haut nicht.
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear-clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        // Kachel-Sampler (M16 Kiste 5): parkettierte Materialkarten
        // sollen keine Kante zeigen — Repeat-Adressierung wickelt uv
        // ein, lineare Mip-Stufen plus Anisotropie verwischen den
        // Uebergang weich. Ohne ANISOTROPIC_FILTERING im Adapter klemmt
        // wgpu-core die 8 hart auf 1 — was gilt, verraet
        // `anisotropie_stufe` (ehrliche Grenze, kein Treiber-Betrug).
        let sampler_kachel = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("kachel-repeat"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });

        // 1×1-Weiß als Fallback für Materialien ohne Textur.
        let white = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("white"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &white,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[255, 255, 255, 255],
            wgpu::TexelCopyBufferLayout::default(),
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let white_view = white.create_view(&wgpu::TextureViewDescriptor::default());

        // Reliefblatt-Default (M16 Kiste 4): ein 1×1-R32Float mit 0 —
        // gebunden seit je, gesampelt nur von `fs_graph`. Ohne echtes
        // Blatt liefert jede Hoehe 0 und jede Steigung 0 (ehrliche Flache).
        let relief_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("relief-blatt"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &relief_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pod_bytes(&0.0f32),
            wgpu::TexelCopyBufferLayout::default(),
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let relief_view = relief_tex.create_view(&wgpu::TextureViewDescriptor::default());

        // Wertblatt-Defaults (M17-B3): je ein 1×1-R32Float mit 0 — das
        // ehrliche Nullblatt, solange keine Matte gebunden ist; die
        // spaeteren Eingaenge `feuchte`/`schaum` lesen dann 0 ueberall.
        let feuchte_tex = null_blatt(&device, &queue, "feuchte-blatt");
        let feuchte_view = feuchte_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let schaum_tex = null_blatt(&device, &queue, "schaum-blatt");
        let schaum_view = schaum_tex.create_view(&wgpu::TextureViewDescriptor::default());

        // Splat-Fallback (M16 Kiste 6): eine weisse 1×1-Schicht im
        // Array-Format — gebunden seit je, gesampelt nur vom
        // `schicht`-Knoten. Ohne gebundenes Set mischt er weiss in
        // weiss; die Basis-Pipeline ruehrt die Bindung nie an.
        let splats_fallback = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("splats-white"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &splats_fallback,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[255, 255, 255, 255],
            wgpu::TexelCopyBufferLayout::default(),
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        // Die View muss die Array-Dimension tragen — eine 1×1 mit einer
        // Schicht waehlt sonst defaultgemaess D2 und die Bindung klagt.
        let splats_view = splats_fallback.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });

        let cam_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cam-uni"),
            size: std::mem::size_of::<CamUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cam_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cam-bind"),
            layout: &g0,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: cam_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&relief_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&splats_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&feuchte_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&schaum_view),
                },
            ],
        });

        // Swapchain für die Fenster-Surface: ihr Format bestimmt die
        // Pipelines. Erstkonfiguration mit der physischen Fenstergröße;
        // der Created-Event ruft anschließend ohnehin `resize` auf.
        let (surface_cfg, format) = match &surface {
            Some(s) => {
                #[cfg(feature = "window")]
                let (cw, ch) = {
                    let w = self
                        .window_src
                        .as_ref()
                        .expect("Surface nur mit window_src");
                    let sz = w.inner_size();
                    (sz.width.max(1), sz.height.max(1))
                };
                #[cfg(all(feature = "web", not(feature = "window")))]
                let (cw, ch) = match &self.canvas {
                    Some(c) => (c.width().max(1), c.height().max(1)),
                    None => (1280u32, 720u32),
                };
                #[cfg(not(any(feature = "window", feature = "web")))]
                let (cw, ch) = (1280u32, 720u32);
                let cfg = s.get_default_config(&adapter, cw, ch).ok_or_else(|| {
                    GfxError::Surface("Surface-Konfiguration nicht verfügbar".into())
                })?;
                s.configure(&device, &cfg);
                let f = cfg.format;
                (Some(cfg), f)
            }
            None => (None, wgpu::TextureFormat::Rgba8UnormSrgb),
        };

        // Identitäts-Bones (n=0, Matrizen egal — der Shader prüft n
        // zuerst); ein Puffer für alle unhäuteten Batches.
        let bone_identity = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bones-identity"),
            size: std::mem::size_of::<BoneUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(
            &bone_identity,
            0,
            pod_bytes(&BoneUni {
                n: 0,
                _pad: [0; 3],
                mats: [[[0.0; 4]; 4]; MAX_BONES],
            }),
        );

        let pipe_opaque = make_pipeline(&device, &module, &g0, &g1, false, format, "fs");
        let pipe_blend = make_pipeline(&device, &module, &g0, &g1, true, format, "fs");

        let mut inner = Inner {
            device,
            queue,
            size: (0, 0),
            instance,
            format,
            surface,
            surface_cfg,
            color: white.clone(),
            color_view: white_view.clone(),
            depth: white,
            depth_view: white_view.clone(),
            sampler,
            sampler_kachel,
            white_view,
            relief_tex,
            relief_view,
            relief_params: [0.0, 0.0, 1.0, 0.0],
            feuchte_tex,
            feuchte_view,
            feuchte_params: [0.0, 0.0, 1.0, 0.0],
            schaum_tex,
            schaum_view,
            schaum_params: [0.0, 0.0, 1.0, 0.0],
            licht_dir: LIGHT_DIR,
            licht_phase: 0.0,
            splats_view,
            splats_fallback,
            splat_cache: HashMap::new(),
            cam_buf,
            g1,
            cam_bind,
            split_cams: Vec::new(),
            bone_identity,
            pipe_opaque,
            pipe_blend,
            g0,
            pipe_graph: HashMap::new(),
            graph_text: None,
            terrain_text: None,
            aniso_stufe: if adapter
                .get_downlevel_capabilities()
                .flags
                .contains(wgpu::DownlevelFlags::ANISOTROPIC_FILTERING)
            {
                8
            } else {
                1
            },
            mesh_cache: HashMap::new(),
            cell_cache: HashMap::new(),
            tex_cache: HashMap::new(),
            sheet_cache: HashMap::new(),
            ui_over: None,
            clock,
            passclock,
        };
        // Box AD: vor init gesetzte Materialbindung jetzt bauen.
        if let Some(text) = self.graph_pending.take() {
            inner.set_graph(Some(&text));
        }
        // M16 Kiste 7: dasselbe gilt fuer das Terrain-Programm.
        if let Some(text) = self.terrain_pending.take() {
            inner.set_terrain_graph(Some(&text));
        }
        // M18 Kiste 1: ein vor `init` gesetztes Licht der Weltuhr greift
        // jetzt — und bleibt gesetzt, weil die Welt nicht umzieht.
        if let Some((d, p)) = self.licht_pending {
            inner.licht_dir = d;
            inner.licht_phase = p;
        }
        inner.make_target(1280, 720);
        self.inner = Some(inner);
        Ok(())
    }

    // ---------- UI (M4 P1) ----------

    /// UI-Pass auf ein eigenes RGBA16F-Ziel (linear): malt `dl` über den
    /// Font-Atlas `atlas` und liefert das Ergebnis quantisiert als RGBA8
    /// — Byte-layout identisch zu `re_render::rasterize()`, damit der
    /// Beweis-Test Pixel für Pixel diffen kann. Float-Akkumulation im
    /// 16F-Ziel spiegelt dabei die float-Akkumulation der CPU-Referenz.
    pub fn render_ui_offscreen(
        &mut self,
        dl: &re_render::ui::DrawList,
        atlas: &re_render::ui::FontAtlas,
        w: u32,
        h: u32,
        clear: re_render::ui::Rgba,
    ) -> Result<Vec<u8>, GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let ui = self
            .ui
            .get_or_insert_with(|| ui::UiGpu::new(&inner.device, wgpu::TextureFormat::Rgba16Float));
        let target = inner.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui-target"),
            size: wgpu::Extent3d {
                width: w.max(1),
                height: h.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let gpu_atlas = ui.upload_atlas(&inner.device, &inner.queue, atlas);
        let mut encoder = inner
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("ui-frame"),
            });
        ui.render(
            &inner.device,
            &inner.queue,
            &mut encoder,
            &view,
            (w.max(1), h.max(1)),
            dl,
            Some(&gpu_atlas),
            clear,
        )?;
        inner.queue.submit(std::iter::once(encoder.finish()));
        // RGBA16F = 8 Byte/Pixel (4 Kanäle à 2 Byte).
        let raw = readback_texture(&inner.device, &inner.queue, &target, w.max(1), h.max(1), 8)?;
        // RGBA16F-Rohbytes → f32 → dieselbe 8-Bit-Quantisierung wie die
        // CPU-Referenz (Klemmen auf 0..1, kaufmännisches Runden).
        let n = (w.max(1) * h.max(1)) as usize;
        let mut out = vec![0u8; n * 4];
        for i in 0..n {
            for k in 0..4 {
                let bits = u16::from_le_bytes([raw[i * 8 + k * 2], raw[i * 8 + k * 2 + 1]]);
                let v = f32::from_bits(deferred::half_to_f32_bits(bits));
                out[i * 4 + k] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
        Ok(out)
    }

    // ---------- Bild ----------

    /// Inhalt des letzten Frames als RGBA8 (Zeilen ohne Copy-Padding).
    /// Nur im Offscreen-Modus — das Fenster präsentiert direkt auf den
    /// Bildschirm, dort gibt es kein auslesbares Ziel.
    pub fn readback_rgba(&mut self) -> Result<(u32, u32, Vec<u8>), GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        if inner.surface.is_some() {
            return Err(GfxError::Surface(
                "Readback im Fenstermodus nicht verfügbar".into(),
            ));
        }
        let (w, h) = inner.size;
        let unpadded = w * 4;
        let padded = unpadded.div_ceil(COPY_ROW_ALIGN) * COPY_ROW_ALIGN;
        let staging = inner.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(padded) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = inner
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("re-readback"),
            });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &inner.color,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        inner.queue.submit([enc.finish()]);

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        inner
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| GfxError::Device(format!("poll: {e}")))?;
        rx.recv()
            .map_err(|_| GfxError::Device("map-Kanal abgerissen".into()))?
            .map_err(|e| GfxError::Device(format!("map: {e}")))?;
        let view = slice
            .get_mapped_range()
            .map_err(|e| GfxError::Device(format!("mapped range: {e}")))?;
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for row in view.chunks_exact(padded as usize) {
            out.extend_from_slice(&row[..unpadded as usize]);
        }
        drop(view);
        staging.unmap();
        Ok((w, h, out))
    }

    // ---------- Deferred (M5) ----------

    /// Ein Deferred-Frame: Geometrie-Pass (MRT-G-Buffer) → optionaler
    /// Schatten-Werfer (Shadow 2.0) → Lighting-Pass → Tone-Mapping →
    /// optional FSR1-Upscale (M5, Box 3: intern mit 1/`upscale.scale`
    /// rendern, EASU + RCAS aufs Display). Die Pass-Reihenfolge kommt
    /// aus dem Render-Graphen (M5, Box 5); `deferred_pass_order()` liefert
    /// den ausgeführten Plan — mit `Some(shadow)` steckt der `d-shadow`-
    /// Knoten darin. Das Ergebnis liegt im Farb-Ziel —
    /// `read_deferred_rgba()` liefert es in Display-Groesse. Nur headless
    /// sinnvoll (Readback-Proof).
    // Die Signatur ist das Frame-Schaltbrett: ein Argument je Feature-
    // Gruppe (Upscale, Sonnen-, Punktlicht-Schatten) — ein Params-Struct
    // ersparte Clippy eine Zeile, kostete aber jede Aufrufstelle zwei
    // Literal-Blöcke.
    #[allow(clippy::too_many_arguments)]
    pub fn render_deferred(
        &mut self,
        camera: &Camera,
        batches: &[DeferredBatch],
        hdr: DeferredHdr,
        lights: &[DeferredLight],
        upscale: Option<DeferredUpscale>,
        shadow: Option<DeferredShadow>,
        pshadow: Option<DeferredPointShadow>,
        temporal: Option<DeferredTemporal>,
        gdr: Option<&GdrFrame>,
        sdfgi: Option<DeferredSdfGi>,
        froxel: Option<DeferredFroxel>,
    ) -> Result<(), GfxError> {
        // Die Ordinaryr-Methode ist der Spezialfall ohne
        // Hardware-Bestellung — eine Implementation, kein Abgleich.
        self.render_deferred_rthw(
            camera, batches, hdr, lights, upscale, shadow, pshadow, temporal, gdr, sdfgi, froxel,
            None,
        )
    }

    /// Deferred-Frame mit beigestelltem Strahlungs-Raster des
    /// Hardware-RT-Zweigs (M6, hw-RT-Auftrag, Phase 2): identisch zu
    /// [`Self::render_deferred`], nur darf `d-sdfgi` das Raster diesmal
    /// nicht selbst sammeln — es kommt fertig in `rthw` herein. Ohne
    /// Bestellung (`rthw = None`) ist das Bild bitgenau das der
    /// Grundmethode; die Kette prüft nur das Rastermaß.
    #[allow(clippy::too_many_arguments)]
    pub fn render_deferred_rthw(
        &mut self,
        camera: &Camera,
        batches: &[DeferredBatch],
        hdr: DeferredHdr,
        lights: &[DeferredLight],
        upscale: Option<DeferredUpscale>,
        shadow: Option<DeferredShadow>,
        pshadow: Option<DeferredPointShadow>,
        temporal: Option<DeferredTemporal>,
        gdr: Option<&GdrFrame>,
        sdfgi: Option<DeferredSdfGi>,
        froxel: Option<DeferredFroxel>,
        rthw: Option<DeferredRtGi<'_>>,
    ) -> Result<(), GfxError> {
        let inner = self
            .inner
            .as_mut()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        // Sichtpuffer-Betrieb (M19, Box 2) ist eine Bau-Entscheidung und
        // bestellt die Meshlet-Kette mit — beides prueft der Eingang.
        let vis_want = gdr.is_some_and(|g| g.visibility);
        if vis_want && !gdr.is_some_and(|g| g.meshlets.is_some()) {
            return Err(GfxError::Device(
                "Sichtpuffer-Betrieb braucht die Meshlet-Kette".into(),
            ));
        }
        let stale = match &self.deferred {
            Some(d) => {
                d.upscale() != upscale
                    || d.shadow() != shadow
                    || d.pshadow() != pshadow
                    || d.temporal() != temporal
                    || d.gdr_enabled() != gdr.is_some_and(|g| g.meshlets.is_none())
                    || d.msl_enabled() != gdr.is_some_and(|g| g.meshlets.is_some())
                    || d.vis_enabled() != vis_want
                    || d.sdfgi() != sdfgi.map(|g| g.scale.max(1))
                    || d.froxel()
                        != froxel.map(|f| [f.grid[0].max(1), f.grid[1].max(1), f.grid[2].max(2)])
            }
            None => true,
        };
        if stale {
            self.deferred = Some(Deferred::new(
                inner,
                upscale,
                shadow,
                pshadow,
                temporal,
                gdr.is_some_and(|g| g.meshlets.is_none()),
                gdr.is_some_and(|g| g.meshlets.is_some()),
                vis_want,
                inner.graph_text.as_ref().map(|(_, t)| t.as_str()),
                sdfgi.map(|g| g.scale.max(1)),
                froxel.map(|f| [f.grid[0].max(1), f.grid[1].max(1), f.grid[2].max(2)]),
            ));
        }
        // M19, Box 2: der Materialisierungs-Pfad faengt dasselbe Programm
        // wie der Vorwaertspfad — der Stempelvergleich in der Methode
        // haelt den Neubau auf echte Wechsel beschraenkt.
        if let Some(d) = self.deferred.as_mut() {
            let text = inner.graph_text.as_ref().map(|(_, t)| t.as_str());
            d.set_vis_graph(&inner.device, text);
        }
        self.deferred.as_mut().expect("gerade erzeugt").render(
            inner, camera, batches, hdr, lights, gdr, sdfgi, froxel, rthw,
        )?;
        self.frames += 1;
        Ok(())
    }

    /// Roh-Inhalt der G-Buffer-Targets des letzten Deferred-Frames.
    pub fn read_gbuffer(&self) -> Result<GBufferReadback, GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_gbuffer(inner)
    }

    /// M19, Box 2: Sichtpuffer des letzten Deferred-Frames — ein u32-Wort
    /// je Pixel (Meshlet 15 | Schiene 12 | Dreieck 5; frei = 0xFFFFFFFF).
    pub fn read_deferred_vis(&self) -> Result<Vec<u32>, GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_vis(inner)
    }

    /// Roh-Inhalt des HDR-Float-Targets (vor Tone-Mapping) des letzten
    /// Deferred-Frames — fuer den Pixel-Diff gegen die CPU-Referenz.
    pub fn read_hdr(&self) -> Result<HdrReadback, GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_hdr(inner)
    }

    /// Die Depth-Buffer des letzten Deferred-Frames als f32 — der
    /// Test rekonstruiert damit dieselbe Sichttiefe wie der Shader.
    pub fn read_deferred_depth(&self) -> Result<Vec<f32>, GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_depth(inner)
    }

    /// Die Licht-Listen des GPU-Compute-Cullings (CLUSTER_CAP Eintraege
    /// je Cluster: Slot 0 = Anzahl, Slot 1.. = Indizes).
    pub fn read_cluster_lights(&self) -> Result<Vec<u32>, GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_cluster_lights(inner)
    }

    /// Inhalt des GI-Sammel-Rasters des letzten Deferred-Frames (M6,
    /// Box 2 Live): (Breite, Hoehe, 4 f32-Words je Texel, Zeilen-major).
    /// Ohne bestellte Stufe liefert es das Platzhalter-Raster (Schwarz).
    pub fn read_sdfgi_rgba(&self) -> Result<(u32, u32, Vec<f32>), GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_sdfgi(inner)
    }

    /// Inhalt des Foxel-Nebel-Rasters des letzten Deferred-Frames (M6,
    /// Box 3): (X, Y, Z, 4 f32-Words je Zelle; Schicht-major — z
    /// aussen, dann y, dann x). rgb = In-Streuung, a = Extinktion.
    /// Ohne bestellte Stufe liefert es das Platzhalter-Raster (Schwarz).
    pub fn read_froxel_grid(&self) -> Result<(u32, u32, u32, Vec<f32>), GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_froxel_grid(inner)
    }

    /// Das beleuchtete Deferred-Endergebnis als RGBA8 (Zeilen ohne
    /// Copy-Padding) — bei Upscale das FSR1-Bild in Display-Groesse,
    /// sonst das tone-gemappte interne Ziel. Seitenarm zu
    /// `readback_rgba()` für den Forward-Pfad.
    pub fn read_deferred_rgba(&self) -> Result<(u32, u32, Vec<u8>), GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        let (w, h) = inner.size;
        Ok((w.max(1), h.max(1), d.read_final(inner)?))
    }

    /// Bilanz des Seiten-Palasts (hochgeladen, entlassen, resident);
    /// `None`, solange keine Palette ueber den Kachelstrom laeuft
    /// (M19, Kiste 5). Fuer Tore und Panel.
    pub fn vis_palast_bilanz(&self) -> Option<(u64, u64, u64)> {
        self.deferred.as_ref()?.vis_palast_bilanz()
    }

    /// Die Shadow-Map der Kaskade `cascade` als f32-Tiefen (quadratisch,
    /// Zeilen ohne Padding) — fuer den Beweis gegen die CPU-Referenz.
    /// Groesse (Kantenlaenge) und Tiefen 0..1; 1.0 = nichts gezeichnet.
    pub fn read_deferred_shadow_map(&self, cascade: usize) -> Result<(u32, Vec<f32>), GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_shadow_map(inner, cascade)
    }

    /// Eine Atlas-Schicht des Punktlicht-Atlas (Schicht = Slot · 6 +
    /// Gesicht, Shadow 2.0 clustered) als f32-Tiefen — wie
    /// [`Self::read_deferred_shadow_map`] fur die Sonnen-Kaskaden.
    pub fn read_deferred_point_shadow_map(
        &self,
        layer: usize,
    ) -> Result<(u32, Vec<f32>), GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_point_shadow_map(inner, layer)
    }

    /// Die aktuelle Akkumulations-History des temporalen Upscalers
    /// (Display-Groesse, RGBA-Float, Zeilen-major) — Beweiskanal fuer
    /// die Spiegelung des CPU-Kerns `re_render::tupscale` (M5,
    /// Desktop-Stufe).
    pub fn read_deferred_temporal(&self) -> Result<(u32, u32, Vec<[f32; 4]>), GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_temporal(inner)
    }

    /// Die Indirect-Argumente des letzten GPU-getriebenen Frames vom
    /// GPU-Buffer zurueckgelesen — je Mesh (index_count, instance_count,
    /// first_index, base_vertex, first_instance). Beweiskanal des
    /// Spiegel-Tests gegen den CPU-Kern `re_render::gdr::cull`.
    pub fn read_deferred_gdr_args(&self) -> Result<Vec<GdrArgsRow>, GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_gdr_args(inner)
    }

    /// Die sichtbaren Instanz-IDs des letzten GPU-getriebenen Frames
    /// (Rohinhalt des Listen-Buffers, fuellungsweise als Menge
    /// deterministisch).
    pub fn read_deferred_gdr_list(&self) -> Result<Vec<u32>, GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_gdr_list(inner)
    }

    /// Die Indirect-Argumente des letzten Meshlet-Frames vom GPU-Buffer
    /// zurueckgelesen — je Meshlet (index_count, instance_count,
    /// first_index, base_vertex, first_instance). Beweiskanal des
    /// Spiegel-Tests gegen den CPU-Kern `re_render::meshlet::cull`
    /// (M19, Box 1).
    pub fn read_deferred_msl_args(&self) -> Result<Vec<GdrArgsRow>, GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_msl_args(inner)
    }

    /// Die sichtbaren Instanz-IDs des letzten Meshlet-Frames (Rohinhalt
    /// des Listen-Buffers, fuellungsweise als Menge deterministisch).
    pub fn read_deferred_msl_list(&self) -> Result<Vec<u32>, GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        d.read_msl_list(inner)
    }

    /// Die Pass-Folge des letzten Deferred-Frames — der Beweis, dass
    /// der Executor dem kompilierten Render-Graphen folgt (M5, Box 5).
    /// Vor dem ersten Deferred-Frame kommt der Plan ohne Ausführung.
    pub fn deferred_pass_order(&self) -> Result<Vec<String>, GfxError> {
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        Ok(d.pass_order().to_vec())
    }

    /// Das tone-gemappte interne Ziel in interner Groesse — bei Upscale
    /// die display-kodierte Eingabe der FSR1-Kette (CPU-Referenz-Beweis).
    pub fn read_deferred_internal(&self) -> Result<(u32, u32, Vec<u8>), GfxError> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let d = self
            .deferred
            .as_ref()
            .ok_or_else(|| GfxError::Device("kein Deferred-Frame gerendert".into()))?;
        let (w, h) = d.internal_size();
        Ok((w, h, d.read_internal(inner)?))
    }

    /// Sichtbeleg: das beleuchtete Deferred-Ergebnis als PNG.
    pub fn export_deferred_png(&self, path: &str) -> Result<(), GfxError> {
        let (w, h, rgba) = self.read_deferred_rgba()?;
        image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8)
            .map_err(|e| GfxError::Device(format!("PNG: {e}")))?;
        Ok(())
    }
}

impl Inner {
    /// Zeichenziele (neu) anlegen. Die Depth-Textur gibt es in beiden
    /// Modi; die Farb-Ziel-Textur nur headless — im Fenstermodus liefert
    /// die Surface pro Frame ihre eigenen Texturen.
    fn make_target(&mut self, w: u32, h: u32) {
        let size = wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
            depth_or_array_layers: 1,
        };
        if self.surface.is_none() {
            let color = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("target"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            self.color_view = color.create_view(&wgpu::TextureViewDescriptor::default());
            self.color = color;
        }
        let depth = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        self.depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
        self.depth = depth;
        self.size = (w.max(1), h.max(1));
    }

    /// Swapchain neu konfigurieren + Depth anpassen. `configure` panickt,
    /// wenn noch eine Surface-Textur lebt — die hält render() nur lokal
    /// und hat sie vor diesem Aufruf längst gepresent.
    fn resize(&mut self, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        if let (Some(surface), Some(cfg)) = (&self.surface, self.surface_cfg.as_mut()) {
            if cfg.width != w || cfg.height != h {
                cfg.width = w;
                cfg.height = h;
                surface.configure(&self.device, cfg);
            }
        }
        self.make_target(w, h);
    }
}

impl Inner {
    fn ensure_mesh(&mut self, mesh: &Mesh) {
        // Key is the address, validity is the content stamp: in-place edits
        // (terrain brush, decimate) refresh the stamp, and a fresh mesh that
        // inherits this address gets a new one — both force a re-upload.
        let key = (mesh as *const Mesh) as usize;
        if self
            .mesh_cache
            .get(&key)
            .is_some_and(|g| g.stamp == mesh.stamp)
        {
            return;
        }
        let gpu = self.upload_mesh_gpu(mesh);
        self.mesh_cache.insert(key, gpu);
    }

    /// GPU-Buffer (Vertex + Index) fuer ein Mesh anlegen und fuellen —
    /// geteilter Kern von `ensure_mesh` und `upload_cell`. Traegt das
    /// Mesh einen `skin` mit vollen Einfluss-Listen, wandern
    /// JOINTS/WEIGHTS in den Vertex-Block (Animation Box B); sonst
    /// bleibt der Skin-Anteil leer (Gewichte 0 = Bind-Position).
    fn upload_mesh_gpu(&mut self, mesh: &Mesh) -> MeshGpu {
        let skin = mesh.skin.as_ref().filter(|sk| {
            sk.joints.len() >= mesh.positions.len() && sk.weights.len() >= mesh.positions.len()
        });
        let mut verts = Vec::with_capacity(mesh.positions.len());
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
        let vertex = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mesh-vert"),
            size: (verts.len() * std::mem::size_of::<Vtx>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&vertex, 0, pod_vec_bytes(&verts));
        let mut gpu = MeshGpu {
            vertex: Some(vertex),
            index: None,
            n_vertices: mesh.positions.len() as u32,
            n_indices: 0,
            stamp: mesh.stamp,
        };
        if let Some(idx) = mesh.indices.as_ref().filter(|v| !v.is_empty()) {
            let b = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mesh-idx"),
                size: (idx.len() * 4) as u64,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&b, 0, pod_vec_bytes(idx));
            gpu.n_indices = idx.len() as u32;
            gpu.index = Some(b);
        }
        gpu
    }

    fn ensure_texture(&mut self, path: &str) -> Option<wgpu::TextureView> {
        if let Some((_, v)) = self.tex_cache.get(path) {
            return Some(v.clone());
        }
        // Dekodierung zentral in re-io (PNG/JPEG/TGA/BMP/QOI + natives
        // DDS und KTX2 + EXR). Der Größenwächter bleibt: erst Kopf
        // prüfen, dann decodieren — knapper RAM ist kniffelig. Für
        // DDS, KTX2 und EXR misst re-io selbst (16k-Grenze), `image`
        // kennt diese Formate nicht.
        let native = path.rsplit('.').next().is_some_and(|e| {
            ["dds", "ktx2", "exr"]
                .iter()
                .any(|x| e.eq_ignore_ascii_case(x))
        });
        if !native {
            let (dw, dh) = image::ImageReader::open(path)
                .ok()?
                .with_guessed_format()
                .ok()?
                .into_dimensions()
                .ok()?;
            if dw > 8192 || dh > 8192 {
                return None;
            }
        }
        let img = re_io::tex::decode(std::path::Path::new(path)).ok()?;
        let (w, h) = (img.width, img.height);
        // Mip-Kette: mitgelieferte Stufen (DDS/KTX2) bevorzugt, sonst
        // rechnerisch ergänzen — Streaming ohne Mips ist Kantenflimmern.
        let chain = if img.mips.is_empty() {
            re_io::tex::build_mip_chain(&img.rgba, w, h)
        } else {
            img.mips
        };
        // wgpu erlaubt nur floor(log2(max))+1 Stufen; Dateien, die mehr
        // erklären, werden schlicht beschnitten.
        let cap = (w.max(h) as f32).log2().floor() as u32 + 1;
        let mip_count = (1 + chain.len() as u32).min(cap);
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("albedo"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: mip_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &img.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        for (i, m) in chain.iter().take(mip_count as usize - 1).enumerate() {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 1 + i as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &m.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(m.width * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: m.width,
                    height: m.height,
                    depth_or_array_layers: 1,
                },
            );
        }
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        self.tex_cache.insert(path.to_string(), (tex, view.clone()));
        Some(view)
    }

    /// Splat-Set als 2D-Array (M16 Kiste 6): jede Karte eine Schicht,
    /// von der Platte gelesen, sonst baugleich zu
    /// `ensure_texture_array_bytes` — Regeln und Bau teilt der Kern
    /// `splat_satz`.
    fn ensure_texture_array(&mut self, pfade: &[String]) -> Result<wgpu::TextureView, String> {
        if pfade.is_empty() || pfade.len() > 16 {
            return Err(format!(
                "ein Splat-Set traegt 1..=16 Karten, gebracht sind {}",
                pfade.len()
            ));
        }
        let schluessel = pfade.join("|");
        if let Some((_, v)) = self.splat_cache.get(&schluessel) {
            return Ok(v.clone());
        }
        let mut daten = Vec::with_capacity(pfade.len());
        for p in pfade {
            daten.push(
                std::fs::read(p).map_err(|e| format!("Splat-Karte '{p}' oeffnet nicht: {e}"))?,
            );
        }
        let rohbilder: Vec<(String, &[u8])> = pfade
            .iter()
            .cloned()
            .zip(daten.iter().map(|d| d.as_slice()))
            .collect();
        self.splat_satz(&schluessel, &rohbilder)
    }

    /// M16 Kiste 7: Bytes-Version von `ensure_texture_array` — Cache-
    /// Schluessel ist die FNV-Kette der Blobstempel, alle Regeln
    /// dieselben. Eingebettete Karten brauchen kein Dateisystem.
    fn ensure_texture_array_bytes(
        &mut self,
        bilder: &[&[u8]],
    ) -> Result<wgpu::TextureView, String> {
        if bilder.is_empty() || bilder.len() > 16 {
            return Err(format!(
                "ein Splat-Set traegt 1..=16 Karten, gebracht sind {}",
                bilder.len()
            ));
        }
        let schluessel = bilder
            .iter()
            .map(|b| fnv64_bytes(b).to_string())
            .collect::<Vec<_>>()
            .join("+");
        if let Some((_, v)) = self.splat_cache.get(&schluessel) {
            return Ok(v.clone());
        }
        let rohbilder: Vec<(String, &[u8])> = bilder
            .iter()
            .enumerate()
            .map(|(i, b)| (format!("karte {i}"), *b))
            .collect();
        self.splat_satz(&schluessel, &rohbilder)
    }

    /// Der gemeinsame Kern beider Ladewege: dekodiert wie
    /// `ensure_texture` (eigene Mip-Kette pro Schicht, Rgba8UnormSrgb).
    /// Alle Karten müssen dieselbe Kantenlaenge haben — ein Array
    /// verlangt gleichformige Schichten — und hoechstens 8192 groß
    /// sein. Fehler sagen ehrlich ab; das Halfet-Format (DDS/KTX2) ist
    /// hier nicht vorgesehen, es bleiben die kuratierten PNG-Karten.
    fn splat_satz(
        &mut self,
        schluessel: &str,
        rohbilder: &[(String, &[u8])],
    ) -> Result<wgpu::TextureView, String> {
        // Erst alles dekodieren, dann bauen — eine kranke Karte darf
        // kein halb volles Array hinterlassen.
        let mut bilder = Vec::with_capacity(rohbilder.len());
        let mut kante: Option<(u32, u32)> = None;
        for (name, b) in rohbilder {
            let (dw, dh) = image::ImageReader::new(std::io::Cursor::new(b))
                .with_guessed_format()
                .map_err(|e| format!("Splat-Karte '{name}' Format ratlos: {e}"))?
                .into_dimensions()
                .map_err(|e| format!("Splat-Karte '{name}' Kopf schadhaft: {e}"))?;
            if dw > 8192 || dh > 8192 {
                return Err(format!("Splat-Karte '{name}' ueberschreitet 8192 Kante"));
            }
            match kante {
                None => kante = Some((dw, dh)),
                Some((w, h)) if (w, h) != (dw, dh) => {
                    return Err(format!(
                        "Splat-Karten müssen dieselbe Kantenlaenge haben: \
                         '{name}' ist {dw}x{dh}, die erste Karte {w}x{h}"
                    ))
                }
                _ => {}
            }
            let img = re_io::tex::decode_bytes(b)
                .map_err(|e| format!("Splat-Karte '{name}' dekodiert nicht: {e}"))?;
            bilder.push(img);
        }
        let (w, h) = kante.expect("nach der ersten Karte gesetzt");
        let kap = (w.max(h) as f32).log2().floor() as u32 + 1;
        // Stufenzahl: kleinste Kette im Set (mitgelieferte Stufen zaehlen
        // mit), beschnitten auf die Adaptergrenze — alle Schichten eines
        // Arrays teilen sich die Mip-Ebenen.
        let stufen = bilder
            .iter()
            .map(|b| {
                (if b.mips.is_empty() {
                    re_io::tex::build_mip_chain(&b.rgba, b.width, b.height).len()
                } else {
                    b.mips.len()
                } + 1)
                    .min(kap as usize)
            })
            .min()
            .unwrap_or(1) as u32;
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("splats"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: rohbilder.len() as u32,
            },
            mip_level_count: stufen,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (lage, bild) in bilder.iter().enumerate() {
            let eigene;
            let kette = if bild.mips.is_empty() {
                eigene = re_io::tex::build_mip_chain(&bild.rgba, w, h);
                &eigene
            } else {
                &bild.mips
            };
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: lage as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &bild.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            for (i, m) in kette.iter().take(stufen as usize - 1).enumerate() {
                self.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &tex,
                        mip_level: 1 + i as u32,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: lage as u32,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    &m.rgba,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(m.width * 4),
                        rows_per_image: None,
                    },
                    wgpu::Extent3d {
                        width: m.width,
                        height: m.height,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        let view = tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        self.splat_cache
            .insert(schluessel.to_string(), (tex, view.clone()));
        Ok(view)
    }

    /// D2Array-Sicht auf die weisse 1×1-Fallback-Schicht.
    fn splats_fallback_view(&self) -> wgpu::TextureView {
        self.splats_fallback
            .create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            })
    }

    /// Die Kamera-Bindung haelt Reliefblatt, Wertblaetter und Karten-Set —
    /// neu bauen; Handles vorher klonen, damit keine Leihe nachhaelt.
    fn cam_bind_nachbinden(&mut self) {
        let (device, g0, cam_buf, relief, splats) = (
            self.device.clone(),
            self.g0.clone(),
            self.cam_buf.clone(),
            self.relief_view.clone(),
            self.splats_view.clone(),
        );
        let (feuchte, schaum) = (self.feuchte_view.clone(), self.schaum_view.clone());
        self.cam_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cam-bind"),
            layout: &g0,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: cam_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&relief),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&splats),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&feuchte),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&schaum),
                },
            ],
        });
        // M21 Kiste 10: nach gebogener Layout-Umbiegung sind auch die
        // Reserve-Slips veraltet — der nächste Split-Rahmen baut sie neu.
        self.split_cams.clear();
    }

    /// M21 Kiste 10: Kamera-Slot `view` (view >= 1) sicherstellen und
    /// als (Puffer, Bindung) leihen — Spiegelung der `cam_bind`-Einträge,
    /// nur binding 0 zeigt auf den eigenen Uniform-Puffer. Wächst bei
    /// Bedarf bis zur Zahl der Ansichten.
    fn cam_slot(&mut self, view: usize) -> (wgpu::Buffer, wgpu::BindGroup) {
        while self.split_cams.len() < view {
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("cam-split"),
                size: std::mem::size_of::<CamUni>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let (device, g0) = (self.device.clone(), self.g0.clone());
            let (relief, splats, feuchte, schaum) = (
                self.relief_view.clone(),
                self.splats_view.clone(),
                self.feuchte_view.clone(),
                self.schaum_view.clone(),
            );
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cam-split-bind"),
                layout: &g0,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&relief),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&splats),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&feuchte),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&schaum),
                    },
                ],
            });
            self.split_cams.push((buf, bind));
        }
        let (buf, bind) = &self.split_cams[view - 1];
        (buf.clone(), bind.clone())
    }

    /// Wertblatt-Kern (M17-B3): Raster-Eingaben pruefen und als
    /// R32Float-Textur hochladen; meldet (Textur, Params). Dieselben
    /// Grenzen und ehrlichen Absagen wie das Reliefblatt.
    fn blatt_laden(
        &self,
        label: &'static str,
        origin: [f32; 2],
        step: f32,
        seite: u32,
        werte: &[f32],
    ) -> Result<(wgpu::Texture, [f32; 4]), String> {
        if !step.is_finite() || step <= 0.0 {
            return Err("step erwartet endliche, positive Meter pro Texel".to_string());
        }
        if !(origin[0].is_finite() && origin[1].is_finite()) {
            return Err("origin erwartet endliche Weltkoordinaten".to_string());
        }
        if seite == 0 || seite > 4096 {
            return Err("seite erwartet 1..=4096".to_string());
        }
        let soll = (seite * seite) as usize;
        if werte.len() != soll {
            return Err(format!(
                "werte erwartet {soll} Werte fuer ein Blatt {seite}x{seite} — gebracht sind {}",
                werte.len()
            ));
        }
        if werte.iter().any(|h| !h.is_finite()) {
            return Err("werte traegt einen nicht-endlichen Wert".to_string());
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: seite,
                height: seite,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pod_vec_bytes(werte),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(seite * 4),
                rows_per_image: Some(seite),
            },
            wgpu::Extent3d {
                width: seite,
                height: seite,
                depth_or_array_layers: 1,
            },
        );
        Ok((tex, [origin[0], origin[1], step, seite as f32 - 1.0]))
    }
}

impl Inner {
    /// Box AD: Materialprogramm binden (`Some`) oder lösen (`None`).
    fn set_graph(&mut self, text: Option<&str>) {
        self.set_programm(text, false);
    }

    /// M16 Kiste 7: Terrain-Programm binden — eigenes Memo,
    /// gemeinsamer Programmtopf (nach Stempel).
    fn set_terrain_graph(&mut self, text: Option<&str>) {
        self.set_programm(text, true);
    }

    /// Ein Programm in den Viewport- oder Terrain-Slot binden (`Some`)
    /// oder lösen (`None`). Pro Stempel baut das Duo genau einmal; der
    /// Cache hält höchstens acht Programme und verjüngt ehrlich: die
    /// Verjüngung behält beide gebundenen Slots, damit ein gebundenes
    /// Programm nie still zur Basis-Pipeline zerfällt.
    fn set_programm(&mut self, text: Option<&str>, gelaende: bool) {
        let Some(text) = text else {
            if gelaende {
                self.terrain_text = None;
            } else {
                self.graph_text = None;
            }
            return;
        };
        let stamp = fnv64(text);
        let gebunden = if gelaende {
            &self.terrain_text
        } else {
            &self.graph_text
        };
        if gebunden
            .as_ref()
            .is_some_and(|(s, _)| *s == stamp && self.pipe_graph.contains_key(s))
        {
            return;
        }
        if !self.pipe_graph.contains_key(&stamp) {
            if self.pipe_graph.len() >= 8 {
                let ansicht = self.graph_text.as_ref().map(|(s, _)| *s);
                let gel = self.terrain_text.as_ref().map(|(s, _)| *s);
                self.pipe_graph
                    .retain(|k, _| *k == stamp || Some(*k) == ansicht || Some(*k) == gel);
            }
            let quelle = graph_quelle(text);
            let module = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("re-material"),
                    source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Owned(quelle)),
                });
            self.pipe_graph.insert(
                stamp,
                MaterialVariant {
                    opaque: make_pipeline(
                        &self.device,
                        &module,
                        &self.g0,
                        &self.g1,
                        false,
                        self.format,
                        "fs_graph",
                    ),
                    blend: make_pipeline(
                        &self.device,
                        &module,
                        &self.g0,
                        &self.g1,
                        true,
                        self.format,
                        "fs_graph",
                    ),
                },
            );
        }
        let paar = Some((stamp, text.to_string()));
        if gelaende {
            self.terrain_text = paar;
        } else {
            self.graph_text = paar;
        }
    }
}

fn make_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    g0: &wgpu::BindGroupLayout,
    g1: &wgpu::BindGroupLayout,
    blend: bool,
    format: wgpu::TextureFormat,
    // Fragment-Einstieg: "fs" (Basis) oder "fs_graph" (Variante).
    fs_eintrag: &str,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("re-layout"),
        bind_group_layouts: &[Some(g0), Some(g1)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if blend { "re-blend" } else { "re-opaque" }),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vtx>() as wgpu::BufferAddress,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &FORWARD_ATTRS,
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None, // M1: Windings gemischt, siehe Moduldoku
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(!blend),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fs_eintrag),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl GfxBackend for WgpuBackend {
    fn name(&self) -> &'static str {
        "wgpu"
    }

    fn init(&mut self) -> Result<(), GfxError> {
        if self.inner.is_some() {
            return Ok(());
        }
        // Nativ: der Spin-Poll-Blocker treibt die wgpu-Futures selbst.
        #[cfg(not(target_arch = "wasm32"))]
        {
            block_on(self.init_inner())
        }
        // Web: Sync-Init würde den Browser-Loop erspinpen — klarer
        // Wächter statt Hänger; der Weg heißt `init_async`.
        #[cfg(target_arch = "wasm32")]
        {
            Err(GfxError::Device(
                "web: sync init blockiert den Browser-Loop — WgpuBackend::init_async().await"
                    .into(),
            ))
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        if let Some(inner) = self.inner.as_mut() {
            inner.resize(width, height);
            // Deferred-Targets passen nicht mehr — beim naechsten
            // render_deferred in neuer Groesse neu anlegen.
            self.deferred = None;
        }
    }

    /// Fenster-Handle übernehmen (nur mit Feature `window` baubar).
    #[cfg(feature = "window")]
    fn set_window_source(
        &mut self,
        src: std::sync::Arc<dyn std::any::Any + Send + Sync>,
    ) -> Result<(), GfxError> {
        WgpuBackend::set_window_source(self, src)
    }

    fn upload_texture(
        &mut self,
        id: u64,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), GfxError> {
        let inner = self
            .inner
            .as_mut()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        let need = (width as usize) * (height as usize) * 4;
        if width == 0 || height == 0 || rgba.len() < need {
            return Err(GfxError::Device(format!(
                "upload_texture({id}): {width}x{height} braucht {need} RGBA-Bytes, hat {}",
                rgba.len()
            )));
        }
        let tex = inner.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sheet"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // SC1-Palettenwerte sind sRGB — wie bei den Albedo-Texturen.
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        inner.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        inner.sheet_cache.insert(id, (tex, view, width, height));
        Ok(())
    }

    /// Stream-Zelle in die GPU-Residenz (M3c-Handoff): Buffer anlegen,
    /// ab jetzt zeichnen Batches mit `cell == Some(id)`. Doppelte
    /// Anmeldung wird ignoriert — die Pipeline liefert nur einmal.
    fn upload_cell(&mut self, id: u64, mesh: &Mesh) -> Result<(), GfxError> {
        let inner = self
            .inner
            .as_mut()
            .ok_or_else(|| GfxError::Device("init nicht ausgeführt".into()))?;
        if !inner.cell_cache.contains_key(&id) {
            let gpu = inner.upload_mesh_gpu(mesh);
            inner.cell_cache.insert(id, gpu);
        }
        Ok(())
    }

    /// GPU-Ressourcen einer Zelle freigeben (Schonfrist ist vorbei).
    fn release_cell(&mut self, id: u64) {
        if let Some(inner) = self.inner.as_mut() {
            inner.cell_cache.remove(&id);
        }
    }

    fn render(&mut self, camera: &Camera, batches: &[DrawBatch]) -> Result<(), GfxError> {
        self.render_with_ui(camera, batches, None)
    }
}

/// Eine Ansicht auf dem geteilten Ziel (M21 Kiste 10): das
/// Viewport-Rechteck, seine Kamera und die Batches, die dort zu
/// sehen sein sollen.
pub struct SplitView<'a> {
    pub viewport: re_render::Viewport,
    pub camera: Camera,
    pub batches: &'a [DrawBatch<'a>],
}

impl WgpuBackend {
    /// Szenen-Bild mit optionalem UI-Overlay auf demselben Farbziel
    /// (M4 P1): erst Szenen-Pass, dann UI-Pass (LoadOp::Load), dann
    /// wie üblich present. `ui_dl` = Draw-List + Font-Atlas.
    pub fn render_with_ui(
        &mut self,
        camera: &Camera,
        batches: &[DrawBatch],
        ui_dl: Option<(&re_render::ui::DrawList, &re_render::ui::FontAtlas)>,
    ) -> Result<(), GfxError> {
        // Der Einkamera-Fall: eine Ansicht über die ganze Fläche — so
        // bleibt der gepinnte Weg auf exakt demselben Befehlsstrom.
        let size = self.inner.as_ref().map(|i| i.size).unwrap_or((0, 0));
        let views = [SplitView {
            viewport: re_render::Viewport::full(size.0, size.1),
            camera: *camera,
            batches,
        }];
        self.render_frame(&views, ui_dl)
    }

    /// M21 Kiste 10: geteilte Fläche — zwei Spieler, eine Maschine.
    /// Jede Ansicht malt ihre Batches mit eigener Kamera in ihr
    /// Viewport-Rechteck; das UI-Overlay liegt wie üblich über die
    /// ganze Fläche. Die Uhr stempelt den Szenen-Pass der ersten
    /// Ansicht; ab Ansicht zwei startet nur die Tiefe neu — Lücken,
    /// die eine Ansicht nicht ausmalen, behalten den Farbgrund der
    /// ersten. Eine leere Ansichtensliste ist redlich verweigert.
    pub fn render_splits(&mut self, views: &[SplitView<'_>]) -> Result<(), GfxError> {
        self.render_frame(views, None)
    }

    /// Der eigentliche Frame-Umlauf für ein oder mehrere Ansichten:
    /// Ansicht 0 klart das Farbziel, jede folgende lädt es und klart
    /// nur die Tiefe. `render_with_ui` ist der Fall einer Ansicht.
    fn render_frame(
        &mut self,
        views: &[SplitView<'_>],
        ui_dl: Option<(&re_render::ui::DrawList, &re_render::ui::FontAtlas)>,
    ) -> Result<(), GfxError> {
        // M21 Kiste 6: laufenden Schuss-Auftrag vorlesen; er bleibt
        // bewaffnet, bis ein Frame wirklich durchgemalt und geschossen
        // wurde (übersprungene Frames — verdeckt, Outdated — kosten ihn nicht).
        let shot = self.schuss.clone();
        let inner = match self.inner.as_mut() {
            Some(i) => i,
            None => return Err(GfxError::Device("init nicht ausgeführt".into())),
        };
        if views.is_empty() {
            return Err(GfxError::Device("Rahmen ohne Ansichten".into()));
        }
        let multi = views.len() > 1;

        // Farbziel und Griffe vorlesen: alle Ansichten teilen sich
        // ein Ziel und einen Submit; inner bleibt frei, weil jede
        // Ansicht Uniform und Batches vor ihrem Pass selbst vorbereitet.
        let device = inner.device.clone();
        let queue = inner.queue.clone();
        let depth_view = inner.depth_view.clone();
        // Farbziel: im Fenstermodus die aktuelle Swapchain-Textur (der
        // SurfaceTexture-Handle muss bis zum present() alive bleiben),
        // headless die feste Ziel-Textur.
        let mut frame: Option<wgpu::SurfaceTexture> = None;
        let color_view = match &inner.surface {
            Some(surface) => match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(st)
                | wgpu::CurrentSurfaceTexture::Suboptimal(st) => {
                    let v = st
                        .texture
                        .create_view(&wgpu::TextureViewDescriptor::default());
                    frame = Some(st);
                    v
                }
                // Verdeckt/minimiert oder Acquire-Knappheit: Frame folgenlos überspringen.
                wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                    return Ok(())
                }
                // Outdated/Lost: Swapchain mit gespeicherter Konfiguration
                // neu anlegen, diesen Frame auslassen.
                _ => {
                    if let Some(cfg) = inner.surface_cfg.clone() {
                        surface.configure(&inner.device, &cfg);
                    }
                    return Ok(());
                }
            },
            None => inner.color_view.clone(),
        };
        let pipe_opaque = inner.pipe_opaque.clone();
        let pipe_blend = inner.pipe_blend.clone();
        let ansicht = inner
            .graph_text
            .as_ref()
            .and_then(|(s, _)| inner.pipe_graph.get(s))
            .map(|v| (v.opaque.clone(), v.blend.clone()));
        // M16 Kiste 7: der Terrain-Slot — derselbe Topf, anderes Memo.
        let gelaende = inner
            .terrain_text
            .as_ref()
            .and_then(|(s, _)| inner.pipe_graph.get(s))
            .map(|v| (v.opaque.clone(), v.blend.clone()));

        // Box AC: heimgelaufene Runde abholen, Griffe für eine neue
        // Messrunde leihen (None = Uhr schweigt oder Runde unterwegs).
        let clocked = inner.clock.take_frame();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("re-frame"),
        });

        for (k, view) in views.iter().enumerate() {
            let cam = CamUni {
                view_proj: mat4(view.camera.view_proj()),
                light_dir_time: [
                    inner.licht_dir[0],
                    inner.licht_dir[1],
                    inner.licht_dir[2],
                    inner.licht_phase,
                ],
                inv_view_proj: mat4(view.camera.view_proj().inverse()),
                eye: CamUni::eye_of(&view.camera),
                relief: inner.relief_params,
                feuchte: inner.feuchte_params,
                schaum: inner.schaum_params,
            };
            let cam_bind = if k == 0 {
                inner.queue.write_buffer(&inner.cam_buf, 0, pod_bytes(&cam));
                inner.cam_bind.clone()
            } else {
                let (buf, bind) = inner.cam_slot(k);
                inner.queue.write_buffer(&buf, 0, pod_bytes(&cam));
                bind
            };

            // Phase 1: Buffers/Textures/Bind-Groups vorbereiten (inner &mut).
            // Opaque zuerst, Transparent danach (Konvention des Traits).
            let mut prepared: Vec<Prepared> = Vec::with_capacity(view.batches.len());
            for pass_kind in [false, true] {
                for b in view.batches {
                    // Billboard-Sprites gehören immer in den Blend-Pass.
                    let transparent = b.sprite.is_some() || b.material.base_color[3] < 0.999;
                    if transparent != pass_kind || b.mesh.positions.is_empty() {
                        continue;
                    }
                    // Zell-Batches zeichnen aus der GPU-Residenz (M3c):
                    // fehlt die Zelle, wird uebersprungen, nie nachgeladen.
                    let mg = match b.cell {
                        Some(id) => match inner.cell_cache.get(&id) {
                            Some(mg) => mg,
                            None => continue,
                        },
                        None => {
                            inner.ensure_mesh(b.mesh);
                            let key = (b.mesh as *const Mesh) as usize;
                            match inner.mesh_cache.get(&key) {
                                Some(mg) => mg,
                                None => continue,
                            }
                        }
                    };
                    let (Some(vbuf), ibuf) = (mg.vertex.clone(), mg.index.clone()) else {
                        continue;
                    };
                    let (n_vertices, n_indices) = (mg.n_vertices, mg.n_indices);

                    let (tex_view, has_texture, uv_rect) = match &b.sprite {
                        Some(sp) => match inner.sheet_cache.get(&sp.texture) {
                            Some((_, v, w, h)) => {
                                (v.clone(), [1u32, 1, 0, 0], re_render::uv_rect(sp, *w, *h))
                            }
                            None => (inner.white_view.clone(), [0u32; 4], [0.0, 0.0, 1.0, 1.0]),
                        },
                        None => {
                            let has_tex = match &b.material.albedo_texture_id {
                                Some(p) => inner.ensure_texture(p).is_some(),
                                None => false,
                            };
                            let v = b
                                .material
                                .albedo_texture_id
                                .as_ref()
                                .and_then(|p| inner.tex_cache.get(p).map(|(_, v)| v.clone()))
                                .unwrap_or_else(|| inner.white_view.clone());
                            (v, [has_tex as u32, 0, 0, 0], [0.0, 0.0, 1.0, 1.0])
                        }
                    };

                    let uni = BatchUni {
                        world: mat4(b.world),
                        base_color: b.material.base_color,
                        has_texture,
                        uv_rect,
                    };
                    let uni_buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("batch-uni"),
                        size: std::mem::size_of::<BatchUni>() as u64,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    inner.queue.write_buffer(&uni_buf, 0, pod_bytes(&uni));
                    // Bones (Animation Box B): gehäutete Batches bekommen
                    // ihren Matrix-Block, alle übrigen binden den
                    // Identitäts-Puffer (n = 0) — deren Bild bleibt
                    // bitgleich zum Weg vor Box B.
                    let bone_buf = match (b.bones, b.mesh.skin.as_ref()) {
                        (Some(list), Some(_)) => {
                            let n = list.len().min(MAX_BONES);
                            let mut uni = BoneUni {
                                n: n as u32,
                                _pad: [0; 3],
                                mats: [[[0.0; 4]; 4]; MAX_BONES],
                            };
                            for (slot, m) in uni.mats[..n].iter_mut().zip(list) {
                                *slot = m.to_cols_array_2d();
                            }
                            let buf = inner.device.create_buffer(&wgpu::BufferDescriptor {
                                label: Some("bones-uni"),
                                size: std::mem::size_of::<BoneUni>() as u64,
                                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                                mapped_at_creation: false,
                            });
                            inner.queue.write_buffer(&buf, 0, pod_bytes(&uni));
                            buf
                        }
                        _ => inner.bone_identity.clone(),
                    };
                    let sampler = inner.sampler.clone();
                    let sampler_kachel = inner.sampler_kachel.clone();
                    let bind = inner.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("batch-bind"),
                        layout: &inner.g1,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uni_buf.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::TextureView(&tex_view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::Sampler(&sampler),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: bone_buf.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: wgpu::BindingResource::Sampler(&sampler_kachel),
                            },
                        ],
                    });

                    prepared.push(Prepared {
                        blend: transparent,
                        prog: if b.sprite.is_some() {
                            Programm::Basis
                        } else if b.terrain && inner.terrain_text.is_some() {
                            Programm::Gelaende
                        } else if inner.graph_text.is_some() {
                            Programm::Ansicht
                        } else {
                            Programm::Basis
                        },
                        vbuf,
                        ibuf,
                        n_vertices,
                        n_indices,
                        bind,
                    });
                }
            }

            {
                let c = view.camera.clear_color;
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(if multi { "re-split" } else { "re-pass" }),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: if k == 0 {
                                wgpu::LoadOp::Clear(wgpu::Color {
                                    r: c[0] as f64,
                                    g: c[1] as f64,
                                    b: c[2] as f64,
                                    a: c[3] as f64,
                                })
                            } else {
                                // Die Fläche folgt aus dem ersten Clear —
                                // nur die Tiefe startet neu.
                                wgpu::LoadOp::Load
                            },
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: clocked.as_ref().filter(|_| k == 0).map(|c| {
                        wgpu::RenderPassTimestampWrites {
                            query_set: &c.query_set,
                            beginning_of_pass_write_index: Some(0),
                            end_of_pass_write_index: Some(1),
                        }
                    }),
                    ..Default::default()
                });

                if multi {
                    let v = view.viewport;
                    pass.set_viewport(
                        v.x as f32,
                        v.y as f32,
                        v.width as f32,
                        v.height as f32,
                        0.0,
                        1.0,
                    );
                    pass.set_scissor_rect(v.x, v.y, v.width, v.height);
                }
                let mut current_pipe: Option<(bool, Programm)> = None;
                for p in &prepared {
                    // M16 Kiste 7: Terrain-Batches fallen ehrlich ab — ohne
                    // Terrain-Programm malen sie im Viewport-Programm,
                    // ohne das seine die Basis-Pipeline.
                    let prog = match p.prog {
                        Programm::Gelaende => {
                            if gelaende.is_some() {
                                Programm::Gelaende
                            } else if ansicht.is_some() {
                                Programm::Ansicht
                            } else {
                                Programm::Basis
                            }
                        }
                        Programm::Ansicht if ansicht.is_some() => Programm::Ansicht,
                        _ => Programm::Basis,
                    };
                    let key = (p.blend, prog);
                    if current_pipe != Some(key) {
                        let (op, bl) = match prog {
                            Programm::Gelaende => {
                                let (o, b) = gelaende.as_ref().expect("Slot abgefragt");
                                (o, b)
                            }
                            Programm::Ansicht => {
                                let (o, b) = ansicht.as_ref().expect("Slot abgefragt");
                                (o, b)
                            }
                            Programm::Basis => (&pipe_opaque, &pipe_blend),
                        };
                        pass.set_pipeline(if key.0 { bl } else { op });
                        pass.set_bind_group(0, &cam_bind, &[]);
                        current_pipe = Some(key);
                    }
                    pass.set_bind_group(1, &p.bind, &[]);
                    pass.set_vertex_buffer(0, p.vbuf.slice(..));
                    if let Some(ib) = &p.ibuf {
                        pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..p.n_indices, 0, 0..1);
                    } else {
                        pass.draw(0..p.n_vertices, 0..1);
                    }
                }
            }
        }
        // Box AC: Overlay-Zacken — ohne Overlay fallen sie zusammen
        // (ehrliche Null statt letzter Frame-Wert).
        if let Some(c) = clocked.as_ref().filter(|c| c.overlay) {
            enc.write_timestamp(&c.query_set, 2);
        }
        // UI-Overlay (M4 P1): Panels über dasselbe Farbziel malen, ohne
        // es zu löschen; Pipeline lazy für das Ziel-Format angelegt.
        if let Some((dl, atlas)) = ui_dl {
            let (fmt, size) = (inner.format, inner.size);
            let gpu = inner
                .ui_over
                .get_or_insert_with(|| ui::UiGpu::new(&device, fmt));
            let gpu_atlas = gpu.upload_atlas(&device, &queue, atlas);
            gpu.render_overlay(
                &device,
                &queue,
                &mut enc,
                &color_view,
                size,
                dl,
                Some(&gpu_atlas),
            )?;
        }
        if let Some(c) = clocked.as_ref().filter(|c| c.overlay) {
            enc.write_timestamp(&c.query_set, 3);
        }
        if let Some(c) = &clocked {
            // Zacken ins Resolve-Buffer (Offset 0 ist 256-fach ✓) und
            // von dort ins lesbare Staging-Buffer.
            let kante = c.qcount as u64 * 8;
            enc.resolve_query_set(&c.query_set, 0..c.qcount, &c.resolve, 0);
            enc.copy_buffer_to_buffer(&c.resolve, 0, &c.staging, 0, kante);
        }
        queue.submit([enc.finish()]);
        if let Some(c) = &clocked {
            let done = inner.clock.done.clone();
            let gled = c.staging.clone();
            let kante = c.qcount as u64 * 8;
            c.staging
                .map_async(wgpu::MapMode::Read, 0..kante, move |res| {
                    let heim = match res {
                        Ok(()) => {
                            let gelesen = gled.get_mapped_range(0..kante).ok().map(|vy| {
                                let mut z = [0u64; 4];
                                for (i, b) in vy.chunks_exact(8).enumerate().take(4) {
                                    z[i] = u64::from_le_bytes(b.try_into().expect("acht Bytes"));
                                }
                                z
                            });
                            gled.unmap();
                            gelesen
                        }
                        Err(_) => None,
                    };
                    if let Ok(mut d) = done.lock() {
                        *d = Some(heim);
                    }
                });
            inner.clock.mark_in_flight();
        }
        // M21 Kiste 6: Schuss-Auftrag? Die gerenderte Farbziel-Textur ist
        // noch alive (Swapchain-Stück bis present, Offscreen-Ziel fest) —
        // auslesen und als PNG schreiben, bevor präsentiert wird.
        let mut shot_heim: Option<Result<std::path::PathBuf, String>> = None;
        if let Some(ziel) = shot.as_ref() {
            let (w, h) = inner.size;
            let ger = (|| -> Result<(), GfxError> {
                let quelle = match &frame {
                    Some(st) => &st.texture,
                    None => &inner.color,
                };
                let bpp = quelle
                    .format()
                    .block_copy_size(None)
                    .ok_or_else(|| GfxError::Device("Farbziel nicht blockkopierbar".into()))?;
                if bpp != 4 {
                    return Err(GfxError::Device(format!(
                        "Farbziel {bpp} Bytes/Pixel — PNG will RGBA8"
                    )));
                }
                let mut raw = readback_texture(&inner.device, &inner.queue, quelle, w, h, 4)?;
                if matches!(
                    quelle.format(),
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
                ) {
                    for px in raw.chunks_exact_mut(4) {
                        px.swap(0, 2);
                    }
                }
                re_io::png::write_png_rgba8(ziel, w, h, &raw)
                    .map_err(|e| GfxError::Device(format!("PNG {ziel:?}: {e}")))?;
                Ok(())
            })();
            shot_heim = Some(ger.map(|()| ziel.clone()).map_err(|e| e.to_string()));
        }
        if let Some(st) = frame {
            // wgpu 30: Presenten ist ein Queue-Schritt NACH dem Submit.
            queue.present(st);
        }
        if let Some(r) = shot_heim {
            self.schuss = None;
            self.schuss_bericht = Some(r);
        }
        self.frames += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{fnv64, graph_quelle, licht_eichen, ticks_nach_ms, LIGHT_DIR, SHADER};

    #[test]
    fn licht_eichen_normiert_und_wehrt() {
        // M18 Kiste 1: die Sonne kommt als Einheitsvektor an — der Eicher
        // laesst sie unveraendert (bis auf die Norm-Rundung), ruestet aber
        // einen scharfen Vektor auf Laenge 1 und klemmt die Phase.
        let (d, p) = licht_eichen([3.0, 4.0, 0.0], 1.7).unwrap();
        assert!((d[0] - 0.6).abs() < 1e-6 && (d[1] - 0.8).abs() < 1e-6);
        assert_eq!(p, 1.0);
        let e = licht_eichen([0.0, 0.0, 0.0], 0.5).unwrap_err();
        assert!(e.contains("entartet"));
        assert!(licht_eichen([f32::NAN, 1.0, 0.0], 0.0).is_err());
        // Die Vorgabe-Richtung ist bereits einheitsnah und ueberlebt.
        let (n, _) = licht_eichen(LIGHT_DIR, 0.0).unwrap();
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        assert!((len - 1.0).abs() < 1e-5);
    }

    #[test]
    fn graphsplice_setzt_kompilat_zwischen_die_marken() {
        // Basis-Shader: genau eine Default-Graph-Funktion.
        assert_eq!(SHADER.matches("fn material_graph").count(), 1);
        let kompilat = concat!(
            "struct MaterialAus {\n    basis: vec4<f32>,\n}\n",
            "fn material_graph(uv: vec2<f32>, welt: vec3<f32>, hoehe: f32, steigung: f32, neigung: f32) -> MaterialAus {\n",
            "    return MaterialAus(vec4<f32>(1.0, 0.0, 0.0, 1.0));\n}\n",
        );
        let quelle = graph_quelle(kompilat);
        assert_eq!(quelle.matches("struct MaterialAus").count(), 1);
        assert_eq!(quelle.matches("fn material_graph").count(), 1);
        assert!(quelle.contains("return MaterialAus(vec4<f32>(1.0, 0.0, 0.0, 1.0));"));
        // Basis- und Graph-Einstieg bleiben beide erhalten.
        assert!(quelle.contains("fn fs(i : VsOut)"));
        assert!(quelle.contains("fn fs_graph(i : VsOut)"));
        // Zweiter Anlauf mit gleichem Text: Bit für Bit dasselbe.
        assert_eq!(graph_quelle(kompilat), quelle);
    }

    #[test]
    fn fnv_stempelt_stabil_und_unterscheidet() {
        assert_eq!(fnv64("hallo"), fnv64("hallo"));
        assert_ne!(fnv64("hallo"), fnv64("hallo!"));
        assert_eq!(fnv64(""), 0xcbf2_9ce4_8422_2325);
    }

    #[test]
    fn uhr_rechnet_ticks_und_verweigert_rueckwaerts() {
        // 1e6 Ticks à 1 ns = 1 ms.
        assert_eq!(ticks_nach_ms(1_000_000, 2_000_000, 1.0), Some(1.0));
        assert_eq!(ticks_nach_ms(500, 500, 1.0), Some(0.0));
        assert_eq!(ticks_nach_ms(2000, 1000, 1.0), None, "Ende vor Anfang");
        // Halbe Tick-Länge: gleiche Zackenzahl, halbe Millisekunden.
        assert_eq!(ticks_nach_ms(0, 4000, 0.5), Some(0.002));
        assert_eq!(ticks_nach_ms(0, 30_000_000, 1.0), Some(30.0));
    }
}
