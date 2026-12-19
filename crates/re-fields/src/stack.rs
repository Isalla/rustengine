//! Clipmap-Ebenen des Windes (M17, Kasten 1 / Box B).
//!
//! Ein [`FieldStack`] stapelt [`Field`]-Ebenen um die Kamera: Ebene 0
//! mit Grundzellenweite, jede nächste mit doppelter Zellenweite und
//! damit doppeltem Spann — dieselbe Gitterzahl, halbe Auflösung,
//! doppelte Reichweite. Wie bei `re-world`s Clipmap gilt:
//!
//! * **Einrasten statt Nachziehen**: Eine Ebene bleibt stehen, bis die
//!   Kamera ihre Zelle verlässt; dann wird sie auf das Ganzzahl-Gitter
//!   der Zellenweite eingerastet und aus dem Stempelsamen
//!   (Seed ⊕ Ebene ⊕ Eck-Indizes) neu aufgebaut — feststoff- und
//!   stempelgleich, egal wann die Kamera durchkam.
//! * **Budget pro Ebene**: Ebene k taktet alle 2^k Takte — dieselbe
//!   Zellzahl pro Takt, aber seltener getaktet, die grobe Ebene
//!   kostet ein Viertel der Rechenzeit der feinen pro Sekunde. Das
//!   Takt-Schema ist fest und wird im Test auf die Zelle nachgewiesen.
//! * **Eine Lese-Tür**: [`FieldStack::sample`] nimmt die feinste
//!   Ebene, die den Punkt deckt — Vegetation, Partikel und Co. sehen
//!   keine Ebenennaht, weil die Einrast-Gitter ineinandergreifen.
//!
//! Die Ebenen taktet jede für sich — [`FieldStack::step_par`] verteilt
//! sie über den Kernpool von `re-tasks` (M20, Abnehmer-Pfad), bitgenau
//! wie [`FieldStack::step`].
//!
//! Der Stapel merkt Hindernisse als Welt-Rechtecke; jeder Neuaufbau
//! presst sie in die Zellen der betroffenen Ebene, damit die
//! Ummantuerung der Weltgeometrie Kamerasprünge überlebt.

use crate::field::{Field, FieldCfg};

/// Ein Weltrechteck in Metern (XZ, Ränder inklusive) — Hindernis oder
/// Maskenbaustein, ebenenunabhängig gespeichert.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub z0: f32,
    pub x1: f32,
    pub z1: f32,
}

/// Bauvorschrift des Stapels — Ebene 0 trägt `base_cell` und `dt`;
/// alle Ebenen teilen Gitterzahl, Kräfte und Stammsamen.
#[derive(Clone, Copy, Debug)]
pub struct StackCfg {
    /// Ebenenanzahl, mindestens 1.
    pub levels: usize,
    /// Zellen in X je Ebene, mindestens 3.
    pub w: usize,
    /// Zellen in Z je Ebene, mindestens 3.
    pub h: usize,
    /// Zellenweite von Ebene 0 in Metern, > 0.
    pub base_cell: f32,
    /// Taktdauer von Ebene 0 in Sekunden, > 0.
    pub dt: f32,
    pub wind: [f32; 2],
    pub turbulence: f32,
    pub vorticity: f32,
    pub iters: u32,
    /// Stammsame — jede Ebenen-Inkarnation mischt Ebene und
    /// Eck-Indizes dazu.
    pub seed: u64,
}

