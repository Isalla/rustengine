//! M22 Kiste 4 — Stoff und weiche Körper: der Verlet-Kern.
//!
//! Zwei Kleinkörper auf derselben Naht, beide als kinematische
//! Insassen neben dem Rigid-Body-Löser (Muster: `stepper` — ein
//! Takt, der niemanden stört): [`Stoff`] ist ein Punktnetz mit
//! Streck-, Scher- und Biegezwingen (ein Tischtuch, eine Flagge),
//! [`DruckKoerper`] ein Quader aus acht Knoten mit Kanten-,
//! Diagonal- und Volumen-Zwang (ein praller Beutel, der sich auf
//! dem Boden zusammenknüllt und wieder aufrichtet).
//!
//! Takt-Doktrin wie im ganzen Haus: ausschließlich `+ - * /` und
//! `sqrt` in fester Reihenfolge, kein FMA, kein transzendentes
//! `sin`/`cos`, kein Zufall — zwei frische Kleinkörper mit gleichem
//! Baukasten und gleichem Skript liefern bitgenaue Spuren
//! (`tests/stoff.rs`). Die Rechenfolge läuft, wie die Welt selbst,
//! in `f32`.
//!
//! Bewusste, dokumentierte Näherungen dieser Kiste:
//! * Positions-Projektion statt XPBD mit Lagrange-Multiplikatoren —
//!   die Härte hängt an Zählung und Reihenfolge der Iterationen
//!   (beide fest), nicht an einem Multiplikator-Feld;
//! * kein Eigenkontakt — das Netz fällt durch sich selbst hindurch,
//!   wenn man es darauf anlegt; Selbstkollision bleibt ein späterer
//!   Kasten;
//! * das Volumen des Druckkörpers ist die Signierte Summe fünfer
//!   Tetraeder-Determinanten (reine Grundrechenarten), die
//!   Volumen-Korrektur skaliert gleichmäßig um den Schwerpunkt —
//!   ein Weichmacher, keine Drucklöser-Physik.

/// Ein Knotenort: drei `f32` (x, y, z), bewusst ohne Bibliotheks-
/// Vektor — jede Operation steht explizit da, Zug für Zug.
pub type Ort = [f32; 3];

/// Die Bauanleitung des Tuchs: Gitter, Masse, Zeit und Material.
#[derive(Clone, Copy, Debug)]
pub struct StoffCfg {
    /// Zeilen des Netzes (2..=64).
    pub reihen: usize,
    /// Spalten des Netzes (2..=64).
    pub spalten: usize,
    /// Knotenabstand in Metern (> 0).
    pub abstand: f32,
    /// Zeitschritt in Sekunden (> 0, Vorgabe 1/60).
    pub dt: f32,
    /// Zwingen-Iterationen pro Schritt (1..=32, Vorgabe 6).
    pub iterationen: u32,
    /// Steifheit der Streckzwingen 0..=1 (Vorgabe 1).
    pub steifheit: f32,
    /// Steifheit der Scherzwingen 0..=1 (Vorgabe 0.5).
    pub scherheit: f32,
    /// Steifheit der Biegezwingen 0..=1 (Vorgabe 0.1).
    pub biegheit: f32,
    /// Dämpfung 0..=0.5 pro Schritt (Vorgabe 0.01).
    pub daempfung: f32,
    /// Reibung an Fanganlagen 0..=1 (Vorgabe 0.25): wie viel von der
    /// Tangential-Geschwindigkeit ein Kontakt pro Aufprall lässt.
    pub reibung: f32,
    /// Beschleunigung in m/s² (Vorgabe [0, -9.81, 0]).
    pub gravitaet: Ort,
    /// Wind als Beschleunigung aufs ganze Tuch (Vorgabe null).
    pub wind: Ort,
}

impl Default for StoffCfg {
    fn default() -> Self {
        Self {
            reihen: 8,
            spalten: 8,
            abstand: 0.25,
            dt: 1.0 / 60.0,
            iterationen: 6,
            steifheit: 1.0,
            scherheit: 0.5,
            biegheit: 0.1,
            daempfung: 0.01,
            reibung: 0.25,
            gravitaet: [0.0, -9.81, 0.0],
            wind: [0.0, 0.0, 0.0],
        }
    }
}

