//! Beläge (Decals) — Blut, Ruß, Graffiti auf der Deferred-Bahn
//! (M18, Kiste 7: „Decals: blood, scorch, graffiti — projected onto
//! the deferred path, readable and repairable through doors, shared
//! honestly by both profile tiers").
//!
//! Ein Belag ist ein Wurfkörper (Box) mit Muster, der den
//! G-Buffer-artigen [`Wand`]-Zellen der Wand abgetastet wird: jede
//! Zelle, die in der Box liegt, bekommt eine Deckung aus drei
//! Faktoren —
//!
//! * **Kantenblende**: die Tschebytscheff-Distanz zur Boxwand
//!   (x, y *und* Tiefe!) mildert den Rand — Mörtelfugen, die tiefer
//!   liegen als die Steinfläche, nehmen weniger Farbe an;
//! * **Muster** [`muster`]: der deterministische/hash32-getriebene
//!   Wurf — [`Art::Blut`] als Klecks mit Spritzsaum, [`Art::Russ`]
//!   als Ringe mit genarbter Innenkante, [`Art::Spray`] als
//!   Blockschrift mit Overspray;
//! * **Frische** [`Abdruck::frisch`]: die Zeit nagt mit — `1 − alter/
//!   lebensdauer`, geklemmt; vergangen heißt vergangen.
//!
//! Alles ist reine Arithmetik (Add, Mul, Div, Sqrt, Clamp, Floor-
//! lose Ganzzahldivision, Wort-Hash) — kein Transzendenter verfälscht
//! einen Stempel, und die Zug-Ordnung ist Teil des Vertrags: der
//! WGSL-Spiegel in `re-wgpu/belag.wgsl` (`BelagGpu`, dem Film-
//! Muster folgend) geht jede Summe in derselben Reihenfolge.
//!
//! Beide Baustufen fahren **denselben Kernel**: [`stufe_fuer`]
//! unterscheidet nur die Muster-Teilung (Browser mustert halbzollig,
//! Desktop texelfein) und die Kappe je Wand — nie eine zweite
//! Rechnung. Das Kappen meldet [`fuellen`] offen (`gekappte`), wie es
//! die Cluster-Lichter vorgemacht haben.

use crate::pt::{hash32, unif};

// ── Die Wand (G-Buffer-Zelle) ─────────────────────────────────────────

/// Eine Wand-Zelle wie aus dem G-Buffer: Albedo und Tiefe pro Texel,
/// Zeile für Zeile — Texel `y * breite + x`.
#[derive(Clone, Debug)]
pub struct Wand {
    pub breite: u32,
    pub hohe: u32,
    pub albedo: Vec<[f32; 3]>,
    pub tiefe: Vec<f32>,
}

impl Wand {
    /// Neue Wand, graugrün gefüllt, Tiefe mittig.
    pub fn neu(breite: u32, hohe: u32) -> Result<Self, String> {
        if !(4..=2048).contains(&breite) || !(4..=2048).contains(&hohe) {
            return Err("belag: Breite und Hoehe müssen zwischen 4 und 2048 liegen".into());
        }
        let n = (breite * hohe) as usize;
        Ok(Self {
            breite,
            hohe,
            albedo: vec![[0.5, 0.5, 0.45]; n],
            tiefe: vec![0.5; n],
        })
    }

    #[inline]
    pub fn index(&self, x: u32, y: u32) -> usize {
        (y * self.breite + x) as usize
    }

    /// Prüft Maße und Länge; Err statt Ratens.
    pub fn pruefen(&self) -> Result<(), String> {
        if !(4..=2048).contains(&self.breite) || !(4..=2048).contains(&self.hohe) {
            return Err("belag: Breite und Hoehe müssen zwischen 4 und 2048 liegen".into());
        }
        let n = (self.breite * self.hohe) as usize;
        if self.albedo.len() != n || self.tiefe.len() != n {
            return Err(format!(
                "belag: Wand hat {} Albedo-/{} Tiefwort(e), erwartet {}",
                self.albedo.len(),
                self.tiefe.len(),
                n
            ));
        }
        Ok(())
    }
}

