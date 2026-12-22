//! Deterministischer Figuren-Stepper für Relief und Wasser (M22, Kiste 2).
//!
//! Der Stepper ist eine kinematische Kapsel — er läuft neben der
//! Rigid-Body-Welt her und schreibt niemanden an. Relief und Wasser
//! kommen als Funktionen von außen herein (`ground`, `water`), genau wie
//! die Wasser-Kopplung der M14-Kästen eine Schleife außerhalb des
//! Physik-Takts ist: gleiche Funktionen, gleiche Schrittfolge, gleiche
//! Spur. Der Zwillingslauf-Beweis liegt in `tests/stepper.rs`.
//!
//! Die Kapsel steht auf ihrem Fußpunkt `pos.y`; `height` ist der Abstand
//! Fuß bis Scheitel. Pro Schritt gilt eine feste Reihenfolge:
//!
//! 1. Sprungwunsch (nur auf festem Grund),
//! 2. Wasserstand an der aktuellen Stelle prüfen (nur lesend),
//! 3. Horizontalantrieb (Boden, Luft oder Wasser),
//! 4. Schwerkraft, Auftrieb und Schwimm-Dämpfung,
//! 5. horizontales Schritt mit Stufen-Auftritt und Wand-Gleitpass,
//! 6. vertikales Schritt mit Boden- und Kanten-Einrasten,
//! 7. Hang-Rutsche bei Überneigung.
//!
//! Im Takt stehen ausschließlich `+ - * /`, `sqrt` und Vergleiche — wie im
//! ganzen Haus. Transzendentes lebt allein in den hereingereichten
//! Funktionen; auf Relief und Wasser schreibt der Stepper nie zurück.
//!
//! Bewusste, dokumentierte Vereinfachungen dieser Kiste:
//! * der senkrechte Wasserkontakt ist ein Auftriebsgleichgewicht mit
//!   gesättigter Dämpfung — die Wipphöhe hat einen kleinen negativen
//!   Versatz, die volle Oszillator-Rechnung bleibt M25;
//! * die Wasserfläche ist eine reine Lesehilfe, keine Wand: eine Figur
//!   taucht durch sie hindurch ein und aus;
//! * Decken und schräge Wände prüft die Kapsel nur am Fußpunkt, nicht am
//!   Scheitel — Leitern und Dächer sind eigene spätere Kästen.

/// Kennzahlen des Steppers. Alle Längen in Metern, alle Tempos in m/s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepperCfg {
    /// Kapselradius (Kopf- und Fußhalbkugel).
    pub radius: f64,
    /// Gesamthöhe Fuß bis Scheitel, mindestens `2 * radius`.
    pub height: f64,
    /// Schwerkraftbetrag (vorzeichenlos, wirkt abwärts).
    pub gravity: f64,
    /// Absprungtempo nach oben.
    pub jump_speed: f64,
    /// Zieltempo am Boden und in der Luft; die Wunschkomponenten sind
    /// Anteile in −1..=1 davon.
    pub move_speed: f64,
    /// Beschleunigungsrate am Boden (1/s, gesättigt — schießt nie über
    /// das Ziel hinaus).
    pub accel: f64,
    /// Beschleunigungsrate in der Luft (1/s, ebenso gesättigt).
    pub air_accel: f64,
    /// Begehbare Neigung als Gradientenbetrag `|∇h|` (Tangens des
    /// Winkels). Darüber rutscht die Figur ab.
    pub max_gradient: f64,
    /// Höchste Stufe, die der Schritt überwindet, und Tiefe des
    /// Kanten-Einrastens beim Hinuntergehen.
    pub max_step: f64,
    /// Auftrieb als Vielfaches der Schwerkraft bei ganzer Eintauch-Tiefe.
    /// 1 ist neutrale Schwemme, unter 1 sinkt die Figur.
    pub buoyancy: f64,
    /// Schwimmtempo unter Wasser (horizontal und senkrecht).
    pub swim_speed: f64,
    /// Dämpfungsrate des Wassers (1/s · Eintauch-Tiefe), gesättigt.
    pub water_drag: f64,
}

impl Default for StepperCfg {
    fn default() -> Self {
        Self {
            radius: 0.3,
            height: 1.8,
            gravity: 9.81,
            jump_speed: 5.0,
            move_speed: 4.0,
            accel: 12.0,
            air_accel: 2.0,
            max_gradient: 1.2,
            max_step: 0.45,
            buoyancy: 1.05,
            swim_speed: 2.5,
            water_drag: 3.0,
        }
    }
}

impl StepperCfg {
    /// Prüft alle Kennzahlen; Panic mit Hausmeldungen bei Unsinn.
    pub fn validate(&self) {
        for (name, wert) in [
            ("radius", self.radius),
            ("height", self.height),
            ("gravity", self.gravity),
            ("jump_speed", self.jump_speed),
            ("move_speed", self.move_speed),
            ("accel", self.accel),
            ("air_accel", self.air_accel),
            ("max_gradient", self.max_gradient),
            ("max_step", self.max_step),
            ("buoyancy", self.buoyancy),
            ("swim_speed", self.swim_speed),
            ("water_drag", self.water_drag),
        ] {
            assert!(
                wert.is_finite() && wert >= 0.0,
                "Stepper-Kennzahl {name} muss endlich und nicht negativ sein"
            );
        }
        assert!(
            self.radius > 0.0 && self.height >= 2.0 * self.radius,
            "Die Kapsel muss mindestens so hoch wie ihr doppelter Radius sein"
        );
    }
}

