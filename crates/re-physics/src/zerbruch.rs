//! Deterministischer Zerbruch: Stückelung nach Same (M26, Kiste 2).
//!
//! Gleiches Objekt, gleicher Schlag, gleicher Same ⇒ gleiche Ruine.
//! Ein Bruchstück ist hier die Schnittmenge von Halbräumen
//! ([`Ebne`]: Punkte mit `n·p ≤ h`); der Würfel kommt mit seinen sechs
//! Randebenen, jeder Bruch wirft genau eine Ebene dazu — auf der einen
//! Seite mit `n`, auf der anderen mit `−n`. Deshalb gilt per Bau:
//! Die Stücke einer Zerlegung überlappen nie (zwei Stücke unterscheiden
//! sich in mindestens einer Ebene mit entgegengesetzten Vorzeichen) und
//! füllen das Objekt exakt. Welcher Schnitt als nächster fällt, wo er
//! sitzt und wie er liegt, entscheidet allein der Same — keine
//! Systembibliothek, kein Laufzeit-Zufall: dieselbe Schlagfolge,
//! bitgleich dieselbe Ruine (der Walk-Stempel unten nagelt das fest).
//!
//! Die Arithmetik bleibt Hausware: `+ - * /` und `sqrt`; die
//! Volumenmessung rekonstruiert Ecken als Schnittpunkte von
//! Ebennentripeln, legt pro Ebene den Umriss (2D-Hülle auf der Ebene)
//! und summiert den Divergenzsatz — alles rationale Operationen, von
//! Lauf zu Lauf bitgleich.
//!
//! An die Löser-Naht (M22) gibt [`als_brocken`] die Stücke weiter: als
//! massegleiche Quader (der Löser kennt noch keine convex hulls —
//! ehrlich: Formtreue folgt, wenn der Löser sie kann) mit Schwung aus
//! [`wurf`] (vom Schlagpunkt weg, rational fallend mit der
//! Entfernung) und mit Material-Identität aus [`crate::schaden`],
//! damit jedes Trümmerstück seine eigenen Schwellen trägt.
//!
//! Ehrliche Lücke dieses Schlags: das Trümmer-LOD (altes Geröll
//! ausdünnen) wohnt noch nicht hier, und keine Tür ruft den Zerbruch
//! auf — die Stückelung steht als Kern bereit.

use crate::rigid::Body;
use crate::schaden::Material;
use glam::{Quat, Vec3};

/// Ein Punkt im Raum.
pub type Pkt = [f32; 3];