impl StoffCfg {
    /// Der Wächter: alles endlich, Zahlen in ihren Grenzen.
    pub fn pruefe(&self) -> Result<(), String> {
        if !(2..=64).contains(&self.reihen) || !(2..=64).contains(&self.spalten) {
            return Err("stoff: Zeilen und Spalten muessen zwischen 2 und 64 liegen".into());
        }
        if !(self.abstand.is_finite() && self.abstand > 0.0 && self.abstand <= 100.0) {
            return Err("stoff: Knotenabstand muss zwischen 0 und 100 Metern liegen".into());
        }
        if !(self.dt.is_finite() && self.dt > 0.0 && self.dt <= 1.0) {
            return Err("stoff: Zeitschritt muss zwischen 0 und 1 Sekunden liegen".into());
        }
        if !(1..=32).contains(&self.iterationen) {
            return Err("stoff: Iterationen muessen zwischen 1 und 32 liegen".into());
        }
        for wert in [self.steifheit, self.scherheit, self.biegheit] {
            if !(wert.is_finite() && (0.0..=1.0).contains(&wert)) {
                return Err("stoff: Steifheiten muessen zwischen 0 und 1 liegen".into());
            }
        }
        if !(self.daempfung.is_finite() && (0.0..=0.5).contains(&self.daempfung)) {
            return Err("stoff: Daempfung muss zwischen 0 und 0.5 liegen".into());
        }
        if !(self.reibung.is_finite() && (0.0..=1.0).contains(&self.reibung)) {
            return Err("stoff: Reibung muss zwischen 0 und 1 liegen".into());
        }
        for achse in self.gravitaet.into_iter().chain(self.wind) {
            if !achse.is_finite() || achse.abs() > 100.0 {
                return Err("stoff: Gravitation und Wind betragsmaessig bis 100".into());
            }
        }
        Ok(())
    }
}

/// Eine Strecke zwischen zwei Knoten mit Ruhelänge und Härte.
#[derive(Clone, Copy)]
struct Zwinge {
    a: u32,
    b: u32,
    ruhe: f32,
    hart: f32,
}

/// Das Tischtuch: ein Punktnetz im Verlet-Takt, festhaltbar an
/// beliebigen Knoten, gefangen von Ebenen und Kugeln.
pub struct Stoff {
    cfg: StoffCfg,
    orte: Vec<Ort>,
    vorher: Vec<Ort>,
    masse: Vec<f32>,
    zwingen: Vec<Zwinge>,
    ebenen: Vec<(Ort, f32)>,
    kugeln: Vec<(Ort, f32)>,
    schritte: u64,
}

impl Stoff {
    /// Backt das Tuch flach in der xy-Ebene (x waagerecht, y hoch):
    /// Ecke (0, 0) liegt am Ursprung.
    pub fn new(cfg: StoffCfg) -> Result<Self, String> {
        cfg.pruefe()?;
        let mut orte = Vec::with_capacity(cfg.reihen * cfg.spalten);
        for r in 0..cfg.reihen {
            for s in 0..cfg.spalten {
                orte.push([s as f32 * cfg.abstand, -(r as f32) * cfg.abstand, 0.0]);
            }
        }
        let vorher = orte.clone();
        let masse = vec![1.0f32; orte.len()];
        let zwingen = zwingen_weben(&orte, cfg.reihen, cfg.spalten, &cfg);
        Ok(Self {
            cfg,
            orte,
            vorher,
            masse,
            zwingen,
            ebenen: Vec::new(),
            kugeln: Vec::new(),
            schritte: 0,
        })
    }

    /// Knotenindex der Stelle (Zeile, Spalte).
    pub fn knoten(&self, reihe: usize, spalte: usize) -> usize {
        reihe * self.cfg.spalten + spalte
    }

    /// Legt einen Knoten fest (unbeweglich) oder wieder frei.
    pub fn setze_fest(&mut self, knoten: usize, fest: bool) {
        if knoten < self.orte.len() {
            self.masse[knoten] = if fest { 0.0 } else { 1.0 };
        }
    }

    /// Holt einen Knoten an eine Weltstelle (setzt auch die
    /// Verlet-Vorgeschichte — kein Ruck beim Umhängen).
    pub fn setze_ort(&mut self, knoten: usize, ort: Ort) {
        if knoten < self.orte.len() {
            self.orte[knoten] = ort;
            self.vorher[knoten] = ort;
        }
    }

    /// Dreht den Wind — jede Achse betragsmäßig bis 100, sonst
    /// Fehler statt Schweigen.
    pub fn setze_wind(&mut self, wind: Ort) -> Result<(), String> {
        for achse in wind {
            if !achse.is_finite() || achse.abs() > 100.0 {
                return Err("stoff: Wind betragsmaessig bis 100".into());
            }
        }
        self.cfg.wind = wind;
        Ok(())
    }

