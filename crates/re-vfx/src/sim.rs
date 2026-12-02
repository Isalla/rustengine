//! Die Teilchenwelt: fester SoA-Pool pro Effektplatz, fester
//! Schrittablauf, bitgenaues Replay.
//!
//! Ein Schritt pro Effektplatz (immer dieselbe Reihenfolge, darum
//! replay-fest):
//! 1. Emittieren: Burst-Vorrat und Rate-Akkumulator setzen neue
//!    Teilchen in den Pool (Append, feste Indizes).
//! 2. Formen: die Module der Kette der Reihe nach auf alle
//!    Teilchen (Gravity → Drag → Swirl — Kettenreihenfolge!).
//! 3. Integrieren, altern, rodung: `pos += v·dt`, `age += dt`;
//!    Erledigte fliegen per Swap-Remove — das Nachrück-Teilchen
//!    wird im selben Durchlauf an gleicher Stelle weiterbearbeitet,
//!    die Reihenfolge bleibt so über jeden Replay identisch.
//!
//! Nach allen Plätzen baut der Instanz-Puffer neu auf: Color- und
//! Size-Gradient werden hier — und nur hier — aus dem Altersanteil
//! gemischt. Die GPU-Schiene (Box B) konsumiert genau diese Auslage.
//!
//! Pools gehören zum Effektplatz: Sterben kann nie Indizes eines
//! anderen Platzes verschieben, ein globaler Zeiger-Flickwerk-Pass
//! erübrigt sich.

use crate::chain::{Emitter, Module};
use crate::curve::{ColorRamp, Curve};
use crate::rng::Rng;

/// Obergrenze für lebende Teilchen — das Render-Budget der Box B.
#[derive(Clone, Copy, Debug)]
pub struct FxCfg {
    pub max_particles: usize,
}

impl Default for FxCfg {
    fn default() -> Self {
        Self {
            max_particles: 4096,
        }
    }
}

/// Ein Teilchen für die Render-Schiene (Box B füllt daraus die
/// Billboard-Charge). Reine Daten, keine Lebensdauer mehr.
///
/// Speicherbild: 32 Byte, Ausrichtung 4 — direkt als Instanz-Stream
/// in einen GPU-Buffer kopierbar (`FxWorld::charge_bytes`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FxInstance {
    pub pos: [f32; 3],
    pub size: f32,
    pub color: [f32; 4],
}

/// Spaltenweiser SoA-Pool eines Effektplatzes.
#[derive(Clone, Debug, Default)]
struct Pool {
    x: Vec<f32>,
    y: Vec<f32>,
    z: Vec<f32>,
    vx: Vec<f32>,
    vy: Vec<f32>,
    vz: Vec<f32>,
    age: Vec<f32>,
    life: Vec<f32>,
}

/// Eine laufende Effektplatz-Instanz.
#[derive(Clone, Debug)]
struct PlaySlot {
    /// Eigene Zufallsquelle — der Play-Index sichert den Startwert,
    /// dieselbe Aufruffolge trifft immer dieselbe Folge.
    rng: Rng,
    chain: Vec<Module>,
    pool: Pool,
    /// Rest der Nachschub-Rechnung (Teilchen; der Bruch bleibt).
    nach_akku: f32,
    /// Noch abzuarbeitender Initialstoß.
    burst_offen: u32,
    /// Nach `stop` kein Nachschub mehr; der Rest altert aus.
    verstummt: bool,
}

/// Die Welt: Effektplätze und Instanz-Auslage.
pub struct FxWorld {
    pub cfg: FxCfg,
    plays: Vec<PlaySlot>,
    instanzen: Vec<FxInstance>,
}

impl FxWorld {
    pub fn new(cfg: FxCfg) -> Self {
        Self {
            cfg,
            plays: Vec::new(),
            instanzen: Vec::new(),
        }
    }

