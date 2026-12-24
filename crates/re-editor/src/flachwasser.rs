//! M14 Kiste 5b — Flachwasser-Löser und Brandung.
//!
//! Ein linearer Flachwasser-Löser (lange Wellen) auf einem MAC-artigen
//! Gitter mit Sprungverfahren: die Auslenkung `eta` sitzt in den
//! Zellzentren, die Geschwindigkeiten `u`/`v` auf den Facen — der
//! Impuls- und der Stetigkeitsschritt wechseln sich ab, ein Paar ist
//! ein Zeitschritt. Das Bett ist eine gleichmaessige Spülrinne:
//! Zeile 0 ist das flache Ufer, Zeile `kanten-1` die offene See, die
//! Tiefe waechst linear bis `anlauf` Meter Kuestenabstand. Land
//! (Tiefe 0) blockiert Flaesse voellig — Wellen laufen flach auf und
//! die Kuestenlinie bleibt, wo das Bett sie hat.
//!
//! Bewusste, dokumentierte Vereinfachungen dieser Kiste:
//! * linearisiert (keine Advektion) — nichtlineare Terms sind M25-
//!   Vorsatz;
//! * das Branden ist ein Lese-Kriterium (Wassertiefe unter
//!   `BRECH_INDEX` mal Kammhoehe), kein Rueckkopplungs-Strudel;
//! * das Becken ist an allen Raendern Mauer — Wellen werden innen
//!   erzeugt; offene See-Raender kommen mit dem Gelaende-Anschluss
//!   (M25), nicht durch nachtraegliche Goldlaeufer.
//!
//! Determinismus wie im ganzen Haus: reines f64, feste
//! Schleifenreihenfolge, nur `+ - * / sqrt`; die Quellpuls-Herrichtung
//! ist ein Polynomialbuckel (kein `exp`). Zwei Laeufe mit gleichen
//! Parametern sind bitgleich — das ist das Tor unten.

use re_agent::capability::ToolSpec;
use re_plugin::Seam;
use serde_json::{json, Value};

use crate::meer::stempel;
use crate::pcg::hex16;

/// Fallbeschleunigung (Hauswert).
pub const G: f64 = 9.81;
/// CFL-Zahl des Sprungverfahrens.
pub const CFL_ZAHL: f64 = 0.5;
/// Brech-Index (flache Brandung): nasse Tiefe unter diesem Vielfachen
/// der lokalen Kammhoehe (= 2·|eta|) => Schaum. Grobe Feldgroesse für
/// Sandstraende.
pub const BRECH_INDEX: f64 = 0.78;
/// Schaum-Erinnerung pro Schritt: Zerfall auf diesen Faktor (monoton,
/// kein Nachschwingen).
pub const SCHAUM_ZERFALL: f64 = 0.95;
/// Schritt-Kappe pro Backvorgang (64·64-Blatt, 4096 Schritte sind
/// Schluss — die JSON-Laufzeit bleibt ehrlich).
pub const SCHRITTE_MAX: u64 = 4096;
/// Dichte eines Steinbrockens (Hauswert, kg/m³ — Granit).
pub const STEIN_DICHTE: f64 = 2500.0;
/// Tempo-Gewinn beim Eintauchen: pro m/s waechst die gehobene Menge um
/// diesen Anteil — lineare Naeherung, Hauswert, kein Messwert.
pub const TEMPO_GEWINN: f64 = 0.05;
/// Unterhalb dieser Muldentiefe (Meter) antwortet die Oberflaeche
/// nicht mehr — was der Loeser nicht mehr heben kann, ist keine Welle,
/// sondern Rundung. Ehrliche Absage statt stiller Null.
pub const MULDE_MIN: f64 = 1e-4;

/// Der Karten-Zustand: Ruhtiefe (0 = Land, statisch), Auslenkung eta
/// um die stille Wasserlinie, Facen-Geschwindigkeiten u (n+1 Facen je
/// Zeile) und v (n+1 Facen je Spalte), Schaum 0..=1 und die Bilanz
/// des Brandungslaufs.
#[derive(Clone, Debug)]
pub struct FlachKarte {
    pub kanten: usize,
    pub masche: f64,
    pub zeit: f64,
    pub schritte: u64,
    pub dt: f64,
    pub tiefe: Vec<f64>,
    pub eta: Vec<f64>,
    pub u: Vec<f64>,
    pub v: Vec<f64>,
    pub schaum: Vec<f64>,
    /// Laufprotokoll: welche Zelle je gebrochen ist (zaehlt einmal).
    recall: Vec<bool>,
    pub brandung: BrandungBilanz,
}

/// Was ein Lauf an Brandung zeigte: Zellzahl (je erreicht), groester
/// Schaumwert ueber die Zeit und der erste Brecher mit seinen Massen.
#[derive(Clone, Debug, Default)]
pub struct BrandungBilanz {
    pub zellen: u64,
    pub schaum_max: f64,
    pub erste_zeit: Option<f64>,
    pub erste_tiefe: f64,
    pub erster_kamm: f64,
}

fn zweierpotenz_ok(kanten: usize) -> bool {
    (8..=64).contains(&kanten) && kanten & kanten.saturating_sub(1) == 0
}

impl FlachKarte {
    /// Das Schaumfeld als Wertblatt (M17-B3): der Materialgraph zapft
    /// es mit `schaum` — die CPU im `Taster`, die GPU ueber
    /// `bind_schaum`, bitgleich. `anker` ist die Weltlage der
    /// Karten-Ecke unten links; die Texelzentren ruecken auf die
    /// Zellmitten (halbe Masche). f64→f32 exakt gerundet.
    pub fn schaum_blatt(&self, anker: [f64; 2]) -> crate::material::Wertblatt {
        crate::material::Wertblatt {
            origin: [
                (anker[0] + self.masche * 0.5) as f32,
                (anker[1] + self.masche * 0.5) as f32,
            ],
            step: self.masche as f32,
            seite: self.kanten as u32,
            werte: self.schaum.iter().map(|v| *v as f32).collect(),
        }
    }