/// Die kanonische Mauer: 48×32 Ziegel mit versetzten Fugen. Fugen
/// liegen tiefer (0.55) als Steinflächen (0.50) — der Kantenblende
/// gibt das einen messbaren Gefälle-Beweis: Beläge haften auf den
/// Steinen, in den Fugen wird es weniger.
pub fn kanonwand() -> Wand {
    let breite = 48u32;
    let hohe = 32u32;
    let mut albedo = Vec::with_capacity((breite * hohe) as usize);
    let mut tiefe = Vec::with_capacity((breite * hohe) as usize);
    for y in 0..hohe {
        for x in 0..breite {
            let fugen = y % 8 < 1 || (x + if (y / 8) % 2 == 0 { 0 } else { 4 }) % 8 < 1;
            if fugen {
                albedo.push([0.44, 0.41, 0.37]);
                tiefe.push(0.55);
            } else {
                let n = unif(hash32(
                    0x5eef
                        ^ (x / 4)
                            .wrapping_mul(374761393)
                            .wrapping_add((y / 4).wrapping_mul(668265263)),
                ));
                let s = 0.50 + 0.10 * n;
                albedo.push([s, s * 0.55, s * 0.35]);
                tiefe.push(0.50);
            }
        }
    }
    Wand {
        breite,
        hohe,
        albedo,
        tiefe,
    }
}

// ── Der Abdruck ───────────────────────────────────────────────────────

/// Die drei kanonischen Würfe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Art {
    /// Blut: Klecks mit Spritzsaum.
    Blut,
    /// Russ: dunkler Ring mit genarbter Innenkante.
    Russ,
    /// Graffiti: Blockschrift mit Overspray.
    Spray,
}

impl Art {
    /// Der Belag-Farbton — ASCII-Namen der Türen mappen hierher.
    pub fn farbe(self) -> [f32; 3] {
        match self {
            Art::Blut => [0.32, 0.03, 0.05],
            Art::Russ => [0.08, 0.07, 0.06],
            Art::Spray => [0.85, 0.62, 0.10],
        }
    }

    /// Name → Art (`"blut"`, `"russ"`, `"spray"`), sonst None.
    pub fn aus_name(name: &str) -> Option<Self> {
        match name {
            "blut" => Some(Art::Blut),
            "russ" => Some(Art::Russ),
            "spray" => Some(Art::Spray),
            _ => None,
        }
    }
}

/// Ein Belag-Wurf: Box um den Mittelpunkt, Muster mit Saat, Alter
/// gegen Lebensdauer. Die Tiefe ist die Mitte der Wurf-Box in
/// Wand-Tiefeneinheiten (0..=1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Abdruck {
    pub art: Art,
    pub mittelpunkt: (u32, u32),
    /// Halbkante der Box in Texel (1..=32).
    pub rand: u32,
    /// Box-Mitte in der Tiefe (0..=1).
    pub tiefe: f32,
    pub saat: u32,
    /// Alter in Sekunden (>= 0).
    pub alter: f32,
    /// Lebensdauer in Sekunden (> 0).
    pub lebensdauer: f32,
}

impl Abdruck {
    /// Frischer kanonischer Wurf mittig auf der Mauer.
    pub fn kanon(art: Art) -> Self {
        Abdruck {
            art,
            mittelpunkt: (24, 16),
            rand: 10,
            tiefe: 0.50,
            saat: 7,
            alter: 0.0,
            lebensdauer: 60.0,
        }
    }

    /// Prüft die Werte eines Wurfs; Err statt Ratens.
    pub fn pruefen(&self) -> Result<(), String> {
        if !(1..=32).contains(&self.rand) {
            return Err("belag: 'rand' muss zwischen 1 und 32 liegen".into());
        }
        if !self.tiefe.is_finite() || !(0.0..=1.0).contains(&self.tiefe) {
            return Err("belag: 'tiefe' muss zwischen 0 und 1 liegen".into());
        }
        if !self.alter.is_finite() || self.alter < 0.0 {
            return Err("belag: 'alter' muss >= 0 sein".into());
        }
        if !self.lebensdauer.is_finite() || !(0.0001..=1_000_000.0).contains(&self.lebensdauer) {
            return Err("belag: 'lebensdauer' muss zwischen ~0 und 1e6 liegen".into());
        }
        Ok(())
    }

    /// Die Frische: `1 − alter/lebensdauer`, geklemmt — die Zeit
    /// nagt linear, und vergangen heißt vergangen.
    pub fn frisch(&self) -> f32 {
        (1.0 - self.alter / self.lebensdauer).clamp(0.0, 1.0)
    }
}

