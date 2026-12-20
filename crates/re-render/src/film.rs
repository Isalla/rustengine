//! Film-Kästchen — die Nach-Kette kriegt den Look (M18, Kiste 6:
//! „bloom first, then depth of field and motion blur,
//! vignette/grain/edge tints — plus an FXAA-class web floor").
//!
//! Fünf Pixel-Pässe, jeder ein zustandsloser Kern über einem
//! [`Bild`], jeder in `re-wgpu/film.wgsl` Zug-für-Zug gespiegelt:
//!
//! * [`bloom`] — Leuchtpass (Schwelle gegen Luma) und ein
//!   separabler Zelt-Weichzeichner, verstärkt aufs Original;
//! * [`unschaerfe`] — Tiefenunschärfe: Kreis der Unschärfe aus
//!   `|tiefe - fokus| · skala` (ganzzahlig abgestuft), Kasten-Mittel
//!   über der Scheibe; in der Fokalebene bleibt das Bild bitgleich;
//! * [`zug`] — Bewegungsunschärfe: gleiche Taps entlang der
//!   Geschwindigkeit, bilinear abgetastet;
//! * [`rand`] — der Kantenauftritt: Vignette, deterministisches Korn
//!   (bijektiver [`crate::pt::hash32`]-Strom, auf der GPU wortgleich)
//!   und chromatische Aberration;
//! * [`fxaa`] — der Web-Boden: Kantenerkennung über fünf Luma-Nachbarn,
//!   beidseitige Tastrichtung, A/B-Auswahl — in glatten Flächen
//!   bitgleicher Durchgriff, gemildertes kann niemand behaupten.
//!
//! Die Treppe kodifiziert [`stufe_fuer`]: Desktop fährt das volle
//! Kästchen ohne FXAA (die Schärfe-Kette übernimmt), der Browser
//! stellt den Bloom schmal, lässt DoF und Zug weg und schaltet den
//! FXAA-Boden an — derselbe Kernel, redlich gestuft, kein versteckter
//! Zweitkernel.
//!
//! Alle Pässe sind rein arithmetisch (Add, Mul, Div, Clamp, Floor,
//! Ganzzahl-Hash) — kein Transzendenter verfälscht einen Stempel,
//! und die Zug-Ordnung ist Teil des Vertrags: der WGSL-Spiegel
//! (`FilmGpu`) geht jede Summe in derselben Reihenfolge.

use crate::pt::{hash32, unif};

// ── Das Bild ──────────────────────────────────────────────────────────

/// Ein RGB-Bild Zeile für Zeile: Texel `y * breite + x`.
#[derive(Clone, Debug)]
pub struct Bild {
    pub breite: u32,
    pub hohe: u32,
    pub texel: Vec<[f32; 3]>,
}

impl Bild {
    /// Neues Bild, dunkel gefüllt.
    pub fn neu(breite: u32, hohe: u32, rand: [f32; 3]) -> Result<Self, String> {
        if !(4..=2048).contains(&breite) || !(4..=2048).contains(&hohe) {
            return Err("film: Breite und Hoehe müssen zwischen 4 und 2048 liegen".into());
        }
        Ok(Self {
            breite,
            hohe,
            texel: vec![rand; (breite * hohe) as usize],
        })
    }

    #[inline]
    pub fn index(&self, x: u32, y: u32) -> usize {
        (y * self.breite + x) as usize
    }

    /// Texel mit Klemmung an den Rand — der Rand wiederholt sich.
    #[inline]
    pub fn klemm(&self, x: u32, y: u32) -> [f32; 3] {
        self.texel[self.index(x.min(self.breite - 1), y.min(self.hohe - 1))]
    }

    /// Prüft Maße und Länge; Err statt Ratens.
    pub fn pruefen(&self) -> Result<(), String> {
        if !(4..=2048).contains(&self.breite) || !(4..=2048).contains(&self.hohe) {
            return Err("film: Breite und Hoehe müssen zwischen 4 und 2048 liegen".into());
        }
        if self.texel.len() != (self.breite * self.hohe) as usize {
            return Err(format!(
                "film: Bild hat {} Texel, erwartet {}",
                self.texel.len(),
                self.breite * self.hohe
            ));
        }
        Ok(())
    }
}

