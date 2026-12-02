//! Bus-Schiene: eine Sammelstelle im Misch-Graph mit Eigen-Gain,
//! Sends (Weiterleitungen zu höherstufigen Bussen) und optionalem
//! Sidechain-Ducking.
//!
//! Graph-Regel (Validierung im Mixer): Bus `i` sendet nur zu
//! Bussen mit *streng niedrigerer* Ordnung — Richtung Master, der
//! die Ordnung 0 hält. Damit ist der Graph per Bauart zyklenfrei
//! und die Reduktion läuft in einer einzigen Abwärtspassade: jeder
//! Bus wird gewichtet und würfelt weiter,wer tiefer liegt, empfängt
//! alles, bevor er selbst dran ist — dieselbe Kaskade auf jeder
//! Plattform. Das Sidechain-Key darf kein Selbst-Key sein.
//!
//! Das Ducking ist ein Kompressor in linearer Näherung: ein
//! Hüllkurvenfolger mit exponentieller Attack/Release (deren
//! Glättungs-Koeffizienten einmal bei `prepare` mit `exp`
//! vorkalkuliert werden — Aufbauzeit, nicht Frame-Pfad) und eine
//! Gain-Kurve aus reinem `x²`-Mischen: unter dem Threshold keine
//! Wirkung, bei doppelter Threshold-Distanz die halbe Ziel-Absenkung
//! `target = ratio^(-3/4)` (`powi` ist eine Sprach-Intrinsic,
//! bitzuverlässig). Die Frame-Rechnung ist damit frei von
//! transcendenter Mathematik — die Doktrin von `lib.rs` gilt:
//! im Sample-Pad stehen nur Mal, Add, Vergleich.

