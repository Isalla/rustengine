//! Screen-Space-Glanz — Reflexion, Streuung und weiche
//! Umgebungsverdeckung (M18, Kiste 3).
//!
//! Drei Kerne, ein Marsch-Werkzeug: `spiegelung` wirft den
//! Spiegelstrahl durchs Sichtfeld (der klassisch billige
//! Screen-Space-Weg: marches im Projektionsbild, binäre
//! Nachlesung am Rand, Kanten- und Winkelaussteuerung),
//! `ausleuchtung` nimmt denselben Marsch mit Spreizung als
//! einen Schwenk Umgebungslicht (SSGI — eine Abstrahlung,
//! Gewichte handlich hart), und `dmpfen` ist die weiche
//! Umgebungsverdeckung: Scheiben-Taster aus der PCG-Kette auf
//! der Tiefenpur, linearer Rand, keine Transzendenten.
//!
//! Doktrin wie im Froxel-Kern: alles `f32` mit festgelegter
//! Auswertungs-Reihenfolge (Klammerung wie in WGSL gespiegelt —
//! `re-wgpu/glanz.wgsl`), PCG als u32-Kette (bitexakt, dieselbe
//! Regel wie in [`crate::clouds`]). Das Kabinett ([`kabinett`])
//! ist eine geschlossene Referenz-Szene (Boden + Kugel, analytisch
//! in Sichtkoordinaten) — Türen, Tore und Spiegel laufen auf ihr,
//! Zug für Zug.

use crate::gbuffer::octahedral_decode;

/// Konstante 2^32 als exaktes f32-Wort für die Hash-Normierung —
/// Division durch eine Zweierpotenz ist auf beiden Seiten exakt.
const INV_U32: f32 = 4294967296.0;

/// Ein PCG-Tritt — dieselbe u32-Kette Zug für Zug in `glanz.wgsl`
/// (Multiplikation und Addition laufen mod 2^32, bitexakt).
fn klett(h: u32) -> u32 {
    h.wrapping_mul(747796405).wrapping_add(2891336453)
}

/// Hash in `0..1` — Teilung durch eine Zweierpotenz, beidseits
/// exakt gerundet.
fn brutto(h: u32) -> f32 {
    h as f32 / INV_U32
}

/// Der Regie-Block der Screen-Space-Märsche: Bildschirm-Maß,
/// Kamera-Konstanten und die Marsch-Knöpfe. `tangens` trägt die
/// halbe Öffnung als vorberechnetes Wort — die Tür rechnet
/// `tan(fovy/2)`, der Spiegel übernimmt dasselbe Wort, keine
/// zweite Transzendente.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glanz {
    /// Breite des Bildschirms (Pixel, 8..=512).
    pub breit: u32,
    /// Höhe des Bildschirms (Pixel, 8..=512).
    pub hohe: u32,
    /// Nahe-Schnitt (0.01..=10).
    pub nah: f32,
    /// Fern-Schnitt (mindestens das Zehnfache von `nah`, ≤100000).
    pub fern: f32,
    /// `tan(fovy/2)` — vorberechnetes Wort (0.1..=5).
    pub tangens: f32,
    /// Seitenverhältnis Breite/Höhe (0.2..=5).
    pub format: f32,
    /// Marschtritte je Pixel (4..=64).
    pub schritte: u32,
    /// Letzte Marschweite in Metern (0.5..=1000).
    pub weite: f32,
    /// Haut-Dicke für die Trefferprüfung in Metern (0.01..=10).
    pub dicke: f32,
}

impl Glanz {
    /// Güteprüfung — jede Grenze mit Meldung.
    pub fn pruefen(&self) -> Result<(), String> {
        if !(8..=512).contains(&self.breit) || !(8..=512).contains(&self.hohe) {
            return Err("glanz: breit/hoch muessen zwischen 8 und 512 liegen".into());
        }
        if !(0.01..=10.0).contains(&self.nah) {
            return Err("glanz: nah muss zwischen 0.01 und 10 liegen".into());
        }
        if !(50.0..=100_000.0).contains(&self.fern) || self.fern < 10.0 * self.nah {
            return Err("glanz: fern braucht 50..=100000 und mindestens 10 x nah".into());
        }
        if !(0.1..=5.0).contains(&self.tangens) {
            return Err("glanz: tangens muss zwischen 0.1 und 5 liegen".into());
        }
        if !(0.2..=5.0).contains(&self.format) {
            return Err("glanz: format muss zwischen 0.2 und 5 liegen".into());
        }
        if !(4..=64).contains(&self.schritte) {
            return Err("glanz: schritte muessen zwischen 4 und 64 liegen".into());
        }
        if !(0.5..=1000.0).contains(&self.weite) {
            return Err("glanz: weite muss zwischen 0.5 und 1000 liegen".into());
        }
        if !(0.01..=10.0).contains(&self.dicke) {
            return Err("glanz: dicke muss zwischen 0.01 und 10 liegen".into());
        }
        Ok(())
    }
}