#[inline]
fn mal(a: Pkt, b: Pkt) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn kreuz(a: Pkt, b: Pkt) -> Pkt {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Eine Randebene: alles mit `n·p ≤ h` liegt innen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ebne {
    pub n: Pkt,
    pub h: f32,
}

impl Ebne {
    /// Untergrund (negativ) bis Überschuss (positiv) des Punkts.
    #[inline]
    pub fn tiefe(&self, p: Pkt) -> f32 {
        mal(self.n, p) - self.h
    }
}

/// Toleranz für die Rekonstruktion (Skala: Meter, Bruchstücke ab ~cm).
const RAHM: f32 = 1e-3;

/// Ein konvexes Stück: die Schnittmenge seiner Randebenen.
#[derive(Clone, Debug, PartialEq)]
pub struct Stueck {
    pub ebenen: Vec<Ebne>,
}

impl Stueck {
    /// Der Achsenquader von `min` bis `max`; Muell (nicht endlich,
    /// Min nicht unter Max) ist kein Körper.
    pub fn quader(min: Pkt, max: Pkt) -> Option<Self> {
        for a in 0..3 {
            if !min[a].is_finite() || !max[a].is_finite() || min[a] >= max[a] {
                return None;
            }
        }
        let mut e = Vec::with_capacity(6);
        for a in 0..3 {
            let mut n = [0.0f32; 3];
            n[a] = 1.0;
            e.push(Ebne { n, h: max[a] });
            e.push(Ebne {
                n: [-n[0], -n[1], -n[2]],
                h: -min[a],
            });
        }
        Some(Self { ebenen: e })
    }

    /// Die Ecken: Schnittpunkte je dreier Randebenen, die alle
    /// Halbräume erfüllen. Feste Iterationsreihenfolge — bitfest.
    pub fn ecken(&self) -> Vec<Pkt> {
        let m = self.ebenen.len();
        let mut out = Vec::new();
        if m < 3 {
            return out;
        }
        for i in 0..m {
            for j in (i + 1)..m {
                for k in (j + 1)..m {
                    let ni = self.ebenen[i].n;
                    let nj = self.ebenen[j].n;
                    let nk = self.ebenen[k].n;
                    let det = mal(ni, kreuz(nj, nk));
                    if det.abs() < 1e-6 {
                        continue;
                    }
                    let x = kreuz(nj, nk);
                    let y = kreuz(nk, ni);
                    let z = kreuz(ni, nj);
                    let hi = self.ebenen[i].h;
                    let hj = self.ebenen[j].h;
                    let hk = self.ebenen[k].h;
                    let p = [
                        (hi * x[0] + hj * y[0] + hk * z[0]) / det,
                        (hi * x[1] + hj * y[1] + hk * z[1]) / det,
                        (hi * x[2] + hj * y[2] + hk * z[2]) / det,
                    ];
                    if self.ebenen.iter().all(|e| e.tiefe(p) <= RAHM) {
                        out.push(p);
                    }
                }
            }
        }
        out
    }

    /// Mittelpunkt: Mittel der rekonstruierten Ecken (leeres Stück
    /// liefert den Ursprung).
    pub fn mittelpunkt(&self) -> Pkt {
        let e = self.ecken();
        if e.is_empty() {
            return [0.0; 3];
        }
        let s = e.len() as f32;
        [
            e.iter().map(|p| p[0]).sum::<f32>() / s,
            e.iter().map(|p| p[1]).sum::<f32>() / s,
            e.iter().map(|p| p[2]).sum::<f32>() / s,
        ]
    }

    /// Das Volumen: pro Randebene der Umriss ihrer Ecken (2D-Hülle in
    /// der Ebene), als Fächer über den Divergenzsatz summiert.
    pub fn volumen(&self) -> f32 {
        let ecken = self.ecken();
        if ecken.len() < 4 {
            return 0.0;
        }
        let mut v = 0.0f32;
        for e in &self.ebenen {
            // Achse mit dem kleinsten Normalenanteil ist die Projektions-
            // richtung: die Ebene fällt nie entlang ihrer eigenen Achse zusammen.
            let (mut achse, mut best) = (0usize, f32::MAX);
            for a in 0..3 {
                let b = e.n[a].abs();
                if b < best {
                    best = b;
                    achse = a;
                }
            }
            let mut u = [0.0f32; 3];
            u[achse] = 1.0;
            let q = kreuz(e.n, u);
            let ql = (mal(q, q)).sqrt();
            if ql <= 1e-6 {
                continue;
            }
            let vv = [q[0] / ql, q[1] / ql, q[2] / ql];
            let rand: Vec<(f32, f32, Pkt)> = ecken
                .iter()
                .filter(|p| e.tiefe(**p).abs() <= RAHM)
                .map(|p| (mal(*p, u), mal(*p, vv), *p))
                .collect();
            let huelle = hull2d(&rand);
            if huelle.len() < 3 {
                continue;
            }
            let a0 = rand[huelle[0]].2;
            for t in 1..huelle.len() - 1 {
                let b = rand[huelle[t]].2;
                let c = rand[huelle[t + 1]].2;
                v += mal(a0, kreuz(b, c)) / 6.0;
            }
        }
        v
    }

    /// Der Achsenquader um die rekonstruierten Ecken: (min, max).
    pub fn huuelle(&self) -> Option<(Pkt, Pkt)> {
        let e = self.ecken();
        if e.is_empty() {
            return None;
        }
        let mut lo = e[0];
        let mut hi = e[0];
        for p in &e[1..] {
            for a in 0..3 {
                if p[a] < lo[a] {
                    lo[a] = p[a];
                }
                if p[a] > hi[a] {
                    hi[a] = p[a];
                }
            }
        }
        Some((lo, hi))
    }
}

/// 2D-Hülle (monotone Kette) der Punkte; liefert Indizes gegen `rand`
/// im Uhrzeigersinn-entgegengesetzten Umlauf (von außen gesehen CCW,
/// weil die Projektionsbasis `(u, v, n)` rechtsständig ist).
fn hull2d(rand: &[(f32, f32, Pkt)]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..rand.len()).collect();
    idx.sort_by(|a, b| {
        rand[*a]
            .0
            .total_cmp(&rand[*b].0)
            .then(rand[*a].1.total_cmp(&rand[*b].1))
    });
    idx.dedup_by(|a, b| rand[*a].0 == rand[*b].0 && rand[*a].1 == rand[*b].1);
    if idx.len() < 3 {
        return Vec::new();
    }
    let kreuz2 = |o: usize, a: usize, b: usize| -> f32 {
        (rand[a].0 - rand[o].0) * (rand[b].1 - rand[o].1)
            - (rand[a].1 - rand[o].1) * (rand[b].0 - rand[o].0)
    };
    let mut unter: Vec<usize> = Vec::new();
    for &i in &idx {
        while unter.len() >= 2 && kreuz2(unter[unter.len() - 2], unter[unter.len() - 1], i) <= 0.0 {
            unter.pop();
        }
        unter.push(i);
    }
    let mut oben: Vec<usize> = Vec::new();
    for &i in idx.iter().rev() {
        while oben.len() >= 2 && kreuz2(oben[oben.len() - 2], oben[oben.len() - 1], i) <= 0.0 {
            oben.pop();
        }
        oben.push(i);
    }
    unter.pop();
    oben.pop();
    unter.extend(oben);
    unter
}