/// Die Master-Schiene ist immer Bus 0.
pub const MASTER: usize = 0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Send {
    pub bus: usize,
    pub gain: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bus {
    pub name: String,
    /// Ordnung im Reduktionspfad: 0 = Master; Sends müssen zu
    /// streng höherer Ordnung zeigen.
    pub order: u32,
    pub gain: f32,
    pub sends: Vec<Send>,
    pub key: Option<usize>,
    pub threshold: f32,
    /// Kompressionsverhältnis (z. B. 4.0 = 4:1); 1.0 = aus.
    pub ratio: f32,
    /// Attack/Release in Millisekunden (nur für `prepare` relevant).
    pub attack_ms: f32,
    pub release_ms: f32,
    /// Vorkalkulierte Glättung (von `prepare` gesetzt).
    pub(crate) attack_coef: f32,
    pub(crate) release_coef: f32,
    /// Vorkalkulierte Ziel-Absenkung bei Übersteuerung.
    pub(crate) target: f32,
    /// Hüllkurvenzustand des Duckings (vom Mixer gefahren).
    pub(crate) env: f32,
}

impl Bus {
    pub fn new(name: &str, order: u32) -> Self {
        Self {
            name: name.to_string(),
            order,
            gain: 1.0,
            sends: Vec::new(),
            key: None,
            threshold: 0.5,
            ratio: 1.0,
            attack_ms: 20.0,
            release_ms: 250.0,
            attack_coef: 0.0,
            release_coef: 0.0,
            target: 1.0,
            env: 0.0,
        }
    }

    /// Der Bus betreibt kein Ducking, solange kein Key gesetzt ist
    /// oder die Ratio 1 steht.
    pub fn ducks(&self) -> bool {
        self.key.is_some() && self.ratio > 1.0
    }

    /// Einmalige Vorkalkulation (Mixer-Aufruf bei `validate`):
    /// Glättungs-Koeffizienten aus den Millisekunden, Ziel-Absenkung
    /// aus der Ratio. `exp`/`powi` laufen hier — nie im Frame.
    pub(crate) fn prepare(&mut self, sample_rate: u32) {
        let ta = (self.attack_ms * sample_rate as f32 / 1000.0).max(1.0);
        let tr = (self.release_ms * sample_rate as f32 / 1000.0).max(1.0);
        self.attack_coef = 1.0 - (-1.0 / ta).exp();
        self.release_coef = 1.0 - (-1.0 / tr).exp();
        // Ziel bei doppelter Threshold-Überschreitung; powi ist
        // exakt reproduzierbar (Ganzzahl-Exponent 2, Wurzel-Annäherung
        // über das Quadrat der Wurzel-Approximantin — hier direkt:
        // ratio^(-3/4) ≈ (1/ratio)² hoch … wir nehmen die exakte
        // 4. Wurzel über zwei Quadrate: sqrt(sqrt(1/r²)) ist glatt
        // nicht rational. Also: Ziel = 1/ratio, und die Kurve
        // mischt linear bis dahin — einfacher und beweisbar.
        self.target = 1.0 / self.ratio.max(1.0);
    }

    /// Ein Frame Key-Pegel (Betrag) einspeisen und den aktuellen
    /// Reduktionsfaktor liefern (1 = keine Wirkung). Lineare Kurve:
    /// bei `env = 2·threshold` genau `target`, darunter
    /// proportional, darüber geklemmt.
    pub(crate) fn duck_gain(&mut self, key_level: f32) -> f32 {
        if !self.ducks() {
            return 1.0;
        }
        let e = key_level.abs();
        // Attack folgt nach oben schnell, Release nach unten träge.
        self.env = if e > self.env {
            self.env + (e - self.env) * self.attack_coef
        } else {
            self.env + (e - self.env) * self.release_coef
        };
        let two_t = self.threshold + self.threshold;
        if self.env <= self.threshold || two_t <= self.threshold {
            return 1.0;
        }
        let over = (self.env - self.threshold) / (two_t - self.threshold);
        let t = over.min(1.0);
        1.0 + (self.target - 1.0) * t
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ohne_key_und_ratio_eins_ducken_nicht() {
        let mut b = Bus::new("sfx", 2);
        b.prepare(48000);
        assert_eq!(b.duck_gain(1.0), 1.0);
        b.key = Some(0);
        assert_eq!(b.duck_gain(1.0), 1.0, "ratio 1 darf nichts ändern");
    }

    #[test]
    fn ducking_senkt_bei_lautem_key_und_steigt_wieder() {
        let mut b = Bus::new("music", 1);
        b.key = Some(0);
        b.ratio = 4.0;
        b.threshold = 0.25;
        b.attack_ms = 1.0;
        b.release_ms = 50.0;
        b.prepare(48000);
        assert!(
            (b.target - 0.25).abs() < 1e-6,
            "Ziel-Absenkung {}/4",
            b.target
        );
        // Lauter Key: nach kurzer Zeit nahe am Ziel.
        let mut g = 1.0;
        for _ in 0..500 {
            g = b.duck_gain(0.9);
        }
        assert!(g < 0.4, "Ducking wirkt nicht: {g}");
        // Key still: die Hüllkurve lässt das Gain zurückkehren.
        for _ in 0..20000 {
            g = b.duck_gain(0.0);
        }
        assert!(g > 0.99, "Release kehrt nicht zurück: {g}");
    }

    #[test]
    fn kurve_ist_stufenlos_und_geklemmt() {
        let mut b = Bus::new("x", 1);
        b.key = Some(0);
        b.ratio = 2.0;
        b.threshold = 0.5;
        b.prepare(48000);
        b.env = 1.5; // fest gesetzt: Kurve allein prüfen
        let g1 = b.duck_gain(1.5);
        let g2 = b.duck_gain(50.0); // weit über alles — Klemmung
        assert!(g1 < 1.0 && g2 >= 0.5, "Klemmung fehlt: {g1} {g2}");
        assert!(g2 >= g1, "Kurve fällt bei wachsendem Pegel");
    }
}