/// Was ein Schritt über die Lage meldet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepperReport {
    /// Figur steht auf festem Grund.
    pub grounded: bool,
    /// Der Schritt ist gegen eine zu hohe Stufe oder Wand gelaufen.
    pub blocked: bool,
    /// Eintauch-Tiefe ins Wasser (0 = trocken, 1 = ganz unter der Fläche).
    /// Gemessen an der Stelle vor dem Schritt.
    pub submerged: f64,
}

/// Die kinematische Figur: Lage (Fußpunkt), Tempo und Grundkontakt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stepper {
    /// Fußpunkt der Kapsel.
    pub pos: (f64, f64, f64),
    /// Tempo in m/s.
    pub vel: (f64, f64, f64),
    /// Steht die Figur auf festem Grund?
    pub grounded: bool,
    pub cfg: StepperCfg,
}

impl Stepper {
    /// Figur bei `pos` (Fußpunkt) auf dem Boden der Höhe `ground(x, z)`
    /// ansetzen. Der Start wird sofort eingerastet.
    pub fn new(pos: (f64, f64, f64), cfg: StepperCfg, ground: impl Fn(f64, f64) -> f64) -> Self {
        cfg.validate();
        let h = ground(pos.0, pos.2);
        assert!(h.is_finite(), "Das Relief muss endliche Höhen liefern");
        Self {
            pos: (pos.0, h, pos.2),
            vel: (0.0, 0.0, 0.0),
            grounded: true,
            cfg,
        }
    }

    /// Ein fester Schritt. `wish` sind die horizontalen Wünsche als
    /// Anteile in −1..=1, `wish_up` der senkrechte Schwimmwunsch
    /// (ebenfalls −1..=1, nur im Wasser wirksam), `jump` bittet um den
    /// Absprung. `ground` ist das Relief, `water` die Wasserfläche
    /// (`None` = trockenes Land).
    pub fn step<G, W>(
        &mut self,
        dt: f64,
        wish: (f64, f64),
        wish_up: f64,
        jump: bool,
        ground: G,
        water: Option<W>,
    ) -> StepperReport
    where
        G: Fn(f64, f64) -> f64,
        W: Fn(f64, f64) -> f64,
    {
        assert!(
            dt.is_finite() && dt > 0.0,
            "Die Schrittdauer muss positiv und endlich sein"
        );
        let wish = (
            klemm(wish.0, -1.0, 1.0),
            klemm(wish.1, -1.0, 1.0),
            klemm(wish_up, -1.0, 1.0),
        );
        let cfg = self.cfg;

        // 1 — Sprung nur vom festen Grund.
        if jump && self.grounded {
            self.vel.1 = cfg.jump_speed;
            self.grounded = false;
        }

        // 2 — Wasserlage an der aktuellen Stelle (die Fläche wird nur
        // gelesen, nie beschrieben).
        let mut submerged = 0.0;
        if let Some(water) = &water {
            let s = water(self.pos.0, self.pos.2);
            assert!(s.is_finite(), "Die Wasserfläche muss endlich sein");
            submerged = klemm((s - self.pos.1) / cfg.height, 0.0, 1.0);
        }

        // 3 — Horizontalantrieb: am Zieltempo des Mediums gesättigt nach.
        let (ziel_x, ziel_z, rate) = if submerged > 0.0 {
            (
                wish.0 * cfg.swim_speed,
                wish.1 * cfg.swim_speed,
                cfg.water_drag * submerged,
            )
        } else if self.grounded {
            (wish.0 * cfg.move_speed, wish.1 * cfg.move_speed, cfg.accel)
        } else {
            (
                wish.0 * cfg.move_speed,
                wish.1 * cfg.move_speed,
                cfg.air_accel,
            )
        };
        self.vel.0 = mitreiessen(self.vel.0, ziel_x, rate, dt);
        self.vel.2 = mitreiessen(self.vel.2, ziel_z, rate, dt);

        // 4 — Schwerkraft; im Wasser zusätzlich Auftrieb und senkrechtes
        // Schwimmen (die Fläche selbst ist keine Wand).
        if !self.grounded || submerged > 0.0 {
            self.vel.1 -= cfg.gravity * dt;
        }
        if submerged > 0.0 {
            self.vel.1 += cfg.buoyancy * cfg.gravity * submerged * dt;
            let schwimm_ziel = wish.2 * cfg.swim_speed;
            self.vel.1 = mitreiessen(self.vel.1, schwimm_ziel, cfg.water_drag * submerged, dt);
        }

        // 5 — Horizontales Schritt: eine zu hohe Kante blockiert in jedem
        // Zustand (auch im Flug — Springen führt nicht durch Wände). Der
        // Rest des Tempos gleitet an der Flächen Tangentialebene entlang.
        let was_grounded = self.grounded;
        let mut blocked = false;
        let mut nx = self.pos.0 + self.vel.0 * dt;
        let mut nz = self.pos.2 + self.vel.2 * dt;
        if ground(nx, nz) - self.pos.1 > cfg.max_step {
            let (gx, gz) = gradient(&ground, nx, nz, cfg.radius);
            let dot = self.vel.0 * gx + self.vel.2 * gz;
            let nenn = 1.0 + gx * gx + gz * gz;
            self.vel.0 -= gx * dot / nenn;
            self.vel.2 -= gz * dot / nenn;
            nx = self.pos.0 + self.vel.0 * dt;
            nz = self.pos.2 + self.vel.2 * dt;
            blocked = true;
            if ground(nx, nz) - self.pos.1 > cfg.max_step {
                nx = self.pos.0;
                nz = self.pos.2;
            }
        }
        self.pos.0 = nx;
        self.pos.2 = nz;

        // 6 — Vertikales Schritt mit Boden- und Kanten-Einrasten. Der
        // Auftrieb hebt den Körper auch vom Grund ab, darum zählt er als
        // freies Stück, sobald Wasser im Spiel ist.
        if !self.grounded || submerged > 0.0 {
            self.pos.1 += self.vel.1 * dt;
        }
        let hohe = ground(self.pos.0, self.pos.2);
        if self.pos.1 <= hohe {
            self.pos.1 = hohe;
            if self.vel.1 < 0.0 {
                self.vel.1 = 0.0;
            }
            self.grounded = true;
        } else if was_grounded
            && self.pos.1 - hohe <= cfg.max_step
            && self.vel.1 <= 0.0
            && submerged == 0.0
        {
            // Über eine Kante gegangen: einrasten statt kurz fliegen.
            self.pos.1 = hohe;
            self.vel.1 = 0.0;
            self.grounded = true;
        } else {
            self.grounded = false;
        }

        // 7 — Hang-Rutsche: wird der Grund zu steil, verlässt die Figur
        // ihn und gleitet die Gefällinie hinunter. Die Neigung misst die
        // flachere Seite, damit eine Wandkante nicht als Hang zählt.
        if self.grounded && submerged == 0.0 {
            let (gx, gz) = neigung(&ground, self.pos.0, self.pos.2, cfg.radius);
            let s2 = gx * gx + gz * gz;
            if s2 > cfg.max_gradient * cfg.max_gradient {
                let s = s2.sqrt();
                let rutsch = cfg.gravity * s / (1.0 + s2) * dt;
                self.vel.0 -= gx / s * rutsch;
                self.vel.2 -= gz / s * rutsch;
                self.grounded = false;
            }
        }

        StepperReport {
            grounded: self.grounded,
            blocked,
            submerged,
        }
    }
}

