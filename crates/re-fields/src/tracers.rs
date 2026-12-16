//! Tracer: die ersten Konsumenten derselben Tür (M17, Kasten 1).
//!
//! Ein [`Tracers`]-Schwarm ist der Rohling für alles, was im Feld
//! segelt: Pollen und Regen (M14-Wetter), Gischt- und Sprühpunkte
//! (M14-Wasser), Fährtenleger für VFX-Emissionen. Sie kennen nur die
//! Lese-Tür [`Flow`] — dieselbe, die Vegetation und Audio benutzen —
//! und schieben sich mit fester Schrittfolge durchs Feld:
//!
//! 1. Strömung an der eigenen Lage lesen (bilinear, klemmend),
//! 2. Verschiebung `v·dt`, gedeckelt vom CFL-Zaun `cap` (Meter pro
//!    Takt — kein Tracer springt über eine Zelle hinweg in den
//!    Feststoff hinein),
//! 3. über den Auslass in X hinaus? Aus dem Brunnen in den
//!    Streubereich zurück (Feststoff abgewiesen) — seitliche Flucht
//!    bleibt Messgut, keine Hausflucht.
//!
//! Determinismus wie im Feld: feste Reihenfolge Punkt für Punkt, ein
//! benannter Brunnen, nur IEEE-Grundrechenarten und `sqrt`. Die
//! Zwillingsläufe vergleichen [`Tracers::bytes`] (Punkte + Brunnen).

use crate::rng::Rng;

/// Die eine Lese-Tür: Weltlage rein, Wind raus. [`crate::Field`] und
/// [`crate::FieldStack`] sind die Träger; Konsumenten binden nur dieses.
pub trait Flow {
    /// Wind in Metern pro Sekunde an der Weltposition (XZ).
    fn flow(&self, x: f32, z: f32) -> [f32; 2];

    /// Feststoff an der Weltposition — Standard: keine Wand.
    fn solid(&self, _x: f32, _z: f32) -> bool {
        false
    }
}

impl Flow for crate::field::Field {
    #[inline]
    fn flow(&self, x: f32, z: f32) -> [f32; 2] {
        self.sample(x, z)
    }
    #[inline]
    fn solid(&self, x: f32, z: f32) -> bool {
        self.solid_at(x, z)
    }
}

impl Flow for crate::stack::FieldStack {
    #[inline]
    fn flow(&self, x: f32, z: f32) -> [f32; 2] {
        self.sample(x, z)
    }
    #[inline]
    fn solid(&self, x: f32, z: f32) -> bool {
        self.solid_at(x, z)
    }
}

/// Bauvorschrift des Schwarms.
#[derive(Clone, Copy, Debug)]
pub struct TracerCfg {
    /// Anzahl Punkte, mindestens 1.
    pub count: usize,
    /// Einsatzgebiet in Weltmetern (XZ), x0 < x1, z0 < z1.
    pub x0: f32,
    pub x1: f32,
    pub z0: f32,
    pub z1: f32,
    /// Streuband in Z — Weichen Neu-Streuungen von der vollen Höhe ab
    /// (z. B. ein schmales Anströmband); None: über volle Höhe.
    pub spawn_band: Option<[f32; 2]>,
    /// Schrittweite in Sekunden, > 0 — passend zum Feldtakt wählen.
    pub dt: f32,
    /// CFL-Zaun: maximale Meter Verschiebung pro Takt, > 0.
    pub cap: f32,
    /// Brunnenstartwert für Streuung und Wiederbesatz.
    pub seed: u64,
}

/// Ein Schwarm punktförmiger Passive — trägt keine Masse zurück ins
/// Feld (einseitige Kopplung; die Gegenkopplung ist Kasten E).
#[derive(Clone, Debug)]
pub struct Tracers {
    cfg: TracerCfg,
    rng: Rng,
    pts: Vec<[f32; 2]>,
    /// Gezählte Wiederbesatz-Streuungen (Diagnose).
    respawned: u64,
}

impl Tracers {
    /// Schwarm aus dem Brunnen übers Einsatzgebiet streuen; Punkte in
    /// Feststoff werden abgewiesen und neu gewürfelt.
    pub fn new<F: Flow>(cfg: TracerCfg, field: &F) -> Self {
        assert!(cfg.count >= 1, "ein Schwarm braucht Punkte");
        assert!(cfg.x1 > cfg.x0 && cfg.z1 > cfg.z0, "Einsatzgebiet verkehrt");
        assert!(
            cfg.dt > 0.0 && cfg.cap > 0.0,
            "dt und cap müssen positiv sein"
        );
        let mut t = Tracers {
            cfg,
            rng: Rng(cfg.seed),
            pts: Vec::with_capacity(cfg.count),
            respawned: 0,
        };
        for _ in 0..cfg.count {
            let p = t.scatter(field);
            t.pts.push(p);
        }
        t
    }

    /// Ein Takt: lesen, deckeln, schieben, außer Haus neu streuen.
    pub fn step<F: Flow>(&mut self, field: &F) {
        let dt = self.cfg.dt;
        let cap = self.cfg.cap;
        for i in 0..self.pts.len() {
            let p = self.pts[i];
            let v = field.flow(p[0], p[1]);
            let mut dx = v[0] * dt;
            let mut dz = v[1] * dt;
            let len = (dx * dx + dz * dz).sqrt();
            if len > cap {
                let k = cap / len;
                dx *= k;
                dz *= k;
            }
            let mut np = [p[0] + dx, p[1] + dz];
            if Self::outside(&self.cfg, np) {
                np = self.scatter(field);
                self.respawned += 1;
            }
            self.pts[i] = np;
        }
    }