    /// Einen Effektplatz mit gegebener Modul-Kette starten. Gibt die
    /// Play-Kennung zurück. Der Initialstoß wird sofort abgearbeitet,
    /// damit Frame 1 schon Funken zeigt.
    pub fn play(&mut self, chain: Vec<Module>) -> u32 {
        let id = self.plays.len() as u32;
        let mut slot = PlaySlot {
            rng: Rng(0x5EED_0001_0000_0000 ^ u64::from(id)),
            chain,
            pool: Pool::default(),
            nach_akku: 0.0,
            burst_offen: 0,
            verstummt: false,
        };
        if let Some(e) = emitter_des(&slot.chain) {
            slot.burst_offen = e.burst;
        }
        let budget = self.cfg.max_particles.saturating_sub(self.live_count());
        slot.emittiere(&budget, 0.0); // Burst vor dem ersten Takt
        self.plays.push(slot);
        id
    }

    /// Graph starten: kompiliert das Kantengerüst in die lineare Kette
    /// und legt sie wie `play` als neuen Effektplatz aus. Ein Fehler im
    /// Graph lässt den World unangetastet.
    pub fn play_graph(
        &mut self,
        graph: &crate::graph::FxGraph,
    ) -> Result<u32, crate::graph::GraphError> {
        Ok(self.play(graph.compile()?))
    }

    /// Nachschub abschalten; das Licht geht aus, die Glut altert aus.
    pub fn stop(&mut self, id: u32) {
        if let Some(slot) = self.plays.get_mut(id as usize) {
            slot.verstummt = true;
        }
    }

    /// Sofort auslöschen, samt Restglut.
    pub fn kill(&mut self, id: u32) {
        if let Some(slot) = self.plays.get_mut(id as usize) {
            slot.pool = Pool::default();
            slot.verstummt = true;
        }
    }

    /// Ein fester Simulationsschritt über alle Effektplätze.
    pub fn step(&mut self, dt: f32) {
        for i in 0..self.plays.len() {
            let budget = self.cfg.max_particles.saturating_sub(self.live_count());
            let slot = &mut self.plays[i];
            slot.emittiere(&budget, dt);
            slot.formen(dt);
            slot.integrieren_altern_rodung(dt);
        }
        self.build_instanzen();
    }

    /// Die Render-Auslage des letzten Schritts.
    pub fn instances(&self) -> &[FxInstance] {
        &self.instanzen
    }

    /// Dieselbe Auslage als roher Byte-Stream (32 Byte je Teilchen)
    /// für den Upload in einen GPU-Instanz-Buffer. Die Umwandlung
    /// ist ein Null-Kopierer: `FxInstance` ist `repr(C)` mit
    /// 4-Byte-Ausrichtung, jedes Feld liegt lückenlos hintereinander.
    pub fn charge_bytes(&self) -> &[u8] {
        let p = self.instanzen.as_ptr().cast::<u8>();
        let n = self.instanzen.len() * std::mem::size_of::<FxInstance>();
        // SAFETY: repr(C), Align=4 ⇒ Zeiger ist gültig, Größe ein
        // Vielfaches der Elementgröße, kein Padding-Feld (geprüft
        // vom Tor `speicherbild_der_charge`).
        unsafe { std::slice::from_raw_parts(p, n) }
    }

    /// Lebende Teilchen über alle Effektplätze.
    pub fn live_count(&self) -> usize {
        self.plays.iter().map(|s| s.pool.x.len()).sum()
    }

    fn build_instanzen(&mut self) {
        self.instanzen.clear();
        for slot in &self.plays {
            let mut farbe: Option<Farbverlauf> = None;
            let mut groesse: Option<Groessenverlauf> = None;
            for m in &slot.chain {
                match m {
                    Module::ColorLerp { from, to } => {
                        farbe = Some(Farbverlauf::Zweipunkt(*from, *to))
                    }
                    Module::ColorRamp { ramp } => farbe = Some(Farbverlauf::Kurve(ramp.clone())),
                    Module::SizeLerp { from, to } => {
                        groesse = Some(Groessenverlauf::Zweipunkt(*from, *to))
                    }
                    Module::SizeRamp { curve } => {
                        groesse = Some(Groessenverlauf::Kurve(curve.clone()))
                    }
                    _ => {}
                }
            }
            let n = slot.pool.x.len();
            for i in 0..n {
                let t = (slot.pool.age[i] / slot.pool.life[i]).clamp(0.0, 1.0);
                let color = match &farbe {
                    Some(v) => v.eval(t),
                    None => [1.0, 1.0, 1.0, 1.0],
                };
                let size = match &groesse {
                    Some(v) => v.eval(t),
                    None => 1.0,
                };
                self.instanzen.push(FxInstance {
                    pos: [slot.pool.x[i], slot.pool.y[i], slot.pool.z[i]],
                    size,
                    color,
                });
            }
        }
    }
}