    /// Spannt eine unendliche Ebene als Hindernis. Die Normale wird
    /// auf Länge 1 gebracht, `hoehe` misst dann Meter: Punkte mit
    /// `n̂·x + hoehe < 0` liegen hinter ihr und werden herausgehoben.
    pub fn add_ebene(&mut self, normal: Ort, hoehe: f32) -> Result<(), String> {
        if !(normal[0].is_finite()
            && normal[1].is_finite()
            && normal[2].is_finite()
            && hoehe.is_finite())
        {
            return Err("stoff: Ebenen-Normale nicht endlich".into());
        }
        let laenge = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        if laenge == 0.0 {
            return Err("stoff: Ebenen-Normale ist der Nullvektor".into());
        }
        self.ebenen.push((
            [normal[0] / laenge, normal[1] / laenge, normal[2] / laenge],
            hoehe,
        ));
        Ok(())
    }

    /// Spannt eine Kugel als Hindernis (Mittelpunkt, Radius > 0).
    pub fn add_kugel(&mut self, mittel: Ort, radius: f32) -> Result<(), String> {
        if !(mittel[0].is_finite() && mittel[1].is_finite() && mittel[2].is_finite())
            || !(radius.is_finite() && radius > 0.0)
        {
            return Err("stoff: Kugel nicht endlich oder Radius <= 0".into());
        }
        self.kugeln.push((mittel, radius));
        Ok(())
    }

    /// Der Takt, `zahl` mal: Trägheit, Zwingen, Fanganlagen.
    pub fn schritte(&mut self, zahl: u64) {
        let dt = self.cfg.dt;
        let daf = 1.0 - self.cfg.daempfung;
        let dt2 = dt * dt;
        for _ in 0..zahl {
            // 1) Trägheit: Verlet mit Dämpfung, Schwerkraft und Wind.
            for i in 0..self.orte.len() {
                if self.masse[i] == 0.0 {
                    self.vorher[i] = self.orte[i];
                    continue;
                }
                for a in 0..3 {
                    let neu = self.orte[i][a]
                        + (self.orte[i][a] - self.vorher[i][a]) * daf
                        + (self.cfg.gravitaet[a] + self.cfg.wind[a]) * dt2;
                    self.vorher[i][a] = self.orte[i][a];
                    self.orte[i][a] = neu;
                }
            }
            // 2) Zwingen in fester Reihenfolge, feste Runden — und
            // 3) die Fanganlagen nach jeder Runde, damit kein Knoten
            // durch den Tisch fällt und dort verweilt.
            for _ in 0..self.cfg.iterationen {
                for z in &self.zwingen {
                    let (a, b) = (z.a as usize, z.b as usize);
                    let dx = self.orte[b][0] - self.orte[a][0];
                    let dy = self.orte[b][1] - self.orte[a][1];
                    let dz = self.orte[b][2] - self.orte[a][2];
                    let laenge = (dx * dx + dy * dy + dz * dz).sqrt();
                    if laenge == 0.0 {
                        continue;
                    }
                    let wa = if self.masse[a] == 0.0 { 0.0 } else { 1.0 };
                    let wb = if self.masse[b] == 0.0 { 0.0 } else { 1.0 };
                    let masse = wa + wb;
                    if masse == 0.0 {
                        continue;
                    }
                    let korr = (laenge - z.ruhe) / laenge * z.hart;
                    let fa = korr * (wa / masse);
                    let fb = korr * (wb / masse);
                    self.orte[a][0] += dx * fa;
                    self.orte[a][1] += dy * fa;
                    self.orte[a][2] += dz * fa;
                    self.orte[b][0] -= dx * fb;
                    self.orte[b][1] -= dy * fb;
                    self.orte[b][2] -= dz * fb;
                }
                self.fangen();
            }
            self.schritte += 1;
        }
    }

    fn fangen(&mut self) {
        let reib = 1.0 - self.cfg.reibung;
        for i in 0..self.orte.len() {
            if self.masse[i] == 0.0 {
                continue;
            }
            let v = [
                self.orte[i][0] - self.vorher[i][0],
                self.orte[i][1] - self.vorher[i][1],
                self.orte[i][2] - self.vorher[i][2],
            ];
            for e in 0..self.ebenen.len() {
                let (n, h) = self.ebenen[e];
                let tiefe =
                    self.orte[i][0] * n[0] + self.orte[i][1] * n[1] + self.orte[i][2] * n[2] + h;
                if tiefe < 0.0 {
                    self.kontakt(i, n, v, tiefe, reib);
                }
            }
            for k in 0..self.kugeln.len() {
                let (m, r) = self.kugeln[k];
                let dx = self.orte[i][0] - m[0];
                let dy = self.orte[i][1] - m[1];
                let dz = self.orte[i][2] - m[2];
                let laenge = (dx * dx + dy * dy + dz * dz).sqrt();
                if laenge < r {
                    // Die Einheitsnormale zeigt von der Mitte nach
                    // außen; die Eindringung ist laenge - r, negativ
                    // wie bei der Ebene — dieselbe Kontakt-Regel.
                    let n = if laenge == 0.0 {
                        [0.0f32, 1.0, 0.0]
                    } else {
                        [dx / laenge, dy / laenge, dz / laenge]
                    };
                    self.kontakt(i, n, v, laenge - r, reib);
                }
            }
        }
    }

