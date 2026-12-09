//! Temporaler Upscaler-Kern (M5, Desktop-Stufe): FSR2-artige Referenz.
//!
//! Der Weg der schwachen Stufe (FSR1, raum-Stationär) lebt in [`fsr`](crate::fsr); diese
//! Datei ist die zeitliche Gegenstufe: intern in `render_size` mit
//! Subpixel-Jitter rendern, in `display_size` (History-Auflösung)
//! akkumulieren. Der Kern ist — wie beim TAA — die Zug-fuer-Zug-
//! Referenz des GPU-Passes `d-temporal` und folgt dem FSR2-Rezept in
//! seiner Grundform:
//!
//! 1. **Phasenkorrektur**: der aktuelle Frame wird in der
//!    Display-Rasterung so sampelt, als stünde die Kamera unjittert —
//!    die absolute Jitter-Phase
//!    [`JitterPattern::offset`](crate::jitter::JitterPattern::offset)
//!    des Frames zieht den Abtastpunkt im internen Bild gegen. Damit liegt die
//!    Akkumulation in einem festen, unjitterten Display-Raster: die
//!    Frames eines Laufs mitteln sich an gemeinsamen Bildpositionen, und die
//!    verschiedenen Subpixel-Phasen ergeben zusammen ein
//!    4×-Supersampling — schaerfer als jede Einzelphase-Bilinearkette.
//! 2. **Reprojektion**: `history = pixel − velocity` — in der
//!    unjitterten Akkumulations-Rasterung traegt nur die Objekt-
//!    Bewegung den Abtastpunkt. (FSR2 akkumuliert in der jitterten
//!    Render-Rasterung und braucht dort das Jitter-Delta; diese Stufe
//!    tauscht das Delta gegen die Phasenkorrektur ein — dieselbe
//!    Wirkung, weniger Bueroatie.)
//! 3. **Box-Clamp in YCoCg**: die Nachbarschafts-Varianzbox des
//!    aktuellen Frames begrenzt die History — in YCoCg, damit der
//!    Helligkeitskanal die Farbkanäle nicht zerren kann. Dehnung zur
//!    History-Hin (`extended_toward`, Jimenez-Trick) gegen
//!    Überklemmen echter Kontrastkanten.
//! 4. **Akkumulation**: `out = history + (current − history) · blend`,
//!    ungültige History (Frame 1, Reset) geht hart durch.
//!
//! Die Phasenkorrektur ist Sache des Aufrufers (der die Kamera jittert
//! und den aktuellen Frame sampelt — CPU wie GPU-Schleife); der Kern
//! sieht nur die bereits auf die gemeinsame Rasterung gezogenen Werte.
//!
//! Die Adapter-Slots ([`DesktopTier`]) sind die ehrliche Luecke zu den
//! Vendor-SDKs: FSR2/3, XeSS und DLSS sind NDA- bzw. Binary-Kandidaten
//! und koennen nicht MIT-sauber vendored werden — der eigene Kern ist
//! der portable Stand-in, der Slot der Ort, an dem ein lizenziertes
//! Backend eingesteckt wird (Muster wie M10).

use crate::temporal::{History, RgbBox};

/// Konfiguration des temporalen Upscalers (Filter-Gewichte).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TemporalUpscaleCfg {
    /// Anteil des aktuellen Frames bei gueltiger History (0.1 = wie ein
    /// 10-Frame-Gleitmittel — Jitter-Aliase sterben damit aus).
    pub blend: f32,
    /// Standardabweichungs-Vielfaches der YCoCg-Varianzbox.
    pub box_k: f32,
    /// Box-Dehnung zur History (0 = harte Klemme).
    pub box_extend: f32,
}

impl Default for TemporalUpscaleCfg {
    fn default() -> Self {
        Self {
            blend: 0.1,
            box_k: 1.25,
            box_extend: 0.6,
        }
    }
}

/// RGB → YCoCg (linear, reversibel; die Luminanz ist exakt der
/// RGB-Mittelwert-Wert, damit bleibt der Vergleich Farb-neutral).
pub fn rgb_to_ycocg(c: [f32; 3]) -> [f32; 3] {
    let y = 0.25 * c[0] + 0.5 * c[1] + 0.25 * c[2];
    let co = c[0] - c[2];
    let cg = -0.5 * c[0] + c[1] - 0.5 * c[2];
    [y, co, cg]
}

/// Umkehrung von [`rgb_to_ycocg`] (exakte Algebra, keine Naeherung).
pub fn ycocg_to_rgb(c: [f32; 3]) -> [f32; 3] {
    let [y, co, cg] = c;
    [
        y + 0.5 * co - 0.5 * cg,
        y + 0.5 * cg,
        y - 0.5 * co - 0.5 * cg,
    ]
}

