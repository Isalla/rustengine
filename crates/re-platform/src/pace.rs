//! Pausen-Naht und Zeitlupe (M21-4) — für Spielende, am gelieferten `dt`.
//!
//! Der Takt kommt vom Treiber durch `PlatformEvent::Tick { dt, .. }` und
//! wird hier nur **umgebogen**: Die Welt bekommt einen skalierten
//! [`PaceTick::game_dt`] (0 im Standbild, kleiner in der Zeitlupe), Menüs
//! und Effekte bekommen den rohen [`PaceTick::wall_dt`] und laufen weiter,
//! während die Welt friert. Der schritt-feste Kern der Simulation bleibt
//! unberührt — er summt weiterhin feste Schritte aus `game_dt` auf, die
//! Naht ändert nur, wie viel Weltzeit pro Wandertakt nachfließt.
//!
//! Wie bei den Spielständen gilt die Doktrin: **die Engine sieht niemals
//! die Uhr.** Rohe `dt` wird eingegossen, alles hier ist reine Arithmetik —
//! dieselbe Rufolge ergibt auf jeder Maschine dieselbe Zahlenfolge.

/// Obergrenze für den Zeitfaktor (8× schnell ist genug Turbo für alles).
pub const MAX_SCALE: f32 = 8.0;

/// Was ein Takt aus der Naht holt: Welt-Zeit für die Simulation, Wand-Zeit
/// für Menüs, und der aktuelle Faktor (für HUD-Einblendungen wie „0,25×").
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaceTick {
    /// Verstrichene Weltzeit — `0` im Standbild (oder gedehnt in Zeitlupe).
    pub game_dt: f32,
    /// Verstrichene Wandzeit — läuft immer, damit das Menü atmet.
    pub wall_dt: f32,
    /// Aktueller Zeitfaktor (während einer Rampe zwischen alt und neu).
    pub scale: f32,
}

/// Die Naht zwischen Treiber-Takt und Spielwelt.
#[derive(Debug, Clone)]
pub struct Pace {
    paused: bool,
    scale: f32,
    target: f32,
    ramp: f32,
    treppen: u32,
    welt_alt: f64,
}

impl Default for Pace {
    fn default() -> Self {
        Self::new()
    }
}