    /// Ein Kontakt-Stoß: Ort auf die Fläche heben, Normal-Tempo tilgen,
    /// Tangential-Tempo an der Reibung nagen lassen. `n` ist Einheits-
    /// normal zur erlaubten Seite, `tiefe` die Eindring-Tiefe (negativ).
    fn kontakt(&mut self, i: usize, n: Ort, v: Ort, tiefe: f32, reib: f32) {
        let vn = v[0] * n[0] + v[1] * n[1] + v[2] * n[2];
        for a in 0..3 {
            let neu = self.orte[i][a] - n[a] * tiefe;
            let tan = (v[a] - n[a] * vn) * reib;
            self.orte[i][a] = neu;
            self.vorher[i][a] = neu - tan;
        }
    }

    /// Die Zahl getakteter Schritte seit dem Backen.
    pub fn takt(&self) -> u64 {
        self.schritte
    }

    /// Der Ort eines Knotens.
    pub fn ort(&self, knoten: usize) -> Option<Ort> {
        self.orte.get(knoten).copied()
    }

    /// Der tiefste Knoten (y) — für Berichte und Tore.
    pub fn tiefster(&self) -> Ort {
        let mut tiefer = self.orte[0];
        for o in &self.orte[1..] {
            if o[1] < tiefer[1] {
                tiefer = *o;
            }
        }
        tiefer
    }

    /// Die Konfiguration.
    pub fn cfg(&self) -> &StoffCfg {
        &self.cfg
    }
}

/// Webt die Zwingen des Netzes: erst alle Streck (Zeilen, dann
/// Spalten), dann alle Scher (beide Diagonalen, zeilenweise), dann
/// alle Biege (Übersprungenes, zeilen- dann spaltenweise) — die
/// Reihenfolge ist das Gesetz, jeder Lauf webt sie gleich.
fn zwingen_weben(orte: &[Ort], reihen: usize, spalten: usize, cfg: &StoffCfg) -> Vec<Zwinge> {
    let idx = |r: usize, s: usize| (r * spalten + s) as u32;
    let strecke = |a: u32, b: u32, hart: f32| -> Zwinge {
        let (p, q) = (&orte[a as usize], &orte[b as usize]);
        let dx = q[0] - p[0];
        let dy = q[1] - p[1];
        let dz = q[2] - p[2];
        Zwinge {
            a,
            b,
            ruhe: (dx * dx + dy * dy + dz * dz).sqrt(),
            hart,
        }
    };
    let mut z = Vec::new();
    for r in 0..reihen {
        for s in 0..spalten {
            if s + 1 < spalten {
                z.push(strecke(idx(r, s), idx(r, s + 1), cfg.steifheit));
            }
        }
    }
    for r in 0..reihen {
        for s in 0..spalten {
            if r + 1 < reihen {
                z.push(strecke(idx(r, s), idx(r + 1, s), cfg.steifheit));
            }
        }
    }
    for r in 0..reihen {
        for s in 0..spalten {
            if r + 1 < reihen && s + 1 < spalten {
                z.push(strecke(idx(r, s), idx(r + 1, s + 1), cfg.scherheit));
            }
        }
    }
    for r in 0..reihen {
        for s in 0..spalten {
            if r + 1 < reihen && s > 0 {
                z.push(strecke(idx(r, s), idx(r + 1, s - 1), cfg.scherheit));
            }
        }
    }
    for r in 0..reihen {
        for s in 0..spalten {
            if s + 2 < spalten {
                z.push(strecke(idx(r, s), idx(r, s + 2), cfg.biegheit));
            }
        }
    }
    for r in 0..reihen {
        for s in 0..spalten {
            if r + 2 < reihen {
                z.push(strecke(idx(r, s), idx(r + 2, s), cfg.biegheit));
            }
        }
    }
    z
}