/// Temporaler Upscaler-Zustand: double-buffered History in
/// Display-Auflösung, ein Filterschritt pro Display-Pixel.
///
/// Wie beim [`Taa`](crate::temporal::Taa) liefert der Aufruhr die
/// Werte — `current` und `neighborhood` sampelt der Aufruhr aus dem
/// phasenkorrigiert hochskalierten aktuellen Frame (die GPU macht
/// dafuer einen 3×3-Stencil im Pass) — der Kern rechnet Reprojektion,
/// Clamp und Mischung.
#[derive(Clone, Debug)]
pub struct TemporalUpscaler {
    pub cfg: TemporalUpscaleCfg,
    history: History,
    next: History,
}

impl TemporalUpscaler {
    /// History in Display-Größe (die Akkumulations-Auflösung).
    pub fn new(display_width: u32, display_height: u32) -> Self {
        Self {
            cfg: TemporalUpscaleCfg::default(),
            history: History::new(display_width, display_height),
            next: History::new(display_width, display_height),
        }
    }

    pub fn display_size(&self) -> (u32, u32) {
        (self.history.width, self.history.height)
    }

    /// Ein Frame-Schritt fuer Display-Pixel `(x, y)` der unjitterten
    /// Akkumulations-Rasterung.
    ///
    /// * `current` — der phasenkorrigiert hochskalierte Farbwert des
    ///   Pixels (Jitter-Phase bereits gegengezogen)
    /// * `neighborhood` — 3×3-Nachbarschaft von `current` (Box-Quelle)
    /// * `velocity` — Objekt-Bewegung in Display-Pixeln seit dem
    ///   letzten Frame (statische Welt = null)
    ///
    /// Gibt den akkumulierten Wert zurueck; erst [`Self::commit`] macht
    /// ihn zur History des naechsten Frames.
    pub fn step(
        &mut self,
        x: u32,
        y: u32,
        current: [f32; 3],
        neighborhood: &[[f32; 3]],
        velocity: [f32; 2],
    ) -> [f32; 3] {
        let hx = x as f32 - velocity[0];
        let hy = y as f32 - velocity[1];
        let h_rgb = self.history.sample_bilinear(hx, hy);
        let valid = self.history.weight_bilinear(hx, hy) > 1e-3;
        // Box-Clamp in YCoCg: Luminanz- und Farbkanal getrennt
        // begrenzt — ein Helligkeits-Ausreisser verschiebt die Chroma
        // nicht, und umgekehrt.
        let box_ycocg = RgbBox::from_variance(
            &neighborhood
                .iter()
                .copied()
                .map(rgb_to_ycocg)
                .collect::<Vec<_>>(),
            self.cfg.box_k,
        )
        .extended_toward(rgb_to_ycocg(h_rgb), self.cfg.box_extend);
        let clipped = ycocg_to_rgb(box_ycocg.clamp(rgb_to_ycocg(h_rgb)));
        let t = if valid {
            self.cfg.blend.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let out = [
            clipped[0] + (current[0] - clipped[0]) * t,
            clipped[1] + (current[1] - clipped[1]) * t,
            clipped[2] + (current[2] - clipped[2]) * t,
        ];
        self.next.set(x, y, [out[0], out[1], out[2], 1.0]);
        out
    }

    /// Frame beenden: Next wird History, der alte Puffer wird geleert.
    pub fn commit(&mut self) {
        std::mem::swap(&mut self.history, &mut self.next);
        for p in self.next.pixels.iter_mut() {
            *p = [0.0; 4];
        }
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    /// History zuruecksetzen (Kamerawechsel, Resizes, Object-ID-Bruch):
    /// naechster Frame geht hart durch.
    pub fn reset(&mut self) {
        for p in self.history.pixels.iter_mut() {
            *p = [0.0; 4];
        }
    }
}

/// Die Desktop-Stufe als Slots: der eigene portable Kern laeuft immer;
/// die Vendor-Adapter sind erklaerte Luecken (NDA-Binaerkram, kein
/// MIT-cleaner Port) — hier wird eingesteckt, wenn ein lizenziertes
/// SDK vorliegt. Ehrlich dokumentiert statt imaginär implementiert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopTier {
    /// Der portable Kern dieses Moduls + GPU-Pass `d-temporal`.
    InHouseTemporal,
    /// AMD FSR 2/3 — SDK-Slot (benoetigt AMD-FidelityFX-License-Key).
    VendorFsr2,
    /// Intel XeSS — SDK-Slot (XPSS-Lizenz + proprietaria Binaerkern).
    VendorXeSs,
    /// NVIDIA DLSS — SDK-Slot (NDA, nur mit GeForce-Toolkit-Zugang).
    VendorDlss,
}

impl DesktopTier {
    /// Laeuft dieser Slot ohne zusaetzliche Vendor-SDK?
    pub fn available(self) -> bool {
        matches!(self, DesktopTier::InHouseTemporal)
    }