    /// Bettherrichtung: Spülrinne mit linearer Tiefenrampe.
    /// Wächter: Kantenlaenge Zweierpotenz 8..=64, Masche 1..=50 m,
    /// Seetiefe 0.2..=200 m, Anlaufstrecke endlich >= 0 (0 = ganze
    /// Gitterbreite).
    pub fn setze(kanten: usize, masche: f64, tiefe_see: f64, anlauf: f64) -> Result<Self, String> {
        if !zweierpotenz_ok(kanten) {
            return Err("Flachwasser: Kantenlaenge muss Zweierpotenz 8..=64 sein".into());
        }
        if !(masche.is_finite() && (1.0..=50.0).contains(&masche)) {
            return Err("Flachwasser: Masche muss zwischen 1 und 50 Metern liegen".into());
        }
        if !(tiefe_see.is_finite() && (0.2..=200.0).contains(&tiefe_see)) {
            return Err("Flachwasser: Seetiefe muss zwischen 0.2 und 200 Metern liegen".into());
        }
        if !(anlauf.is_finite() && (0.0..=100_000.0).contains(&anlauf)) {
            return Err(
                "Flachwasser: Uferanlauf nicht endlich oder ausserhalb 0..=100000 m".into(),
            );
        }
        let n = kanten;
        let anlauf_m = if anlauf <= 0.0 {
            (n - 1) as f64 * masche
        } else {
            anlauf
        };
        // Zeile z traegt das Gefaelle: d = z*masche ist der
        // Kuestenabstand, bei d >= anlauf_m steht volle Seetiefe.
        let mut tiefe = Vec::with_capacity(n * n);
        for z in 0..n {
            let d = z as f64 * masche;
            let anteil = if d >= anlauf_m { 1.0 } else { d / anlauf_m };
            let t = tiefe_see * anteil;
            for _x in 0..n {
                tiefe.push(t);
            }
        }
        let karte = Self {
            kanten: n,
            masche,
            zeit: 0.0,
            schritte: 0,
            dt: 0.0,
            tiefe,
            eta: vec![0.0; n * n],
            u: vec![0.0; (n + 1) * n],
            v: vec![0.0; (n + 1) * n],
            schaum: vec![0.0; n * n],
            recall: vec![false; n * n],
            brandung: BrandungBilanz::default(),
        };
        // Zeitschritt aus der CFL-Grenze des Betts (die tiefste Zeile
        // bestimmt). sqrt ist erlaubt — es ist Haustrechenart.
        let h_max = karte.tiefe.iter().cloned().fold(0.0_f64, f64::max);
        let dt = CFL_ZAHL * masche / (G * h_max).sqrt();
        let mut karte = karte;
        karte.dt = dt;
        Ok(karte)
    }

    /// Die CFL-Grenze des Betts — der Zeitschritt, den der Loeser
    /// selbst waehlt und nie ueberschreitet.
    pub fn cfl_grenze(&self) -> f64 {
        self.dt
    }

    /// Ein Quell-Puls (Polynomialbuckel, Radius 1.5 Maschen):
    /// `eta += amp * (1 - r²/2.25)²` auf nassen Zellen. Kein
    /// Transzendentes, endliche Trägerbreite, Land bleibt trocken.
    /// Wächter: Zelle im Blatt, Amplitude endlich 0..=1 m.
    pub fn quelle(&mut self, qx: usize, qz: usize, amp: f64) -> Result<(), String> {
        if qx >= self.kanten || qz >= self.kanten {
            return Err("Flachwasser: Quelle ausserhalb des Blatts".into());
        }
        if !(amp.is_finite() && (0.0..=1.0).contains(&amp)) {
            return Err("Flachwasser: Quell-Amplitude muss zwischen 0 und 1 Meter liegen".into());
        }
        let n = self.kanten;
        for z in 0..n {
            for x in 0..n {
                let i = z * n + x;
                if self.tiefe[i] <= 0.0 {
                    continue;
                }
                let dx = x as f64 - qx as f64;
                let dz = z as f64 - qz as f64;
                let r2 = dx * dx + dz * dz;
                if r2 < 2.25 {
                    let f = 1.0 - r2 / 2.25;
                    self.eta[i] += amp * f * f;
                }
            }
        }
        Ok(())
    }

    /// Ein Stein plumpst ins Blatt: was er verdraengt, fehlt der
    /// Oberflaeche als Mulde, und der Loeser fuehrt diese Mulde in
    /// rollende Wellen ueber. `masse` in Kilogramm, `tempo` in
    /// Metern pro Sekunde beim Eintauchen. Die verdraengte Menge ist
    /// `masse / STEIN_DICHTE`, die Muldentiefe diese Menge pro
    /// Zellflaeche mit linearem Tempo-Gewinn, der Fussabdruck
    /// waechst mit der Wurzel der Menge pro Flaeche — rationale
    /// Arithmetik dazu `sqrt` als Haustrechenart. Land bleibt
    /// trocken, Muell sagt ab, Schwaechlinge unter `MULDE_MIN`
    /// Metern Mulde sagen ebenfalls ab, und die Mulde durchstoessen
    /// weder das Bett noch die Meter-Kappe der Quelle. Meldet die
    /// deponierte Muldentiefe.
    pub fn schlag(&mut self, sx: usize, sz: usize, masse: f64, tempo: f64) -> Result<f64, String> {
        if sx >= self.kanten || sz >= self.kanten {
            return Err("Flachwasser: Schlag ausserhalb des Blatts".into());
        }
        if !masse.is_finite() || masse <= 0.0 {
            return Err("Flachwasser: 'masse' braucht positive endliche Kilogramm".into());
        }
        if !tempo.is_finite() || tempo < 0.0 {
            return Err("Flachwasser: 'tempo' braucht endliche Meter pro Sekunde".into());
        }
        let i = sz * self.kanten + sx;
        if self.tiefe[i] <= 0.0 {
            return Err("Flachwasser: der Schlag trifft Land — kein Wasser, keine Welle".into());
        }
        let menge = masse / STEIN_DICHTE;
        let zelle = self.masche * self.masche;
        let hub = menge * (1.0 + tempo * TEMPO_GEWINN) / zelle;
        let mulde = hub.min(0.9 * self.tiefe[i]).min(1.0);
        if !(mulde.is_finite() && mulde >= MULDE_MIN) {
            return Err("Flachwasser: der Schlag hebt zu wenig Wasser fuer eine Welle".into());
        }
        let schritt = (menge / zelle).sqrt().clamp(1.0, 4.0);
        let r2 = schritt * schritt;
        let n = self.kanten;
        let x0 = sx.saturating_sub(schritt as usize + 1);
        let x1 = (sx + schritt as usize + 1).min(n - 1);
        let z0 = sz.saturating_sub(schritt as usize + 1);
        let z1 = (sz + schritt as usize + 1).min(n - 1);
        for z in z0..=z1 {
            for x in x0..=x1 {
                let j = z * n + x;
                if self.tiefe[j] <= 0.0 {
                    continue;
                }
                let dx = x as f64 - sx as f64;
                let dz = z as f64 - sz as f64;
                let d2 = dx * dx + dz * dz;
                if d2 < r2 {
                    let f = 1.0 - d2 / r2;
                    self.eta[j] -= mulde * f * f;
                }
            }
        }
        Ok(mulde)
    }