/// Die Treppe des Screen-Space-Glanzes (M18, Kiste 3): **Voll** läuft
/// Spiegelung und Streuung über den ganzen Schirm; **Halb** nimmt die
/// Streuung (ein Taster je Pixel) und die Dämpfung, die Spiegelung nur
/// im halben Maß; **Boden** bleibt die weiche Umgebungsverdeckung —
/// sie braucht allein das Tiefenfeld und ist damit auf jedem Adapter
/// erreichbar, der ein Depth lesen kann.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlanzStufe {
    /// Desktop: Spiegelung + Streuung + Dämpfung, voller Schirm.
    Voll,
    /// Browser bis ein Megapixel: Streuung + Dämpfung.
    Halb,
    /// Browser jenseits eines Megapixel: nur Dämpfung.
    Boden,
}

impl GlanzStufe {
    /// Der Name für Türen und Protokolle.
    pub fn name(self) -> &'static str {
        match self {
            GlanzStufe::Voll => "voll",
            GlanzStufe::Halb => "halb",
            GlanzStufe::Boden => "boden",
        }
    }
    /// Spiegelt diese Stufe den vollen Reflexionsmarsch?
    pub fn spiegelung_an(self) -> bool {
        matches!(self, GlanzStufe::Voll)
    }
    /// Trägt diese Stufe die Streuung (SSGI)?
    pub fn streuung_an(self) -> bool {
        matches!(self, GlanzStufe::Voll | GlanzStufe::Halb)
    }
    /// Dämpfung trägt jede Stufe — sie ist der Boden.
    pub fn dmpfung_an(self) -> bool {
        true
    }
}

/// Die Treppen-Regel: reine Ganzzahl-Arithmetik, kein Zustand. Auf
/// dem Desktop immer Voll; im Browser entscheidet das Schirmmaß —
/// bis 1.048.576 Pixel (ein Megapixel) Halb, darüber Boden. Größerer
/// Schirm steigt nie auf, das ist die Monotonie der Treppe.
pub fn stufe_fuer(browser: bool, breit: u32, hohe: u32) -> GlanzStufe {
    if !browser {
        return GlanzStufe::Voll;
    }
    let pixel = breit as u64 * hohe as u64;
    if pixel <= 1_048_576 {
        GlanzStufe::Halb
    } else {
        GlanzStufe::Boden
    }
}

/// Sichttiefe aus nicht-linearem Depth — Zug für Zug dieselbe
/// Klammerung wie in `deferred.wgsl` (`cinfo.near * cinfo.far /
/// (cinfo.far - depth * (cinfo.far - cinfo.near))`).
pub fn sichttiefe(d: f32, nah: f32, fern: f32) -> f32 {
    let a = nah * fern;
    let b = fern - d * (fern - nah);
    a / b
}

/// Umkehrung: lineare Sichttiefe → nicht-lineares Depth-Wort,
/// feste Klammerung — dieselbe Spur in Rust und WGSL.
fn tiefe_aus_lin(d: f32, nah: f32, fern: f32) -> f32 {
    let e = fern - nah;
    (d - nah) * fern / (d * e)
}

/// Eine Szene im Projektionsbild: Farbe, nicht-lineares Depth und
/// Normalen (Sichtkoordinaten, einheitslang) je Pixel — Zeilenmajor,
/// Länge `breit*hoch`.
#[derive(Clone, Debug, PartialEq)]
pub struct Szenefeld {
    /// RGB je Pixel, 0..=1 linear.
    pub farbe: Vec<[f32; 3]>,
    /// Nicht-lineares Depth je Pixel (0..=1, 1 = Hintergrund).
    pub tiefe: Vec<f32>,
    /// View-Feste Normale je Pixel (einheitslang; Hintergrund beliebig).
    pub normalen: Vec<[f32; 3]>,
}