// ── Same und Schnitte ──────────────────────────────────────────────

/// SplitMix-artige Mischfunktion — reine Ganzzahl-Arithmetik, damit
/// der Same von Lauf zu Lauf derselbe zieht.
fn quirl(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    x
}

fn ziehe(same: u64, nr: u64, stelle: usize) -> u64 {
    quirl(
        same ^ (nr.wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ (stelle as u64).wrapping_mul(0xff51_afd7_ed55_8ccd)),
    )
}

/// Richtung aus dem Wurf: Gittervektor −3..3, normalisiert. Der
/// Nullvektor kann nicht ziehen (Ausweg: Achse).
fn richtung(h: u64) -> Pkt {
    let a = ((h & 7) as i32 - 3) as f32;
    let b = (((h >> 3) & 7) as i32 - 3) as f32;
    let c = (((h >> 6) & 7) as i32 - 3) as f32;
    let l2 = a * a + b * b + c * c;
    if l2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let l = l2.sqrt();
    [a / l, b / l, c / l]
}

/// Gleichverteilte Zahl in `[0, 1)` aus den Bits `anteil*8 .. +24`.
fn einheit(h: u64, anteil: u32) -> f32 {
    ((h >> (40 + anteil * 8)) & 0x00ff_ffff) as f32 / 16_777_216.0
}

/// Die Zerlegung: der Quader von `min` bis `max` wird, vom Same
/// getrieben, bis auf `ziel` Stücke zerteilt. `schlag` (optional) ist
/// der Einschlag: mit ihm fällt der nächste Schnitt im Stück, dessen
/// Mittelpunkt dem Schlag am nächsten liegt (Gleichstand: die
/// niedrigste Stelle), ohne ihm im größten Stück. Die Schnitt-Ebene
/// sitzt am Stück-Mittelpunkt mit einem Same-Versatz, der beiden
/// Seiten atembaren Rest lässt — so wächst die Ruine gleichmäßig von
/// innen nach außen und kein Schnitt verrennt sich ins Leere.
/// Muell-Geometrie zerfällt zu nichts.
pub fn zerlege(min: Pkt, max: Pkt, same: u64, ziel: usize, schlag: Option<Pkt>) -> Vec<Stueck> {
    let Some(stamm) = Stueck::quader(min, max) else {
        return Vec::new();
    };
    let mut stuecke = vec![stamm];
    let ziel = ziel.max(1);
    let mut nr = 0u64;
    let mut stecken = 0usize;
    while stuecke.len() < ziel && nr < 4096 {
        // Stück waehlen: schlag-naechster Mittelpunkt, sonst groesstes
        // Volumen (feste Reihenfolge, bitfest).
        let mut waehl = 0usize;
        let mut best = f32::MAX;
        match schlag {
            Some(s) => {
                for (i, st) in stuecke.iter().enumerate() {
                    let z = st.mittelpunkt();
                    let d = [z[0] - s[0], z[1] - s[1], z[2] - s[2]];
                    let k = mal(d, d);
                    if k < best {
                        best = k;
                        waehl = i;
                    }
                }
            }
            None => {
                best = -1.0;
                for (i, st) in stuecke.iter().enumerate() {
                    let v = st.volumen();
                    if v > best {
                        best = v;
                        waehl = i;
                    }
                }
            }
        }
        let st = stuecke.swap_remove(waehl);
        let h = ziehe(same, nr, waehl);
        nr += 1;
        let n = richtung(h >> 9);
        let ecken = st.ecken();
        if ecken.len() < 4 {
            stuecke.push(st);
            stecken += 1;
            if stecken >= 64 {
                break;
            }
            continue;
        }
        // Mittelpunkt als Anker: er liegt im Inneren, und die Spannen
        // zu beiden Extremen sind beide positiv — der Versatz wird auf
        // 0,45 der kuerzeren begrenzt, damit beide Seiten atmen.
        let anker = st.mittelpunkt();
        let mit = mal(n, anker);
        let mut hoch = 0.0f32;
        let mut tief = 0.0f32;
        for p in &ecken {
            let a = mal(n, *p) - mit;
            if a > hoch {
                hoch = a;
            }
            if -a > tief {
                tief = -a;
            }
        }
        let atem = hoch.min(tief);
        if atem <= 1e-3 {
            stuecke.push(st);
            stecken += 1;
            if stecken >= 64 {
                break;
            }
            continue;
        }
        let absatz = (einheit(h, 0) * 2.0 - 1.0) * 0.45 * atem;
        let hn = mit + absatz;
        let mut links = st.clone();
        links.ebenen.push(Ebne { n, h: hn });
        let mut rechts = st;
        rechts.ebenen.push(Ebne {
            n: [-n[0], -n[1], -n[2]],
            h: -hn,
        });
        stuecke.push(links);
        stuecke.push(rechts);
    }
    stuecke
}