/// Die Bauanleitung des Druckkörpers.
#[derive(Clone, Copy, Debug)]
pub struct DruckCfg {
    /// Kantenlänge des ruhenden Würfels in Metern (0.05..=10).
    pub kante: f32,
    /// Zeitschritt (s) — wie im Tuch.
    pub dt: f32,
    /// Iterationen pro Schritt (1..=32).
    pub iterationen: u32,
    /// Kantensteifheit 0..=1 (Vorgabe 1).
    pub steifheit: f32,
    /// Volumen-Härte 0..=1 (Vorgabe 0.5): wie fest die Acht gegen
    /// das Ruhevolumen gehalten wird.
    pub prallheit: f32,
    /// Dämpfung 0..=0.5.
    pub daempfung: f32,
    /// Reibung an Fanganlagen 0..=1 (Vorgabe 0.25).
    pub reibung: f32,
    /// Beschleunigung (Vorgabe [0, -9.81, 0]).
    pub gravitaet: Ort,
}

impl Default for DruckCfg {
    fn default() -> Self {
        Self {
            kante: 1.0,
            dt: 1.0 / 60.0,
            iterationen: 8,
            steifheit: 1.0,
            prallheit: 0.5,
            daempfung: 0.01,
            reibung: 0.25,
            gravitaet: [0.0, -9.81, 0.0],
        }
    }
}

impl DruckCfg {
    /// Der Wächter — wie beim Tuch.
    pub fn pruefe(&self) -> Result<(), String> {
        if !(self.kante.is_finite() && (0.05..=10.0).contains(&self.kante)) {
            return Err("druck: Kantenlaenge muss zwischen 0.05 und 10 Metern liegen".into());
        }
        if !(self.dt.is_finite() && self.dt > 0.0 && self.dt <= 1.0) {
            return Err("druck: Zeitschritt muss zwischen 0 und 1 Sekunden liegen".into());
        }
        if !(1..=32).contains(&self.iterationen) {
            return Err("druck: Iterationen muessen zwischen 1 und 32 liegen".into());
        }
        for wert in [self.steifheit, self.prallheit] {
            if !(wert.is_finite() && (0.0..=1.0).contains(&wert)) {
                return Err(
                    "druck: Steifheit und Prallheit muessen zwischen 0 und 1 liegen".into(),
                );
            }
        }
        if !(self.daempfung.is_finite() && (0.0..=0.5).contains(&self.daempfung)) {
            return Err("druck: Daempfung muss zwischen 0 und 0.5 liegen".into());
        }
        if !(self.reibung.is_finite() && (0.0..=1.0).contains(&self.reibung)) {
            return Err("druck: Reibung muss zwischen 0 und 1 liegen".into());
        }
        for achse in self.gravitaet {
            if !achse.is_finite() || achse.abs() > 100.0 {
                return Err("druck: Gravitation betragsmaessig bis 100".into());
            }
        }
        Ok(())
    }
}

/// Der weiche Körper: acht Knoten eines Würfels, verwebt mit Kanten,
/// Flächendiagonalen, Raumdiagonalen — und dem Ruhevolumen als
/// unsichtbarer Lunge.
pub struct DruckKoerper {
    cfg: DruckCfg,
    orte: [Ort; 8],
    vorher: [Ort; 8],
    zwingen: Vec<Zwinge>,
    ruhe_volumen: f32,
    ebenen: Vec<(Ort, f32)>,
    schritte: u64,
}

/// Die fünf Tetraeder einer Würfels-Zerlegung (Knoten: 0 (0,0,0),
/// 1 (+x,0,0), 2 (0,+y,0), 3 (+x,+y,0), 4 (0,0,+z) ... 7 (+x,+y,+z)
/// — Achsen wie im Haus). Die mittlere Vier (0,5,3,6) ist der
/// Kern, die vier Ecken 1, 2, 4, 7 bekamen je einen Kegel; alle
/// fünf sind so gereiht, dass ihre Determinanten positiv stehen —
/// die signierte Summe ist dann genau das Ruhevolumen.
const VIERTLER: [[u32; 4]; 5] = [
    [0, 1, 3, 5],
    [0, 3, 2, 6],
    [0, 4, 5, 6],
    [3, 6, 5, 7],
    [0, 5, 3, 6],
];