/// Same einer Ebenen-Inkarnation: Seed ⊕ Ebene ⊕ Eck-Indizes.
/// Reine Ganzzahlarithmetik mit Murmur-Finalizern — gleicher Aufruf,
/// gleicher Brunnenstart, über alle Plattformen.
fn stamp(seed: u64, level: usize, ox: i64, oz: i64) -> u64 {
    let mut h = seed ^ 0x9E37_79B9_7F4A_7C15;
    h = h
        .wrapping_add(level as u64)
        .wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    h ^= (ox as u64).wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    h = h
        .rotate_left(27)
        .wrapping_add(oz as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^ (h >> 31)
}

/// Ganzzahliger Zellindex einer Weltkoordinate auf einer Ebenenweite —
/// `floor` als exakter IEEE-Befehl, kein Rundungs-Herzschlag.
fn cell_floor(v: f32, cell: f32) -> i64 {
    (v / cell).floor() as i64
}

/// Höhenfunktion in Weltmetern (XZ) — Reliefquelle der Maske. Als
/// Function-Pointer kopier- und stashbar, damit der Stapel sie über
/// Einrast-Neuaufbauten hinweg behält.
pub type Relief = fn(f32, f32) -> f32;

#[derive(Clone, Debug)]
pub struct FieldStack {
    cfg: StackCfg,
    cam: [f32; 2],
    fields: Vec<Field>,
    /// Weltlage der linken unteren Ecke je Ebene.
    origins: Vec<[f32; 2]>,
    /// Taktzähler des Stapels (Takt 0 taktet alle Ebenen).
    tick: u64,
    /// Gezählte Zell-Aktualisierungen je Ebene — das Streamer-Budget.
    stepped: Vec<u64>,
    /// Gezählte Ebenen-Neuaufbauten (Diagnose und Tor).
    rebuilt: u64,
    rects: Vec<Rect>,
    /// Reliefmaske: (Luftlinie, Höhenfunktion in Weltmetern) — wird
    /// bei jedem Neuaufbau hinter den Rechtecken in die Ebene gepresst.
    relief: Option<(f32, Relief)>,
}

impl FieldStack {
    /// Stapel bei Kamera `cam` bauen: alle Ebenen eingerastet, frisch
    /// aus dem Stempelsamen, ohne Bewegung.
    pub fn new(cfg: StackCfg, cam: [f32; 2]) -> Self {
        assert!(cfg.levels >= 1, "ein Stapel braucht Ebenen");
        let mut s = FieldStack {
            cfg,
            cam,
            fields: Vec::with_capacity(cfg.levels),
            origins: Vec::with_capacity(cfg.levels),
            tick: 0,
            stepped: vec![0; cfg.levels],
            rebuilt: 0,
            rects: Vec::new(),
            relief: None,
        };
        for k in 0..cfg.levels {
            let (o, ox, oz) = s.lattice(k, cam);
            let f = s.build(k, o, stamp(cfg.seed, k, ox, oz));
            s.fields.push(f);
            s.origins.push(o);
        }
        s
    }

    /// Kamera führen: Ebenen einrasten, überquerte Ebenen neu aufbauen.
    /// Rückgabe: Zahl der Neuaufbauten dieses Aufrufs.
    pub fn move_cam(&mut self, cam: [f32; 2]) -> u64 {
        self.cam = cam;
        let mut n = 0;
        for k in 0..self.cfg.levels {
            let (o, ox, oz) = self.lattice(k, cam);
            if o != self.origins[k] {
                let f = self.build(k, o, stamp(self.cfg.seed, k, ox, oz));
                self.fields[k] = f;
                self.origins[k] = o;
                n += 1;
            }
        }
        self.rebuilt += n;
        n
    }

    /// Ein Takt: Ebene k taktet, wenn `tick` durch 2^k teilbar ist —
    /// festes Schema, auf die Zelle nachweisbar ([`FieldStack::stepped`]).
    pub fn step(&mut self) {
        for k in 0..self.cfg.levels {
            let phase = 1u64 << k;
            if self.tick.is_multiple_of(phase) {
                self.fields[k].step();
                self.stepped[k] += (self.cfg.w * self.cfg.h) as u64;
            }
        }
        self.tick += 1;
    }

    /// Derselbe Takt durch den Kernpool (M20-Kiste 2 — erster Abnehmer
    /// des Task-Modells): Die Ebenen taktet jeder für sich, und sie
    /// taktet unabhängig voneinander — der Pool leiht sich die
    /// Ebenenfelder als disjunkte Schreibräume, der Join folgt der
    /// Ebenenreihenfolge. Kein Feld sieht ein anderes, keine Zelle
    /// gruppiert Fließkomma um: das Ergebnis ist bitgenau das von
    /// [`FieldStack::step`] (Tor: `stufen_para_bitgenau`). Bei einer
    /// einzigen taktenden Ebene lohnt die Parallelität nicht — dann
    /// übernimmt [`FieldStack::step`] selbst.
    pub fn step_par(&mut self, pool: &re_tasks::Pool) {
        let phasen: Vec<usize> = (0..self.cfg.levels)
            .filter(|k| self.tick.is_multiple_of(1u64 << k))
            .collect();
        if phasen.len() < 2 {
            return self.step();
        }
        // Disjunkte Leihe: jede taktende Ebene wird einzeln
        // herausgeschnitten — der Borrow-Checker bürgt, dass sich kein
        // Feld in zwei Händen findet.
        let mut leihe: Vec<&mut Field> = Vec::with_capacity(phasen.len());
        let mut reste = &mut self.fields[..];
        let mut basis = 0usize;
        for &k in &phasen {
            let (_vor, schwanz) = reste.split_at_mut(k - basis);
            let (feld, weiter) = schwanz.split_first_mut().unwrap();
            leihe.push(feld);
            reste = weiter;
            basis = k + 1;
        }
        pool.map_scoped(leihe, |feld| feld.step());
        for &k in &phasen {
            self.stepped[k] += (self.cfg.w * self.cfg.h) as u64;
        }
        self.tick += 1;
    }

    /// Wind an einer Weltposition — feinste deckende Ebene, sonst
    /// Klemmung der gröbsten. Dieselbe Tür für Vegetation, Partikel,
    /// Wasser und Audio.
    pub fn sample(&self, x: f32, z: f32) -> [f32; 2] {
        for k in 0..self.cfg.levels {
            if self.covers(k, x, z) {
                return self.fields[k].sample(x, z);
            }
        }
        self.fields[self.cfg.levels - 1].sample(x, z)
    }

    /// Steht an der Weltlage Feststoff? Die feinste deckende Ebene
    /// entscheidet; außerhalb aller Ebenen: nein.
    pub fn solid_at(&self, x: f32, z: f32) -> bool {
        for k in 0..self.cfg.levels {
            if self.covers(k, x, z) {
                return self.fields[k].solid_at(x, z);
            }
        }
        false
    }

    /// Grundwind für alle Ebenen neu setzen — die Wetter-Tür: Was
    /// `wetter` an der Kamerastelle an Synoptik meldet, tritt hier
    /// ein; die Ebenen gleiten über ihre Relaxation hinterher.
    pub fn set_wind(&mut self, wind: [f32; 2]) {
        self.cfg.wind = wind;
        for f in &mut self.fields {
            f.set_wind(wind);
        }
    }

    /// Ein Takt der Wetter-Kopplung: Grundwind setzen, Kamera führen.
    /// Genau diese Tür wird M14-Wetter pro Takt durchschreiten —
    /// Rückgabe wie bei [`FieldStack::move_cam`]: Neuaufbauten.
    pub fn follow(&mut self, cam: [f32; 2], wind: [f32; 2]) -> u64 {
        self.set_wind(wind);
        self.move_cam(cam)
    }

    /// Hindernis in Weltmetern — in alle Ebenen gepresst und für
    /// künftige Neuaufbauten gemerkt.
    pub fn add_rect(&mut self, r: Rect) {
        self.rects.push(r);
        for k in 0..self.cfg.levels {
            let (x0, z0, x1, z1) = self.rect_cells(k, self.origins[k], r);
            self.fields[k].add_rect(x0, z0, x1, z1);
        }
    }

    /// Gegenkopplungs-Tür (Kiste 3): Punktwirbel in Weltmetern in alle
    /// Ebenen einschießen. Bei gleichem `gamma` trägt jede Ebene die
    /// gleiche Zirkulation — die feine mahlt den Kern aus, die grobe
    /// hält den Fernwirbel über ihren Einrast-Neuaufbau hinaus wach.
    /// Im Gegensatz zu [`FieldStack::add_rect`] kein Merksatz: ein
    /// Einschuss ist ein Ereignis dieses Takts, kein Bestand der Welt.
    pub fn add_wirbel(&mut self, cx: f32, cz: f32, gamma: f32) {
        for k in 0..self.cfg.levels {
            self.fields[k].add_wirbel(cx, cz, gamma);
        }
    }

    /// Gegenkopplungs-Tür (Kiste 3): gerichteten Schub in Weltmetern
    /// in alle Ebenen einschießen — ein wandernder Nachlauf ist ein
    /// Schub gegen die Fahrtrichtung. Wer später im Nachlauf liest
    /// (`sample`), addiert die Vorwärtskomponente: Windschatten.
    pub fn add_schub(&mut self, cx: f32, cz: f32, sx: f32, sz: f32) {
        for k in 0..self.cfg.levels {
            self.fields[k].add_schub(cx, cz, sx, sz);
        }
    }

    /// Reliefmaske als Höhenfunktion in Weltmetern plus Luftlinie —
    /// auf alle Ebenen gepresst und bei jedem Einrast-Neuaufbau
    /// wieder gepresst. Function-Pointer statt Closure: kopierbar,
    /// stashbar und damit stapel- und stempeltauglich.
    pub fn set_relief(&mut self, luftlinie: f32, erhebung: Relief) {
        self.relief = Some((luftlinie, erhebung));
        for k in 0..self.cfg.levels {
            self.fields[k].mask_by_height(luftlinie, erhebung);
        }
    }

    /// Weltrechteck auf Zellindizes einer Ebene in Lage `o` biegen.
    fn rect_cells(&self, k: usize, o: [f32; 2], r: Rect) -> (usize, usize, usize, usize) {
        let cell = self.cell(k);
        let w = self.cfg.w as i64 - 1;
        let h = self.cfg.h as i64 - 1;
        (
            cell_floor(r.x0 - o[0], cell).clamp(0, w) as usize,
            cell_floor(r.z0 - o[1], cell).clamp(0, h) as usize,
            cell_floor(r.x1 - o[0], cell).clamp(0, w) as usize,
            cell_floor(r.z1 - o[1], cell).clamp(0, h) as usize,
        )
    }

    /// Ebene aus dem Samen aufbauen und alle gemerkten Hindernisse
    /// in ihre Zellen pressen.
    fn build(&self, k: usize, o: [f32; 2], seed: u64) -> Field {
        let c = self.cfg;
        let mut f = Field::new(FieldCfg {
            w: c.w,
            h: c.h,
            cell: self.cell(k),
            dt: self.dt(k),
            wind: c.wind,
            turbulence: c.turbulence,
            vorticity: c.vorticity,
            iters: c.iters,
            origin: o,
            seed,
        });
        let rects = self.rects.clone();
        for r in rects {
            let (x0, z0, x1, z1) = self.rect_cells(k, o, r);
            f.add_rect(x0, z0, x1, z1);
        }
        if let Some((linie, erhebung)) = self.relief {
            f.mask_by_height(linie, erhebung);
        }
        f
    }

    /// Einrast-Gitter: Ecke und Eck-Indizes der Ebene für die Kamera.
    fn lattice(&self, k: usize, cam: [f32; 2]) -> ([f32; 2], i64, i64) {
        let cell = self.cell(k);
        let span_x = self.cfg.w as f32 * cell;
        let span_z = self.cfg.h as f32 * cell;
        let ox = cell_floor(cam[0] - span_x * 0.5, cell);
        let oz = cell_floor(cam[1] - span_z * 0.5, cell);
        ([ox as f32 * cell, oz as f32 * cell], ox, oz)
    }

    fn covers(&self, k: usize, x: f32, z: f32) -> bool {
        let cell = self.cell(k);
        let o = self.origins[k];
        x >= o[0]
            && x < o[0] + self.cfg.w as f32 * cell
            && z >= o[1]
            && z < o[1] + self.cfg.h as f32 * cell
    }

    /// Weltweite der Ebene k in Metern — `base_cell · 2^k`. Tür für
    /// Spiegel und Konsumenten (der Upload braucht die Zellweite).
    pub fn cell(&self, k: usize) -> f32 {
        self.cfg.base_cell * (1u32 << k) as f32
    }

    /// Taktdauer der Ebene k in Sekunden — `dt · 2^k`; grobe Ebenen
    /// schreiten in größeren Zeitschritten, dafür seltener.
    pub fn dt(&self, k: usize) -> f32 {
        self.cfg.dt * (1u32 << k) as f32
    }

    /// Die Ebene selbst — read-only Lese-Tür für den GPU-Spiegel
    /// (Anfangspaket bauen, Parität prüfen) und für Diagnoseläufe.
    pub fn level(&self, k: usize) -> &Field {
        assert!(k < self.cfg.levels, "Ebene außerhalb des Stapels");
        &self.fields[k]
    }

    // --- Diagnosen -----------------------------------------------------

    /// Zell-Aktualisierungen je Ebene seit Bau — das Streamer-Budget.
    pub fn stepped(&self) -> &[u64] {
        &self.stepped
    }

    pub fn rebuilt(&self) -> u64 {
        self.rebuilt
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn cam(&self) -> [f32; 2] {
        self.cam
    }

    pub fn origins(&self) -> &[[f32; 2]] {
        &self.origins
    }

    pub fn dims(&self) -> (usize, usize) {
        (self.cfg.w, self.cfg.h)
    }

    /// Vollspur aller Ebenen als Little-Endian-Bytes — der Stoff der
    /// Zwillingsläufe: Taktzähler, dann Ebene für Ebene die Geschwindigkeit.
    pub fn trace_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.tick.to_le_bytes());
        for f in &self.fields {
            out.extend_from_slice(&f.velocity_bytes());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> StackCfg {
        StackCfg {
            levels: 3,
            w: 64,
            h: 32,
            base_cell: 0.5,
            dt: 1.0 / 30.0,
            wind: [2.0, 0.0],
            turbulence: 0.1,
            vorticity: 1.5,
            iters: 16,
            seed: 21,
        }
    }

    /// Kameraspur: Schritte, die über Ebenenzellen springen.
    fn wander(s: &mut FieldStack, ticks: usize) {
        for i in 0..ticks {
            s.step();
            if i % 5 == 4 {
                s.move_cam([s.cam()[0] + 1.7, s.cam()[1] - 0.9]);
            }
        }
    }

    /// Determinismus-Tor des Stapels: zwei frische Stapel — gleicher
    /// Same, Spur, Taktzahl — die Vollspur muss bitgenau gleich sein.
    #[test]
    fn stapel_zwillinge_bitgenau() {
        let mut a = FieldStack::new(cfg(), [0.0, 0.0]);
        let mut b = FieldStack::new(cfg(), [0.0, 0.0]);
        a.add_rect(Rect {
            x0: 3.0,
            z0: -1.0,
            x1: 4.0,
            z1: 2.0,
        });
        b.add_rect(Rect {
            x0: 3.0,
            z0: -1.0,
            x1: 4.0,
            z1: 2.0,
        });
        wander(&mut a, 140);
        wander(&mut b, 140);
        assert_eq!(a.trace_bytes(), b.trace_bytes());
        assert!(a.rebuilt() > 0, "die Spur hat kein Ebenengitter gekreuzt");
    }

    /// Paritäts-Tor des Abnehmer-Wegs (M20-Kiste 2): dieselbe
    /// Taktfolge durch verschiedene Hände — sequentiell, Einstern-Pool,
    /// Vielkern-Pool — muss bitgenau dieselbe Vollspur und denselben
    /// Zählerstand liefern.
    #[test]
    fn stufen_para_bitgenau() {
        use re_tasks::Pool;
        let wander_par = |pool: &Pool| {
            let mut s = FieldStack::new(cfg(), [0.0, 0.0]);
            s.add_rect(Rect {
                x0: 3.0,
                z0: -1.0,
                x1: 4.0,
                z1: 2.0,
            });
            for i in 0..60 {
                s.step_par(pool);
                if i % 5 == 4 {
                    s.move_cam([s.cam()[0] + 1.7, s.cam()[1] - 0.9]);
                }
            }
            s
        };
        let mut einer = FieldStack::new(cfg(), [0.0, 0.0]);
        einer.add_rect(Rect {
            x0: 3.0,
            z0: -1.0,
            x1: 4.0,
            z1: 2.0,
        });
        wander(&mut einer, 60);
        for kerne in [1usize, 4] {
            let pool = Pool::with_threads(kerne);
            let para = wander_par(&pool);
            assert_eq!(
                para.trace_bytes(),
                einer.trace_bytes(),
                "step_par mit {kerne} Kernen wich von der sequentiellen Spur ab"
            );
            assert_eq!(
                para.stepped(),
                einer.stepped(),
                "die Zähler weichen mit {kerne} Kernen ab"
            );
            assert_eq!(para.rebuilt(), einer.rebuilt());
        }
    }

    /// Einrasten aufs Ganzzahl-Gitter: Sprünge setzen die Ecken auf
    /// Zellvielfache und halten die Kamera mitten drin; Schritte
    /// unter einer Zelle lösen keinen einzigen Neuaufbau aus.
    #[test]
    fn einrasten_folgt_dem_gitter() {
        let mut s = FieldStack::new(cfg(), [0.0, 0.0]);
        let ecken_start = s.origins().to_vec();
        s.move_cam([1000.25, -777.5]);
        let ecken_fern = s.origins().to_vec();
        assert_ne!(ecken_start, ecken_fern);
        for (k, o) in ecken_fern.iter().enumerate() {
            let cell = s.cell(k);
            let o = *o;
            assert_eq!(o[0], cell_floor(o[0], cell) as f32 * cell);
            assert_eq!(o[1], cell_floor(o[1], cell) as f32 * cell);
            let (wx, wz) = s.dims();
            assert!(o[0] <= 1000.25 && 1000.25 < o[0] + wx as f32 * cell);
            assert!(o[1] <= -777.5 && -777.5 < o[1] + wz as f32 * cell);
        }
        let mut r = FieldStack::new(cfg(), [0.0, 0.0]);
        for i in 1..10 {
            r.move_cam([i as f32 * 0.01, 0.0]);
        }
        assert_eq!(r.rebuilt(), 0);
    }

    /// Das Budget-Schema auf die Zelle: Ebene k taktet jede 2^k-te
    /// Teilung — nach 100 Takten exakt 100/50/25 Bündel Zell-Updates.
    #[test]
    fn budget_pro_ebene_exakt() {
        let mut s = FieldStack::new(cfg(), [0.0, 0.0]);
        for _ in 0..100 {
            s.step();
        }
        let zelle = (cfg().w * cfg().h) as u64;
        assert_eq!(s.stepped(), &[100 * zelle, 50 * zelle, 25 * zelle]);
    }

    /// Eine Lese-Tür: im Ruhezustand (ohne Turbulenz und Drall) liefert
    /// jede deckende Ebene den Grundwind — und weit draußen klemmt die
    /// gröbste Ebene, ohne Naht.
    #[test]
    fn sample_liest_alle_ebenen() {
        let mut c = cfg();
        c.turbulence = 0.0;
        c.vorticity = 0.0;
        let mut s = FieldStack::new(c, [12.0, -4.5]);
        for _ in 0..40 {
            s.step();
        }
        for p in [(12.0, -4.5), (12.4, -4.2), (400.0, 90.0), (-900.0, -60.0)] {
            let v = s.sample(p.0, p.1);
            assert!(
                (v[0] - c.wind[0]).abs() < 1e-3 && (v[1] - c.wind[1]).abs() < 1e-3,
                "Ebene/Lage {p:?} liefert {v:?}"
            );
        }
    }

    /// Das Hindernis überlebt den Kamerasprung: nach dem Einrasten
    /// steht die Weltmauer noch als Ruhe im feinsten Gitter.
    #[test]
    fn hindernis_bleibt_bei_kamerasturz() {
        let mut c = cfg();
        c.turbulence = 0.0;
        c.vorticity = 0.0;
        let mut s = FieldStack::new(c, [0.0, 0.0]);
        s.add_rect(Rect {
            x0: 3.0,
            z0: -0.5,
            x1: 3.6,
            z1: 0.5,
        });
        s.move_cam([10.0, 0.0]);
        s.step();
        // Mauermitte: im feinsten Gitter muss Ruhe stehen.
        let v = s.sample(3.3, 0.0);
        assert!(v[0].abs() < 1e-6 && v[1].abs() < 1e-6, "Mauer weg: {v:?}");
    }

    /// Riegel über die volle Höhe mit Pass, in Weltmetern: X 3 bis
    /// 11,5 m, Durchlass von Z −1,5 bis 1,5 m.
    fn riegel(x: f32, z: f32) -> f32 {
        let wand = (3.0..=11.5).contains(&x);
        let pass = (-1.5..1.5).contains(&z);
        if wand && !pass {
            1.0
        } else {
            0.0
        }
    }

    /// Relief am Stapel: Die Düse steht im Pass, die Wand bleibt ruhig,
    /// und das Einrasten presst das Relief neu — Zwillinge bleiben
    /// bitgenau, auch über Neuaufbauten hinweg.
    #[test]
    fn relief_rastet_mit() {
        let mut c = cfg();
        c.turbulence = 0.0;
        c.vorticity = 0.0;
        let mut s = FieldStack::new(c, [0.0, 0.0]);
        s.set_relief(0.5, riegel);
        for _ in 0..400 {
            s.step();
        }
        let jet = s.sample(7.0, 0.0);
        assert!(jet[0] > 2.6, "keine Düse im Pass: {jet:?}");
        let wand = s.sample(7.0, 4.0);
        assert!(
            wand[0].abs() < 1e-6 && wand[1].abs() < 1e-6,
            "Mauer fließt: {wand:?}"
        );
        // Kamerasprung: Das Einrasten muss das Relief wieder aufpressen.
        s.move_cam([9.0, -0.3]);
        assert!(s.solid_at(7.0, 4.0), "Relief beim Einrasten verloren");
        assert!(!s.solid_at(7.0, 0.0), "Pass zugewachsen");
        s.step();
        // Zwilling: gleiche Spur, gleiche Vollspur.
        let mut a = FieldStack::new(c, [0.0, 0.0]);
        let mut b = FieldStack::new(c, [0.0, 0.0]);
        a.set_relief(0.5, riegel);
        b.set_relief(0.5, riegel);
        wander(&mut a, 160);
        wander(&mut b, 160);
        assert_eq!(a.trace_bytes(), b.trace_bytes());
        assert!(a.rebuilt() > 0, "die Spur hat kein Raster gekreuzt");
    }

    /// Wetter-Tür: Nach neuem Grundwind weicht das Feld gleitend um —
    /// am frischen Einlass steht der Wind eher als im abgewandten
    /// Schweif (Advektionsverzug), und am Ende steht überall der Zielwert.
    #[test]
    fn wetter_tür_schiebt_den_wind_um() {
        let mut c = cfg();
        c.turbulence = 0.0;
        c.vorticity = 0.0;
        let mut s = FieldStack::new(c, [0.0, 0.0]);
        for _ in 0..200 {
            s.step();
        }
        assert!((s.sample(0.0, 0.0)[0] - 2.0).abs() < 1e-3);
        // Windkehre: jetzt weht es nach −X, Einlass ist die Ostseite.
        s.set_wind([-2.0, 0.0]);
        for _ in 0..120 {
            s.step();
        }
        let einlass = s.sample(14.0, 0.0)[0];
        let schweif = s.sample(-14.0, 0.0)[0];
        assert!(
            einlass < schweif,
            "kein Advektionsverzug: Ost {einlass} vs West {schweif}"
        );
        // Und es geht ganz herum: nach genug Takten steht überall der Zielwind.
        for _ in 0..1200 {
            s.step();
        }
        let v = s.sample(-10.0, 0.0)[0];
        assert!((v + 2.0).abs() < 0.5, "Relaxation konvergiert nicht: {v}");
    }

    /// follow() — Kamera und Grundwind im Takt der Wetterlage — ist
    /// stempelfest: zwei Stapel auf gleicher Spur bleiben bitgenau,
    /// auch über Ebenen-Neuaufbauten mit wechselndem Wind.
    #[test]
    fn folgen_ist_stempelfest() {
        let wind = |i: usize| -> [f32; 2] {
            [1.5 + 0.5 * (i % 7) as f32, 0.3 * ((i / 3) % 5) as f32 - 0.6]
        };
        let mut a = FieldStack::new(cfg(), [0.0, 0.0]);
        let mut b = FieldStack::new(cfg(), [0.0, 0.0]);
        for i in 0..240 {
            let t = i as f32;
            let cam = [t * 0.13, -t * 0.05];
            a.follow(cam, wind(i));
            b.follow(cam, wind(i));
            a.step();
            b.step();
        }
        assert!(a.rebuilt() > 0, "die Spur hat kein Raster gekreuzt");
        assert_eq!(a.rebuilt(), b.rebuilt());
        assert_eq!(a.trace_bytes(), b.trace_bytes());
    }

    /// Gegenkopplung (Kiste 3): ein Wirbel-Einschuss in den Stapel
    /// dreht an derselben Weltstelle in jeder Ebene gleichsinnig —
    /// die feine mahlt den Kern, die grobe hält den Fernwirbel — und
    /// ein Schub trifft jeden Kern derselben Weltstelle mit voller
    /// Kraft. Beides ohne einzigen Takt: die Türen wirken sofort.
    #[test]
    fn einschuss_gilt_fuer_alle_ebenen() {
        let still = StackCfg {
            wind: [0.0, 0.0],
            turbulence: 0.0,
            vorticity: 0.0,
            ..cfg()
        };
        let mut s = FieldStack::new(still, [0.0, 0.0]);
        s.add_wirbel(0.0, 0.0, 4.0);
        for k in 0..3 {
            let rechts = s.level(k).sample(4.0, 0.0);
            assert!(rechts[1] > 0.5, "Ebene {k} dreht nicht mit: {rechts:?}");
        }
        // Frischer Stapel: auf dem alten stünde noch der Wirbel, und der
        // überdeckte am Kernprobe-Punkt die Schub-Spalte.
        let mut s = FieldStack::new(still, [0.0, 0.0]);
        s.add_schub(0.0, 0.0, 3.0, 0.0);
        for k in 0..3 {
            // Die Weltstelle (0,0) liegt auf einer Gitterecke — der
            // nächstliegende Zellmittelpunkt steht diagonal um c/2 weg,
            // dort zählt k = c²/(c²/2 + c²) = 2/3, maßstabsunabhängig.
            // Vollkraft wäre nur auf einem Kern mitten im Feld messbar.
            let (o, c) = s.level(k).frame();
            let ix = ((0.0 - o[0]) / c).floor();
            let iz = ((0.0 - o[1]) / c).floor();
            let kern = s
                .level(k)
                .sample(o[0] + (ix + 0.5) * c, o[1] + (iz + 0.5) * c);
            assert!(
                (kern[0] - 2.0).abs() < 0.1 && kern[1] == 0.0,
                "Ebene {k} bekommt den Schub verzerrt ab: {kern:?}"
            );
        }
    }
}
