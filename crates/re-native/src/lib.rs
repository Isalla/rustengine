//! `re-native` — der native Vulkan-Pfad der Engine.
//!
//! Heimstätte des Hardware-RT-Zweigs (M6): die Deferred-Kette kann die
//! Software-Sammlung (`d-sdfgi`, Kugelverfolgung im SDF) gegen echte
//! Hardware-Strahlen tauschen, wenn ein RT-fähiger Adapter da ist —
//! ohne Adapter bleibt `rt::available()` false und am Bild ändert sich
//! bitgenau nichts. wgpu (unsere Version) kennt kein Raytracing, daher
//! läuft dieser Pfad direkt über **ash/Vulkan** (Laden zur Laufzeit wie
//! bei libGL, ADR-0004-konform); der Einstieg ist
//! `VK_KHR_ray_query` im Compute-Shader, nicht die volle
//! Ray-Tracing-Pipeline.
//!
//! Interop-Stufe: die RT-Ressourcen leben ganz auf Vulkan-Seite; der
//! Austausch mit wgpu geschieht über einen Wirt-speicher-Puffer
//! (`VK_EXT_external_memory_host`-Würde: host-koherent, ohne
//! wgpu-Interna anzufassen). Die Begründung der Wahl steht in
//! `docs/rendering.md`.
//!
//! Das Crate ist Standard-**ohne** Feature gebaut (`rt` aus): CI und Pi
//! sehen dann gar keine Vulkan-Abhängigkeit.

#![forbid(unsafe_op_in_unsafe_fn)]

#[cfg(feature = "rt")]
pub mod rt;

/// Version des nativen Pfads — die Tore vergleichen sie mit dem
/// Backend-Protokoll (`re-wgpu`, Feature `rthw`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