impl DruckKoerper {
    /// Backt den Würfel mit Ecke 0 am gegebenen Ort, Achsen parallel.
    pub fn new(cfg: DruckCfg, ecke0: Ort) -> Result<Self, String> {
        cfg.pruefe()?;
        let k = cfg.kante;
        let [x, y, z] = ecke0;
        let orte: [Ort; 8] = [
            [x, y, z],
            [x + k, y, z],
            [x, y + k, z],
            [x + k, y + k, z],
            [x, y, z + k],
            [x + k, y, z + k],
            [x, y + k, z + k],
            [x + k, y + k, z + k],
        ];
        let vorher = orte;
        let mut zwingen = Vec::new();
        const KANTEN: [(u32, u32); 12] = [
            (0, 1),
            (0, 2),
            (1, 3),
            (2, 3),
            (4, 5),
            (4, 6),
            (5, 7),
            (6, 7),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ];
        for (a, b) in KANTEN {
            zwingen.push(Zwinge {
                a,
                b,
                ruhe: dist(&orte, a, b),
                hart: cfg.steifheit,
            });
        }
        const FLAECHEN: [(u32, u32); 12] = [
            (0, 3),
            (1, 2),
            (4, 7),
            (5, 6),
            (0, 6),
            (2, 4),
            (1, 7),
            (3, 5),
            (0, 5),
            (1, 4),
            (2, 7),
            (3, 6),
        ];
        const RAUM: [(u32, u32); 4] = [(0, 7), (1, 6), (2, 5), (3, 4)];
        let schaerfe = cfg.steifheit * 0.5;
        for (a, b) in FLAECHEN {
            zwingen.push(Zwinge {
                a,
                b,
                ruhe: dist(&orte, a, b),
                hart: schaerfe,
            });
        }
        for (a, b) in RAUM {
            zwingen.push(Zwinge {
                a,
                b,
                ruhe: dist(&orte, a, b),
                hart: schaerfe,
            });
        }
        let ruhe_volumen = volumen(&orte);
        Ok(Self {
            cfg,
            orte,
            vorher,
            zwingen,
            ruhe_volumen,
            ebenen: Vec::new(),
            schritte: 0,
        })
    }

    /// Ebene als Boden — wie im Tuch: Normale wird einheitslang,
    /// `hoehe` misst Meter.
    pub fn add_ebene(&mut self, normal: Ort, hoehe: f32) -> Result<(), String> {
        if !(normal[0].is_finite()
            && normal[1].is_finite()
            && normal[2].is_finite()
            && hoehe.is_finite())
        {
            return Err("druck: Ebenen-Normale nicht endlich".into());
        }
        let laenge = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        if laenge == 0.0 {
            return Err("druck: Ebenen-Normale ist der Nullvektor".into());
        }
        self.ebenen.push((
            [normal[0] / laenge, normal[1] / laenge, normal[2] / laenge],
            hoehe,
        ));
        Ok(())
    }

    /// Der Takt, `zahl` mal.
    pub fn schritte(&mut self, zahl: u64) {
        let dt = self.cfg.dt;
        let daf = 1.0 - self.cfg.daempfung;
        let dt2 = dt * dt;
        for _ in 0..zahl {
            for i in 0..8 {
                for a in 0..3 {
                    let neu = self.orte[i][a]
                        + (self.orte[i][a] - self.vorher[i][a]) * daf
                        + self.cfg.gravitaet[a] * dt2;
                    self.vorher[i][a] = self.orte[i][a];
                    self.orte[i][a] = neu;
                }
            }
            for _ in 0..self.cfg.iterationen {
                for z in &self.zwingen {
                    let (a, b) = (z.a as usize, z.b as usize);
                    let dx = self.orte[b][0] - self.orte[a][0];
                    let dy = self.orte[b][1] - self.orte[a][1];
                    let dz = self.orte[b][2] - self.orte[a][2];
                    let laenge = (dx * dx + dy * dy + dz * dz).sqrt();
                    if laenge == 0.0 {
                        continue;
                    }
                    let korr = (laenge - z.ruhe) / laenge * z.hart * 0.5;
                    self.orte[a][0] += dx * korr;
                    self.orte[a][1] += dy * korr;
                    self.orte[a][2] += dz * korr;
                    self.orte[b][0] -= dx * korr;
                    self.orte[b][1] -= dy * korr;
                    self.orte[b][2] -= dz * korr;
                }
                self.lunge();
                self.fangen();
            }
            self.schritte += 1;
        }
    }

    /// Die unsichtbare Lunge: weicht das Volumen vom Ruhevolumen ab,
    /// atmet jeder Knoten gleichmäßig vom Schwerpunkt weg oder hin.
    fn lunge(&mut self) {
        let v = volumen(&self.orte);
        if self.ruhe_volumen <= 0.0 || v <= 0.0 {
            return;
        }
        let mut m = [0.0f32; 3];
        for o in &self.orte {
            for a in 0..3 {
                m[a] += o[a];
            }
        }
        for w in m.iter_mut() {
            *w /= 8.0;
        }
        let fehler = (self.ruhe_volumen - v) / self.ruhe_volumen;
        let kor = self.cfg.prallheit * fehler * (1.0 / 3.0);
        for o in self.orte.iter_mut() {
            for a in 0..3 {
                o[a] += (o[a] - m[a]) * kor;
            }
        }
    }