/// Farbverlauf des Auslage-Passes: der Zweipunkt rechnet bitgenau
/// `a + (b − a)·t` wie zu Box-A-Zeiten, die Kurve delegiert an den
/// Mehrpunkt-Zug (Box C). In der Kette gewinnt der letzte Verlauf.
enum Farbverlauf {
    Zweipunkt([f32; 4], [f32; 4]),
    Kurve(ColorRamp),
}

impl Farbverlauf {
    fn eval(&self, t: f32) -> [f32; 4] {
        match self {
            Farbverlauf::Zweipunkt(a, b) => [
                a[0] + (b[0] - a[0]) * t,
                a[1] + (b[1] - a[1]) * t,
                a[2] + (b[2] - a[2]) * t,
                a[3] + (b[3] - a[3]) * t,
            ],
            Farbverlauf::Kurve(r) => r.eval(t),
        }
    }
}

/// Größenverlauf — dieselbe Zweiteilung, ein Kanal.
enum Groessenverlauf {
    Zweipunkt(f32, f32),
    Kurve(Curve),
}

impl Groessenverlauf {
    fn eval(&self, t: f32) -> f32 {
        match self {
            Groessenverlauf::Zweipunkt(a, b) => a + (b - a) * t,
            Groessenverlauf::Kurve(c) => c.eval(t),
        }
    }
}

fn emitter_des(chain: &[Module]) -> Option<Emitter> {
    chain.iter().find_map(|m| match m {
        Module::Emit(e) => Some(*e),
        _ => None,
    })
}

impl PlaySlot {
    fn emittiere(&mut self, budget: &usize, dt: f32) {
        let mut frei = *budget;
        while self.burst_offen > 0 && frei > 0 {
            self.spawn();
            self.burst_offen -= 1;
            frei -= 1;
        }
        if self.verstummt {
            return;
        }
        let Some(e) = emitter_des(&self.chain) else {
            return;
        };
        if e.rate <= 0.0 {
            return;
        }
        self.nach_akku += e.rate * dt;
        let ganze = self.nach_akku as usize;
        self.nach_akku -= ganze as f32;
        let n = ganze.min(frei);
        for _ in 0..n {
            self.spawn();
        }
    }

    fn spawn(&mut self) {
        let Some(e) = emitter_des(&self.chain) else {
            return;
        };
        let achse = norm(e.axis);
        let richt = self.rng.direction();
        let s = e.spread.clamp(0.0, 1.0);
        let dir = norm([
            achse[0] * (1.0 - s) + richt[0] * s,
            achse[1] * (1.0 - s) + richt[1] * s,
            achse[2] * (1.0 - s) + richt[2] * s,
        ]);
        let v = self.rng.range(e.speed[0], e.speed[1]);
        let life = self.rng.range(e.life[0], e.life[1]).max(1e-4);
        let p = &mut self.pool;
        p.x.push(e.origin[0]);
        p.y.push(e.origin[1]);
        p.z.push(e.origin[2]);
        p.vx.push(dir[0] * v);
        p.vy.push(dir[1] * v);
        p.vz.push(dir[2] * v);
        p.age.push(0.0);
        p.life.push(life);
    }

    fn formen(&mut self, dt: f32) {
        // Der Wirbel dreht um die Welt-Y-Achse — ein fester Anker,
        // damit Teilchen, die am Emitter-Ursprung starten, nie
        // Hebel-null gefangen bleiben.
        let u = [0.0f32; 3];
        for m in &self.chain {
            match m {
                Module::Gravity { g } => {
                    for i in 0..self.pool.x.len() {
                        self.pool.vx[i] += g[0] * dt;
                        self.pool.vy[i] += g[1] * dt;
                        self.pool.vz[i] += g[2] * dt;
                    }
                }
                Module::Drag { per_step } => {
                    let f = 1.0 - per_step.clamp(0.0, 1.0);
                    for i in 0..self.pool.x.len() {
                        self.pool.vx[i] *= f;
                        self.pool.vy[i] *= f;
                        self.pool.vz[i] *= f;
                    }
                }
                Module::Swirl { per_step } => {
                    // Tangente t = (dz, 0, −dx) — reine Grundoperationen.
                    for i in 0..self.pool.x.len() {
                        let dx = self.pool.x[i] - u[0];
                        let dz = self.pool.z[i] - u[2];
                        self.pool.vx[i] += dz * per_step;
                        self.pool.vz[i] -= dx * per_step;
                    }
                }
                _ => {}
            }
        }
    }

