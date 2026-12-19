//! M17 Kasten 1 — Szenen-Stapel: die Wetterkarte treibt das Windfeld.
//!
//! Hier sitzt der erste lebende Konsument von `re-fields`: Die
//! synthetische Wetterkarte aus M14 Kiste 5d ([`crate::wetter`])
//! meldet an der Kamerastelle die Synoptik, und [`SzenenWind`] führt
//! über die Wetter-Tür einen [`re_fields::FieldStack`] hinter ihr
//! her — pro Takt: abfragen, Wind setzen, Kameraspur folgen. Das
//! Feld selbst bleibt unangetastet: Es ist der Referenzkern von
//! re-fields (Doktrin, Tore, Stempel); dieses Modul ist die Handhabe.
//!
//! Headless und deterministisch wie die Karte: kein Fenster, kein
//! Adapter, keine Zeitquelle — die Taktzeit in Sekunden bringt der
//! Rufer mit. Tore in `tests/windfeld.rs`: punktgenaue Relaxation
//! auf die Synoptik (ohne Drall), Kameraspur mit Umbauten,
//! Drall-Anker (Mittel folgt dem Wind, Wirbel blühen), bitgenauer
//! Zwillingslauf.

use crate::wetter::{self, Rahmen, Zelle};
use re_fields::{FieldStack, StackCfg};

/// Wetterbau der Szene: Bauvorschrift des Stapels und Rahmen der
/// Karte (optional mit Autoren-Tiefdruckzelle) reisen zusammen.
#[derive(Clone, Copy, Debug)]
pub struct SzenenCfg {
    /// Bauvorschrift des Clipmap-Stapels (Ebenen, Gitter, Kräfte).
    pub stapel: StackCfg,
    /// Kartenrahmen der Wetterbrücke.
    pub rahmen: Rahmen,
    /// Optionale Tiefdruckzelle der Autoren-Tür.
    pub zelle: Option<Zelle>,
}

/// Der wettergetriebene Szenen-Stapel: pro Takt tritt die Synoptik
/// von der Kamerastelle ins Feld, das über seine Relaxation
/// hinterhergleitet — und dabei Umströmung, Wirbel und Projektion
/// behält.
#[derive(Clone, Debug)]
pub struct SzenenWind {
    stack: FieldStack,
    rahmen: Rahmen,
    zelle: Option<Zelle>,
    zeit_s: f64,
    wind_sichtbar: [f32; 2],
}

impl SzenenWind {
    /// Stapel bauen: Der Grundwind startet sogleich auf dem
    /// Synoptikwert von Taktzeit `zeit_s` — kein Einschwingen des
    /// ganzen Feldes beim ersten Schritt.
    pub fn new(cfg: SzenenCfg, cam: [f32; 2], zeit_s: f64) -> Result<Self, String> {
        let (wx, wz) = wetter::wind(
            cam[0] as f64,
            cam[1] as f64,
            zeit_s,
            &cfg.rahmen,
            cfg.zelle.as_ref(),
        )?;
        let mut sc = cfg.stapel;
        sc.wind = [wx as f32, wz as f32];
        Ok(Self {
            stack: FieldStack::new(sc, cam),
            rahmen: cfg.rahmen,
            zelle: cfg.zelle,
            zeit_s,
            wind_sichtbar: sc.wind,
        })
    }

    /// Ein Szenen-Takt: Wetter an der Kamerastelle abfragen, Stapel
    /// über Wind und Kameraspur führen und ihn einen Takt takten
    /// (Ebene k schreitet in jeder 2^k-ten Runde). Rückgabe:
    /// Ebenen-Neuaufbauten wie bei [`FieldStack::follow`].
    pub fn tick(&mut self, cam: [f32; 2], zeit_s: f64) -> Result<u64, String> {
        let (wx, wz) = wetter::wind(
            cam[0] as f64,
            cam[1] as f64,
            zeit_s,
            &self.rahmen,
            self.zelle.as_ref(),
        )?;
        self.wind_sichtbar = [wx as f32, wz as f32];
        self.zeit_s = zeit_s;
        let umbauten = self.stack.follow(cam, self.wind_sichtbar);
        // M20, Kiste 2: der Takt läuft über den Task-Brunnen — die
        // Ebenen schreiten unabhängig voneinander und der Join folgt
        // der Ebenenordnung, also bitgenau wie der sequentielle Tritt
        // (Tor `stufen_para_bitgenau` in re-fields).
        self.stack.step_par(re_tasks::Pool::shared());
        Ok(umbauten)
    }

    /// Der Stapel als Lese-Tür: Konsumenten (Vegetation, VFX, Wasser,
    /// Audio) zapfen [`FieldStack::sample`] an — dieselbe Weltlage.
    pub fn stack(&self) -> &FieldStack {
        &self.stack
    }

    /// Der Stapel als Schreib-Tür: Hindernisse (Geometrie-Meldungen)
    /// pressen über [`FieldStack::add_rect`] und
    /// [`FieldStack::set_relief`] in die Masken.
    pub fn stack_mut(&mut self) -> &mut FieldStack {
        &mut self.stack
    }

    /// Gegenkopplung (Kiste 3): ein wandernder Körper wirft einen
    /// Punktwirbel in die Strömung — [`FieldStack::add_wirbel`] durch
    /// alle Ebenen. `gamma > 0` gegen den Uhrzeigersinn.
    pub fn wirbel(&mut self, x: f32, z: f32, gamma: f32) {
        self.stack.add_wirbel(x, z, gamma);
    }

    /// Gegenkopplung (Kiste 3): gerichteter Schub ins Feld — ein
    /// wandernder Nachlauf ist ein Schub entlang der Fahrtrichtung
    /// hinter dem Körper. Die Windschatten-Leser-Tür ist dieselbe wie
    /// für Vegetation und Partikel: [`FieldStack::sample`] an der
    /// Folge-Stelle — später auch fürs Auto-Rennspiel.
    pub fn schub(&mut self, x: f32, z: f32, sx: f32, sz: f32) {
        self.stack.add_schub(x, z, sx, sz);
    }

    /// Der letzte Synoptikwind (m/s) — worauf das Feld relaxiert.
    pub fn wind(&self) -> [f32; 2] {
        self.wind_sichtbar
    }

    /// Die letzte Taktzeit in Sekunden.
    pub fn zeit(&self) -> f64 {
        self.zeit_s
    }
}
