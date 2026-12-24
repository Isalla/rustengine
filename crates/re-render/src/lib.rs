//! # re-render — GPU-Renderer der Rust Engine (RE)
//!
//! Meilenstein M1: realzeitfaehiger Renderer, der die Szenen aus
//! [`re_core`] mit den Materialien und Albedo-Texturen aus `re-io`
//! (glTF 2.0 inkl. `baseColorTexture`) darstellt.
//!
//! Dieses Crate enthaelt nur plattformneutrale Konzepte:
//! - [`backend`] — das [`backend::GfxBackend`]-Trait. Wer rendern will,
//!   implementiert dieses Trait; der RE-Kern kennt keine GPU-API.
//! - [`camera`]  — Kamera-Mathematik (View/Proj), abstrakt, WebGL-tauglich.
//!
//! M5 (Render-Pipeline V2) bringt die deterministische Mathe-Schicht,
//! die jedes Backend teilt und die headless testbar ist — die GPU-Paesse
//! spiegeln diese Kurven und Indexrechnungen Kanal-fuer-Kanal:
//! - [`hdr`]     — Belichtung (EV100, Augen-Adaption), Tone-Kurven
//!   (Reinhard, ACES, AgX), sRGB-Transfer.
//! - [`shadow`]  — CSM-Kaskaden-Aufteilung (practical split).
//! - [`cluster`] — Cluster-Grid (Kacheln x log-Tiefscheiben) fuer
//!   Licht-Culling und Clustered Shadows.
//! - [`jitter`]  — Subpixel-Jitter (Halton) fuer TAA und Upscaler.
//! - [`gbuffer`] — oktaedrische Normalen-Kodierung und das
//!   G-Buffer-Kanal-Layout als Daten (ADR-0003).
//! - [`cull`]    — Frustum-Ebenen, Kugel/AABB-Tests, Hi-Z-Occlusion.
//! - [`temporal`] — TAA-Referenz: Reprojektion, Box-Clamp, Akkumulation
//!   (dieselbe Plumbing wie FSR 2/3 und DLSS).
//! - [`graph`]   — Render-Graph: Pässe/Ressourcen als Daten, topo-
//!   sortiert, mit Layout-Transitionen und Lebensspannen (Aliasing-
//!   Grundlage).
//!
//! Geplante Backend-Module (je ein eigener Crate, ggf. eigenes Repo):
//! - `re-wgpu`     (oeffentlich): Vulkan (Linux), DX11/DX12 (Windows),
//!   Metal (macOS), WebGPU (wasm32) — alles ueber ein einziges wgpu-HAL.
//! - `re-software` (oeffentlich): Referenz-Rasterer fuer headless
//!   Tests und Geraete ohne GPU-Backend.
//! - `re-<konsole>-nda` (privat): SDK-Kleber hinter demselben Trait,
//!   per git-submodule eingeklinkt — der oeffentliche Kern bleibt
//!   NDA-frei.

pub mod anschlag;
pub mod backend;
pub mod bake;
pub mod belag;
pub mod benetzt;
pub mod beweis;
pub mod billboard;
pub mod brechung;
pub mod camera;
pub mod clipmap;
pub mod clouds;
pub mod cluster;
pub mod clustered;
pub mod cull;
pub mod film;
pub mod froxel;
pub mod fsr;
pub mod gbuffer;
pub mod gdr;
pub mod gi;
pub mod glanz;
pub mod godrays;
pub mod graph;
pub mod hdr;
pub mod jitter;
pub mod kachelstrom;
pub mod kaustik;
pub mod meshdf;
pub mod meshlet;
pub mod ocean;
pub mod offline;
pub mod pointshadow;
pub mod pt;
pub mod rr;
pub mod sdf;
pub mod sediment;
pub mod shadow;
pub mod sichtpuffer;
pub mod sonde;
pub mod stroemung;
pub mod temporal;
pub mod tiefenlicht;
pub mod treiber;
pub mod tupscale;
pub mod ui;
pub mod vsm;
pub mod walze;
pub mod wolkenform;

pub use backend::{DrawBatch, GfxBackend, GfxBackendSend, GfxError, NullBackend, Sprite};
pub use billboard::{billboard_matrix, unit_quad, uv_rect};
pub use camera::{split_views, view_at, Camera, Viewport};
pub use cluster::{
    cluster_view_aabb, cull_lights, log_z_bounds, sphere_intersects_aabb, ClusterGrid, SphereLight,
};
pub use cull::{Frustum, HiZPyramid, Plane};
pub use fsr::{easu, fsr1, rcas};
pub use gbuffer::{
    octahedral_decode, octahedral_encode, pack_visibility_id, quantize_uv, unpack_visibility_id,
    ChannelSemantic, GBufferLayout, GBufferTarget, GfxFormat, Surface,
};
pub use gdr::{GdrArgs, GdrArgsRow, GdrCullResult, GdrInstance, ScreenWindow};
pub use gi::{
    fenster_fuer, grid_dim, level_count, pixel_size, step_texels, RcCascades, RcConfig, RcScene,
};
pub use graph::{
    Access, AccessKind, CompiledGraph, GraphError, Layout, PassDesc, RenderGraph, ResourceSpan,
};
pub use hdr::{
    ev100_from_luminance, exposure_from_ev100, linear_to_srgb, luminance, mean_luminance,
    srgb_to_linear, AdaptiveExposure, HdrPipeline, ToneCurve, MIDDLE_GRAY,
};
pub use jitter::{halton, JitterPattern};
pub use meshlet::{
    MeshRange, MeshletCullResult, MeshletDesc, MeshletGeometry, MeshletVertex, MSL_MAX_TRIS,
    MSL_MAX_VERTS,
};
pub use pointshadow::{face_of, PointShadowFit, FACE_DIR, FACE_UP, PS_MAX_SLOTS};
pub use sdf::{
    gather, hemi_dir, radical2, radical3, trace, GatherCfg, GatherPoint, Hit, SdfKind, SdfPrim,
    SdfRay, SdfScene, TraceCfg, V3,
};
pub use shadow::{
    cascade_for_depth, depth_bias, fit_cascade, pcf_box3x3, project_shadow, CascadeFit,
    CascadeSetup,
};
pub use temporal::{History, RgbBox, Taa};
pub use tupscale::{rgb_to_ycocg, ycocg_to_rgb, DesktopTier, TemporalUpscaleCfg, TemporalUpscaler};
pub use ui::{
    dock_layout, rasterize, scissor_rect, DockNode, DrawCmd, DrawList, FontAtlas, Glyph,
    PanelPlacement, Rect, Rgba, Theme, ThemeColors, ThemeMetrics, UiError, UiVertex, ASCII_CHARS,
};