    /// Die Quell-Tür (M27 Kiste 4): `menge` Kubikmeter Wasser, still
    /// in eine nasse Zelle gegossen — kein Puls, keine Geschwindigkeit,
    /// keine Form; nur der Stand steigt um die Menge pro Zellflaeche,
    /// unter der einen Meter-Kappe wie bei Quelle und Schlag. Land,
    /// Muell und Ueberlauf weisen die Tür ab und lassen das Blatt
    /// unangetastet. Meldet den neuen Stand.
    pub fn giessen(&mut self, gx: usize, gz: usize, menge: f64) -> Result<f64, String> {
        if gx >= self.kanten || gz >= self.kanten {
            return Err("Flachwasser: Giessen ausserhalb des Blatts".into());
        }
        if !menge.is_finite() || menge <= 0.0 {
            return Err("Flachwasser: Giessen braucht endliche Kubikmeter > 0".into());
        }
        let i = gz * self.kanten + gx;
        if self.tiefe[i] <= 0.0 {
            return Err("Flachwasser: die Quelle trifft Land — kein Wasser, kein Guss".into());
        }
        let hub = menge / (self.masche * self.masche);
        if self.eta[i] + hub > 1.0 {
            return Err("Flachwasser: der Guss uebersteigt die Meter-Kappe".into());
        }
        self.eta[i] += hub;
        Ok(self.eta[i])
    }

    /// Die Senken-Tür (M27 Kiste 4): `menge` Kubikmeter Wasser, still
    /// aus einer nassen Zelle abgepumpt — der Stand sinkt um die Menge
    /// pro Zellflaeche, und er darf das Bett nie durchstossen: die
    /// Grenze liegt bei 0.9 mal Ruhtiefe unter der Wasserlinie, wie im
    /// Schlag. Land, Muell und Uebersaugen weisen die Tür ab und lassen
    /// das Blatt unangetastet. Meldet den neuen Stand.
    pub fn zapfen(&mut self, zx: usize, zz: usize, menge: f64) -> Result<f64, String> {
        if zx >= self.kanten || zz >= self.kanten {
            return Err("Flachwasser: Zapfen ausserhalb des Blatts".into());
        }
        if !menge.is_finite() || menge <= 0.0 {
            return Err("Flachwasser: Zapfen braucht endliche Kubikmeter > 0".into());
        }
        let i = zz * self.kanten + zx;
        if self.tiefe[i] <= 0.0 {
            return Err("Flachwasser: die Senke trifft Land — kein Wasser, kein Zapfen".into());
        }
        let hub = menge / (self.masche * self.masche);
        if self.eta[i] - hub < -(0.9 * self.tiefe[i]) {
            return Err("Flachwasser: die Senke wuerde das Bett durchstossen".into());
        }
        self.eta[i] -= hub;
        Ok(self.eta[i])
    }