    fn integrieren_altern_rodung(&mut self, dt: f32) {
        let mut i = 0;
        while i < self.pool.x.len() {
            self.pool.x[i] += self.pool.vx[i] * dt;
            self.pool.y[i] += self.pool.vy[i] * dt;
            self.pool.z[i] += self.pool.vz[i] * dt;
            self.pool.age[i] += dt;
            if self.pool.age[i] >= self.pool.life[i] {
                self.pool.x.swap_remove(i);
                self.pool.y.swap_remove(i);
                self.pool.z.swap_remove(i);
                self.pool.vx.swap_remove(i);
                self.pool.vy.swap_remove(i);
                self.pool.vz.swap_remove(i);
                self.pool.age.swap_remove(i);
                self.pool.life.swap_remove(i);
                // Das nachrückte Teilchen steht jetzt auf i und wird
                // im selben Durchlauf noch integriert — Absicht: so
                // verliert kein Teilchen einen Takt, ganz gleich wo
                // es starb.
            } else {
                i += 1;
            }
        }
    }
}

/// Normierung ohne Transzendente; Nullvektor fällt auf +Y zurück.
fn norm(v: [f32; 3]) -> [f32; 3] {
    let l2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if l2 < 1e-12 {
        return [0.0, 1.0, 0.0];
    }
    let inv = 1.0 / l2.sqrt();
    [v[0] * inv, v[1] * inv, v[2] * inv]
}