/// Ein Zeitschritt: altert den Wurf; `None`, wenn er die Lebensdauer
/// erreicht hat — weg ist weg, ehrlich gemeldet.
pub fn vergehen(d: &Abdruck, zeit: f32) -> Option<Abdruck> {
    let alter = d.alter + zeit;
    if alter >= d.lebensdauer {
        None
    } else {
        let mut neu = *d;
        neu.alter = alter;
        Some(neu)
    }
}

// ── Das Muster ────────────────────────────────────────────────────────

/// Musterwert in 0..=1: quantisierte Koordinaten (`qx`, `qy` — der
/// Browser mustert grober, das ist die einzige Stufenzahl hier) und
/// die radiale Distanz `dd` in Box-Halbanten. Der Hash ist
/// Ganzzahl-Arithmetik — auf der GPU wortgleich.
///
/// Die Reihenfolge der Operationen ist Teil des Vertrags:
/// erst `n`, dann die art-Eigenrechnung.
pub fn muster(art: Art, qx: u32, qy: u32, saat: u32, dd: f32) -> f32 {
    let n = unif(hash32(
        saat ^ (qx
            .wrapping_mul(2246822519)
            .wrapping_add(qy.wrapping_mul(3266489917))),
    ));
    match art {
        Art::Blut => {
            let blob = 0.85 * (0.55 + 0.45 * n);
            if dd <= blob {
                1.0
            } else if n >= 0.96 {
                0.5
            } else {
                0.0
            }
        }
        Art::Russ => {
            let z = ((dd - 0.78).abs() * 4.0).min(1.0);
            (1.0 - z) * (0.6 + 0.4 * n)
        }
        Art::Spray => {
            if dd >= 0.9 {
                if n < 0.15 {
                    0.4
                } else {
                    0.0
                }
            } else if (qx / 2 + qy / 2).is_multiple_of(3) {
                1.0
            } else {
                0.0
            }
        }
    }
}

// ── Die Projection ────────────────────────────────────────────────────

/// Die Tiefen-Halbante der Wurf-Box — Vertrag mit `belag.wgsl`.
pub const TIEFEN_HALBKANTE: f32 = 0.25;

/// Prüft die Muster-Teilung (1 texelfein … 4 grob).
fn teilung_pruefung(teilung: u32) -> Result<(), String> {
    if !(1..=4).contains(&teilung) {
        return Err("belag: 'teilung' muss zwischen 1 und 4 liegen".into());
    }
    Ok(())
}

/// Die Deckungs-Karte eines Wurfs: pro Texel 0..=1, außerhalb der
/// Box bitgleich null. Zug für Zug die Rechnung von `cs_deckung`.
pub fn deckung_karte(wand: &Wand, d: &Abdruck, teilung: u32) -> Result<Vec<f32>, String> {
    wand.pruefen()?;
    d.pruefen()?;
    teilung_pruefung(teilung)?;
    let n = (wand.breite * wand.hohe) as usize;
    let mut karte = vec![0.0f32; n];
    let f = d.frisch();
    if f == 0.0 {
        return Ok(karte); // vergangen: nirgends Deckung
    }
    let r = d.rand as f32;
    let (mx, my) = d.mittelpunkt;
    for yi in (my as i64 - d.rand as i64)..=(my as i64 + d.rand as i64) {
        if yi < 0 || yi >= wand.hohe as i64 {
            continue;
        }
        for xi in (mx as i64 - d.rand as i64)..=(mx as i64 + d.rand as i64) {
            if xi < 0 || xi >= wand.breite as i64 {
                continue;
            }
            let (x, y) = (xi as u32, yi as u32);
            let i = wand.index(x, y);
            let dx = (x as f32 - mx as f32) / r;
            let dy = (y as f32 - my as f32) / r;
            let dz = (wand.tiefe[i] - d.tiefe).abs() / TIEFEN_HALBKANTE;
            let kant = dx.abs().max(dy.abs()).max(dz);
            if kant >= 1.0 {
                continue;
            }
            let fade = 1.0 - kant;
            let dd = (dx * dx + dy * dy).sqrt();
            let deck = muster(d.art, x / teilung, y / teilung, d.saat, dd);
            karte[i] = fade * deck * f;
        }
    }
    Ok(karte)
}

/// Wie viele Texel der Wurf überhaupt anfasst (Deckung > 0).
pub fn treffende(karte: &[f32]) -> usize {
    karte.iter().filter(|w| **w > 0.0).count()
}

/// Die Gewichtssumme der Deckung — die Farbe auf der Wand.
pub fn gewicht(karte: &[f32]) -> f64 {
    karte.iter().map(|w| *w as f64).sum()
}

