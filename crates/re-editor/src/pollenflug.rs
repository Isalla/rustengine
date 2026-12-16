//! M17 Kiste 3 — Kopplung Wetter: Pollen sitzt am Grund, Sturm und
//! Spieler scheuchen sie auf.
//!
//! Die Blumenfeld-Tür der Kopplung (nach [`crate::duenst`] am Wasser und
//! [`crate::felsfeuchte`] am Regen): ein [`Pollenflug`]-Schwarm sitzt
//! punktförmig auf der Wiese und kennt zwei Zustände. **Sitzend** rührt
//! sich kein Korn — bis an seiner Stelle der Wind des M17-Felds über
//! die Abhebe-Schwelle steigt *oder* der Spieler als wandernder Kreis
//! ihm zu nahe kommt (**Aufscheuchen**). **Fliegend** folgt das Korn
//! dem Feld mit einstellbarem Folgeanteil (leichte Pusteblumen-Samen
//! fast reibungsfrei), bis die Schwebezeit abgelaufen ist oder eine
//! Feststoffwand den Flug fängt; dann sitzt es neu — am neuen Ort,
//! für immer, bis der nächste Schub kommt.
//!
//! Headless und deterministisch wie die Kerne: feste Reihenfolge Korn
//! für Korn, ein benannter Splitmix-Brunnen für die Streuung, nur
//! `+ - * /` und `sqrt`. Einmal aufgescheucht, verlässt das Korn die
//! Wiese ohne Wiederbesatz (echte Wiese, keine Attrappe) — der Zähler
//! [`Pollenflug::aufgescheucht`] meldet, wie oft es insgesamt passierte.
//! Tore in `tests/pollenflug.rs`: Stille hält bitfest, Sturm hebt und
//! trägt exakt, der Spieler scheucht auf und fort, Zwillinge bleiben
//! bitgleich.

use re_fields::Flow;

/// Bauvorschrift der Wiese.
#[derive(Clone, Copy, Debug)]
pub struct PollenCfg {
    /// Anzahl Körner, mindestens 1.
    pub count: usize,
    /// Wiese in Weltmetern (XZ), x0 < x1, z0 < z1.
    pub x0: f32,
    pub x1: f32,
    pub z0: f32,
    pub z1: f32,
    /// Abhebe-Schwelle (m/s): darüber hebt Wind an der Kornstelle ab.
    pub abheben: f32,
    /// Schwebezeit in Sekunden ab dem Aufschwung (größer 0).
    pub schwebe: f32,
    /// Folgeanteil 0..=1: wie treu das Korn dem Feldwind folgt.
    pub folge: f32,
    /// Radius des Spielers in Metern (größer 0): Nähe scheucht auf.
    pub radius: f32,
    /// Brunnenstartwert für die Streuung.
    pub seed: u64,
}