fn klemm(w: f64, lo: f64, hi: f64) -> f64 {
    if w < lo {
        lo
    } else if w > hi {
        hi
    } else {
        w
    }
}

/// Saturierter Mitreißer: schiebt `wert` um den Bruchteil
/// `min(rate · dt, 1)` Richtung `ziel` — dieselbe Regel wie die
/// Wasser-Kopplung der M14-Kästen, nie über das Ziel hinausschießend.
fn mitreiessen(wert: f64, ziel: f64, rate: f64, dt: f64) -> f64 {
    let anteil = klemm(rate * dt, 0.0, 1.0);
    wert + (ziel - wert) * anteil
}

/// Zentraler Differenzen-Gradient des Reliefs; der Abstand reitet auf dem
/// Kapselradius, damit die Kante einer Stufe nicht als Senke zählt.
fn gradient(ground: impl Fn(f64, f64) -> f64, x: f64, z: f64, radius: f64) -> (f64, f64) {
    let d = if radius * 0.5 > 0.05 {
        radius * 0.5
    } else {
        0.05
    };
    let gx = (ground(x + d, z) - ground(x - d, z)) / (2.0 * d);
    let gz = (ground(x, z + d) - ground(x, z - d)) / (2.0 * d);
    (gx, gz)
}

/// Die flachere einseitige Neigung je Achse — die echte Hänge beiderseits
/// gleich messen, während eine Wandkante (steil nach oben, flach nach
/// unten) nicht als Hang durchgeht, an dem man abrutschen könnte.
fn neigung(ground: impl Fn(f64, f64) -> f64, x: f64, z: f64, radius: f64) -> (f64, f64) {
    let d = if radius * 0.5 > 0.05 {
        radius * 0.5
    } else {
        0.05
    };
    let g0 = ground(x, z);
    let flacher = |vor: f64, zuruck: f64| {
        if vor.abs() < zuruck.abs() {
            vor
        } else {
            zuruck
        }
    };
    let gx = flacher((ground(x + d, z) - g0) / d, (g0 - ground(x - d, z)) / d);
    let gz = flacher((ground(x, z + d) - g0) / d, (g0 - ground(x, z - d)) / d);
    (gx, gz)
}