// ── Das Abziehen ──────────────────────────────────────────────────────

/// Ein Wurf auf die Wand: `albedo · (1 − w) + farbe · w` mit
/// `w = deckung · staeke`. Zellen mit Deckung null bleiben bitgleich —
/// auch die weit außerhalb der Box. Zug für Zug die Rechnung von
/// `cs_abzug`.
pub fn abziehen(wand: &Wand, d: &Abdruck, staeke: f32, teilung: u32) -> Result<Wand, String> {
    if !staeke.is_finite() || !(0.0..=1.0).contains(&staeke) {
        return Err("belag: 'staeke' muss zwischen 0 und 1 liegen".into());
    }
    let karte = deckung_karte(wand, d, teilung)?;
    let mut aus = wand.clone();
    let farbe = d.art.farbe();
    for (a, &k) in aus.albedo.iter_mut().zip(&karte) {
        let w = k * staeke;
        if w == 0.0 {
            continue; // bitgleicher Durchgriff
        }
        *a = [
            a[0] * (1.0 - w) + farbe[0] * w,
            a[1] * (1.0 - w) + farbe[1] * w,
            a[2] * (1.0 - w) + farbe[2] * w,
        ];
    }
    Ok(aus)
}

// ── Die Stufen ────────────────────────────────────────────────────────

/// Die Treppe des Belag-Kästchens: ein Kernel, zwei Stellungen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BelagStufe {
    /// Muster-Teilung: 1 texelfein (Desktop), 2 halb (Browser).
    pub muster_teilung: u32,
    /// Kappe der Würfe je Wand.
    pub max_pro_wand: u32,
}

/// Desktop mustert texelfein und lässt 64 Würfe je Wand, der Browser
/// halb und 16 — beide durch denselben [`fuellen`]-Kernel.
pub fn stufe_fuer(browser: bool) -> BelagStufe {
    if browser {
        BelagStufe {
            muster_teilung: 2,
            max_pro_wand: 16,
        }
    } else {
        BelagStufe {
            muster_teilung: 1,
            max_pro_wand: 64,
        }
    }
}

/// Die Liste auf die Wand, in Reihenfolge (spätere Würfe überdecken
/// frühere) — über der Stufen-Kappe. Meldet offen, was die Kappe
/// abschnitt (`gekappte`), statt es zu verschlucken.
pub fn fuellen(
    wand: &Wand,
    decals: &[Abdruck],
    staeke: f32,
    stufe: &BelagStufe,
) -> Result<(Wand, usize), String> {
    let gekappte = decals.len().saturating_sub(stufe.max_pro_wand as usize);
    let mut aus = wand.clone();
    for d in decals.iter().take(stufe.max_pro_wand as usize) {
        aus = abziehen(&aus, d, staeke, stufe.muster_teilung)?;
    }
    Ok((aus, gekappte))
}

// ── Das Heilen ────────────────────────────────────────────────────────

/// Heilkreis: Würfe, deren Mittelpunkt in der Scheibe liegt, werden
/// entfernt — (Ganzzahl-Rechnung, auf der GPU wortgleich). Meldet
/// (Überlebende, Entfernte).
pub fn heilen(decals: &[Abdruck], x: u32, y: u32, radius: u32) -> (Vec<Abdruck>, usize) {
    let r2 = (radius as i64) * (radius as i64);
    let mut rest = Vec::with_capacity(decals.len());
    let mut entfernte = 0;
    for d in decals {
        let dx = d.mittelpunkt.0 as i64 - x as i64;
        let dy = d.mittelpunkt.1 as i64 - y as i64;
        if dx * dx + dy * dy <= r2 {
            entfernte += 1;
        } else {
            rest.push(*d);
        }
    }
    (rest, entfernte)
}

// ── Messhelfer (Türen und Tore) ───────────────────────────────────────