/// Referenz-Szene der Nacht: ein dunkles Schachbrett mit zwei
/// Lampenreihen — HDR, damit die Leuchtschwelle zu beißen hat.
pub fn nachtgrund() -> Bild {
    let breite = 48;
    let hohe = 32;
    let mut texel = Vec::with_capacity((breite * hohe) as usize);
    for y in 0..hohe {
        for x in 0..breite {
            let dunkel = if (x / 4 + y / 4) % 2 == 0 { 0.06 } else { 0.02 };
            let c = if x % 16 == 8 && y % 16 == 8 {
                [3.2, 2.4, 1.6] // Lampe
            } else if x % 16 == 2 && y % 16 == 13 {
                [1.8, 1.8, 2.6] // kühle Laterne
            } else {
                [dunkel, dunkel, dunkel * 1.25]
            };
            texel.push(c);
        }
    }
    Bild {
        breite,
        hohe,
        texel,
    }
}

/// Referenz-Tiefenrampe: links nah (0), rechts fern (1).
pub fn tiefenrampe(bild: &Bild) -> Vec<f32> {
    let n = (bild.breite * bild.hohe) as usize;
    let mut t = vec![0.0f32; n];
    for (i, slot) in t.iter_mut().enumerate() {
        let x = (i as u32) % bild.breite;
        *slot = (x as f32 + 0.5) / bild.breite as f32;
    }
    t
}

/// Scherendes Geschwindigkeitsfeld:nur in x, je Zeile stärker.
pub fn schergesch(bild: &Bild, staerke: f32) -> Vec<[f32; 2]> {
    let n = (bild.breite * bild.hohe) as usize;
    let mut g = vec![[0.0f32; 2]; n];
    for (i, slot) in g.iter_mut().enumerate() {
        let y = (i as u32) / bild.breite;
        *slot = [staerke * (y as f32 - bild.hohe as f32 * 0.5) * 0.25, 0.0];
    }
    g
}

/// Referenz-Treppe für den FXAA-Boden: diagonale Schwarz-Weiß-Stufen
/// nebst einem glatten weißen Block (Durchgriff-Beweis).
pub fn treppenbild() -> Bild {
    let breite = 40;
    let hohe = 40;
    let mut texel = Vec::with_capacity((breite * hohe) as usize);
    for y in 0..hohe {
        for x in 0..breite {
            let c = if x >= 28 && y < 10 {
                [1.0, 1.0, 1.0] // glatte Fläche
            } else if x >= 28 || y < 10 {
                [0.0, 0.0, 0.0]
            } else if (x + y / 3) % 3 < 1 {
                [1.0, 1.0, 1.0]
            } else {
                [0.0, 0.0, 0.0]
            };
            texel.push(c);
        }
    }
    Bild {
        breite,
        hohe,
        texel,
    }
}

// ── Stufen ────────────────────────────────────────────────────────────

/// Die Treppe des Film-Kästchens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilmStufe {
    /// Zelt-Radius des Blooms (5 voll, 3 schmal).
    pub bloom_rand: u32,
    /// Backt der Bloom in halber Auflösung? (Browser: ja — hier als
    /// Faktor kodiert, der Kern selbst rechnet in Zielauflösung.)
    pub halb_aufloesung: bool,
    pub schaerfe_an: bool,
    pub zug_an: bool,
    pub korn_an: bool,
    /// FXAA-Boden der Glättungsstufe (nur Browser an).
    pub fxaa_an: bool,
}

/// Desktop fährt das volle Kästchen ohne FXAA, der Browser den
/// schmalen Bloom mit FXAA-Boden — ein Kernel, zwei Stellungen.
pub fn stufe_fuer(browser: bool) -> FilmStufe {
    if browser {
        FilmStufe {
            bloom_rand: 3,
            halb_aufloesung: true,
            schaerfe_an: false,
            zug_an: false,
            korn_an: true,
            fxaa_an: true,
        }
    } else {
        FilmStufe {
            bloom_rand: 5,
            halb_aufloesung: false,
            schaerfe_an: true,
            zug_an: true,
            korn_an: true,
            fxaa_an: false,
        }
    }
}

// ── Bausteine (Vertrag mit film.wgsl) ─────────────────────────────────