    fn fangen(&mut self) {
        let reib = 1.0 - self.cfg.reibung;
        for i in 0..8 {
            let v = [
                self.orte[i][0] - self.vorher[i][0],
                self.orte[i][1] - self.vorher[i][1],
                self.orte[i][2] - self.vorher[i][2],
            ];
            for (n, h) in &self.ebenen {
                let tiefe =
                    self.orte[i][0] * n[0] + self.orte[i][1] * n[1] + self.orte[i][2] * n[2] + h;
                if tiefe < 0.0 {
                    // Wie im Tuch: Normal-Tempo stirbt, Tangente reibt.
                    let vn = v[0] * n[0] + v[1] * n[1] + v[2] * n[2];
                    for a in 0..3 {
                        let neu = self.orte[i][a] - n[a] * tiefe;
                        let tan = (v[a] - n[a] * vn) * reib;
                        self.orte[i][a] = neu;
                        self.vorher[i][a] = neu - tan;
                    }
                }
            }
        }
    }

    /// Zahl getakteter Schritte.
    pub fn takt(&self) -> u64 {
        self.schritte
    }

    /// Ort eines Knotens (0..8).
    pub fn ort(&self, knoten: usize) -> Option<Ort> {
        self.orte.get(knoten).copied()
    }

    /// Das aktuelle Volumen (fünf Tetraeder, Determinanten-Art).
    pub fn volumen(&self) -> f32 {
        volumen(&self.orte)
    }

    /// Das Ruhevolumen des Würfels.
    pub fn ruhe_volumen(&self) -> f32 {
        self.ruhe_volumen
    }
}