impl Pace {
    /// Laufend, 1×, ohne Rampe.
    pub fn new() -> Self {
        Self {
            paused: false,
            scale: 1.0,
            target: 1.0,
            ramp: 0.0,
            treppen: 0,
            welt_alt: 0.0,
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Standbild an/aus. Der Menü-Faden läuft weiter, nur `game_dt` friert.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Für die Pause-Taste.
    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }

    /// Aktueller Faktor (während einer Rampe: der Zwischenwert).
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Ziel-Faktor setzen (auf `0..=MAX_SCALE` geklemmt). Bei eingestellter
    /// Rampe gleitet der Faktor hin, sonst springt er sofort — die
    /// filmische Zeitlupe ist ein sanftes `set_scale(0.25)` mit Rampe.
    pub fn set_scale(&mut self, target: f32) {
        self.target = target.clamp(0.0, MAX_SCALE);
    }

    /// Faktor ohne Rampe setzen — der harte Schnitt für Anker-Momente.
    pub fn set_scale_now(&mut self, scale: f32) {
        self.scale = scale.clamp(0.0, MAX_SCALE);
        self.target = self.scale;
    }

    /// Zeit in Sekunden, die eine volle Faktor-Einheit zum Gleiten braucht
    /// (`0` = sofort, die Einstellung der Stunde). 0.5 heißt: von 1× auf
    /// 0,25× in 0,375 s.
    pub fn set_ramp(&mut self, secs_per_unit: f32) {
        self.ramp = secs_per_unit.max(0.0);
    }

    /// Einzeltritt: der nächste Takt lässt die Welt einen Takt weit laufen,
    /// als wäre nicht pausiert — der Frame-Schritt fürs Pausen-Menü.
    pub fn step(&mut self) {
        self.treppen += 1;
    }

    /// Verstrichene Weltzeit seit Nahtbeginn (der Spielstand-Stempel wartet
    /// draußen — hier fließt nur, was die Naht selbst durchließ).
    pub fn game_elapsed(&self) -> f64 {
        self.welt_alt
    }

    /// Verstrichene Weltzeit auf Null setzen (neues Spiel im selben Prozess).
    pub fn reset_game_elapsed(&mut self) {
        self.welt_alt = 0.0;
    }

    /// Ein Wandertakt hinein, ein Welttakt heraus. Rampe gleitet an der
    /// Wandzeit, Standbild frisst die Weltzeit (außer der Einzeltritt).
    pub fn tick(&mut self, wall_dt: f32) -> PaceTick {
        let wall = wall_dt.max(0.0);
        if self.ramp > 0.0 {
            let schritt = wall / self.ramp;
            let drein = (self.target - self.scale).clamp(-schritt, schritt);
            self.scale += drein;
        } else {
            self.scale = self.target;
        }
        let mut game = wall * self.scale;
        if self.paused {
            if self.treppen > 0 {
                self.treppen -= 1;
            } else {
                game = 0.0;
            }
        }
        self.welt_alt += game as f64;
        PaceTick {
            game_dt: game,
            wall_dt: wall,
            scale: self.scale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laufende_naht_laesst_alles_durch() {
        let mut p = Pace::new();
        let t = p.tick(1.0 / 60.0);
        assert_eq!(t.game_dt, t.wall_dt);
        assert_eq!(t.scale, 1.0);
        assert!(!p.is_paused());
        let zweiter = p.tick(0.5);
        assert_eq!(zweiter.game_dt, 0.5);
        assert!((p.game_elapsed() - (1.0f64 / 60.0 + 0.5)).abs() < 1e-9);
    }

    #[test]
    fn bildstill_frisst_die_welt_nicht_die_menues() {
        let mut p = Pace::new();
        p.set_paused(true);
        let t = p.tick(0.25);
        assert_eq!(t.game_dt, 0.0, "Welt steht");
        assert_eq!(t.wall_dt, 0.25, "Menue atmet weiter");
        assert!(p.game_elapsed() == 0.0, "und wachst nicht");
        p.toggle_pause();
        assert_eq!(p.tick(0.25).game_dt, 0.25, "weiter geht alles");
    }

    #[test]
    fn zeitlupe_dehnt_und_turbo_rafft() {
        let mut p = Pace::new();
        p.set_scale_now(0.25);
        assert_eq!(p.tick(1.0).game_dt, 0.25);
        p.set_scale_now(4.0);
        assert_eq!(p.tick(1.0).game_dt, 4.0);
        // Klemmen nach beiden Seiten — kaputte Menues koennen nichts richten.
        p.set_scale_now(-2.0);
        assert_eq!(p.tick(1.0).scale, 0.0);
        p.set_scale_now(999.0);
        assert_eq!(p.tick(1.0).scale, MAX_SCALE);
    }

    #[test]
    fn rampe_gleitet_gleichmaessig_zur_zeitlupe() {
        let mut p = Pace::new();
        p.set_ramp(1.0); // eine Faktor-Einheit pro Sekunde
        p.set_scale(0.0); // von 1x Richtung Standbild
        let reihe: Vec<f32> = (0..4).map(|_| p.tick(0.25).scale).collect();
        assert_eq!(
            reihe,
            vec![0.75, 0.5, 0.25, 0.0],
            "lineares Gleiten an der Wandzeit"
        );
        assert_eq!(p.tick(0.25).game_dt, 0.0, "unten angekommen bleibt Ruhe");
    }

    #[test]
    fn einzeltritt_stoesst_einen_takt_an() {
        let mut p = Pace::new();
        p.set_paused(true);
        p.step();
        assert_eq!(p.tick(0.1).game_dt, 0.1, "ein Takt darf durch");
        assert_eq!(p.tick(0.1).game_dt, 0.0, "und dann wieder Standbild");
        p.step();
        p.step();
        assert_eq!(p.tick(0.1).game_dt, 0.1);
        assert_eq!(p.tick(0.1).game_dt, 0.1, "getretene Treppen zaehlen");
        assert_eq!(p.tick(0.1).game_dt, 0.0);
    }

    #[test]
    fn doppelte_naehte_naehen_gleich() {
        // Determinismus-Doktrin: gleiche Ruffolge, gleiche Zahlen — hier
        // gegen einen Zwilling bewiesen, der dieselbe Szene durchläuft.
        let szene = |p: &mut Pace| {
            let mut spuren = Vec::new();
            for dt in [1.0 / 60.0; 40] {
                if dt == 1.0 / 60.0 && spuren.len() == 10 {
                    p.toggle_pause();
                    p.set_scale(0.25);
                    p.set_ramp(0.5);
                } else if spuren.len() == 20 {
                    p.toggle_pause();
                    p.step();
                }
                spuren.push(p.tick(dt).game_dt);
            }
            spuren
        };
        let a = szene(&mut Pace::new());
        let b = szene(&mut Pace::new());
        assert_eq!(a, b);
        assert_eq!(
            Pace::new().game_elapsed().to_bits(),
            0.0f64.to_bits(),
            "frische Nahten starten bei null"
        );
    }

    #[test]
    fn negative_und_lose_takte_verletzen_nichts() {
        let mut p = Pace::new();
        assert_eq!(p.tick(-5.0).wall_dt, 0.0, "Zeitreisen einrueckeln");
        assert_eq!(p.tick(-5.0).game_dt, 0.0);
        assert_eq!(p.game_elapsed(), 0.0);
        p.reset_game_elapsed();
        assert_eq!(p.game_elapsed(), 0.0);
    }
}