    pub fn positions(&self) -> &[[f32; 2]] {
        &self.pts
    }

    pub fn respawned(&self) -> u64 {
        self.respawned
    }

    /// Vollspur des Schwarms: Punktliste plus Brunnenzustand,
    /// Little-Endian — der Stoff der Zwillingsläufe.
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pts.len() * 8 + 8);
        for p in &self.pts {
            out.extend_from_slice(&p[0].to_le_bytes());
            out.extend_from_slice(&p[1].to_le_bytes());
        }
        out.extend_from_slice(&self.rng.0.to_le_bytes());
        out
    }

    /// Rückführ-Tür am Auslass: nur das Ende in X-Richtung holt zurück
    /// in den Streubereich — seitliche Flucht ist keine Hausflucht,
    /// sondern Messgut.
    fn outside(cfg: &TracerCfg, p: [f32; 2]) -> bool {
        p[0] < cfg.x0 || p[0] > cfg.x1
    }

    /// Gleichverteilte Streuung im Einsatzgebiet (in Z im Streuband),
    /// Feststoff abgewiesen. Feste Zugzahl je Wurf: erst X, dann Z.
    /// Setzt voraus, dass das Gebiet nicht randvoll Feststoff steht —
    /// das liegt beim Rufer.
    fn scatter<F: Flow>(&mut self, field: &F) -> [f32; 2] {
        let (b0, b1) = match self.cfg.spawn_band {
            Some([a, b]) => (a, b),
            None => (self.cfg.z0, self.cfg.z1),
        };
        loop {
            let x = self.cfg.x0 + (self.cfg.x1 - self.cfg.x0) * self.rng.unit();
            let z = b0 + (b1 - b0) * self.rng.unit();
            if !field.solid(x, z) {
                return [x, z];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::field::{Field, FieldCfg};

    fn feld(seed: u64) -> Field {
        Field::new(FieldCfg {
            w: 128,
            h: 64,
            cell: 0.5,
            dt: 1.0 / 30.0,
            wind: [2.0, 0.0],
            turbulence: 0.15,
            vorticity: 2.0,
            iters: 24,
            origin: [0.0, 0.0],
            seed,
        })
    }

    fn warm(f: &mut Field, blocks: bool, ticks: usize) {
        if blocks {
            f.add_rect(60, 16, 64, 48);
        }
        for _ in 0..ticks {
            f.step();
        }
    }

    fn tcfg() -> TracerCfg {
        TracerCfg {
            count: 256,
            x0: 1.0,
            x1: 28.0,
            z0: 1.0,
            z1: 30.0,
            spawn_band: None,
            dt: 1.0 / 30.0,
            cap: 0.16,
            seed: 5,
        }
    }

    /// Determinismus-Tor des Schwarms: gleicher Same, gleiches Feld,
    /// gleiche Taktzahl — die Vollspur muss bitgenau gleich sein.
    #[test]
    fn schwarm_zwillinge_bitgenau() {
        let mut fa = feld(13);
        let mut fb = feld(13);
        warm(&mut fa, true, 200);
        warm(&mut fb, true, 200);
        let mut ta = Tracers::new(tcfg(), &fa);
        let mut tb = Tracers::new(tcfg(), &fb);
        for _ in 0..600 {
            fa.step();
            fb.step();
            ta.step(&fa);
            tb.step(&fb);
        }
        assert_eq!(ta.bytes(), tb.bytes());
        assert!(ta.respawned() > 0, "der Schwarm ist nie außer Haus");
        assert_ne!(ta.bytes(), Tracers::new(tcfg(), &fa).bytes());
    }

    /// Kein Tracer durch eine Wand: gegen eine Mauer ohne Lücke segeln
    /// heißt vor der Mauer sterben — nie dahinter, nie darin.
    #[test]
    fn tracer_fliegen_nicht_durch_wände() {
        let mut c = tcfg();
        c.x1 = 15.4;
        let mut f = feld(17);
        // Mauer über die volle Höhe: Zellen 32..34 in X.
        f.add_rect(32, 0, 34, 63);
        for _ in 0..400 {
            f.step();
        }
        let mut t = Tracers::new(c, &f);
        for _ in 0..900 {
            f.step();
            t.step(&f);
            for p in t.positions() {
                assert!(!f.solid_at(p[0], p[1]), "Tracer in der Mauer: {p:?}");
                assert!(p[0] < 15.9, "Tracer durch die Mauer: {p:?}");
            }
        }
    }

    /// Der Nachlauf fächert die Bahn auf: aus einem schmalen Band
    /// startende Punkte landen nach dem Block in breiter Streuung —
    /// die Wirbel ziehen die Fährte auseinander.
    #[test]
    fn nachlauf_fächert_die_bahn_auf() {
        let mut f = feld(23);
        warm(&mut f, true, 300);
        let mut c = tcfg();
        c.count = 128;
        c.x0 = 2.0;
        c.x1 = 29.4;
        c.spawn_band = Some([15.2, 16.8]);
        let mut t = Tracers::new(c, &f);
        for _ in 0..600 {
            f.step();
            t.step(&f);
        }
        let mut z_min = f32::MAX;
        let mut z_max = f32::MIN;
        for p in t.positions() {
            z_min = z_min.min(p[1]);
            z_max = z_max.max(p[1]);
        }
        // Startband: 1,6 m breit; Nachlaufstreuung: mindestens das
        // Dreifache — Wirbel und Umströmung müssen sichtbar fächern.
        assert!(
            z_max - z_min > 4.8,
            "Nachlauf fächert nicht: {z_min}..{z_max}"
        );
    }
}