/// Das Kabinett (Referenz-Szene): ein Boden auf Augenhöhe minus 1,5 m
/// und eine Kugel (Radius 2, Mittelpunkt (0, 0.2, -6)) — analytisch
/// in Sichtkoordinaten, ohne Kamera-Matrix. Normale, Tiefe und Farbe
/// sind geschlossene Ausdrücke, darum läuft jede Stufe (Tür, Kern,
/// GPU-Spiegel) auf exakt derselben Szene.
pub fn kabinett(breit: u32, hohe: u32, nah: f32, fern: f32, tangens: f32, format: f32) -> Szenefeld {
    let n = (breit * hohe) as usize;
    let mut farbe = vec![[0.0f32; 3]; n];
    let mut tiefe = vec![1.0f32; n];
    let mut normalen = vec![[0.0f32; 3]; n];
    let ta = tangens * format;
    for y in 0..hohe {
        for x in 0..breit {
            let nx = ((x as f32 + 0.5) * (2.0 / breit as f32)) - 1.0;
            let ny = 1.0 - ((y as f32 + 0.5) * (2.0 / hohe as f32));
            // Blickrichtung (Sichtkoordinaten, Z zeigt nach vorn als -Z).
            let dx = nx * ta;
            let dy = ny * tangens;
            let dl = (dx * dx + dy * dy + 1.0).sqrt();
            let (dx, dy, dz) = (dx / dl, dy / dl, -1.0 / dl);
            let k = (y * breit + x) as usize;
            // Boden bei y = -1.5.
            let mut t_boden = f32::INFINITY;
            if dy < 0.0 {
                t_boden = 1.5 / -dy;
            }
            // Kugel: |t*d - c| = r mit c = (0, 0.2, -6), r = 2.
            // b = d.c, t^2 - 2bt + (c.c - r^2) = 0 -> t = b - sqrt(b^2 - c^2).
            let cx = 0.0f32;
            let cy = 0.2f32;
            let cz = -6.0f32;
            let b = dx * cx + dy * cy + dz * cz;
            let c2 = cx * cx + cy * cy + cz * cz - 4.0;
            let disc = b * b - c2;
            let mut t_kugel = f32::INFINITY;
            if disc > 0.0 {
                let w = disc.sqrt();
                let t0 = b - w;
                if t0 > 0.0 {
                    t_kugel = t0;
                }
            }
            if t_kugel <= t_boden && t_kugel.is_finite() {
                let px = dx * t_kugel - cx;
                let py = dy * t_kugel - cy;
                let pz = dz * t_kugel - cz;
                let pl = (px * px + py * py + pz * pz).sqrt().max(1e-7);
                normalen[k] = [px / pl, py / pl, pz / pl];
                // Gespeichert wird lineare Augen-Tiefe (-z), nicht die
                // Straellaenge - dieselbe Groesse, die `sichttiefe` liefert.
                let lin = -(dz * t_kugel);
                tiefe[k] = tiefe_aus_lin(lin, nah, fern).clamp(0.0, 1.0);
                farbe[k] = [0.8, 0.25, 0.15];
            } else if t_boden.is_finite() {
                normalen[k] = [0.0, 1.0, 0.0];
                let lin = -(dz * t_boden);
                tiefe[k] = tiefe_aus_lin(lin, nah, fern).clamp(0.0, 1.0);
                farbe[k] = [0.45, 0.47, 0.5];
            }
            // sonst Himmel: tiefe 1, Farbe schwarz
        }
    }
    Szenefeld {
        farbe,
        tiefe,
        normalen,
    }
}

/// Rückgabe der Projektion: NDC → Texel (gerundetes nächstes Wort,
/// kein Mischen — CPU und GPU greifen dasselbe Element). `Some(i)`
/// innerhalb des Schirms.
fn projiziere(p: [f32; 3], g: &Glanz) -> Option<u32> {
    // p in Sichtkoordinaten, Blick nach -Z; Vorwärts-Tiefe ist -z.
    let fd = -p[2];
    if fd <= g.nah {
        return None;
    }
    let ta = g.tangens * g.format;
    let bx = p[0] / (fd * ta);
    let by = p[1] / (fd * g.tangens);
    let fx = (bx * 0.5 + 0.5) * breit_f(g) - 0.5;
    let fy = (1.0 - (by * 0.5 + 0.5)) * hohe_f(g) - 0.5;
    let ix = fx.round();
    let iy = fy.round();
    if ix < 0.0 || iy < 0.0 || ix >= breit_f(g) || iy >= hohe_f(g) {
        return None;
    }
    Some(iy as u32 * g.breit + ix as u32)
}

fn breit_f(g: &Glanz) -> f32 {
    g.breit as f32
}
fn hohe_f(g: &Glanz) -> f32 {
    g.hohe as f32
}