    /// Ein Zeitschritt: Impuls aus dem eta-Gefaelle, Stetigkeit aus
    /// den Facen-Fluessen, dann Brandung lesen und Schaum zerfallen
    /// lassen. Land blockiert als Mauer; nach jedem Schritt wird die
    /// Endlichkeit gepueft — eine divergierende Loesung meldet sich
    /// mit der Schrittnummer, nie still.
    pub fn schritt(&mut self) -> Result<(), String> {
        let n = self.kanten;
        let dt = self.dt;
        let nagel = -(G * dt / self.masche);
        // 1) Impuls: Facen zwischen zwei nassen Zellen bekommen das
        //    eta-Gefaelle; Land auf einer Seite ist Mauer (u = 0).
        for z in 0..n {
            for i in 1..n {
                let l = self.tiefe[z * n + i - 1];
                let r = self.tiefe[z * n + i];
                let f = z * (n + 1) + i;
                if l > 0.0 && r > 0.0 {
                    self.u[f] += nagel * (self.eta[z * n + i] - self.eta[z * n + i - 1]);
                } else {
                    self.u[f] = 0.0;
                }
            }
            self.u[z * (n + 1)] = 0.0;
            self.u[z * (n + 1) + n] = 0.0;
        }
        for x in 0..n {
            for j in 1..n {
                let o = self.tiefe[(j - 1) * n + x];
                let s = self.tiefe[j * n + x];
                let f = x * (n + 1) + j;
                if o > 0.0 && s > 0.0 {
                    self.v[f] += nagel * (self.eta[j * n + x] - self.eta[(j - 1) * n + x]);
                } else {
                    self.v[f] = 0.0;
                }
            }
            self.v[x * (n + 1)] = 0.0;
            self.v[x * (n + 1) + n] = 0.0;
        }
        // 2) Stetigkeit: eta aendert sich um die Flussdifferenz; die
        //    Facentiefe ist der Mittelwert der Nachbarn (Land kann in
        //    eine offene Facentiefe halbe Tiefe mischen, doch an
        //    Land-Facen steht schon u = 0 — der Fluss ist null).
        for z in 0..n {
            for x in 0..n {
                let i = z * n + x;
                let hl = if x > 0 {
                    0.5 * (self.tiefe[i] + self.tiefe[i - 1])
                } else {
                    self.tiefe[i]
                };
                let hr = if x + 1 < n {
                    0.5 * (self.tiefe[i] + self.tiefe[i + 1])
                } else {
                    self.tiefe[i]
                };
                let ho = if z > 0 {
                    0.5 * (self.tiefe[i] + self.tiefe[i - n])
                } else {
                    self.tiefe[i]
                };
                let hu = if z + 1 < n {
                    0.5 * (self.tiefe[i] + self.tiefe[i + n])
                } else {
                    self.tiefe[i]
                };
                let fx_l = self.u[z * (n + 1) + x] * hl;
                let fx_r = self.u[z * (n + 1) + x + 1] * hr;
                let fz_o = self.v[x * (n + 1) + z] * ho;
                let fz_u = self.v[x * (n + 1) + z + 1] * hu;
                self.eta[i] -= (dt / self.masche) * ((fx_r - fx_l) + (fz_u - fz_o));
            }
        }
        // 3) Brandung lesen (Lese-Kriterium, keine Rueckwirkung) und
        //    Schaum zerfallen lassen.
        let n2 = n * n;
        let jetzt = self.zeit + dt;
        for i in 0..n2 {
            let t = self.tiefe[i];
            let kamm = 2.0 * self.eta[i].abs();
            let bricht = t > 0.0 && kamm > 0.0 && t < BRECH_INDEX * kamm;
            if bricht {
                self.schaum[i] = 1.0;
                if self.brandung.schaum_max < 1.0 {
                    self.brandung.schaum_max = 1.0;
                }
                if self.brandung.erste_zeit.is_none() {
                    self.brandung.erste_zeit = Some(jetzt);
                    self.brandung.erste_tiefe = t;
                    self.brandung.erster_kamm = kamm;
                }
                // Jede Zelle zaehlt einmal (Bitvektor als Recall).
                if !self.recall[i] {
                    self.recall[i] = true;
                    self.brandung.zellen += 1;
                }
            } else {
                self.schaum[i] *= SCHAUM_ZERFALL;
                if self.schaum[i] > self.brandung.schaum_max {
                    self.brandung.schaum_max = self.schaum[i];
                }
            }
        }
        // 4) Endlichkeit — sonst warnt die Divergenz nicht mehr.
        if self.eta.iter().any(|w| !w.is_finite()) || self.u.iter().any(|w| !w.is_finite()) {
            return Err(format!(
                "Flachwasser: Loesung divergierte in Schritt {}",
                self.schritte + 1
            ));
        }
        self.zeit = jetzt;
        self.schritte += 1;
        Ok(())
    }

    /// Nasse Zellen (Datentuer-Frage): `tiefe + eta > 0.01`.
    pub fn nass_zellen(&self) -> u64 {
        self.tiefe
            .iter()
            .zip(self.eta.iter())
            .filter(|(t, e)| **t + **e > 0.01)
            .count() as u64
    }

    /// Zellen mit mindestens halber Schaumhaube.
    pub fn schaum_zellen(&self) -> u64 {
        self.schaum.iter().filter(|s| **s >= 0.5).count() as u64
    }

    pub fn eta_min(&self) -> f64 {
        self.eta.iter().cloned().fold(f64::INFINITY, f64::min)
    }

    pub fn eta_max(&self) -> f64 {
        self.eta.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
    }
}

/// Kompletter Backvorgang: Bett, optionaler Quell-Puls, feste
/// Schrittfolge. `dt_wunsch` ueber der CFL-Grenze wird abgesagt (mit
/// der Grenze im Text), nicht übergangen.
pub fn simulation(
    kanten: usize,
    masche: f64,
    tiefe_see: f64,
    anlauf: f64,
    schritte: u64,
    quelle: Option<(usize, usize, f64)>,
    dt_wunsch: Option<f64>,
) -> Result<FlachKarte, String> {
    if schritte > SCHRITTE_MAX {
        return Err(format!(
            "Flachwasser: {} Schritte uebersteigen die Kappe von {SCHRITTE_MAX}",
            schritte
        ));
    }
    let mut karte = FlachKarte::setze(kanten, masche, tiefe_see, anlauf)?;
    if let Some(dt) = dt_wunsch {
        if !(dt.is_finite() && dt > 0.0) {
            return Err("Flachwasser: dt-Wunsch nicht endlich oder <= 0".into());
        }
        if dt > karte.cfl_grenze() {
            return Err(format!(
                "Flachwasser: CFL-Weigerung — gewuenschter Zeitschritt {} uebersteigt die Grenze {}",
                dt,
                karte.cfl_grenze()
            ));
        }
    }
    if let Some((x, z, amp)) = quelle {
        karte.quelle(x, z, amp)?;
    }
    for _ in 0..schritte {
        karte.schritt()?;
    }
    Ok(karte)
}

// ────────────────────────────── Türen ──────────────────────────────

/// Liest eine optionale Zahl mit Vorgabe.
pub(crate) fn zahl(args: &Value, name: &str, default: f64) -> Result<f64, String> {
    match args.get(name) {
        None => Ok(default),
        Some(v) => v
            .as_f64()
            .ok_or_else(|| format!("Parameter '{name}' keine Zahl")),
    }
}

/// Liest eine Ganzzahl-Parameter (JSON-Zahl, wert == ganzzahlig).
pub(crate) fn ganzzahl(args: &Value, name: &str, default: i64) -> Result<i64, String> {
    match args.get(name) {
        None => Ok(default),
        Some(v) => {
            let f = v
                .as_f64()
                .ok_or_else(|| format!("Parameter '{name}' keine Zahl"))?;
            if !f.is_finite() || f != f.floor() {
                return Err(format!("Parameter '{name}' keine Ganzzahl"));
            }
            Ok(f as i64)
        }
    }
}

/// Parameterpaar Bett + Lauf, wie es alle drei Tueren brauchen.
struct KartenParameter {
    kanten: usize,
    masche: f64,
    tiefe_see: f64,
    anlauf: f64,
}