/// Splitmix-Endstufe (die Hauskonstanten, bitwise wie in `wetter`) —
/// derselbe Same, derselbe Wurf.
fn misch(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Gleichverteilte Streuung aus dem Zähler: die oberen 24 Bits machen
/// das f32 in [0, 1) — kein libm, keine Plattform-Lune.
fn streu(zustand: &mut u64) -> f32 {
    *zustand = zustand.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let gem = misch(*zustand);
    ((gem >> 40) as u32 as f32) * (1.0 / (1u32 << 24) as f32)
}

/// Ein Schwarm Pollen und Pusteblumen-Samen: Punkte plus Luftzeit je
/// Korn, Zeilenmajor-Punkte wie im Tracer-Rohling.
#[derive(Clone, Debug)]
pub struct Pollenflug {
    abheben: f32,
    schwebe: f32,
    folge: f32,
    radius: f32,
    pts: Vec<[f32; 2]>,
    /// Verbleibende Schwebezeit je Korn; 0.0 = sitzt (und bleibt es
    /// bitgenau, solange nichts hebt).
    luft: Vec<f32>,
    /// Wie oft insgesamt ein Korn aufschwang (Diagnose).
    aufgescheucht: u64,
}

impl Pollenflug {
    /// Wiese anlegen: alle Körner gleichverteilt sitzend gestreut,
    /// Feststoff am Platz wird abgewiesen und neu gewürfelt.
    pub fn neu<F: Flow>(cfg: &PollenCfg, grund: &F) -> Self {
        assert!(cfg.count >= 1, "eine Wiese braucht Körner");
        assert!(cfg.x1 > cfg.x0 && cfg.z1 > cfg.z0, "Wiese verkehrt");
        assert!(
            cfg.schwebe > 0.0 && cfg.radius > 0.0,
            "schwebe und radius > 0"
        );
        assert!(
            (0.0..=1.0).contains(&cfg.folge),
            "folge muss in 0..=1 liegen"
        );
        let mut brunnen = cfg.seed | 1;
        let mut pts = Vec::with_capacity(cfg.count);
        for _ in 0..cfg.count {
            loop {
                let x = cfg.x0 + (cfg.x1 - cfg.x0) * streu(&mut brunnen);
                let z = cfg.z0 + (cfg.z1 - cfg.z0) * streu(&mut brunnen);
                if !grund.solid(x, z) {
                    pts.push([x, z]);
                    break;
                }
            }
        }
        Pollenflug {
            abheben: cfg.abheben,
            schwebe: cfg.schwebe,
            folge: cfg.folge,
            radius: cfg.radius,
            luft: vec![0.0; pts.len()],
            pts,
            aufgescheucht: 0,
        }
    }

    /// Ein Takt: sitzende Körner gegen Wind und Spielernähe prüfen,
    /// fliegende dem Feld folgen lassen (der Folgeanteil mindert den
    /// Wind, ehe er trägt), Schwebezeit abziehen, Landung an Feststoff
    /// und am Ende der Schwebezeit. `spieler` ist die wandernde
    /// Kreismitte in Weltmetern, None: kein Spieler.
    pub fn tick<F: Flow>(&mut self, wind: &F, dt: f32, spieler: Option<[f32; 2]>) {
        debug_assert!(dt > 0.0, "Taktdauer muss positiv sein");
        let folge = self.folge;
        let r2 = self.radius * self.radius;
        for i in 0..self.pts.len() {
            let p = self.pts[i];
            if self.luft[i] > 0.0 {
                // Fliegen: dem Feld folgen, Zeit abzahlen.
                let v = wind.flow(p[0], p[1]);
                let np = [p[0] + v[0] * folge * dt, p[1] + v[1] * folge * dt];
                let rest = self.luft[i] - dt;
                if wind.solid(np[0], np[1]) {
                    self.luft[i] = 0.0; // Wand gefangen — sitzt am letzten freien Platz
                } else if rest <= 0.0 {
                    self.pts[i] = np;
                    self.luft[i] = 0.0; // exakt 0.0 — die Sitzuhr steht bitgenau
                } else {
                    self.pts[i] = np;
                    self.luft[i] = rest;
                }
            } else {
                // Sitzen: heben Wind oder Spieler das Korn?
                let v = wind.flow(p[0], p[1]);
                let schub = (v[0] * v[0] + v[1] * v[1]).sqrt() > self.abheben;
                let naehe = match spieler {
                    Some([sx, sz]) => {
                        let dx = p[0] - sx;
                        let dz = p[1] - sz;
                        dx * dx + dz * dz < r2
                    }
                    None => false,
                };
                if schub || naehe {
                    self.luft[i] = self.schwebe;
                    self.aufgescheucht += 1;
                }
            }
        }
    }

    pub fn punkte(&self) -> &[[f32; 2]] {
        &self.pts
    }

    pub fn luft(&self) -> &[f32] {
        &self.luft
    }

    /// Körner in der Luft (Sitzen = Luftzeit exakt 0.0).
    pub fn schwebend(&self) -> usize {
        self.luft.iter().filter(|t| **t > 0.0).count()
    }

    pub fn aufgescheucht(&self) -> u64 {
        self.aufgescheucht
    }

    /// Vollspur des Schwarms: Punkte plus Luftzeiten, Little-Endian —
    /// der Stoff der Zwillingsläufe.
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pts.len() * 16);
        for i in 0..self.pts.len() {
            out.extend_from_slice(&self.pts[i][0].to_le_bytes());
            out.extend_from_slice(&self.pts[i][1].to_le_bytes());
            out.extend_from_slice(&self.luft[i].to_le_bytes());
        }
        out
    }
}