/// Der Marsch-Kern: von `p` (Sichtkoordinaten) entlang `r`
/// (einheitslang) bis `g.weite`; gibt Farbe, Treffer-Tiefe und
/// Konfidenz (Winkeleinwand × Kantenausblendung × Abstandsblende).
/// Kein Treffer meldet schwarze Farbe und Tiefe -1.
fn marsch(p: [f32; 3], r: [f32; 3], feld: &Szenefeld, g: &Glanz) -> ([f32; 4], f32) {
    if r[2] >= -1e-5 {
        return ([0.0, 0.0, 0.0, 0.0], -1.0);
    }
    let mut vorher = 0.0f32;
    let mut i = 1u32;
    while i <= g.schritte {
        let d = g.weite * (i as f32 / g.schritte as f32);
        let q = [
            p[0] + r[0] * d,
            p[1] + r[1] * d,
            p[2] + r[2] * d,
        ];
        let treffer = match projiziere(q, g) {
            Some(k) => {
                let td = feld.tiefe[k as usize];
                if td < 1.0 {
                    let sl = sichttiefe(td, g.nah, g.fern);
                    let fd = -q[2];
                    if fd - sl > g.dicke {
                        Some((k as usize, fd, sl))
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            None => None,
        };
        if let Some((k, _fd, _sl)) = treffer {
            // Binäre Nachlesung zwischen `vorher` und `d` — 4 Tritte,
            // dieselbe Folge auf beiden Seiten.
            let (mut lo, mut hi) = (vorher, d);
            for _ in 0..4 {
                let mi = (lo + hi) * 0.5;
                let mq = [
                    p[0] + r[0] * mi,
                    p[1] + r[1] * mi,
                    p[2] + r[2] * mi,
                ];
                match projiziere(mq, g) {
                    Some(k2) => {
                        let td = feld.tiefe[k2 as usize];
                        if td >= 1.0 {
                            lo = mi;
                        } else {
                            let sl = sichttiefe(td, g.nah, g.fern);
                            if -mq[2] - sl > g.dicke {
                                hi = mi;
                            } else {
                                lo = mi;
                            }
                        }
                    }
                    None => hi = mi,
                }
            }
            let dt = (lo + hi) * 0.5;
            let qp = [p[0] + r[0] * dt, p[1] + r[1] * dt, p[2] + r[2] * dt];
            let kt = projiziere(qp, g).unwrap_or(k as u32) as usize;
            let n = feld.normalen[kt];
            let winkeleinwand = (-(n[0] * r[0] + n[1] * r[1] + n[2] * r[2])).clamp(0.0, 1.0);
            // Kantenausblendung: kleinster Rand-Abstand im Normalkoordinaten-
            // raum, erste Achtel weichen.
            let fx = ((kt as u32 % g.breit) as f32 + 0.5) / breit_f(g);
            let fy = ((kt as u32 / g.breit) as f32 + 0.5) / hohe_f(g);
            let rand = fx.min(1.0 - fx).min(fy.min(1.0 - fy));
            let kante = (rand * 8.0).clamp(0.0, 1.0);
            let blende = (1.0 - dt / g.weite).clamp(0.0, 1.0);
            let f = feld.farbe[kt];
            let gw = winkeleinwand * kante * blende;
            return (
                [f[0] * gw, f[1] * gw, f[2] * gw, gw],
                dt,
            );
        }
        vorher = d;
        i += 1;
    }
    ([0.0, 0.0, 0.0, 0.0], -1.0)
}

/// Augenpunkt-Richtung und Oberfläche eines Pixels (Sichtkoordinaten).
fn oberflaeche(k: usize, g: &Glanz, feld: &Szenefeld) -> ([f32; 3], [f32; 3]) {
    let x = (k as u32 % g.breit) as f32;
    let y = (k as u32 / g.breit) as f32;
    let nx = ((x + 0.5) * (2.0 / breit_f(g))) - 1.0;
    let ny = 1.0 - ((y + 0.5) * (2.0 / hohe_f(g)));
    let d = sichttiefe(feld.tiefe[k], g.nah, g.fern);
    let ta = g.tangens * g.format;
    let p = [nx * d * ta, ny * d * g.tangens, -d];
    let pl = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-7);
    (p, [p[0] / pl, p[1] / pl, p[2] / pl])
}

/// Spiegelung: je Pixel der Reflexionsstrahl, Farbe mal Konfidenz —
/// Hintergrundpixel (Depth 1) bleiben schwarz. Zug-für-Zug-Spiegel:
/// `cs_glantz` in `re-wgpu/glanz.wgsl`.
pub fn spiegelung(feld: &Szenefeld, g: &Glanz) -> Result<Vec<[f32; 3]>, String> {
    g.pruefen()?;
    let n = (g.breit * g.hohe) as usize;
    if feld.tiefe.len() != n || feld.farbe.len() != n || feld.normalen.len() != n {
        return Err(format!(
            "glanz: Szenefeld hat {} Worte, erwartet {n}",
            feld.tiefe.len()
        ));
    }
    let mut aus = vec![[0.0f32; 3]; n];
    for (k, slot) in aus.iter_mut().enumerate() {
        if feld.tiefe[k] >= 1.0 {
            continue;
        }
        let (p, v) = oberflaeche(k, g, feld);
        let nn = feld.normalen[k];
        let dot = v[0] * nn[0] + v[1] * nn[1] + v[2] * nn[2];
        let r = [
            v[0] - 2.0 * dot * nn[0],
            v[1] - 2.0 * dot * nn[1],
            v[2] - 2.0 * dot * nn[2],
        ];
        let rl = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt().max(1e-7);
        let r = [r[0] / rl, r[1] / rl, r[2] / rl];
        let (c, _) = marsch(p, r, feld, g);
        *slot = [c[0], c[1], c[2]];
    }
    Ok(aus)
}

/// Streuung (SSGI-Stufe): derselbe Marsch mit Spreizung um den
/// Reflexionsstrahl — je Pixel eine PCG-versetzte Richtung
/// (`samen` hält die Kette fest), Abstrahlung halbiert. Das ist die
/// ehrliche Ein-Abstrahlung-Version von Screen-Space-GI: ein Zug,
/// ein Gewicht, kein Strahlbündel.
pub fn ausleuchtung(
    feld: &Szenefeld,
    g: &Glanz,
    spreizung: f32,
    samen: u32,
) -> Result<Vec<[f32; 3]>, String> {
    g.pruefen()?;
    if !(spreizung.is_finite() && (0.0..=1.0).contains(&spreizung)) {
        return Err("glanz: spreizung muss zwischen 0 und 1 liegen".into());
    }
    let n = (g.breit * g.hohe) as usize;
    if feld.tiefe.len() != n || feld.farbe.len() != n || feld.normalen.len() != n {
        return Err(format!(
            "glanz: Szenefeld hat {} Worte, erwartet {n}",
            feld.tiefe.len()
        ));
    }
    let mut aus = vec![[0.0f32; 3]; n];
    for (k, slot) in aus.iter_mut().enumerate() {
        if feld.tiefe[k] >= 1.0 {
            continue;
        }
        let (p, v) = oberflaeche(k, g, feld);
        let nn = feld.normalen[k];
        let dot = v[0] * nn[0] + v[1] * nn[1] + v[2] * nn[2];
        let r = [
            v[0] - 2.0 * dot * nn[0],
            v[1] - 2.0 * dot * nn[1],
            v[2] - 2.0 * dot * nn[2],
        ];
        let rl = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt().max(1e-7);
        let (rx, ry, rz) = (r[0] / rl, r[1] / rl, r[2] / rl);
        // PCG-Versatz: drei Tritte aus der Kette, ±1-skaliert.
        let h0 = klett(k as u32 ^ samen);
        let h1 = klett(h0);
        let h2 = klett(h1);
        let h3 = klett(h2);
        let jx = brutto(h1) * 2.0 - 1.0;
        let jy = brutto(h2) * 2.0 - 1.0;
        let jz = brutto(h3) * 2.0 - 1.0;
        let mx = rx + (spreizung * jx) * (-nn[0]);
        let my = ry + (spreizung * jy) * (-nn[1]);
        let mz = rz + (spreizung * jz) * (-nn[2]);
        let ml = (mx * mx + my * my + mz * mz).sqrt().max(1e-7);
        let (c, _) = marsch(p, [mx / ml, my / ml, mz / ml], feld, g);
        *slot = [c[0] * 0.5, c[1] * 0.5, c[2] * 0.5];
    }
    Ok(aus)
}

/// Die Regie der weichen Umgebungsverdeckung: Scheibenradius in
/// Weltmetern, Tritt-Zahl und Stärke. Kamera-Maße teilt sie mit
/// [`Glanz`], braucht aber keine Farben.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dmpfung {
    /// Breite des Bildschirms (8..=512).
    pub breit: u32,
    /// Höhe des Bildschirms (8..=512).
    pub hohe: u32,
    /// Nahe-Schnitt (0.01..=10).
    pub nah: f32,
    /// Fern-Schnitt (≥ 10 x nah, ≤100000).
    pub fern: f32,
    /// `tan(fovy/2)` — vorberechnetes Wort (0.1..=5).
    pub tangens: f32,
    /// Seitenverhältnis (0.2..=5).
    pub format: f32,
    /// Scheibenradius in Weltmetern (0.05..=50).
    pub radius: f32,
    /// Taster je Pixel (1..=32).
    pub stiche: u32,
    /// Stärke der Dämpfung (0..=2).
    pub staerke: f32,
    /// Same der PCG-Kette.
    pub samen: u32,
}

impl Dmpfung {
    /// Güteprüfung.
    pub fn pruefen(&self) -> Result<(), String> {
        if !(8..=512).contains(&self.breit) || !(8..=512).contains(&self.hohe) {
            return Err("glanz: breit/hoch muessen zwischen 8 und 512 liegen".into());
        }
        if !(0.01..=10.0).contains(&self.nah) {
            return Err("glanz: nah muss zwischen 0.01 und 10 liegen".into());
        }
        if !(50.0..=100_000.0).contains(&self.fern) || self.fern < 10.0 * self.nah {
            return Err("glanz: fern braucht 50..=100000 und mindestens 10 x nah".into());
        }
        if !(0.1..=5.0).contains(&self.tangens) {
            return Err("glanz: tangens muss zwischen 0.1 und 5 liegen".into());
        }
        if !(0.2..=5.0).contains(&self.format) {
            return Err("glanz: format muss zwischen 0.2 und 5 liegen".into());
        }
        if !(0.05..=50.0).contains(&self.radius) {
            return Err("glanz: radius muss zwischen 0.05 und 50 liegen".into());
        }
        if !(1..=32).contains(&self.stiche) {
            return Err("glanz: stiche muessen zwischen 1 und 32 liegen".into());
        }
        if !(0.0..=2.0).contains(&self.staerke) {
            return Err("glanz: staerke muss zwischen 0 und 2 liegen".into());
        }
        Ok(())
    }
}

/// Weiche Umgebungsverdeckung: je Pixel `stiche` PCG-Taster in der
/// projectiven Scheibe (nächster Texel, kein Mischen), Höhe über der
/// Oberfläche (lineare Differenz) gegen den Radius — lineares
/// Weichmittel, `1 = offen, 0 = vollständig bedeckt`. Kein einziger
/// Transzendenter-Tritt: `round`, `min`, `max` und zwei
/// Zweierpotenz-Teilungen. Zug-für-Zug-Spiegel: `cs_daempfen` in
/// `re-wgpu/glanz.wgsl`.
pub fn dmpfen(tiefen: &[f32], d: &Dmpfung) -> Result<Vec<f32>, String> {
    d.pruefen()?;
    let n = (d.breit * d.hohe) as usize;
    if tiefen.len() != n {
        return Err(format!(
            "glanz: Tiefenfeld hat {} Worte, erwartet {n}",
            tiefen.len()
        ));
    }
    let rand_naeh = 0.02 * d.radius;
    let halbe = d.hohe as f32 * 0.5;
    let mut aus = vec![1.0f32; n];
    for k in 0..n {
        let td = tiefen[k];
        if td >= 1.0 {
            continue; // Himmel: offen.
        }
        let x = (k as u32 % d.breit) as f32;
        let y = (k as u32 / d.breit) as f32;
        let d0 = sichttiefe(td, d.nah, d.fern);
        // Welt-Radius in Bildschirm-Pixel der Höhe.
        let r_px = d.radius * halbe / (d0 * d.tangens);
        let sx = r_px;
        let sy = r_px / d.format;
        let mut h = klett(k as u32 ^ d.samen);
        let mut deckung = 0.0f32;
        for _ in 0..d.stiche {
            h = klett(h);
            let u = brutto(h) * 2.0 - 1.0;
            h = klett(h);
            let v = brutto(h) * 2.0 - 1.0;
            let mx = (x + u * sx).round();
            let my = (y + v * sy).round();
            if mx < 0.0 || my < 0.0 || mx >= d.breit as f32 || my >= d.hohe as f32 {
                continue; // außerhalb: gilt als offen.
            }
            let ks = my as u32 * d.breit + mx as u32;
            let ts = tiefen[ks as usize];
            if ts >= 1.0 {
                continue;
            }
            let hoeh = d0 - sichttiefe(ts, d.nah, d.fern);
            if hoeh > rand_naeh {
                deckung += (1.0 - hoeh / d.radius).max(0.0);
            }
        }
        let mittel = deckung / d.stiche as f32;
        aus[k] = (1.0 - d.staerke * mittel).clamp(0.0, 1.0);
    }
    Ok(aus)
}

/// Oktaedernormale eines Szenefelds dekodieren — die Brücke von
/// gb1 (Halbband-Normale, xy nur) zu den Einheits-Vektoren der
/// Märsche. Dieselbe `octahedral_decode`-Wortpur wie im GBuffer.
pub fn dekode_normalen(octs: &[[f32; 2]]) -> Vec<[f32; 3]> {
    octs.iter()
        .map(|uv| {
            let v = octahedral_decode(*uv);
            [v.x, v.y, v.z]
        })
        .collect()
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn regler() -> Glanz {
        Glanz {
            breit: 48,
            hohe: 32,
            nah: 0.1,
            fern: 100.0,
            tangens: 0.5774,
            format: 1.5,
            schritte: 32,
            weite: 30.0,
            dicke: 0.3,
        }
    }

    fn kabi(g: &Glanz) -> Szenefeld {
        kabinett(g.breit, g.hohe, g.nah, g.fern, g.tangens, g.format)
    }

    #[test]
    fn kabinett_steht_wie_behauptet() {
        let g = regler();
        let f = kabi(&g);
        let mitte = |y: u32| (y * g.breit + g.breit / 2) as usize;
        // Oben (Zeile 0) Himmel, in der Mitte die Kugel, unten der Boden.
        assert!(f.tiefe[mitte(0)] >= 1.0, "oben fehlt der Himmel");
        assert!(f.tiefe[mitte(8)] < 1.0, "Kugel fehlt");
        assert!(f.normalen[mitte(8)][2] > 0.5, "Kugelnormale zeigt nicht zur Kamera");
        assert_eq!(f.farbe[mitte(8)], [0.8, 0.25, 0.15]);
        let unten = mitte(g.hohe - 2);
        assert!(f.tiefe[unten] < 1.0, "unten fehlt der Boden");
        assert!(f.normalen[unten][1] > 0.99, "Bodennormale schief");
        assert_eq!(f.farbe[unten], [0.45, 0.47, 0.5]);
    }

    #[test]
    fn tiefe_und_sichttiefe_heben_sich_auf() {
        // Hin und zurück auf derselben Wortspur — Runden erlaubt,
        // Driften nicht: 1 ULP darf es nicht verlassen.
        for d in [0.0001f32, 0.1, 0.5, 0.999, 1.0] {
            let lin = sichttiefe(d, 0.1, 100.0);
            let z = tiefe_aus_lin(lin, 0.1, 100.0);
            assert!((z - d).abs() <= 2e-6, "Drift bei {d}: {z}");
        }
    }

    #[test]
    fn spiegelung_trifft_den_boden() {
        let g = regler();
        let f = kabi(&g);
        let sp = spiegelung(&f, &g).unwrap();
        // Ganz unten reflektiert der Boden die Kugel: ein Leuchten.
        let zeile = (g.hohe - 2) as usize;
        let leuchten: f32 = (0..g.breit as usize)
            .map(|x| sp[zeile * g.breit as usize + x].iter().sum::<f32>())
            .fold(0.0, f32::max);
        assert!(leuchten > 0.05, "Boden spiegelt nicht: {leuchten}");
        // Alles bleibt farblich im Rahmen.
        assert!(sp.iter().all(|c| c.iter().all(|v| *v >= 0.0 && *v <= 1.0)));
    }

    #[test]
    fn streuung_bleibt_unter_der_spiegelung() {
        let g = regler();
        let f = kabi(&g);
        let sp = spiegelung(&f, &g).unwrap();
        let st = ausleuchtung(&f, &g, 0.6, 7).unwrap();
        let summe = |v: &[[f32; 3]]| -> f32 {
            v.iter().map(|c| c.iter().sum::<f32>()).sum::<f32>()
        };
        let a = summe(&sp);
        let b = summe(&st);
        assert!(b > 0.0 && b < a, "Streuung {b} nicht unter Spiegelung {a}");
    }

    #[test]
    fn dmpfung_kniet_unter_der_kugel() {
        let g = regler();
        let f = kabi(&g);
        let d = Dmpfung {
            breit: g.breit,
            hohe: g.hohe,
            nah: g.nah,
            fern: g.fern,
            tangens: g.tangens,
            format: g.format,
            radius: 0.8,
            stiche: 16,
            staerke: 1.0,
            samen: 11,
        };
        let ao = dmpfen(&f.tiefe, &d).unwrap();
        assert!(ao.iter().all(|v| *v >= 0.0 && *v <= 1.0));
        // Freier Himmel: offen.
        assert!(ao[0] > 0.99, "Himmel gedaempft: {}", ao[0]);
        // Am Fuß der Kugel muss der Boden gemindert sein.
        let zeile = (g.hohe - 2) as usize;
        let mitte = zeile * g.breit as usize + (g.breit as usize / 2);
        assert!(ao[mitte] < 0.95, "keine Dichte am Kugelfuss: {}", ao[mitte]);
    }

    #[test]
    fn zwillinge_bitgleich() {
        let g = regler();
        let f = kabi(&g);
        let a = spiegelung(&f, &g).unwrap();
        let b = spiegelung(&f, &g).unwrap();
        for (x, y) in a.iter().zip(&b) {
            for k in 0..3 {
                assert_eq!(x[k].to_bits(), y[k].to_bits());
            }
        }
        let c = ausleuchtung(&f, &g, 0.5, 3).unwrap();
        let e = ausleuchtung(&f, &g, 0.5, 3).unwrap();
        for (x, y) in c.iter().zip(&e) {
            for k in 0..3 {
                assert_eq!(x[k].to_bits(), y[k].to_bits());
            }
        }
        let d = Dmpfung {
            breit: 32,
            hohe: 24,
            nah: 0.1,
            fern: 200.0,
            tangens: 0.5,
            format: 1.333,
            radius: 1.0,
            stiche: 8,
            staerke: 1.5,
            samen: 5,
        };
        let tiefe = kabinett(32, 24, 0.1, 200.0, 0.5, 1.333).tiefe;
        let m = dmpfen(&tiefe, &d).unwrap();
        let n = dmpfen(&tiefe, &d).unwrap();
        for (x, y) in m.iter().zip(&n) {
            assert_eq!(x.to_bits(), y.to_bits());
        }
    }

    #[test]
    fn hueter_wehren_unfug() {
        let g = regler();
        let falsch = Glanz { schritte: 2, ..g };
        assert!(spiegelung(&kabi(&g), &falsch).is_err());
        let falsch = Glanz { weite: 0.2, ..g };
        assert!(spiegelung(&kabi(&g), &falsch).is_err());
        let falsch = Glanz { fern: 0.5, ..g };
        assert!(spiegelung(&kabi(&g), &falsch).is_err());
        let kurz = Glanz { breit: 16, ..g };
        assert!(spiegelung(&kabi(&g), &kurz).is_err(), "Feldgroessen-Mismatch");
        assert!(ausleuchtung(&kabi(&g), &g, 1.5, 0).is_err(), "Spreizung > 1");
        let d = Dmpfung {
            breit: 48,
            hohe: 32,
            nah: 0.1,
            fern: 100.0,
            tangens: 0.5774,
            format: 1.5,
            radius: 0.8,
            stiche: 16,
            staerke: 1.0,
            samen: 11,
        };
        let falsch = Dmpfung { stiche: 33, ..d };
        assert!(dmpfen(&kabi(&g).tiefe, &falsch).is_err());
        assert!(dmpfen(&kabi(&g).tiefe, &d).is_ok());
        assert!(dmpfen(&vec![0.5; 100], &d).is_err(), "Laengen-Mismatch");
    }

    #[test]
    fn treppe_faellt_voll_halb_boden() {
        // Desktop steigt nie ab; der Browser knickt bei einem Megapixel.
        assert_eq!(stufe_fuer(false, 3840, 2160), GlanzStufe::Voll);
        assert_eq!(stufe_fuer(true, 1280, 720), GlanzStufe::Halb);
        assert_eq!(stufe_fuer(true, 1920, 1080), GlanzStufe::Boden);
        assert_eq!(stufe_fuer(true, 1024, 1024), GlanzStufe::Halb); // genau 1 MP
        let desktop = stufe_fuer(false, 1920, 1080);
        assert!(desktop.spiegelung_an() && desktop.streuung_an() && desktop.dmpfung_an());
        let halb = stufe_fuer(true, 1280, 720);
        assert!(!halb.spiegelung_an() && halb.streuung_an() && halb.dmpfung_an());
        let boden = stufe_fuer(true, 3840, 2160);
        assert!(!boden.spiegelung_an() && !boden.streuung_an() && boden.dmpfung_an());
    }

    #[test]
    fn treppe_klettert_nie_aufwaerts() {
        // Monotonie: wächst der Schirm, fällt die Stufe — niemals umgekehrt.
        let stufen = [0u32, 400_000, 1_048_576, 1_048_577, 4_000_000];
        let hoehe = 1u32;
        let mut letzte_war_besser = true;
        let rang = |s: GlanzStufe| match s {
            GlanzStufe::Voll => 2,
            GlanzStufe::Halb => 1,
            GlanzStufe::Boden => 0,
        };
        let mut vorher = rang(stufe_fuer(true, stufen[0], hoehe));
        for breite in &stufen[1..] {
            let jetzt = rang(stufe_fuer(true, *breite, hoehe));
            letzte_war_besser &= jetzt <= vorher;
            vorher = jetzt;
        }
        assert!(letzte_war_besser, "Treppe klettert aufwaerts");
    }

    #[test]
    fn pcg_kette_sitzt() {
        // Die u32-Kette ist auf jeder Maschine bitexakt — zwei Tritte
        // fest genagelt, die WGSL-Seite muss dieselben Worte sehen.
        assert_eq!(klett(0), 2891336453);
        assert_eq!(klett(klett(0)), 1192405134);
        assert!(brutto(0) == 0.0 && brutto(u32::MAX) <= 1.0);
    }
}