// ── Schwung und Übergabe an die Löser-Naht ─────────────────────────

/// Der Schwung eines Stücks: Masse-Mittelpunkt und Fluchtgeschwindigkeit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flug {
    pub schwer: Pkt,
    pub geschw: Pkt,
}

/// Wurf vom Schlagpunkt weg: Richtung vom Einschlag zum Stück, Tempo
/// `wucht / (1 + entfernung)` — rationale Abnahme, keine Transzendente.
/// Stück im Schlagpunkt selbst fliegt nicht fort (Richtung wäre geraten);
/// Müll (NaN, negative Wucht) wirft nicht.
pub fn wurf(stuecke: &[Stueck], schlag: Pkt, wucht: f32) -> Vec<Flug> {
    let w = if wucht.is_finite() && wucht > 0.0 {
        wucht
    } else {
        0.0
    };
    stuecke
        .iter()
        .map(|s| {
            let z = s.mittelpunkt();
            let d = [z[0] - schlag[0], z[1] - schlag[1], z[2] - schlag[2]];
            let l2 = mal(d, d);
            let l = if l2 > 0.0 { l2.sqrt() } else { 0.0 };
            let temp = w / (1.0 + l);
            let geschw = if l > 1e-6 {
                [d[0] * temp / l, d[1] * temp / l, d[2] * temp / l]
            } else {
                [0.0; 3]
            };
            Flug { schwer: z, geschw }
        })
        .collect()
}

/// Ein Trümmerstück für die Löser-Naht: Körper, Material, Masse.
#[derive(Clone, Debug)]
pub struct Brokken {
    pub koerper: Body,
    pub material: Material,
    pub masse: f32,
}