    pub fn name(self) -> &'static str {
        match self {
            DesktopTier::InHouseTemporal => "in-house temporal (FSR2-art)",
            DesktopTier::VendorFsr2 => "AMD FSR 2/3 (SDK-Slot)",
            DesktopTier::VendorXeSs => "Intel XeSS (SDK-Slot)",
            DesktopTier::VendorDlss => "NVIDIA DLSS (SDK-Slot)",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray(v: f32) -> [f32; 3] {
        [v, v, v]
    }

    #[test]
    fn ycocg_roundtrip_ist_exakt() {
        for c in [
            [0.2, 0.7, 0.4],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [3.3, -0.1, 0.55],
        ] {
            let back = ycocg_to_rgb(rgb_to_ycocg(c));
            for k in 0..3 {
                assert!((c[k] - back[k]).abs() < 1e-5, "{c:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn erster_frame_geht_durch_und_akkumulation_entschaerft() {
        let mut u = TemporalUpscaler::new(2, 2);
        u.cfg.blend = 0.25;
        let wide = [gray(0.0), gray(1.0)];
        // Frame 1: keine History -> current hart durch.
        let out = u.step(0, 0, gray(0.8), &wide, [0.0, 0.0]);
        assert_eq!(out, gray(0.8));
        u.commit();
        // Frame 2: gleiches current -> unveraendert (Fixpunkt).
        let out2 = u.step(0, 0, gray(0.8), &wide, [0.0, 0.0]);
        assert!((out2[0] - 0.8).abs() < 1e-5, "{out2:?}");
        // Sprung auf 0.0: Mischung folgt mit blend-Anteil pro Frame.
        let out3 = u.step(0, 0, gray(0.0), &wide, [0.0, 0.0]);
        assert!(
            (out3[0] - 0.6).abs() < 1e-5,
            "erster Mischschritt: {out3:?}"
        );
    }

    #[test]
    fn ghosting_wird_in_die_nachbarschaft_geclippt() {
        let mut u = TemporalUpscaler::new(1, 1);
        u.cfg.box_extend = 0.0; // harte Klemme
        u.cfg.blend = 0.5;
        let red = [1.0, 0.0, 0.0];
        let green = [0.0, 1.0, 0.0];
        u.step(0, 0, red, &[red], [0.0, 0.0]);
        u.commit();
        // Der Frame wechselt zu Gruen, History ist rot -> Rot darf nur
        // innerhalb der gruenen Box durch (also: gar nicht).
        let out = u.step(0, 0, green, &[green], [0.0, 0.0]);
        // YCoCg-Clamp der roten History in die gruenen Box-Punkt:
        // gemischt wird damit exakt gruen.
        for k in 0..3 {
            assert!((out[k] - green[k]).abs() < 1e-5, "{out:?}");
        }
    }

    #[test]
    fn reprojektion_folgt_der_velocity() {
        let mut u = TemporalUpscaler::new(4, 1);
        u.cfg.blend = 0.5;
        let wide = [gray(0.0), gray(1.0)];
        for x in 0..4 {
            let c = if x == 2 { gray(1.0) } else { gray(0.1) };
            u.step(x, 0, c, &wide, [0.0, 0.0]);
        }
        u.commit();
        // Heller Streif liegt bei x=2 in der History. Velocity +1.5
        // verschiebt den Abtastpunkt auf x − 1.5: bei x=3 trifft er
        // bilinear die 1.0 (h = 0.55), bei x=1 klemmt er auf den
        // dunklen Rand (h = 0.1).
        let out3 = u.step(3, 0, gray(0.1), &wide, [1.5, 0.0]);
        let out1 = u.step(1, 0, gray(0.1), &wide, [1.5, 0.0]);
        // Mischung bei blend 0.5: out = h + (0.1 − h) · 0.5.
        assert!(
            (out3[0] - 0.325).abs() < 1e-5,
            "helle Reprojektion: {out3:?}"
        );
        assert!(
            (out1[0] - 0.1).abs() < 1e-5,
            "dunkle Reprojektion: {out1:?}"
        );
    }

    #[test]
    fn reset_haertet_die_naechsten_frame() {
        let mut u = TemporalUpscaler::new(1, 1);
        u.cfg.blend = 0.5;
        let wide = [gray(0.0), gray(1.0)];
        u.step(0, 0, gray(0.9), &wide, [0.0, 0.0]);
        u.commit();
        u.reset();
        let out = u.step(0, 0, gray(0.3), &wide, [0.0, 0.0]);
        assert_eq!(out, gray(0.3), "nach Reset: hart durchgereicht");
    }

    #[test]
    fn randfaelle_bleiben_nan_frei() {
        let mut u = TemporalUpscaler::new(2, 2);
        u.step(0, 0, gray(0.5), &[gray(0.5)], [0.0, 0.0]);
        u.commit();
        for v in [[100.0f32, -100.0], [0.0, 0.0], [-4.0, 2.0], [3.5, -3.5]] {
            let out = u.step(0, 0, gray(0.5), &[gray(0.5)], v);
            assert!(out.iter().all(|c| c.is_finite()), "{v:?} -> {out:?}");
        }
    }

    #[test]
    fn adapter_slots_sind_ehrlich() {
        assert!(DesktopTier::InHouseTemporal.available());
        for t in [
            DesktopTier::VendorFsr2,
            DesktopTier::VendorXeSs,
            DesktopTier::VendorDlss,
        ] {
            assert!(!t.available(), "{t:?} ohne SDK nicht lauffaehig");
            assert!(!t.name().is_empty());
        }
    }
}