fn bett_aus(args: &Value) -> Result<KartenParameter, String> {
    let kanten_i = ganzzahl(args, "kanten", 32)?;
    if !(8..=64).contains(&kanten_i) || !zweierpotenz_ok(kanten_i as usize) {
        return Err("Parameter 'kanten' muss Zweierpotenz 8..=64 sein".into());
    }
    let masche = zahl(args, "masche", 2.0)?;
    let tiefe_see = zahl(args, "tiefe_see", 8.0)?;
    let anlauf = zahl(args, "anlauf", 0.0)?;
    Ok(KartenParameter {
        kanten: kanten_i as usize,
        masche,
        tiefe_see,
        anlauf,
    })
}

fn quelle_aus(args: &Value, n: usize) -> Result<Option<(usize, usize, f64)>, String> {
    let amp = zahl(args, "amp", 0.0)?;
    if !(amp.is_finite() && (0.0..=1.0).contains(&amp)) {
        return Err("Parameter 'amp' muss zwischen 0 und 1 Meter liegen".into());
    }
    if amp == 0.0 {
        return Ok(None);
    }
    let qx = ganzzahl(args, "quell_x", (n / 2) as i64)?;
    let qz = ganzzahl(args, "quell_z", ((3 * n) / 4) as i64)?;
    if qx < 0 || qz < 0 || qx as usize >= n || qz as usize >= n {
        return Err(format!("Flachwasser: Quelle ausserhalb des {n}x{n}-Blatts"));
    }
    Ok(Some((qx as usize, qz as usize, amp)))
}

/// Haengt die drei Flachwasser-Tueren an die Naht (Meer-Plug-in,
/// Seam `meer`) — reine Funktionen, kein eigener Zustand: jede Tuer
/// backt Bett und Lauf aus ihren Parametern und verwirft sie wieder.
pub fn register_flachwasser_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "meer.flachwasser",
            "Der Flachwasser-Loeser (Kiste 5b): Spülrinne als Bett ('kanten' Zweierpotenz 8..=64 Vorgabe 32, 'masche' Meter 1..=50 Vorgabe 2, 'tiefe_see' Meter 0.2..=200 Vorgabe 8, 'anlauf' Meter bis volle Tiefe, 0 = ganze Breite), optional ein Quell-Puls ('amp' Meter 0..=1, 'quell_x'/'quell_z' Gitterzellen — Vorgabe Mitte See-Streifen) und 'schritte' (0..=4096 Vorgabe 100); der Zeitschritt folgt der CFL-Grenze, ein 'dt_wunsch' darueber wird mit der Grenze im Text abgesagt. Meldet zeit, dt, eta-Grenzen, nasse und schumbedeckte Zellen, Brandungszellen und Stempel ueber eta und Schaum — zweimal gleiche Parameter, zweimal bitgleiche Stempel",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "masche": { "typ": "number" },
                "tiefe_see": { "typ": "number" },
                "anlauf": { "typ": "number" },
                "amp": { "typ": "number" },
                "quell_x": { "typ": "number" },
                "quell_z": { "typ": "number" },
                "schritte": { "typ": "number" },
                "dt_wunsch": { "typ": "number" }
            } }),
        ),
        |args| {
            let p = bett_aus(&args)?;
            let schritte = ganzzahl(&args, "schritte", 100)?;
            if schritte < 0 || schritte as u64 > SCHRITTE_MAX {
                return Err(format!(
                    "Parameter 'schritte' muss zwischen 0 und {SCHRITTE_MAX} liegen"
                ));
            }
            let quelle = quelle_aus(&args, p.kanten)?;
            let dt_wunsch = match args.get("dt_wunsch") {
                None => None,
                Some(v) => Some(
                    v.as_f64()
                        .ok_or("Parameter 'dt_wunsch' keine Zahl")?,
                ),
            };
            let karte = simulation(
                p.kanten,
                p.masche,
                p.tiefe_see,
                p.anlauf,
                schritte as u64,
                quelle,
                dt_wunsch,
            )?;
            Ok(json!({
                "kanten": p.kanten,
                "masche": p.masche,
                "tiefe_see": p.tiefe_see,
                "anlauf": p.anlauf,
                "schritte": karte.schritte,
                "zeit": karte.zeit,
                "dt": karte.dt,
                "eta_min": karte.eta_min(),
                "eta_max": karte.eta_max(),
                "nass_zellen": karte.nass_zellen(),
                "schaum_zellen": karte.schaum_zellen(),
                "brandung_zellen": karte.brandung.zellen,
                "eta_stempel": hex16(stempel(&karte.eta)),
                "schaum_stempel": hex16(stempel(&karte.schaum)),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.kueste",
            "Die Kuestenlinie des Spuelrinnen-Betts im Ruhezustand (Kiste 5b): 'kanten'/'masche'/'tiefe_see'/'anlauf' wie bei `meer.flachwasser`; meldet nasse und trockene Zellen, die Kuestenreihe (kleinste nasse Zeile — Zeile 0 ist Land, Zeile kanten-1 offene See) und Stempel ueber dem Ruhtiefen-Feld — die Kuestenmaske als Datentuer, aus der Bild keine folgt (ehrlich: das Strand-Bild traegt M25)",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "masche": { "typ": "number" },
                "tiefe_see": { "typ": "number" },
                "anlauf": { "typ": "number" }
            } }),
        ),
        |args| {
            let p = bett_aus(&args)?;
            let karte = FlachKarte::setze(p.kanten, p.masche, p.tiefe_see, p.anlauf)?;
            let n = p.kanten;
            let nass = karte
                .tiefe
                .iter()
                .filter(|t| **t > 0.0)
                .count() as u64;
            let kuesten_z = (0..n)
                .find(|z| karte.tiefe[z * n] > 0.0)
                .map(|z| z as u64);
            Ok(json!({
                "kanten": n,
                "masche": p.masche,
                "tiefe_see": p.tiefe_see,
                "anlauf": p.anlauf,
                "nass_zellen": nass,
                "land_zellen": (n * n) as u64 - nass,
                "kuesten_z": kuesten_z,
                "tiefe_stempel": hex16(stempel(&karte.tiefe)),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.brandung",
            "Das Brandungs-Szenario (Kiste 5b): Spuelrinne plus Quell-Puls wie bei `meer.flachwasser` ('kanten'/'masche'/'tiefe_see'/'anlauf'/'amp'/'quell_x'/'quell_z'/'schritte'), gemeldet wird die Bilanz des Lesekriteriums — Zellen, die je brachen (Tiefe < 0.78·Kammhoehe), groester Schaum, und der erste Brecher mit Zeit, Wassertiefe und Kammhoehe (die zwei letzten erfuellen nachweislich die Brech-Bedingung); dazu der Schaumstempel — die Daten-Tuer, die M8-Gischt und Naesse spaeter abholen",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "masche": { "typ": "number" },
                "tiefe_see": { "typ": "number" },
                "anlauf": { "typ": "number" },
                "amp": { "typ": "number" },
                "quell_x": { "typ": "number" },
                "quell_z": { "typ": "number" },
                "schritte": { "typ": "number" }
            } }),
        ),
        |args| {
            let p = bett_aus(&args)?;
            let schritte = ganzzahl(&args, "schritte", 100)?;
            if schritte < 0 || schritte as u64 > SCHRITTE_MAX {
                return Err(format!(
                    "Parameter 'schritte' muss zwischen 0 und {SCHRITTE_MAX} liegen"
                ));
            }
            let quelle = quelle_aus(&args, p.kanten)?;
            let karte = simulation(p.kanten, p.masche, p.tiefe_see, p.anlauf, schritte as u64, quelle, None)?;
            Ok(json!({
                "kanten": p.kanten,
                "masche": p.masche,
                "tiefe_see": p.tiefe_see,
                "anlauf": p.anlauf,
                "schritte": karte.schritte,
                "zeit": karte.zeit,
                "brandung_zellen": karte.brandung.zellen,
                "schaum_max": karte.brandung.schaum_max,
                "erste_brecher_zeit": karte.brandung.erste_zeit,
                "erste_brecher_tiefe": karte.brandung.erste_tiefe,
                "erste_brecher_kamm": karte.brandung.erster_kamm,
                "schaum_stempel": hex16(stempel(&karte.schaum)),
            }))
        },
    );
}