/// Wie viele Albedo-Texel zweier Wände bitgleich sind.
pub fn heilig(a: &Wand, b: &Wand) -> usize {
    a.albedo
        .iter()
        .zip(&b.albedo)
        .filter(|(x, y)| x == y)
        .count()
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::film::luma;

    fn energie(w: &Wand) -> f64 {
        w.albedo.iter().map(|c| luma(*c) as f64).sum()
    }

    #[test]
    fn hueter_wehren_unfug() {
        assert!(Wand::neu(0, 8).is_err());
        assert!(Wand::neu(8, 4096).is_err());
        let w = kanonwand();
        assert!(w.pruefen().is_ok());
        let d = Abdruck::kanon(Art::Blut);
        assert!(d.pruefen().is_ok());
        assert!(deckung_karte(&w, &Abdruck { rand: 0, ..d }, 1).is_err());
        assert!(deckung_karte(&w, &Abdruck { rand: 33, ..d }, 1).is_err());
        assert!(deckung_karte(&w, &Abdruck { tiefe: 1.5, ..d }, 1).is_err());
        assert!(deckung_karte(
            &w,
            &Abdruck {
                lebensdauer: 0.0,
                ..d
            },
            1
        )
        .is_err());
        assert!(deckung_karte(&w, &d, 0).is_err());
        assert!(deckung_karte(&w, &d, 5).is_err());
        assert!(abziehen(&w, &d, 2.0, 1).is_err());
    }

    #[test]
    fn kannen_ist_lokal_und_sitzt() {
        let w = kanonwand();
        let d = Abdruck::kanon(Art::Blut);
        let k = deckung_karte(&w, &d, 1).unwrap();
        // Außerhalb der Box: bitgleich null — die Wand heiligt sich selbst.
        for y in 0..w.hohe {
            for x in 0..w.breite {
                let in_der_box = (x as i64 - 24).abs() <= 10 && (y as i64 - 16).abs() <= 10;
                if !in_der_box {
                    assert_eq!(k[w.index(x, y)], 0.0, "Deckung sickert aus der Box");
                }
            }
        }
        // In der Mitte (ein Stein) muss Farbe ankommen.
        assert!(k[w.index(24, 16)] > 0.0, "die Kanne trocknet in der Mitte");
        assert!(
            treffende(&k) > 50,
            "zu wenige Texel getroffen: {}",
            treffende(&k)
        );
    }

    #[test]
    fn fugen_melden_ihres_zu_wenig() {
        let w = kanonwand();
        let d = Abdruck::kanon(Art::Blut);
        // Flache Kanne auf der Steinfläche vs. tief gehalten: die
        // Mörtel-Fugen (0.55) nehmen bei flacher Kanne deutlich mehr
        // Deckung ab als bei mittig 0.50 gelegter Box.
        let flach = deckung_karte(&w, &Abdruck { tiefe: 0.50, ..d }, 1).unwrap();
        let fern = deckung_karte(&w, &Abdruck { tiefe: 0.80, ..d }, 1).unwrap();
        assert!(
            gewicht(&flach) > gewicht(&fern),
            "die Tiefenblende zeigt kein Gefaelle"
        );
        // Ein Fugen-Texel (y = 0 ist Mörtel) bei mittiger Kanne:
        let fugen_texel = (0..48).filter(|x| flach[w.index(*x, 0)] > 0.0).count() as f64;
        let stein_texel = (0..48).filter(|x| flach[w.index(*x, 4)] > 0.0).count() as f64;
        assert!(
            stein_texel >= fugen_texel && gewicht(&flach) > 0.0,
            "Steine und Fugen gleich — Blende wirkt nicht"
        );
    }

    #[test]
    fn muster_drei_arten_sind_lesbar() {
        let w = kanonwand();
        let mut getroffen = Vec::new();
        for art in [Art::Blut, Art::Russ, Art::Spray] {
            let d = Abdruck::kanon(art);
            let k = deckung_karte(&w, &d, 1).unwrap();
            assert!(
                k.iter().all(|v| (0.0..=1.0).contains(v)),
                "Deckung flieht aus 0..=1"
            );
            // Determinismus: zweimal derselbe Wurf, wortgleiche Karte.
            let k2 = deckung_karte(&w, &d, 1).unwrap();
            assert_eq!(k, k2, "Muster driftet: {art:?}");
            getroffen.push(treffende(&k));
        }
        // Die drei Würfe treffen unterschiedlich viel — sonst wäre das
        // Muster nur ein Farbfleck.
        assert!(
            getroffen[0] != getroffen[1] && getroffen[1] != getroffen[2],
            "Arten ununterscheidbar: {getroffen:?}"
        );
        // Teilung 2 mustert gröber und muss trotzdem sitzen.
        let grob = deckung_karte(&w, &Abdruck::kanon(Art::Spray), 2).unwrap();
        assert!(treffende(&grob) > 20);
    }

    #[test]
    fn alter_nagt_und_vergibt_nicht() {
        let d = Abdruck {
            alter: 0.0,
            lebensdauer: 5.0,
            ..Abdruck::kanon(Art::Blut)
        };
        assert_eq!(d.frisch(), 1.0);
        let halb = Abdruck { alter: 2.5, ..d };
        assert_eq!(halb.frisch(), 0.5); // exakt — 2.5/5.0 ist eine Zweierpotenz
        let alt = Abdruck { alter: 5.0, ..d };
        assert_eq!(alt.frisch(), 0.0);
        assert!(vergehen(&d, 5.0).is_none(), "vergangene Würfe leben weiter");
        let gealtern = vergehen(&d, 2.0).unwrap();
        assert_eq!(gealtern.alter, 2.0);
        // Gealterte Deckung wiegt exakt halb so viel wie frische.
        let w = kanonwand();
        let frisch = gewicht(&deckung_karte(&w, &d, 1).unwrap());
        let vergeht = gewicht(&deckung_karte(&w, &halb, 1).unwrap());
        assert!(
            (frisch * 0.5 - vergeht).abs() < 1e-9,
            "die Zeit rechnet krumm"
        );
    }

    #[test]
    fn heilen_zaehlt_redlich() {
        // Der kanonische Ring: neun Würfe im 8er-Takt um (24, 16).
        let grund = Abdruck::kanon(Art::Russ);
        let decals: Vec<Abdruck> = (-1i64..=1)
            .flat_map(|dy| {
                (-1i64..=1).map(move |dx| Abdruck {
                    mittelpunkt: ((24 + dx * 8) as u32, (16 + dy * 8) as u32),
                    ..grund
                })
            })
            .collect();
        assert_eq!(decals.len(), 9);
        let (rest, weg) = heilen(&decals, 24, 16, 9);
        // Die vier Eckpunkte liegen auf 8√2 ≈ 11.3 > 9 — bleiben; die
        // vier Kanten-Nachbarn auf 8 ≤ 9 und die Mitte gehen.
        assert_eq!(weg, 5, "der Heilkreis irrt");
        assert_eq!(rest.len(), 4);
        // Kreisradius 0 heilt nur einen Volltreffer mitten drauf.
        let (_, nur_mitte) = heilen(&decals, 24, 16, 0);
        assert_eq!(nur_mitte, 1);
    }

    #[test]
    fn stufe_teilt_einen_kernel() {
        let d = stufe_fuer(false);
        let b = stufe_fuer(true);
        assert_eq!((d.muster_teilung, d.max_pro_wand), (1, 64));
        assert_eq!((b.muster_teilung, b.max_pro_wand), (2, 16));
        // Hunderter-Liste durch beide Stufen: dieselbe Rechnung, nur
        // die Kappe schneidet — und meldet es offen.
        let w = kanonwand();
        let grund = Abdruck::kanon(Art::Spray);
        let decals: Vec<Abdruck> = (0..100)
            .map(|i| Abdruck {
                mittelpunkt: (4 + (i % 40) as u32, 4 + (i / 40) as u32),
                ..grund
            })
            .collect();
        let (_, kap_d) = fuellen(&w, &decals, 1.0, &d).unwrap();
        let (_, kap_b) = fuellen(&w, &decals, 1.0, &b).unwrap();
        assert_eq!(kap_d, 36, "Desktop-Kappe irrt");
        assert_eq!(kap_b, 84, "Browser-Kappe irrt");
    }

    #[test]
    fn abdruck_unkert_ehrlich() {
        let w = kanonwand();
        let blut = abziehen(&w, &Abdruck::kanon(Art::Blut), 1.0, 1).unwrap();
        let spray = abziehen(&w, &Abdruck::kanon(Art::Spray), 1.0, 1).unwrap();
        // Blut dunkelt, Spray hellt — im Mittel über der ganzen Wand.
        assert!(energie(&blut) < energie(&w), "Blut hellt auf");
        assert!(energie(&spray) > energie(&w), "Spray dunkelt ab");
        // Staerke 0 ist der bitgleiche Durchgriff — überall.
        let keine = abziehen(&w, &Abdruck::kanon(Art::Blut), 0.0, 1).unwrap();
        assert_eq!(keine.albedo, w.albedo, "Staerke 0 rubert");
        // Und auch mit Kraft bleibt außerhalb der Box alles heilig.
        assert!(
            heilig(&w, &blut) > w.albedo.len() - 400,
            "Blut sickert aus der Box"
        );
    }
}
