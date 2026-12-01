//! Treiber für den Offline-Modus (M7 Box 3): setzt die gelandeten
//! Spiegel zusammen — erst der Path-Tracer (`PtGpu`, Zug-für-Zug zum
//! Kern bewiesen), optional die Ray-Reconstruction (`RrGpu`). Der
//! Encoder (`re_render::offline::encode`) läuft beidseitig auf dem
//! Host; dieses Modul liefert das lineare Bild.
//!
//! Keine neue Numerik: die Zusammensetzungsreihenfolge ist Zug für
//! Zug dieselbe wie im CPU-Kern `re_render::offline::still_linear`.

use crate::pt::PtGpu;
use crate::rr::RrGpu;
use crate::GfxError;
use re_render::pt::{PtAccum, PtCam, PtScene};
use re_render::rr::RrCfg;

/// Der Offline-Treiber: hält Tracer- und Rekonstruktor-Spiegel.
pub struct OfflineGpu {
    tracer: PtGpu,
    recon: RrGpu,
}

impl OfflineGpu {
    /// Beide Gerätesätze aufsetzen — Err, wenn keine GPU erreichbar
    /// ist (dann fällt das Bin auf den CPU-Kern zurück).
    pub fn new() -> Result<Self, GfxError> {
        Ok(Self {
            tracer: PtGpu::new()?,
            recon: RrGpu::new()?,
        })
    }

    /// Ein Offline-Standbild: `passes` Pässe, optional entrauscht.
    /// Liefert interleaved RGB in linearer Skala — direkt an
    /// `re_render::offline::encode` weitergebbar.
    pub fn still(
        &self,
        sc: &PtScene,
        cam: &PtCam,
        w: u32,
        h: u32,
        passes: u32,
        denoise: Option<&RrCfg>,
    ) -> Result<Vec<f32>, GfxError> {
        let rgb = self.tracer.render(sc, cam, w, h, passes)?;
        match denoise {
            Some(cfg) => {
                // Das GPU-Bild als Fortsatz des Akkumulators — die
                // Führung zieht den Jitter des letzten Passes, genau
                // wie der Kern.
                let acc = PtAccum {
                    w,
                    h,
                    n: passes,
                    rgb,
                };
                self.recon.render(sc, cam, &acc, cfg)
            }
            None => Ok(rgb),
        }
    }
}