fn dist(orte: &[Ort; 8], a: u32, b: u32) -> f32 {
    let (p, q) = (&orte[a as usize], &orte[b as usize]);
    let dx = q[0] - p[0];
    let dy = q[1] - p[1];
    let dz = q[2] - p[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// Volumen aus acht Knoten: die signierte Summe der fünf
/// Tetraeder-Determinanten (eine Zerlegung des Würfels) — für
/// orthogonale und leicht verformte Quader positiv, jede
/// Determinant mit Haus-Arithmetik.
fn volumen(orte: &[Ort; 8]) -> f32 {
    let mut v = 0.0f32;
    for tet in VIERTLER {
        let p = &orte[tet[0] as usize];
        let a = &orte[tet[1] as usize];
        let b = &orte[tet[2] as usize];
        let c = &orte[tet[3] as usize];
        let (ux, uy, uz) = (a[0] - p[0], a[1] - p[1], a[2] - p[2]);
        let (wx, wy, wz) = (b[0] - p[0], b[1] - p[1], b[2] - p[2]);
        let (ax, ay, az) = (c[0] - p[0], c[1] - p[1], c[2] - p[2]);
        let det = ux * (wy * az - wz * ay) - uy * (wx * az - wz * ax) + uz * (wx * ay - wy * ax);
        v += det * (1.0 / 6.0);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tuch() -> Stoff {
        Stoff::new(StoffCfg::default()).unwrap()
    }

    #[test]
    fn waechter_wachen() {
        assert!(Stoff::new(StoffCfg {
            reihen: 0,
            ..StoffCfg::default()
        })
        .is_err());
        assert!(Stoff::new(StoffCfg {
            abstand: -1.0,
            ..StoffCfg::default()
        })
        .is_err());
        assert!(Stoff::new(StoffCfg {
            daempfung: 0.9,
            ..StoffCfg::default()
        })
        .is_err());
        assert!(Stoff::new(StoffCfg {
            biegheit: 1.5,
            ..StoffCfg::default()
        })
        .is_err());
        let mut t = tuch();
        assert!(t.add_ebene([0.0, 0.0, 0.0], 0.0).is_err());
        assert!(t.add_kugel([0.0, 1.0, 0.0], -0.5).is_err());
        assert!(DruckKoerper::new(
            DruckCfg {
                kante: 50.0,
                ..DruckCfg::default()
            },
            [0.0; 3]
        )
        .is_err());
    }

    #[test]
    fn festgehaltene_ecke_haelt_der_sturm_nicht_ab() {
        // Ein an der linken oberen Ecke festgezurrtes Tuch im Sturm:
        // der Festhalter bleibt bitgenau an seinem Ort, der freie
        // Zipfel sinkt — alles bleibt endlich.
        let mut t = Stoff::new(StoffCfg {
            wind: [4.0, 0.0, 0.0],
            ..StoffCfg::default()
        })
        .unwrap();
        let oben_links = t.knoten(0, 0);
        t.setze_fest(oben_links, true);
        t.schritte(240);
        assert_eq!(t.ort(oben_links), Some([0.0, 0.0, 0.0]));
        let zipfel = t.ort(t.knoten(7, 7)).unwrap();
        assert!(zipfel[1] < -1.5, "der Zipfel sinkt nicht: {zipfel:?}");
        assert_eq!(zipfel[2], 0.0, "ohne Wind-z driftet nichts aus der Ebene");
        for i in 0..64 {
            let o = t.ort(i).unwrap();
            assert!(o.iter().all(|w| w.is_finite()), "Knoten {i} fliegt fort");
        }
    }

    #[test]
    fn der_tisch_faengt_das_tuch() {
        // Das Tischtuch wird waagerecht über dem Tisch ausgebreitet
        // (Abstand 8 cm) und fällt flach auf die Ebene bei y = -0.03:
        // die gesamte Haut trifft gleichzeitig auf, kein Knoten bleibt
        // unter dem Tisch, und die Höhen-Spreizung ist Fingerbreit.
        let mut t = tuch();
        for r in 0..8 {
            for s in 0..8 {
                let k = t.knoten(r, s);
                t.setze_ort(k, [s as f32 * 0.25, 0.05, r as f32 * 0.25]);
            }
        }
        t.add_ebene([0.0, 1.0, 0.0], 0.03).unwrap();
        t.schritte(300);
        let mut hoch = f32::MIN;
        let mut tief = f32::MAX;
        for i in 0..64 {
            let o = t.ort(i).unwrap();
            assert!(o[1] >= -0.0301, "Knoten {i} liegt unter dem Tisch: {o:?}");
            assert!(o.iter().all(|w| w.is_finite()));
            hoch = hoch.max(o[1]);
            tief = tief.min(o[1]);
        }
        assert!(
            hoch - tief < 0.02,
            "das Tuch liegt nicht flach: Spreizung {}",
            hoch - tief
        );
    }

    #[test]
    fn die_kugel_wirft_das_tuch_ueber_sich() {
        // Das Tuch fällt über einer Kugel aus: kein Knoten sackt
        // unter ihre Haut.
        let mut t = tuch();
        t.add_ebene([0.0, 1.0, 0.0], 3.0).unwrap();
        t.add_kugel([0.875, -1.5, 0.0], 1.0).unwrap();
        t.schritte(360);
        for i in 0..64 {
            let o = t.ort(i).unwrap();
            let dx = o[0] - 0.875;
            let dy = o[1] + 1.5;
            let dz = o[2];
            let laenge = (dx * dx + dy * dy + dz * dz).sqrt();
            assert!(laenge >= 0.999, "Knoten {i} ist in die Kugel gesackt");
        }
    }

    #[test]
    fn der_beutel_knüllt_sich_und_atmet_wieder() {
        // Ein praller Beutel fällt auf den Boden, knüllt sich — und
        // behält sein Volumen nahe am Ruhevolumen.
        let mut d = DruckKoerper::new(DruckCfg::default(), [0.0, 2.0, 0.0]).unwrap();
        let ruhe = d.ruhe_volumen();
        assert!(
            (ruhe - 1.0).abs() < 1e-4,
            "Ruhevolumen soll 1 sein, ist {ruhe}"
        );
        d.add_ebene([0.0, 1.0, 0.0], 0.0).unwrap();
        d.schritte(600);
        let v = d.volumen();
        assert!(
            v > ruhe * 0.5 && v < ruhe * 1.5,
            "das Volumen atmet zu sehr: {v}"
        );
        for i in 0..8 {
            let o = d.ort(i).unwrap();
            assert!(o[1] >= -1e-3, "Knoten {i} sinkt durch den Boden: {o:?}");
            assert!(o.iter().all(|w| w.is_finite()));
        }
    }

    #[test]
    fn zweimal_gewebt_ist_bitgleich() {
        let mut a = tuch();
        let mut b = tuch();
        a.add_ebene([0.0, 1.0, 0.0], -1.0).unwrap();
        b.add_ebene([0.0, 1.0, 0.0], -1.0).unwrap();
        a.setze_fest(0, true);
        b.setze_fest(0, true);
        a.schritte(180);
        b.schritte(180);
        for i in 0..64 {
            assert_eq!(a.ort(i), b.ort(i), "Knoten {i} laeuft auseinander");
        }
        let mut x = DruckKoerper::new(DruckCfg::default(), [0.0, 3.0, 0.0]).unwrap();
        let mut y = DruckKoerper::new(DruckCfg::default(), [0.0, 3.0, 0.0]).unwrap();
        x.schritte(400);
        y.schritte(400);
        for i in 0..8 {
            assert_eq!(x.ort(i), y.ort(i));
        }
    }
}