/// Luma — dieselben Koeffizienten, dieselbe Reihenfolge auf beiden
/// Seiten der Spiegelung.
#[inline]
pub fn luma(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

/// Leuchtpass: alles unter der Schwelle erlischt bitgleich null,
/// der Rest skaliert auf die Überhöhe.
#[inline]
pub fn leuchtpass(c: [f32; 3], schwelle: f32) -> [f32; 3] {
    let l = luma(c);
    if l <= schwelle {
        return [0.0, 0.0, 0.0];
    }
    let k = (l - schwelle) / l;
    [c[0] * k, c[1] * k, c[2] * k]
}

/// Bilinearer Abzug mit Randklemmung — Zug- und Korn-Pass tasten
/// durch ihn ab; die Mischreihenfolge ist Teil des Vertrags.
#[inline]
pub fn abzug(bild: &Bild, fx: f32, fy: f32) -> [f32; 3] {
    let gx = fx.clamp(0.0, bild.breite as f32 - 1.0);
    let gy = fy.clamp(0.0, bild.hohe as f32 - 1.0);
    let x0 = gx.floor() as u32;
    let y0 = gy.floor() as u32;
    let x1 = (x0 + 1).min(bild.breite - 1);
    let y1 = (y0 + 1).min(bild.hohe - 1);
    let tx = gx - x0 as f32;
    let ty = gy - y0 as f32;
    let a0 = bild.klemm(x0, y0);
    let a1 = bild.klemm(x1, y0);
    let b0 = bild.klemm(x0, y1);
    let b1 = bild.klemm(x1, y1);
    let mut out = [0.0f32; 3];
    for k in 0..3 {
        let o =
            (a0[k] * (1.0 - tx) + a1[k] * tx) * (1.0 - ty) + (b0[k] * (1.0 - tx) + b1[k] * tx) * ty;
        out[k] = o;
    }
    out
}

/// Kornwert des Pixels: bijektiver Hash, [−1,1] in drei exakten
/// Schritten — die GPU rechnet mit denselben Ganzzahlworten.
#[inline]
pub fn korn_wert(saat: u32, x: u32, y: u32) -> f32 {
    let h = hash32(
        saat ^ (x
            .wrapping_mul(374761393)
            .wrapping_add(y.wrapping_mul(668265263))),
    );
    unif(h) * 2.0 - 1.0
}

// ── Die fünf Pässe ────────────────────────────────────────────────────

fn rand_pruefung(rand: u32, oben: u32) -> Result<(), String> {
    if !(1..=oben).contains(&rand) {
        return Err(format!("film: Radius muss zwischen 1 und {oben} liegen"));
    }
    Ok(())
}

/// Horizontaler Leucht-Zelt-Pass (Bloom-Hälfte 1): je Pixel der
/// Zeilen-Auszug des Leuchtpasses mit Dreiecksgewichten.
pub fn tent_waagerecht(bild: &Bild, schwelle: f32, rand: u32) -> Result<Bild, String> {
    bild.pruefen()?;
    rand_pruefung(rand, 16)?;
    if !schwelle.is_finite() || !(0.0..=100.0).contains(&schwelle) {
        return Err("film: 'schwelle' muss zwischen 0 und 100 liegen".into());
    }
    let n = (rand + 1) as f32;
    let norm = n * n;
    let mut aus = Bild::neu(bild.breite, bild.hohe, [0.0; 3])?;
    for y in 0..bild.hohe {
        for x in 0..bild.breite {
            let mut summe = [0.0f32; 3];
            for i in 0..=rand {
                let d = i as i64 - rand as i64;
                let sx = (x as i64 + d).clamp(0, bild.breite as i64 - 1) as u32;
                let w = (rand + 1 - d.unsigned_abs() as u32) as f32;
                let c = leuchtpass(bild.klemm(sx, y), schwelle);
                summe[0] += c[0] * w;
                summe[1] += c[1] * w;
                summe[2] += c[2] * w;
            }
            let idx = aus.index(x, y);
            aus.texel[idx] = [summe[0] / norm, summe[1] / norm, summe[2] / norm];
        }
    }
    Ok(aus)
}

/// Vertikaler Zelt-Pass über dem Waagerechten (Bloom-Hälfte 2).
pub fn tent_senkrecht(zw: &Bild, rand: u32) -> Result<Bild, String> {
    zw.pruefen()?;
    rand_pruefung(rand, 16)?;
    let n = (rand + 1) as f32;
    let norm = n * n;
    let mut aus = Bild::neu(zw.breite, zw.hohe, [0.0; 3])?;
    for y in 0..zw.hohe {
        for x in 0..zw.breite {
            let mut summe = [0.0f32; 3];
            for i in 0..=rand {
                let d = i as i64 - rand as i64;
                let sy = (y as i64 + d).clamp(0, zw.hohe as i64 - 1) as u32;
                let w = (rand + 1 - d.unsigned_abs() as u32) as f32;
                let c = zw.texel[x as usize + sy as usize * zw.breite as usize];
                summe[0] += c[0] * w;
                summe[1] += c[1] * w;
                summe[2] += c[2] * w;
            }
            let idx = aus.index(x, y);
            aus.texel[idx] = [summe[0] / norm, summe[1] / norm, summe[2] / norm];
        }
    }
    Ok(aus)
}

/// Verstärken: Original + Bloom · Stärke.
pub fn verstaerken(bild: &Bild, bloom: &Bild, staeke: f32) -> Result<Bild, String> {
    bild.pruefen()?;
    bloom.pruefen()?;
    if bild.breite != bloom.breite || bild.hohe != bloom.hohe {
        return Err("film: Bloom und Bild müssen dieselbe Masse haben".into());
    }
    if !staeke.is_finite() || !(0.0..=4.0).contains(&staeke) {
        return Err("film: 'staeke' muss zwischen 0 und 4 liegen".into());
    }
    let mut aus = Bild::neu(bild.breite, bild.hohe, [0.0; 3])?;
    for i in 0..aus.texel.len() {
        let a = bild.texel[i];
        let b = bloom.texel[i];
        aus.texel[i] = [
            a[0] + b[0] * staeke,
            a[1] + b[1] * staeke,
            a[2] + b[2] * staeke,
        ];
    }
    Ok(aus)
}

/// Der Bloom-Pass: Leuchtpass, Zelt-Kreuz, Verstärkung.
pub fn bloom(bild: &Bild, schwelle: f32, rand: u32, staeke: f32) -> Result<Bild, String> {
    let wa = tent_waagerecht(bild, schwelle, rand)?;
    let se = tent_senkrecht(&wa, rand)?;
    verstaerken(bild, &se, staeke)
}

/// Tiefenunschärfe: Scheibenradius `floor(|tiefe − fokus| · skala)`,
/// gedeckelt, Kasten-Mittel in Zug-Reihenfolge (dy außen, dx innen).
/// In der Fokalebene (Radius 0) bleibt jedes Texel bitgleich.
pub fn unschaerfe(
    bild: &Bild,
    tiefe: &[f32],
    fokus: f32,
    skala: f32,
    max_rand: u32,
) -> Result<Bild, String> {
    bild.pruefen()?;
    if tiefe.len() != bild.texel.len() {
        return Err(format!(
            "film: Tiefe hat {} Worte, erwartet {}",
            tiefe.len(),
            bild.texel.len()
        ));
    }
    if !fokus.is_finite()
        || !skala.is_finite()
        || !(0.0..=1.0).contains(&fokus)
        || !(0.0..=16.0).contains(&skala)
    {
        return Err("film: 'fokus' muss in 0..=1, 'skala' in 0..=16 liegen".into());
    }
    if !(0..=16).contains(&max_rand) {
        return Err("film: 'max_rand' muss zwischen 0 und 16 liegen".into());
    }
    let mut aus = Bild::neu(bild.breite, bild.hohe, [0.0; 3])?;
    for y in 0..bild.hohe {
        for x in 0..bild.breite {
            let i = bild.index(x, y);
            let coc = (tiefe[i] - fokus).abs() * skala;
            let r = if coc >= 1.0 {
                (coc as u32).min(max_rand)
            } else {
                0
            };
            if r == 0 {
                aus.texel[i] = bild.texel[i];
                continue;
            }
            let mut summe = [0.0f32; 3];
            for dy in -(r as i64)..=(r as i64) {
                for dx in -(r as i64)..=(r as i64) {
                    let c = bild.klemm(
                        (x as i64 + dx).clamp(0, bild.breite as i64 - 1) as u32,
                        (y as i64 + dy).clamp(0, bild.hohe as i64 - 1) as u32,
                    );
                    summe[0] += c[0];
                    summe[1] += c[1];
                    summe[2] += c[2];
                }
            }
            let n = ((2 * r + 1) * (2 * r + 1)) as f32;
            aus.texel[i] = [summe[0] / n, summe[1] / n, summe[2] / n];
        }
    }
    Ok(aus)
}

/// Bewegungsunschärfe: `schritte + 1` gleich schwere bilineare Taps
/// entlang der Geschwindigkeit zurück; Tap 0 ist das Pixel selbst.
pub fn zug(bild: &Bild, gesch: &[[f32; 2]], schritte: u32) -> Result<Bild, String> {
    bild.pruefen()?;
    if gesch.len() != bild.texel.len() {
        return Err(format!(
            "film: Geschwindigkeit hat {} Worte, erwartet {}",
            gesch.len(),
            bild.texel.len()
        ));
    }
    rand_pruefung(schritte, 16)?;
    let n = (schritte + 1) as f32;
    let mut aus = Bild::neu(bild.breite, bild.hohe, [0.0; 3])?;
    for y in 0..bild.hohe {
        for x in 0..bild.breite {
            let i = bild.index(x, y);
            let v = gesch[i];
            let mut summe = [0.0f32; 3];
            for t in 0..=schritte {
                let f = t as f32 / schritte as f32;
                let c = abzug(bild, x as f32 - v[0] * f, y as f32 - v[1] * f);
                summe[0] += c[0];
                summe[1] += c[1];
                summe[2] += c[2];
            }
            aus.texel[i] = [summe[0] / n, summe[1] / n, summe[2] / n];
        }
    }
    Ok(aus)
}

/// Der Kantenauftritt: erst chromatische Aberration (radiale
/// Kanalverschiebung), dann Vignette, dann Korn. Mit `aberration` 0
/// bleibt die Mitte bitgleich, mit `stoerung` 0 und `korn` 0 bleibt
/// alles bitgleich — jede Zutat ist ehrlich abschaltbar.
pub fn rand(
    bild: &Bild,
    stoerung: f32,
    korn: f32,
    saat: u32,
    aberration: f32,
) -> Result<Bild, String> {
    bild.pruefen()?;
    for (n, v) in [
        ("stoerung", stoerung),
        ("korn", korn),
        ("aberration", aberration),
    ] {
        if !v.is_finite() || !(0.0..=1.0).contains(&v) {
            return Err(format!("film: '{n}' muss zwischen 0 und 1 liegen"));
        }
    }
    let cx = (bild.breite - 1) as f32 * 0.5;
    let cy = (bild.hohe - 1) as f32 * 0.5;
    let hx = cx.max(1.0);
    let hy = cy.max(1.0);
    let mut aus = Bild::neu(bild.breite, bild.hohe, [0.0; 3])?;
    for y in 0..bild.hohe {
        for x in 0..bild.breite {
            let fx = x as f32;
            let fy = y as f32;
            let nx = fx - cx;
            let ny = fy - cy;
            let rr = (nx / hx) * (nx / hx) + (ny / hy) * (ny / hy);
            let c = if aberration == 0.0 {
                bild.klemm(x, y)
            } else {
                let s = aberration * rr * 0.25;
                let r = abzug(bild, cx + nx * (1.0 + s), cy + ny * (1.0 + s));
                let g = abzug(bild, cx + nx, cy + ny);
                let b = abzug(bild, cx + nx * (1.0 - s), cy + ny * (1.0 - s));
                [r[0], g[1], b[2]]
            };
            let v = 1.0 - stoerung * rr.min(1.0);
            let g = korn_wert(saat, x, y) * korn;
            let i = bild.index(x, y);
            aus.texel[i] = [c[0] * v + g, c[1] * v + g, c[2] * v + g];
        }
    }
    Ok(aus)
}

// FXAA-Konstanten des Bodens (Konsole-Klasse): Spannschwellen,
// Reduce-Faktor, Schritt-Deckel — Vertrag mit film.wgsl.
const FXAA_SPANN_MIN: f32 = 0.0078125;
const FXAA_SPANN: f32 = 0.125;
const FXAA_REDUCE: f32 = 0.125; // 1/8, als Produkt mit 0.25
const FXAA_MIN_SPANN: f32 = 0.0078125; // 1/128
const FXAA_SCHRITT: f32 = 8.0;

/// Der FXAA-Boden: fünf Luma-Nachbarn messen die Kantenspanne;
/// innerhalb der Schwellen bleibt das Texel bitgleich (Durchgriff),
/// sonst tastet der Pass entlang der Kante und wählt A oder B.
pub fn fxaa(bild: &Bild) -> Result<Bild, String> {
    bild.pruefen()?;
    let mut aus = Bild::neu(bild.breite, bild.hohe, [0.0; 3])?;
    for y in 0..bild.hohe {
        for x in 0..bild.breite {
            let m = bild.klemm(x, y);
            let l_m = luma(m);
            let l_n = luma(bild.klemm(x, y.saturating_sub(1)));
            let l_s = luma(bild.klemm(x, (y + 1).min(bild.hohe - 1)));
            let l_w = luma(bild.klemm(x.saturating_sub(1), y));
            let l_e = luma(bild.klemm((x + 1).min(bild.breite - 1), y));
            let span_min = l_m.min(l_n.min(l_s).min(l_w.min(l_e)));
            let span_max = l_m.max(l_n.max(l_s).max(l_w.max(l_e)));
            let spanne = span_max - span_min;
            if spanne < FXAA_SPANN_MIN.max(span_max * FXAA_SPANN) {
                let ai = aus.index(x, y);
                aus.texel[ai] = m; // bitgleicher Durchgriff
                continue;
            }
            let l_nw = luma(bild.klemm(x.saturating_sub(1), y.saturating_sub(1)));
            let l_ne = luma(bild.klemm((x + 1).min(bild.breite - 1), y.saturating_sub(1)));
            let l_sw = luma(bild.klemm(x.saturating_sub(1), (y + 1).min(bild.hohe - 1)));
            let l_se = luma(bild.klemm((x + 1).min(bild.breite - 1), (y + 1).min(bild.hohe - 1)));
            let dir_x = -((l_nw + l_ne) - (l_sw + l_se));
            let dir_y = (l_nw + l_sw) - (l_ne + l_se);
            let reduce = (l_nw + l_ne + l_sw + l_se) * (0.25 * FXAA_REDUCE);
            let dir_reduce = reduce.max(FXAA_MIN_SPANN);
            let rcp = 1.0 / (dir_x.abs().min(dir_y.abs()) + dir_reduce);
            // Schrittweite in Pixelkoordinaten (Vertrag mit film.wgsl):
            // dir mal reziproker Untergrenze, pro Achse auf +-8 gedeckelt.
            let dx = (dir_x * rcp).clamp(-FXAA_SCHRITT, FXAA_SCHRITT);
            let dy = (dir_y * rcp).clamp(-FXAA_SCHRITT, FXAA_SCHRITT);
            let a = abzug(
                bild,
                x as f32 + dx * (1.0 / 3.0 - 0.5),
                y as f32 + dy * (1.0 / 3.0 - 0.5),
            );
            let b = abzug(
                bild,
                x as f32 + dx * (2.0 / 3.0 - 0.5),
                y as f32 + dy * (2.0 / 3.0 - 0.5),
            );
            let mut rgb_a = [0.0f32; 3];
            for k in 0..3 {
                rgb_a[k] = 0.5 * (a[k] + b[k]);
            }
            let c = abzug(bild, x as f32 + dx * -0.5, y as f32 + dy * -0.5);
            let d = abzug(bild, x as f32 + dx * 0.5, y as f32 + dy * 0.5);
            let mut rgb_b = [0.0f32; 3];
            for k in 0..3 {
                rgb_b[k] = rgb_a[k] * 0.5 + 0.25 * (c[k] + d[k]);
            }
            let l_b = luma(rgb_b);
            let i = bild.index(x, y);
            aus.texel[i] = if l_b < span_min || l_b > span_max {
                rgb_a
            } else {
                rgb_b
            };
        }
    }
    Ok(aus)
}

/// Zwischenwerte: Texel mit mittlerer Luma — an reine Schwarz-Weiß-
/// Treppen kann nur ein Weichzeichner herankommen; der Glättungsboden
/// muss sie mehren.
pub fn zwischen(bild: &Bild) -> usize {
    bild.texel
        .iter()
        .filter(|c| {
            let l = luma(**c);
            l > 0.05 && l < 0.95
        })
        .count()
}

/// Kantigkeit: Paare benachbarter Texel mit Luma-Sprung über der
/// Schwelle — das Maß, das der FXAA-Boden messbar senken muss.
pub fn kantig(bild: &Bild, schwelle: f32) -> usize {
    let mut n = 0;
    for y in 0..bild.hohe {
        for x in 0..bild.breite {
            let l = luma(bild.texel[x as usize + y as usize * bild.breite as usize]);
            if x + 1 < bild.breite {
                let r = luma(bild.texel[x as usize + 1 + y as usize * bild.breite as usize]);
                if (r - l).abs() > schwelle {
                    n += 1;
                }
            }
            if y + 1 < bild.hohe {
                let u = luma(bild.texel[x as usize + (y as usize + 1) * bild.breite as usize]);
                if (u - l).abs() > schwelle {
                    n += 1;
                }
            }
        }
    }
    n
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn flaeche(breite: u32, hohe: u32, mut f: impl FnMut(u32, u32) -> [f32; 3]) -> Bild {
        let mut texel = Vec::with_capacity((breite * hohe) as usize);
        for y in 0..hohe {
            for x in 0..breite {
                texel.push(f(x, y));
            }
        }
        Bild {
            breite,
            hohe,
            texel,
        }
    }

    #[test]
    fn hueter_wehren_unfug() {
        assert!(Bild::neu(0, 8, [0.0; 3]).is_err());
        assert!(Bild::neu(8, 4096, [0.0; 3]).is_err());
        let b = nachtgrund();
        assert!(b.pruefen().is_ok());
        let kaputt = Bild {
            breite: 8,
            hohe: 8,
            texel: vec![[0.0; 3]; 7],
        };
        assert!(kaputt.pruefen().is_err());
        assert!(bloom(&b, 1.0, 0, 1.0).is_err());
        assert!(bloom(&b, 1.0, 17, 1.0).is_err());
        assert!(bloom(&b, 1.0, 3, 9.0).is_err());
        assert!(unschaerfe(&b, &[0.5; 7], 0.5, 4.0, 2).is_err());
        assert!(zug(&b, &[[0.0; 2]; 7], 2).is_err());
        assert!(rand(&b, 2.0, 0.0, 7, 0.0).is_err());
    }

    #[test]
    fn stufe_treppt_redlich() {
        let d = stufe_fuer(false);
        let b = stufe_fuer(true);
        assert!(!d.fxaa_an && b.fxaa_an, "der Boden gehoert dem Browser");
        assert!(d.schaerfe_an && d.zug_an && !b.schaerfe_an && !b.zug_an);
        assert_eq!(d.bloom_rand, 5);
        assert_eq!(b.bloom_rand, 3);
        assert!(b.halb_aufloesung && !d.halb_aufloesung);
        assert!(d.korn_an && b.korn_an, "Korn ist billig — beide Stufen");
    }

    #[test]
    fn bloom_hellt_um_die_lampe() {
        let b = nachtgrund();
        let v = bloom(&b, 1.0, 3, 1.0).unwrap();
        // Neben einer Lampe wird es heller, in der fernsten Ecke nicht.
        let i = b.index(9, 8); // direkt rechts der Lampe bei (8,8)
        assert!(v.texel[i][0] > b.texel[i][0] + 0.01, "Bloom bleibt dunkel");
        let ecke = b.index(47, 31); // weit von jeder Lampe
        assert_eq!(v.texel[ecke], b.texel[ecke]);
        // Die Lampe selbst bleibt die hellste Stelle nicht — sie darf
        // wachsen, aber das Bild muss insgesamt naeher an die Weiße.
        let vor: f32 = b.texel.iter().map(|c| luma(*c)).sum();
        let nach: f32 = v.texel.iter().map(|c| luma(*c)).sum();
        assert!(nach > vor, "Bloom schluckt Energie");
    }

    #[test]
    fn schaerfe_laesst_die_fokalebene_heilig() {
        let b = nachtgrund();
        let t = tiefenrampe(&b);
        let fokus = 0.5;
        let v = unschaerfe(&b, &t, fokus, 4.0, 3).unwrap();
        // Bei skala 4 bleibt die Kolonne mit |tiefe-0.5| < 0.25 scharf:
        // Tiefe = (x+0.5)/48 — bei x = 22..=25 ist coc < 1.
        for x in 22..=25 {
            for y in 0..b.hohe {
                assert_eq!(
                    v.texel[b.index(x, y)],
                    b.texel[b.index(x, y)],
                    "Fokalebene rubert"
                );
            }
        }
        // Ganz rechts (coc = 4) muss die lokale Spannweite sinken.
        let span = |bild: &Bild, x0: u32, y0: u32| -> f32 {
            let mut lo = f32::MAX;
            let mut hi = f32::MIN;
            for dy in 0..5u32 {
                for dx in 0..5u32 {
                    let l = luma(
                        bild.texel
                            [(x0 + dx) as usize + ((y0 + dy) as usize) * bild.breite as usize],
                    );
                    lo = lo.min(l);
                    hi = hi.max(l);
                }
            }
            hi - lo
        };
        assert!(
            span(&v, 40, 12) < span(&b, 40, 12),
            "Fernsaum bleibt kantig"
        );
    }

    #[test]
    fn zug_schert_nur_in_x() {
        let b = nachtgrund();
        let g = schergesch(&b, 1.0);
        let v = zug(&b, &g, 3).unwrap();
        // Ein Zeilenpaar mit Scherung: vertikale Kanten (x-Sprung)
        // werden milder, die waagrechte Mittellinie bleibt heilig
        // (Geschwindigkeit 0 bei y = hohe/2).
        let y0 = b.hohe / 2;
        for x in 0..b.breite {
            assert_eq!(
                v.texel[b.index(x, y0)],
                b.texel[b.index(x, y0)],
                "ruhe Zeile rubert"
            );
        }
        let kantig_x = |bild: &Bild, y: u32| -> f32 {
            let mut s = 0.0;
            for x in 1..bild.breite {
                let d = luma(bild.texel[bild.index(x, y)]) - luma(bild.texel[bild.index(x - 1, y)]);
                s += d.abs();
            }
            s
        };
        assert!(
            kantig_x(&v, 4) < kantig_x(&b, 4),
            "Scherung haelt die Kanten"
        );
    }

    #[test]
    fn korn_wort_getreu_und_vignette_exakt() {
        // Deterministisch und in [-1,1]; im Mittel nahe null.
        let mut sum = 0.0f64;
        for y in 0..64u32 {
            for x in 0..64u32 {
                let g = korn_wert(7, x, y);
                assert!((-1.0..=1.0).contains(&g), "Korn flieht: {g}");
                sum += g as f64;
            }
        }
        assert!(sum.abs() / 4096.0 < 0.05, "Korn driftet: {sum}");
        // Vignette ohne alles: Ecke = c * (1 - stoerung) exakt, Mitte
        // bitgleich (33er Kante — die Mitte faellt auf ein Texel).
        let b = flaeche(33, 33, |_, _| [0.5, 0.4, 0.3]);
        let v = rand(&b, 0.3, 0.0, 7, 0.0).unwrap();
        assert_eq!(v.texel[b.index(16, 16)], b.texel[b.index(16, 16)]);
        let e = v.texel[b.index(0, 0)];
        assert_eq!(e[0], 0.5 * 0.7);
        assert_eq!(e[2], 0.3 * 0.7);
        // Alles aus: bitgleiches Bild.
        let n = rand(&b, 0.0, 0.0, 7, 0.0).unwrap();
        assert_eq!(n.texel, b.texel);
    }

    #[test]
    fn fxaa_glaettet_und_laesst_glates_heilig() {
        let b = treppenbild();
        let v = fxaa(&b).unwrap();
        // Der Boden mildert die Treppe: er erfindet Zwischenwerte,
        // wo vorher nur Schwarz und Weiß war — und erfaellt sie nicht
        // bis zur Unkenntlichkeit (Kanten bleiben sitzen).
        assert!(
            zwischen(&v) > zwischen(&b),
            "FXAA bringt keine Zwischenwerte"
        );
        assert!(
            kantig(&v, 0.5) * 2 >= kantig(&b, 0.5),
            "FXAA zerfliesst die Kanten"
        );
        // Der glatte Block (x >= 28, y < 10) bleibt, wie er war —
        // Durchgriff bei Spanne null, bitgleich.
        for y in 1..9 {
            for x in 29..39 {
                assert_eq!(
                    v.texel[b.index(x, y)],
                    b.texel[b.index(x, y)],
                    "glatte Flaeche rubert"
                );
            }
        }
    }
}