// ── Tore ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn brunnen(rate: f32, burst: u32, life: f32) -> Vec<Module> {
        vec![Module::Emit(Emitter {
            origin: [0.0; 3],
            axis: [0.0, 1.0, 0.0],
            spread: 0.0,
            speed: [0.0, 0.0],
            life: [life, life],
            rate,
            burst,
        })]
    }

    #[test]
    fn gravitaet_treibt_analytisch() {
        // Ein Teilchen, Starttempo null, Schwerkraft −10: exakt die
        // semi-implizite Closed form y = −g·dt²·n(n+1)/2.
        let mut w = FxWorld::new(FxCfg::default());
        let mut kette = brunnen(0.0, 1, 100.0);
        kette.push(Module::Gravity {
            g: [0.0, -10.0, 0.0],
        });
        w.play(kette);
        let dt = 1.0 / 60.0;
        for _ in 0..60 {
            w.step(dt);
        }
        let ins = w.instances();
        assert_eq!(ins.len(), 1);
        let n = 60.0f32;
        let erwartet = -10.0 * dt * dt * (n * (n + 1.0) / 2.0);
        assert!(
            (ins[0].pos[1] - erwartet).abs() < 1e-4,
            "Fall {:?} statt {erwartet}",
            ins[0].pos[1]
        );
    }

    #[test]
    fn zwei_welten_bitgenau() {
        // Volle Kette mit Zufallsstreuung, 600 Takte — identische
        // Aufruffolge muss bitidentische Auslage liefern.
        let kette = || {
            vec![
                Module::Emit(Emitter {
                    origin: [0.0, 0.5, 0.0],
                    axis: [0.3, 1.0, -0.2],
                    spread: 0.6,
                    speed: [1.0, 3.0],
                    life: [0.4, 1.1],
                    rate: 55.0,
                    burst: 32,
                }),
                Module::Gravity {
                    g: [0.0, -9.81, 0.0],
                },
                Module::Drag { per_step: 0.012 },
                Module::Swirl { per_step: 0.05 },
                Module::ColorLerp {
                    from: [1.0, 0.8, 0.2, 1.0],
                    to: [0.6, 0.05, 0.0, 0.0],
                },
                Module::SizeLerp {
                    from: 0.3,
                    to: 0.02,
                },
            ]
        };
        let mut a = FxWorld::new(FxCfg::default());
        let mut b = FxWorld::new(FxCfg::default());
        a.play(kette());
        b.play(kette());
        for _ in 0..600 {
            a.step(1.0 / 60.0);
            b.step(1.0 / 60.0);
        }
        assert_eq!(a.live_count(), b.live_count());
        assert!(!a.instances().is_empty());
        for (x, y) in a.instances().iter().zip(b.instances()) {
            assert_eq!(x, y);
        }
    }

    #[test]
    fn leben_erlischt_zur_zeit() {
        let mut w = FxWorld::new(FxCfg::default());
        w.play(brunnen(0.0, 8, 0.25));
        w.step(1.0 / 60.0);
        assert_eq!(w.live_count(), 8);
        for _ in 0..15 {
            w.step(1.0 / 60.0);
        }
        // 16 Takte × 1/60 = 0,266 s > Leben: aus.
        assert_eq!(w.live_count(), 0);
        assert!(w.instances().is_empty());
    }

    #[test]
    fn nachschub_zaehlt_exakt() {
        // 60 Teilchen/s bei dt = 1/60 ⇒ einer pro Takt, auf die Nase.
        let mut w = FxWorld::new(FxCfg::default());
        w.play(brunnen(60.0, 0, 1000.0));
        for i in 1..=100 {
            w.step(1.0 / 60.0);
            assert_eq!(w.live_count(), i, "Takt {i}");
        }
    }

    #[test]
    fn budget_haelt_dicht() {
        let mut w = FxWorld::new(FxCfg { max_particles: 10 });
        w.play(brunnen(100_000.0, 500, 1000.0));
        for _ in 0..50 {
            w.step(1.0 / 60.0);
        }
        assert_eq!(w.live_count(), 10);
    }

    #[test]
    fn dampaetzung_ist_exakte_potenz() {
        // Faktor 0,5 pro Takt bei Zweierpotenz-Tempo: bitgenau.
        let mut w = FxWorld::new(FxCfg::default());
        let mut kette = vec![Module::Emit(Emitter {
            spread: 0.0,
            speed: [2.0, 2.0],
            life: [1000.0, 1000.0],
            rate: 0.0,
            burst: 1,
            ..Default::default()
        })];
        kette.push(Module::Drag { per_step: 0.5 });
        w.play(kette);
        for _ in 0..10 {
            w.step(1.0 / 60.0);
        }
        let ins = w.instances();
        assert_eq!(ins.len(), 1);
        // Tempo können wir nicht direkt sehen — Wegstrecke rechnen:
        // v_n = 2·2⁻ⁿ, y += v·dt in derselben Reihenfolge wie der
        // Lauf. Alles Zweierpotenzen bis auf dt, also bitgenau.
        let dt = 1.0f32 / 60.0;
        let erwartet = (0..10).fold(0.0f32, |acc, k| acc + 2.0f32 * 0.5f32.powi(k + 1) * dt);
        assert_eq!(ins[0].pos[1], erwartet);
    }

    #[test]
    fn swirl_dreht_um_die_weltachse() {
        let dt = 1.0f32 / 60.0;
        let mut w = FxWorld::new(FxCfg::default());
        // Start auf der Achse → Hebel null, keine Drehung.
        let mut kette = vec![Module::Emit(Emitter {
            origin: [0.0; 3],
            spread: 0.0,
            speed: [0.0, 0.0],
            life: [1000.0, 1000.0],
            rate: 0.0,
            burst: 1,
            ..Default::default()
        })];
        kette.push(Module::Swirl { per_step: 0.5 });
        w.play(kette);
        w.step(dt);
        assert_eq!(w.instances()[0].pos, [0.0, 0.0, 0.0]);
        // Außerhalb der Achse: dx = 1 → vz = −0,5, Weg z = −0,5·dt.
        let mut k2 = vec![Module::Emit(Emitter {
            origin: [1.0, 0.0, 0.0],
            spread: 0.0,
            speed: [0.0, 0.0],
            life: [1000.0, 1000.0],
            rate: 0.0,
            burst: 1,
            ..Default::default()
        })];
        k2.push(Module::Swirl { per_step: 0.5 });
        w.play(k2);
        w.step(dt);
        let letzte = w.instances().last().copied().expect("zwei Teilchen");
        assert_eq!(letzte.pos, [1.0, 0.0, -0.5 * dt]);
    }

    #[test]
    fn gradient_mitten_im_leben() {
        let mut w = FxWorld::new(FxCfg::default());
        let mut kette = brunnen(0.0, 1, 1.0);
        kette.push(Module::ColorLerp {
            from: [1.0, 0.0, 0.0, 1.0],
            to: [0.0, 0.0, 1.0, 0.0],
        });
        kette.push(Module::SizeLerp { from: 2.0, to: 0.0 });
        w.play(kette);
        // 30 Takte × 1/60 = 0,5 s: exakt Lebensmitte.
        for _ in 0..30 {
            w.step(1.0 / 60.0);
        }
        let ins = w.instances();
        assert_eq!(ins.len(), 1);
        // Der Alterungszähler häuft dt in f32 — die Lebensmitte
        // kommt auf die Bitstelle knapp, nicht glatt daher.
        let c = ins[0].color;
        for (wert, ziel) in [(c[0], 0.5f32), (c[1], 0.0), (c[2], 0.5), (c[3], 0.5)] {
            assert!((wert - ziel).abs() < 1e-5, "Farbe {c:?}");
        }
        assert!((ins[0].size - 1.0).abs() < 1e-5, "Größe {}", ins[0].size);
    }

    #[test]
    fn stop_laesst_glut_ausgluehen() {
        let mut w = FxWorld::new(FxCfg::default());
        let id = w.play(brunnen(60.0, 0, 0.2));
        for _ in 0..30 {
            w.step(1.0 / 60.0);
        }
        assert!(w.live_count() > 0);
        w.stop(id);
        for _ in 0..60 {
            w.step(1.0 / 60.0);
        }
        assert_eq!(w.live_count(), 0, "nach stop muss die Glut enden");
        // play danach: neuer Platz, alter Index bleibt gültig-stumm.
        let zweiter = w.play(brunnen(0.0, 3, 100.0));
        w.step(1.0 / 60.0);
        assert_eq!(w.live_count(), 3);
        assert!(zweiter > id);
    }

    #[test]
    fn kill_loescht_sofort() {
        let mut w = FxWorld::new(FxCfg::default());
        let a = w.play(brunnen(60.0, 5, 100.0));
        w.play(brunnen(60.0, 5, 100.0));
        w.step(1.0 / 60.0);
        assert_eq!(w.live_count(), 12);
        w.kill(a);
        assert_eq!(w.live_count(), 6);
    }

    #[test]
    fn speicherbild_der_charge() {
        // Das GPU-Andock-Bild: 32 Byte, lückenlos, native Ordnung.
        assert_eq!(std::mem::size_of::<FxInstance>(), 32);
        assert_eq!(std::mem::align_of::<FxInstance>(), 4);
        let ins = FxInstance {
            pos: [1.0, -2.0, 0.25],
            size: 3.5,
            color: [0.0, 0.5, 1.0, 0.75],
        };
        let mut w = FxWorld::new(FxCfg::default());
        w.instanzen.push(ins);
        let b = w.charge_bytes();
        assert_eq!(b.len(), 32);
        let mut soll = Vec::new();
        for v in [
            ins.pos[0],
            ins.pos[1],
            ins.pos[2],
            ins.size,
            ins.color[0],
            ins.color[1],
            ins.color[2],
            ins.color[3],
        ] {
            soll.extend_from_slice(&v.to_ne_bytes());
        }
        assert_eq!(b, soll);
        assert!(FxWorld::new(FxCfg::default()).charge_bytes().is_empty());
    }

    #[test]
    fn ramp_gleich_zweipunkt_bitgenau_und_letzter_verlauf_gewinnt() {
        let emitt = |burst: u32| {
            Module::Emit(Emitter {
                origin: [0.0; 3],
                axis: [0.0, 1.0, 0.0],
                spread: 0.5,
                speed: [1.0, 1.0],
                life: [2.0, 2.0],
                rate: 0.0,
                burst,
            })
        };
        // Platz A: alte Zweipunkt-Module, Platz B: Zweipunkt-Rampen.
        let mut w = FxWorld::new(FxCfg::default());
        w.play(vec![
            emitt(5),
            Module::ColorLerp {
                from: [1.0, 0.4, 0.1, 0.9],
                to: [0.1, 0.0, 0.5, 0.0],
            },
            Module::SizeLerp {
                from: 0.4,
                to: 0.01,
            },
        ]);
        w.play(vec![
            emitt(5),
            Module::ColorRamp {
                ramp: ColorRamp::lerp2([1.0, 0.4, 0.1, 0.9], [0.1, 0.0, 0.5, 0.0]),
            },
            Module::SizeRamp {
                curve: Curve::lerp2(0.4, 0.01),
            },
        ]);
        for _ in 0..50 {
            w.step(1.0 / 60.0);
        }
        let ins = w.instances();
        assert_eq!(ins.len(), 10);
        for i in 0..5 {
            // Zufallsrichtung identisch (gleiche Seed je Platz, gleiche
            // Kette) — Farbe und Größe müssen bitgenau gleich sein.
            assert_eq!(
                ins[i].color.map(f32::to_bits),
                ins[i + 5].color.map(f32::to_bits)
            );
            assert_eq!(ins[i].size.to_bits(), ins[i + 5].size.to_bits());
        }
        // Letzter Verlauf gewinnt: Lerp erst, Ramp danach ⇒ Ramp-Werte.
        let mut v = FxWorld::new(FxCfg::default());
        v.play(vec![
            emitt(2),
            Module::ColorLerp {
                from: [0.0, 0.0, 0.0, 1.0],
                to: [0.0, 0.0, 0.0, 0.0],
            },
            Module::ColorRamp {
                ramp: ColorRamp::lerp2([1.0, 1.0, 1.0, 1.0], [1.0, 1.0, 1.0, 1.0]),
            },
        ]);
        v.step(0.5);
        assert!(
            v.instances()[0].color[0] > 0.9,
            "Ramp verdrängt den früheren Lerp"
        );
    }

    #[test]
    fn kurve_mit_knick_knickt_in_der_lebensmitte() {
        let mut w = FxWorld::new(FxCfg::default());
        w.play(vec![
            Module::Emit(Emitter {
                life: [1.0, 1.0],
                speed: [0.0, 0.0],
                burst: 1,
                rate: 0.0,
                ..Emitter::default()
            }),
            Module::SizeRamp {
                curve: Curve {
                    keys: vec![
                        crate::curve::Key { t: 0.0, value: 1.0 },
                        crate::curve::Key { t: 0.5, value: 3.0 },
                        crate::curve::Key { t: 1.0, value: 0.0 },
                    ],
                },
            },
        ]);
        w.step(0.25); // Altersanteil 0.25 → Höhe zwischen 1 und 3: 2.0
        assert!((w.instances()[0].size - 2.0).abs() < 1e-5);
        w.step(0.25); // t = 0.5 → exakter Stützstellenwert
        assert!((w.instances()[0].size - 3.0).abs() < 1e-5);
        w.step(0.3); // t = 0.8 → fallender Ast: 3 + (0−3)·0.6 = 1.2
        assert!((w.instances()[0].size - 1.2).abs() < 1e-4);
    }

    #[test]
    fn rodung_verliert_keinen_takt() {
        // Leben [0,1] s breit verteilt: mitten im Lauf sterben
        // Teilchen; ein Replay muss auf Bit und Stelle gleich enden.
        let kette = || {
            vec![Module::Emit(Emitter {
                spread: 1.0,
                speed: [1.0, 2.0],
                life: [0.05, 0.9],
                rate: 120.0,
                burst: 40,
                ..Default::default()
            })]
        };
        let mut a = FxWorld::new(FxCfg::default());
        let mut b = FxWorld::new(FxCfg::default());
        a.play(kette());
        b.play(kette());
        for _ in 0..400 {
            a.step(1.0 / 60.0);
            b.step(1.0 / 60.0);
        }
        assert_eq!(a.live_count(), b.live_count());
        assert_eq!(a.instances(), b.instances());
    }
}