// ────────────────────────────── Tests ──────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn gold_para() -> (usize, f64, f64, f64, u64, (usize, usize, f64)) {
        // Feste Beweissaeglung: 32 Kanten, Masche 2 m, See 8 m,
        // sanfter Strandlauf 400 m — die Welle brandet ehrlich an den
        // flachen Uferreihen, Quelle in der See-Haelfte.
        (32, 2.0, 8.0, 400.0, 400, (16, 24, 1.0))
    }

    #[test]
    fn ruhe_erhaelt_sich() {
        let mut karte = FlachKarte::setze(32, 2.0, 8.0, 40.0).unwrap();
        for _ in 0..200 {
            karte.schritt().unwrap();
        }
        // Ohne Quelle bleibt alles exakt null — auch nach 200 Schritten.
        assert_eq!(karte.eta, vec![0.0; 32 * 32].as_slice());
        assert_eq!(karte.u, vec![0.0; 33 * 32].as_slice());
        assert_eq!(karte.v, vec![0.0; 33 * 32].as_slice());
        assert_eq!(karte.schaum, vec![0.0; 32 * 32].as_slice());
        assert_eq!(karte.schritte, 200);
        assert!(karte.zeit > 0.0);
    }

    #[test]
    fn quelle_ebbt_und_wandert() {
        let (kanten, masche, tiefe_see, anlauf, schritte, (qx, qz, amp)) = gold_para();
        let start = {
            let mut k = FlachKarte::setze(kanten, masche, tiefe_see, anlauf).unwrap();
            k.quelle(qx, qz, amp).unwrap();
            k.eta[qz * kanten + qx]
        };
        let karte = simulation(
            kanten,
            masche,
            tiefe_see,
            anlauf,
            schritte,
            Some((qx, qz, amp)),
            None,
        )
        .unwrap();
        // Die Quelle ebbt: am Ursprung ist die Auslenkung deutlich
        // unter dem Startwert.
        assert!(
            karte.eta[qz * kanten + qx].abs() < start,
            "Puls muss an der Quelle ebben: start {start}, jetzt {}",
            karte.eta[qz * kanten + qx]
        );
        // Kausalitaet (CFL von der anderen Seite): die Ecke (0,0) ist
        // rund 29 Maschen entfernt; in der flachen Spuelrinne laeuft
        // die Front gut eine halbe Masche je Schritt — nach 40
        // Schritten muss die Ecke noch exakt ruhen.
        let mut kurzwurf = FlachKarte::setze(kanten, masche, tiefe_see, anlauf).unwrap();
        kurzwurf.quelle(qx, qz, amp).unwrap();
        for _ in 0..40 {
            kurzwurf.schritt().unwrap();
        }
        assert_eq!(
            kurzwurf.eta[0], 0.0,
            "Ecke (0,0) darf vor der Front nicht wackeln"
        );
        // Und 6 Maschen landeinwaerts (Zeile 18) muss der Puls
        // angekomen sein: dort steht Wasser, das laeuft.
        assert!(kurzwurf.eta[18 * kanten + qx].abs() > 0.0);
    }

    #[test]
    fn cfl_weigert_sich() {
        let (kanten, masche, tiefe_see, anlauf, _, quelle) = gold_para();
        let grenze = FlachKarte::setze(kanten, masche, tiefe_see, anlauf)
            .unwrap()
            .cfl_grenze();
        let err = simulation(
            kanten,
            masche,
            tiefe_see,
            anlauf,
            10,
            Some(quelle),
            Some(grenze * 2.0),
        )
        .unwrap_err();
        assert!(
            err.contains("CFL"),
            "Absagetext nennt die CFL-Weigerung: {err}"
        );
        assert!(
            err.contains(&format!("{grenze}")),
            "die Grenze steht im Text: {err}"
        );
        // Darunter wird durchgewinkt.
        assert!(simulation(
            kanten,
            masche,
            tiefe_see,
            anlauf,
            10,
            Some(quelle),
            Some(grenze * 0.5)
        )
        .is_ok());
    }

    #[test]
    fn schritte_kappe_und_hueter() {
        assert!(simulation(32, 2.0, 8.0, 40.0, SCHRITTE_MAX + 1, None, None).is_err());
        assert!(FlachKarte::setze(20, 2.0, 8.0, 40.0).is_err()); // keine Zweierpotenz
        assert!(FlachKarte::setze(4, 2.0, 8.0, 40.0).is_err()); // unter 8
        assert!(FlachKarte::setze(128, 2.0, 8.0, 40.0).is_err()); // ueber 64
        assert!(FlachKarte::setze(32, 0.5, 8.0, 40.0).is_err()); // Masche
        assert!(FlachKarte::setze(32, 2.0, 0.05, 40.0).is_err()); // Tiefe
        assert!(FlachKarte::setze(32, 2.0, 8.0, -1.0).is_err()); // Anlauf
        let mut k = FlachKarte::setze(32, 2.0, 8.0, 40.0).unwrap();
        assert!(k.quelle(32, 0, 0.5).is_err()); // ausserhalb
        assert!(k.quelle(0, 0, 1.5).is_err()); // Amplitude
        assert!(k.quelle(0, 0, f64::NAN).is_err());
    }

    #[test]
    fn brandung_kriterium_haelt_was_es_meldet() {
        // Dieselbe Saeglung wie der Goldlauf: die Welle muss an den
        // flachen Uferreihen brechen, und der gemeldete erste Brecher
        // muss die Brech-Bedingung nachweislich erfuellen.
        let (kanten, masche, tiefe_see, anlauf, schritte, quelle) = gold_para();
        let karte = simulation(
            kanten,
            masche,
            tiefe_see,
            anlauf,
            schritte,
            Some(quelle),
            None,
        )
        .unwrap();
        assert!(
            karte.brandung.zellen > 0,
            "am sanften Strandlauf muss es branden"
        );
        assert_eq!(karte.brandung.schaum_max, 1.0);
        let zeit = karte.brandung.erste_zeit.unwrap();
        let tiefe = karte.brandung.erste_tiefe;
        let kamm = karte.brandung.erster_kamm;
        assert!(tiefe > 0.0, "der erste Brecher steht im Wasser");
        assert!(
            tiefe < BRECH_INDEX * kamm,
            "Brech-Bedingung muss am gemeldeten Brecher gelten: {tiefe} < {} * {kamm}",
            BRECH_INDEX
        );
        assert!(zeit > 0.0 && zeit <= karte.zeit + 1e-9);
    }

    #[test]
    fn zweimal_gleich_ist_bitgleich() {
        let (kanten, masche, tiefe_see, anlauf, schritte, quelle) = gold_para();
        let a = simulation(
            kanten,
            masche,
            tiefe_see,
            anlauf,
            schritte,
            Some(quelle),
            None,
        )
        .unwrap();
        let b = simulation(
            kanten,
            masche,
            tiefe_see,
            anlauf,
            schritte,
            Some(quelle),
            None,
        )
        .unwrap();
        assert_eq!(a.eta, b.eta);
        assert_eq!(a.schaum, b.schaum);
        assert_eq!(stempel(&a.eta), stempel(&b.eta));
        assert_eq!(stempel(&a.schaum), stempel(&b.schaum));
    }

    #[test]
    fn goldstempel_kiste_5b_haelt() {
        let (kanten, masche, tiefe_see, anlauf, schritte, quelle) = gold_para();
        let karte = simulation(
            kanten,
            masche,
            tiefe_see,
            anlauf,
            schritte,
            Some(quelle),
            None,
        )
        .unwrap();
        assert_eq!(hex16(stempel(&karte.eta)), GOLD_STEMPEL_ETA);
        assert_eq!(hex16(stempel(&karte.schaum)), GOLD_STEMPEL_SCHAUM);
        assert_eq!(karte.brandung.zellen, GOLD_BRANDUNG_ZELLEN);
        assert_eq!(karte.schaum_zellen(), GOLD_SCHAUM_ZELLEN);
    }

    // Nach dem ersten echten Lauf gemessen (2026-12-12, Messlauf
    // probe_5b): wer diese Zahlen aendert, aendert den Beweislauf.
    const GOLD_STEMPEL_ETA: &str = "a1b2ebd6211cbf9a";
    const GOLD_STEMPEL_SCHAUM: &str = "870bed7a2cb30840";
    const GOLD_BRANDUNG_ZELLEN: u64 = 48;
    const GOLD_SCHAUM_ZELLEN: u64 = 4;

    #[test]
    fn kueste_ruht_wo_das_bett_es_traegt() {
        let karte = FlachKarte::setze(32, 2.0, 8.0, 40.0).unwrap();
        // Anlauf 40 m = 20 Maschen: Zeilen 0..=19 sind Rampenland
        // (Zeile 0 exakt trocken, Zeilen 1..19 nass mit Rampentiefe),
        // ab Zeile 20 steht volle Seetiefe.
        assert_eq!(karte.tiefe[0], 0.0);
        assert!(karte.tiefe[20 * 32] >= karte.tiefe[19 * 32]);
        assert_eq!(karte.tiefe[31 * 32], 8.0);
        let nass = karte.tiefe.iter().filter(|t| **t > 0.0).count();
        assert_eq!(nass, 32 * 31, "nur die Uferzeile bleibt an Land");
    }

    #[test]
    fn tueren_melden_wie_der_kern() {
        let ctx = welt("k5b");
        let stamm = json!({ "kanten": 32, "masche": 2.0, "tiefe_see": 8.0, "anlauf": 40.0 });
        // Kueste: Ruhe-Bett, Tuer == Kern.
        let kueste = ctx.call("meer.kueste", stamm.clone()).unwrap();
        let kern = FlachKarte::setze(32, 2.0, 8.0, 40.0).unwrap();
        assert_eq!(kueste["nass_zellen"].as_u64().unwrap(), 32 * 31);
        assert_eq!(
            kueste["tiefe_stempel"].as_str().unwrap(),
            hex16(stempel(&kern.tiefe))
        );
        // Flachwasser: 40 Schritte mit Quelle, Tuer == Kern.
        let mut fw = stamm.clone();
        fw["schritte"] = json!(40);
        fw["amp"] = json!(0.5);
        let lauf = ctx.call("meer.flachwasser", fw.clone()).unwrap();
        let kern2 = simulation(32, 2.0, 8.0, 40.0, 40, Some((16, 24, 0.5)), None).unwrap();
        assert_eq!(
            lauf["eta_stempel"].as_str().unwrap(),
            hex16(stempel(&kern2.eta))
        );
        assert_eq!(lauf["dt"].as_f64().unwrap(), kern2.dt);
        assert_eq!(lauf["schritte"].as_u64().unwrap(), 40);
        // CFL-Weigerung durch die Tuer: dt_wunsch ueber der Grenze.
        let mut bose = fw.clone();
        bose["dt_wunsch"] = json!(kern2.dt * 2.0);
        assert!(ctx.call("meer.flachwasser", bose).is_err());
        // Kappen und Hueter.
        let mut ueber = fw.clone();
        ueber["schritte"] = json!(5000);
        assert!(ctx.call("meer.flachwasser", ueber).is_err());
        let mut kaputt = stamm.clone();
        kaputt["kanten"] = json!(20);
        assert!(ctx.call("meer.kueste", kaputt).is_err());
        let mut amp = stamm.clone();
        amp["amp"] = json!(1.5);
        assert!(ctx.call("meer.flachwasser", amp).is_err());
        // Brandung: Bilanz durch die Tuer, Brech-Bedingung erfuellt —
        // dieselbe Saeglung wie der Goldlauf.
        let (kanten, masche, tiefe_see, anlauf, schritte, (qx, qz, amp)) = gold_para();
        let brand = ctx
            .call(
                "meer.brandung",
                json!({ "kanten": kanten, "masche": masche, "tiefe_see": tiefe_see, "anlauf": anlauf, "amp": amp, "quell_x": qx, "quell_z": qz, "schritte": schritte }),
            )
            .unwrap();
        assert!(brand["brandung_zellen"].as_u64().unwrap() > 0);
        let tiefe = brand["erste_brecher_tiefe"].as_f64().unwrap();
        let kamm = brand["erste_brecher_kamm"].as_f64().unwrap();
        assert!(tiefe < BRECH_INDEX * kamm);
        assert_eq!(
            brand["schaum_stempel"].as_str().unwrap(),
            hex16(stempel(
                &simulation(
                    kanten,
                    masche,
                    tiefe_see,
                    anlauf,
                    schritte,
                    Some((qx, qz, amp)),
                    None
                )
                .unwrap()
                .schaum
            ))
        );
    }

    #[test]
    fn schlag_graebt_die_mulde_und_die_welle_rollt() {
        // Ein Stein plumpst in die See: zuerst die Mulde, dann eine
        // Welle, die vom Einschlag fort wandert.
        let mut karte = FlachKarte::setze(32, 2.0, 8.0, 40.0).unwrap();
        let mulde = karte.schlag(16, 20, 25_000.0, 9.0).unwrap();
        assert!(mulde > 0.0 && mulde <= 1.0, "Mulde: {mulde}");
        assert!(
            karte.eta[20 * 32 + 16] < 0.0,
            "der Einschlag muss eine Mulde hinterlassen"
        );
        let stille = karte.eta_max();
        for _ in 0..24 {
            karte.schritt().unwrap();
        }
        assert!(
            karte.eta_max() > stille + 0.05,
            "die Mulde muss als Welle zurueckfedern: {}",
            karte.eta_max()
        );
        // Wanderung: weit draussen hat es sich gehoben, wo vorher
        // nichts war — die rollende Welle ist fortgerueckt.
        let gewandert = (0..32usize)
            .flat_map(|z| (0..32usize).map(move |x| (z, x)))
            .filter(|(z, x)| {
                let dx = *x as f64 - 16.0;
                let dz = *z as f64 - 20.0;
                dx * dx + dz * dz >= 36.0
            })
            .map(|(z, x)| karte.eta[z * 32 + x])
            .fold(0.0f64, f64::max);
        assert!(
            gewandert > 0.02,
            "die rollende Welle muss vom Einschlag fort wandern: {gewandert}"
        );
        // Und die Loesung bleibt eingehegt — der Schlag divergiert nie.
        for _ in 0..400 {
            karte.schritt().unwrap();
        }
        assert!(karte.eta.iter().all(|w| w.is_finite()));
        assert!(karte.eta_max() < 8.0, "die Mulde wellt im Rahmen");
    }

    #[test]
    fn schlag_muell_und_land_sagen_ab() {
        let mut karte = FlachKarte::setze(16, 2.0, 8.0, 40.0).unwrap();
        // Muell: Masse und Tempo haben klare Grenzen.
        assert!(karte.schlag(8, 8, f64::NAN, 4.0).is_err());
        assert!(karte.schlag(8, 8, -3.0, 4.0).is_err());
        assert!(karte.schlag(8, 8, 3.0, f64::NAN).is_err());
        assert!(karte.schlag(8, 8, 3.0, -1.0).is_err());
        assert!(
            karte.schlag(16, 8, 3.0, 1.0).is_err(),
            "ausserhalb des Blatts"
        );
        // Land (Zeile 0 ist trocken) bleibt, wo es ist: keine Mulde,
        // keine Welle, kein Eintrag ins eta-Feld.
        assert!(karte.schlag(8, 0, 40_000.0, 9.0).is_err());
        assert!(karte.eta.iter().all(|w| *w == 0.0));
        // Der winzige Splitter hebt zu wenig fuer eine Welle — ehrliche
        // Absage statt stiller Null.
        assert!(karte.schlag(8, 8, 1e-9, 0.0).is_err());
        assert!(karte.eta.iter().all(|w| *w == 0.0));
    }

    /// Frische Welt mit Registry — Muster wie in den meer-Tuer-Tests.
    fn welt(name: &str) -> crate::EditorContext {
        let ordner = std::env::temp_dir().join(format!("re-flach-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        crate::EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }
}