/// Übergabe: jedes Stück wird zum massegleichen Quader (der Löser
/// kennt noch keine convex hulls — Formtreue folgt mit seinem
/// Convex-Hull-Körper), trägt das Material und Schwung aus [`wurf`].
pub fn als_brocken(
    stuecke: &[Stueck],
    dichte: f32,
    material: Material,
    schlag: Option<Pkt>,
    wucht: f32,
) -> Vec<Brokken> {
    let rho = if dichte.is_finite() && dichte > 0.0 {
        dichte
    } else {
        1.0
    };
    let flug = schlag.map(|s| wurf(stuecke, s, wucht));
    stuecke
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let (lo, hi) = s.huuelle()?;
            let masse = s.volumen() * rho;
            if !masse.is_finite() || masse <= 0.0 {
                return None;
            }
            let pos = Vec3::new(
                (lo[0] + hi[0]) * 0.5,
                (lo[1] + hi[1]) * 0.5,
                (lo[2] + hi[2]) * 0.5,
            );
            let half = Vec3::new(
                (hi[0] - lo[0]) * 0.5,
                (hi[1] - lo[1]) * 0.5,
                (hi[2] - lo[2]) * 0.5,
            );
            let mut koerper = Body::cuboid(pos, Quat::IDENTITY, half, masse);
            if let Some(f) = flug.as_ref() {
                koerper.lin = Vec3::new(f[i].geschw[0], f[i].geschw[1], f[i].geschw[2]);
            }
            Some(Brokken {
                koerper,
                material,
                masse,
            })
        })
        .collect()
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn kiste() -> (Pkt, Pkt) {
        ([0.0, 0.0, 0.0], [1.0, 2.0, 1.0])
    }

    fn ebenen_bits(stuecke: &[Stueck]) -> Vec<u32> {
        stuecke
            .iter()
            .flat_map(|s| {
                s.ebenen
                    .iter()
                    .flat_map(|e| [e.n[0], e.n[1], e.n[2], e.h])
                    .map(|x| x.to_bits())
                    .collect::<Vec<u32>>()
            })
            .collect()
    }

    #[test]
    fn quader_rekonstruiert_sich_selbst() {
        let s = Stueck::quader([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
        assert_eq!(s.ecken().len(), 8);
        assert!((s.volumen() - 6.0).abs() < 1e-4, "volume {}", s.volumen());
        assert_eq!(s.mittelpunkt(), [0.5, 1.0, 1.5]);
        // Muell ist kein Körper.
        assert!(Stueck::quader([1.0, 0.0, 0.0], [1.0, 2.0, 1.0]).is_none());
        assert!(Stueck::quader([f32::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]).is_none());
    }

    #[test]
    fn gleicher_schlag_gleicher_same_gleiche_ruine() {
        let (min, max) = kiste();
        let a = zerlege(min, max, 7, 13, Some([0.2, 0.5, 0.5]));
        let b = zerlege(min, max, 7, 13, Some([0.2, 0.5, 0.5]));
        assert_eq!(a.len(), 13);
        assert_eq!(
            ebenen_bits(&a),
            ebenen_bits(&b),
            "die Kette meldete zwei Ruinen"
        );
        // Anderer Same: andere Bruchlinien.
        let c = zerlege(min, max, 8, 13, Some([0.2, 0.5, 0.5]));
        assert_eq!(c.len(), 13);
        assert_ne!(
            ebenen_bits(&a),
            ebenen_bits(&c),
            "der Same entschied nicht mit"
        );
    }

    #[test]
    fn volumen_bleibt_bei_jeder_zahl_erhalten() {
        let (min, max) = kiste();
        for ziel in [1usize, 2, 5, 13, 33] {
            let st = zerlege(min, max, 99, ziel, None);
            assert_eq!(st.len(), ziel, "ziel {ziel}");
            let summe: f32 = st.iter().map(|s| s.volumen()).sum();
            let fehl = (summe - 2.0).abs() / 2.0;
            assert!(fehl < 2e-3, "ziel {ziel}: summe {summe} fehlt {fehl}");
            // Kein Stück ist hauchduemm.
            for (i, s) in st.iter().enumerate() {
                assert!(s.volumen() > 2e-5, "stück {i} duemm: {}", s.volumen());
            }
        }
    }

    #[test]
    fn stuecke_fuellen_die_kiste_und_bleiben_in_ihr() {
        let (min, max) = kiste();
        let st = zerlege(min, max, 1234, 21, Some([0.5, 1.0, 0.5]));
        for s in &st {
            for p in s.ecken() {
                for a in 0..3 {
                    assert!(
                        p[a] >= min[a] - RAHM && p[a] <= max[a] + RAHM,
                        "ecke {p:?} entkommt"
                    );
                }
            }
        }
        // Zwei Stücke unterscheiden sich in mindestens einer Ebene —
        // Ueberlappen ist by construction ausgeschlossen.
        for (i, s) in st.iter().enumerate() {
            for t in st.iter().skip(i + 1) {
                assert_ne!(s.ebenen, t.ebenen);
            }
        }
    }

    #[test]
    fn wurf_faellt_rational_mit_der_entfernung() {
        let (min, max) = kiste();
        let schlag = [0.1, 1.0, 0.5];
        let st = zerlege(min, max, 5, 9, Some(schlag));
        let flug = wurf(&st, schlag, 3.0);
        assert_eq!(flug.len(), st.len());
        // Sortiert nach Entfernung: das Tempo muss fallen.
        let entfernung = |f: &Flug| {
            let d = [
                f.schwer[0] - schlag[0],
                f.schwer[1] - schlag[1],
                f.schwer[2] - schlag[2],
            ];
            mal(d, d).sqrt()
        };
        let speed = |f: &Flug| mal(f.geschw, f.geschw).sqrt();
        let mut ordnet: Vec<usize> = (0..flug.len()).collect();
        ordnet.sort_by(|a, b| entfernung(&flug[*a]).total_cmp(&entfernung(&flug[*b])));
        for w in ordnet.windows(2) {
            let (x, y) = (flug[w[0]], flug[w[1]]);
            if entfernung(&y) > entfernung(&x) + 1e-6 {
                assert!(speed(&x) > speed(&y), "Tempo steigt mit der Ferne");
            }
        }
        // Richtung: weg vom Schlag (negativer Anteil nur im Toleranzfeld).
        for (f, s) in flug.iter().zip(&st) {
            let d = [
                f.schwer[0] - schlag[0],
                f.schwer[1] - schlag[1],
                f.schwer[2] - schlag[2],
            ];
            if mal(d, d).sqrt() > 0.05 {
                assert!(
                    mal(d, f.geschw) > 0.0,
                    "Stück {s:?} fliegt zum Schlag zurueck"
                );
            }
        }
        // Muell wirft nicht.
        for w in [f32::NAN, -2.0, 0.0] {
            assert!(wurf(&st, schlag, w)
                .iter()
                .all(|f| mal(f.geschw, f.geschw) == 0.0));
        }
    }

    #[test]
    fn brocken_tragen_material_masse_und_schwung() {
        let (min, max) = kiste();
        let st = zerlege(min, max, 42, 8, Some([0.5, 1.0, 0.5]));
        let br = als_brocken(&st, 500.0, Material::Holz, Some([0.5, 1.0, 0.5]), 2.0);
        assert_eq!(br.len(), 8);
        let summe: f32 = br.iter().map(|b| b.masse).sum();
        assert!((summe - 2.0 * 500.0).abs() / 1000.0 < 2e-3, "masse {summe}");
        for b in &br {
            assert_eq!(b.material, Material::Holz);
            assert!(b.koerper.inv_mass > 0.0, "Brocken steht statisch da");
            // Quader-Huelle um die Stueck-Ecken: mittig und positiv.
            match b.koerper.shape {
                crate::rigid::Shape::Cuboid { half } => {
                    assert!(
                        half.x > 0.0 && half.y > 0.0 && half.z > 0.0,
                        "halbe Kanten {half:?}"
                    );
                }
                _ => panic!("Brocken ist kein Quader"),
            }
        }
        // Ohne Schlag bleibt der Brocken schwunglos, sonst fliegt er.
        let ohne = als_brocken(&st, 500.0, Material::Glas, None, 2.0);
        assert!(ohne.iter().all(|b| b.koerper.lin == Vec3::ZERO));
        assert_eq!(ohne[0].material, Material::Glas);
        // Muell-Dichte rechnet wie 1, nicht wie NaN.
        let muell = als_brocken(&st, f32::NAN, Material::Stein, None, 0.0);
        assert!(muell.iter().all(|b| b.masse.is_finite() && b.masse > 0.0));
    }

    #[test]
    fn zerlegungs_walk_stempelt_von_lauf_zu_lauf() {
        // FNV ueber eine ganze Ruine: Ebenen-Bits, Volumata, Schwung.
        let walk = || -> u64 {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for (same, ziel) in [(3u64, 4usize), (77, 16), (1234, 31)] {
                let st = zerlege(
                    [0.0, 0.0, 0.0],
                    [1.0, 2.0, 1.0],
                    same,
                    ziel,
                    Some([0.3, 0.4, 0.6]),
                );
                let fl = wurf(&st, [0.3, 0.4, 0.6], 2.0);
                for (s, f) in st.iter().zip(&fl) {
                    let felder = [
                        s.ebenen.len() as u64,
                        s.volumen().to_bits() as u64,
                        f.geschw[0].to_bits() as u64,
                        f.geschw[2].to_bits() as u64,
                    ];
                    for v in felder {
                        hash ^= v;
                        hash = hash.wrapping_mul(0x0100_0000_01b3);
                    }
                }
            }
            hash
        };
        let a = walk();
        let b = walk();
        assert_eq!(a, b, "die Kette meldete zwei Wahrheiten");
        assert_eq!(format!("{a:016x}"), "7e4b84400ee11c01");
    }
}
