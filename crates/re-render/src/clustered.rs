//! Clustered Forward+ in der Skala (M18, Kiste 4): hunderte dynamische
//! Lichter durch Compute-Cluster — von beiden Baustufen redlich geteilt.
//!
//! [`crate::cluster`] legt seit M5 das Raster und die CPU-Referenz des
//! Licht-Cullings; der Produktions-Pass (`re-wgpu/deferred.wgsl`, `cs_cull`)
//! hält dabei pro Cluster nur die ersten sieben Lichter fest (Slot 0 zählt,
//! Slots 1..8 indizieren). Die Rohtat des Kerns — [`crate::cluster::cull_lights`] —
//! kappt dagegen *nicht*: mit hundert Lichtern laufen CPU-Referenz und GPU
//! in überfüllten Clustern auseinander. Dieser Modul macht die Kappe zum
//! Kernbestandteil und liefert das Werkzeug der Skala:
//!
//! * [`cull_lichter`] — Culling mit derselben Kappung wie der Compute-Pass,
//!   samt dem redlichen Protokoll dessen, was abgeschnitten wurde;
//! * [`dichte`] — Belegungsmetriken (belegt, voll, mittlere, höchste);
//! * [`bedeckung`] — die Lichter, die einen View-Punkt *wirklich* erreichen;
//! * [`faktoren_fuer`] — die Rasterfaktoren beider Baustufen, und die sind
//!   heute gleich: ein Kernel, geteilt statt verschwiegen;
//! * [`schwarm`] — die Referenz-Schar hunderter Lichter, bitstabil ohne
//!   einen einzigen Transzendenten.
//!
//! Das Theorem hinter der Redlichkeit: Culling ändert nur die *Kosten*,
//! nie das *Bild* — solange die Kappe reicht. Jedes Licht, das einen Punkt
//! erreicht, steht in der Rohliste seines Clusters (Konservativität);
//! jedes gelistete Nicht-Bedecker-Licht steuert exakt null bei. Rasterung
//! und Scheibenzahl sind damit reine Kostenschrauben — Desktop und Browser
//! teilen dieselbe Licht-Entscheidung. Ist eine Zelle mit mehr als
//! [`KAPPE`] Kugeln überfüllt, verliert *beide* Baustufen dasselbe: die
//! ersten sieben in Index-Reihenfolge bleiben, der Rest steht im
//! redlichen Protokoll ([`Cullergebnis`]) statt im Verborgenen.

use glam::{Mat4, Vec3, Vec4};

use crate::cluster::{cull_lights, ClusterGrid, SphereLight};

/// Lichter pro Cluster — die Kappe des Produktionspasses. Der Compute-Pass
/// schreibt je Cluster acht Worte: Slot 0 die Anzahl, Slots 1..8 die
/// Licht-Indizes; er behält die *ersten* [`KAPPE`] in Index-Reihenfolge.
pub const KAPPE: usize = 7;

/// Rasterfaktoren einer Baustufe: Kachelgröße, Scheibenzahl, Kappe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Faktoren {
    /// Seitenlänge einer Bildschirm-Kachel in Pixeln.
    pub kachel: u32,
    /// Zahl der logarithmischen Tiefenscheiben.
    pub scheiben: u32,
    /// Lichter pro Cluster (die Kappe des Passes).
    pub kappe: usize,
}

/// Die Faktoren der Baustufe — und beide Zweige antworten *gleich*: Das ist
/// der Kernsatz dieser Kiste. Der Browser bekommt kein zweites, verschlacktes
/// Lichtsystem, sondern genau denselben Kernel mit denselben Werten; die
/// Scheiben sind ihm höchstens pixelkosten-teurer, nie ein anderes Ergebnis.
/// Braucht der Browser je ein eigenes Budget, wohnt die Entscheidung hier —
/// und nur hier.
pub fn faktoren_fuer(browser: bool) -> Faktoren {
    // Der Browser-Wink wird bewusst nicht unterschieden: beide Baustufen
    // tragen exakt dieselben Konstanten — ein Kernel, keine verschluckte
    // Haelfte. Braucht eine Stufe je ein eigenes Budget, wohnt der Zwang
    // ab diesem Punkt hier, und der Paritaets-Test meldet ihn.
    let _ = browser;
    Faktoren {
        kachel: 16,
        scheiben: 4,
        kappe: KAPPE,
    }
}

/// Das Raster einer Baustufe für eine Rendergröße (Kachel-Kante wie bei
/// [`ClusterGrid::for_render_size`], Tiefenanker `nah..fern`).
pub fn gitter(browser: bool, breit: u32, hohe: u32, nah: f32, fern: f32) -> ClusterGrid {
    let f = faktoren_fuer(browser);
    ClusterGrid::for_render_size([breit, hohe], f.kachel, f.scheiben, nah, fern)
}

// ── Culling mit der Kappe des Passes ───────────────────────────────────

/// Das gezaehlte Culling: Listen und Kapp-Protokoll in einem Guß.
#[derive(Clone, Debug, PartialEq)]
pub struct Cullergebnis {
    /// Je Cluster die Licht-Indizes, auf [`KAPPE`] gekappt — Zug für Zug,
    /// was der Compute-Pass in sein Listepuffer schreibt.
    pub listen: Vec<Vec<u32>>,
    /// Gesamtzahl Cluster des Rasters.
    pub cluster: usize,
    /// Längste Rohliste *vor* der Kappnung — der Blick unter die Kappe.
    pub groesste_rohliste: usize,
    /// Wie viele Cluster mussten gekappt werden?
    pub gekappte: usize,
    /// Wie viele Lichter fanden insgesamt keinen Platz mehr?
    pub verworfene: usize,
}

/// CPU-Culling mit derselben Kappung wie der GPU-Pass: die ersten
/// [`KAPPE`] Treffer in Index-Reihenfolge bleiben, der Rest wird
/// redlich gemeldet statt still verschluckt.
pub fn cull_lichter(
    grid: &ClusterGrid,
    view: &Mat4,
    proj: &Mat4,
    lichter: &[SphereLight],
) -> Cullergebnis {
    let roh = cull_lights(grid, view, proj, lichter);
    let mut groesste_rohliste = 0usize;
    let mut gekappte = 0usize;
    let mut verworfene = 0usize;
    let listen: Vec<Vec<u32>> = roh
        .into_iter()
        .map(|liste| {
            groesste_rohliste = groesste_rohliste.max(liste.len());
            if liste.len() > KAPPE {
                gekappte += 1;
                verworfene += liste.len() - KAPPE;
            }
            let mut liste = liste;
            liste.truncate(KAPPE);
            liste
        })
        .collect();
    let cluster = listen.len();
    Cullergebnis {
        listen,
        cluster,
        groesste_rohliste,
        gekappte,
        verworfene,
    }
}

/// Belegungsmetriken eines Cull-Ergebnisses — der Takt der Skala.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dichte {
    /// Gesamtzahl Cluster.
    pub cluster: usize,
    /// Cluster mit mindestens einem Licht.
    pub belegte: usize,
    /// Cluster mit voller Liste (genau [`KAPPE`]).
    pub volle: usize,
    /// Mittlere Belegung über *alle* Cluster.
    pub mittlere: f64,
    /// Höchste Belegung (nach Kappnung: nie über [`KAPPE`]).
    pub hoechste: usize,
}

/// Belegungsmetriken über den Listen (cap-versehen oder nicht — gezählt
/// wird, was dasteht).
pub fn dichte(listen: &[Vec<u32>]) -> Dichte {
    let mut belegte = 0usize;
    let mut volle = 0usize;
    let mut hoechste = 0usize;
    let mut summe = 0usize;
    for liste in listen {
        summe += liste.len();
        if !liste.is_empty() {
            belegte += 1;
        }
        if liste.len() == KAPPE {
            volle += 1;
        }
        hoechste = hoechste.max(liste.len());
    }
    let cluster = listen.len();
    Dichte {
        cluster,
        belegte,
        volle,
        mittlere: if cluster > 0 {
            summe as f64 / cluster as f64
        } else {
            0.0
        },
        hoechste,
    }
}

// ── Das Theorem: Culling ändert Kosten, nie das Bild ────────────────────

/// Die Lichter, die den View-Punkt *wirklich* erreichen: Kugel-Enthaltung
/// ohne jede AABB-Großmut. Der Fragment-Shader addiert genau diese — ein
/// gelistetes Nicht-Bedecker-Licht steuert null bei (Abstand über der
/// Reichweite); ein erreichendes Licht fehlt höchstens dann, wenn die
/// Rohliste die Kappe sprengte und es nicht zu den ersten sieben zählte.
pub fn bedeckung(lichter: &[SphereLight], punkt: Vec3) -> Vec<u32> {
    lichter
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            l.radius > 0.0 && (l.position - punkt).length_squared() < l.radius * l.radius
        })
        .map(|(i, _)| i as u32)
        .collect()
}

/// Der View-Punkt eines Pixels bei gegebener Sichttiefe — dieselbe
/// Rückrechnung wie der Lighting-Pass (`x = ndc_x·d/cot_a`, y gespiegelt).
pub fn ansicht_punkt(proj: &Mat4, breit: u32, hohe: u32, pixel: [u32; 2], tiefe: f32) -> Vec3 {
    let ndc_x = 2.0 * (pixel[0] as f32 + 0.5) / breit as f32 - 1.0;
    let ndc_y = 1.0 - 2.0 * (pixel[1] as f32 + 0.5) / hohe as f32;
    Vec3::new(
        ndc_x * tiefe / proj.x_axis.x,
        ndc_y * tiefe / proj.y_axis.y,
        -tiefe,
    )
}

/// Kugel-Prüfungen eines Cull-Laufs: `Cluster × Lichter` — die rohe
/// Kostenwährung des Compute-Passes (pro Cluster wird jede Kugel einmal
/// gegen das AABB getestet).
pub fn kugel_pruefungen(grid: &ClusterGrid, lichter: &[SphereLight]) -> u64 {
    grid.cluster_count() as u64 * lichter.len() as u64
}

// ── Die Referenz-Schar ──────────────────────────────────────────────────

/// PCG-artiger Wort-Mischer — dieselbe Sprung-Konstanten-Familie wie der
/// Glanz-Kern; rein integer, auf jeder Plattform bitgleich.
fn wort(i: u32) -> u32 {
    i.wrapping_mul(747796405).wrapping_add(2891336453)
}

/// Ein Halbmeter-Tritt aus dem Wort: Bits `shift..` modulo `spanne`, mal 0.5.
fn tritt(w: u32, shift: u32, spanne: u32) -> f32 {
    ((w >> shift) % spanne) as f32 * 0.5
}

/// Die Referenz-Schar: `anzahl` Punktlichter im View-Raum, bitstabil aus
/// integerer Streuung — kein einziger Transzendenter. Dicht gedrängt in
/// einer Kiste von 20 × 12 m vor der Kamera, 20…60 m tief, Reichweiten
/// 5…9 m; in der Mitte liegen regelmäßig weit mehr als [`KAPPE`] Kugeln
/// über einander — genau die Druse, an der die Redlichkeit sich beweisen
/// muss: Kapp-Protokoll statt verschluckter Lichter.
pub fn schwarm(anzahl: u32) -> Vec<SphereLight> {
    let mut out = Vec::with_capacity(anzahl as usize);
    for i in 0..anzahl as usize {
        let w = wort(i as u32);
        let x = tritt(w, 0, 41) - 10.0;
        let y = tritt(w, 6, 25) - 6.0;
        let d = 20.0 + tritt(w, 11, 81) * 0.5;
        let r = 5.0 + ((w >> 18) % 9) as f32 * 0.5;
        out.push(SphereLight::new(Vec3::new(x, y, -d), r));
    }
    out
}

/// Die Projektion der Referenz: wie [`Mat4::perspective_rh`] gebaut, doch
/// das Cotangens-Wort der halben Oeffnung steht fest (1.5) — keine
/// Winkelfunktion, jede Blende exakte f32-Rechnung aus den Maßzahlen.
/// Die Sichtmatrix dazu ist die Identität: die Kamera sitzt im Ursprung
/// und blickt die −Z entlang.
pub fn projektion(breit: u32, hohe: u32, nah: f32, fern: f32) -> Mat4 {
    let cot_y = 1.5f32;
    let aspect = (breit.max(1) as f32) / (hohe.max(1) as f32);
    let cot_x = cot_y / aspect;
    let f = fern / (nah - fern);
    let n = fern * nah / (nah - fern);
    Mat4::from_cols(
        Vec4::new(cot_x, 0.0, 0.0, 0.0),
        Vec4::new(0.0, cot_y, 0.0, 0.0),
        Vec4::new(0.0, 0.0, f, -1.0),
        Vec4::new(0.0, 0.0, n, 0.0),
    )
}

// ── Beweise ─────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn nah_fern() -> (f32, f32) {
        (0.1, 400.0)
    }

    #[test]
    fn faktoren_sind_ueber_beide_baustufen_gleich() {
        assert_eq!(faktoren_fuer(true), faktoren_fuer(false));
        assert_eq!(faktoren_fuer(false).kappe, KAPPE);
        let g = gitter(false, 320, 180, 0.1, 400.0);
        assert_eq!((g.tiles_x, g.tiles_y, g.slice_count()), (20, 12, 4));
    }

    #[test]
    fn kappe_haelt_die_ersten_und_meldet_redlich() {
        // Neun Lichter, deren Kugeln jeden Cluster schneiden: jedes Cluster
        // sieht alle neun roh — gekappt auf die ersten sieben in
        // Index-Reihenfolge, zwei redlich gemeldet.
        let (nah, fern) = nah_fern();
        let grid = gitter(false, 64, 64, nah, fern);
        let lichter = vec![SphereLight::new(Vec3::new(0.0, 0.0, -20.0), 5000.0); 9];
        let e = cull_lichter(
            &grid,
            &Mat4::IDENTITY,
            &projektion(64, 64, nah, fern),
            &lichter,
        );
        assert_eq!(e.cluster, 4 * 4 * 4);
        assert_eq!(e.groesste_rohliste, 9);
        assert_eq!(e.gekappte, e.cluster);
        assert_eq!(e.verworfene, 2 * e.cluster);
        for liste in &e.listen {
            assert_eq!(liste, &(0..7u32).collect::<Vec<_>>());
        }
    }

    #[test]
    fn dichte_zahlen_stimmen() {
        let listen = vec![vec![0u32, 1, 2, 3, 4, 5, 6], vec![0, 1], vec![], vec![2]];
        let d = dichte(&listen);
        assert_eq!((d.cluster, d.belegte, d.volle, d.hoechste), (4, 3, 1, 7));
        assert!((d.mittlere - 2.5).abs() < 1e-12);
    }

    #[test]
    fn schwarm_ist_bitstabil_und_drueckt_in_der_mitte() {
        let a = schwarm(200);
        let b = schwarm(200);
        assert_eq!(a, b);
        assert_eq!(a.len(), 200);
        // Erste Position fest genagelt: wort(0) = 2891336453, Streuung
        // rein integer — dieselben f32-Worte auf jeder Plattform.
        assert_eq!(a[0].position, Vec3::new(-4.0, -2.5, -29.0));
        assert_eq!(a[0].radius, 7.0);
        // Die Druse: mittig liegen mehr als eine Kappe voll Kugeln.
        let mitte = bedeckung(&a, Vec3::new(0.0, 0.0, -40.0));
        assert!(
            mitte.len() > KAPPE,
            "zu wenig Bedeckung in der Mitte: {mitte:?}"
        );
    }

    #[test]
    fn culling_aendert_kosten_nicht_das_bild() {
        // Zwei Auflösungen, dieselbe Schar: jede wirkliche Bedeckung steht
        // in der ROH-Liste des Pixel-Clusters (Konservativitaet — keine
        // False Negatives), und jedes gelistete Nicht-Bedecker-Licht
        // steuert null bei. Verlust durch die Kappe darf es nur dort geben,
        // wo die Rohliste sie sprengt — dann aber denselben in beiden
        // Baustufen.
        let (nah, fern) = nah_fern();
        let lichter = schwarm(60);
        for (breit, hohe) in [(320u32, 180u32), (1280, 720)] {
            let proj = projektion(breit, hohe, nah, fern);
            let grid = gitter(false, breit, hohe, nah, fern);
            let roh = cull_lights(&grid, &Mat4::IDENTITY, &proj, &lichter);
            let e = cull_lichter(&grid, &Mat4::IDENTITY, &proj, &lichter);
            for py in (0..hohe).step_by(13) {
                for px in (0..breit).step_by(11) {
                    for scheibe in 0..grid.slice_count() {
                        let (a, b) = grid.slice_bounds(scheibe).unwrap();
                        let tiefe = (a + b) * 0.5;
                        let p = ansicht_punkt(&proj, breit, hohe, [px, py], tiefe);
                        let idx = grid
                            .locate(px, py, 16, tiefe)
                            .expect("Raster deckt jeden Pixel");
                        let bed = bedeckung(&lichter, p);
                        for li in &bed {
                            assert!(
                                roh[idx as usize].contains(li),
                                "False Negative bei {px}/{py} Scheibe {scheibe}: Licht {li}"
                            );
                        }
                        for li in &e.listen[idx as usize] {
                            let l = &lichter[*li as usize];
                            if !bed.contains(li) {
                                let dist = (l.position - p).length();
                                assert!(
                                    dist >= l.radius,
                                    "gelistet, nicht bedeckend, aber steuert: {li}"
                                );
                            }
                        }
                        // Kapp-Verlust nur ueber der Kappe.
                        let verlust: usize = bed
                            .iter()
                            .filter(|li| !e.listen[idx as usize].contains(li))
                            .count();
                        if verlust > 0 {
                            assert!(
                                roh[idx as usize].len() > KAPPE,
                                "Verlust unter der Kappe bei {px}/{py} Scheibe {scheibe}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn kugel_pruefungen_zaehlt_die_rohe_waehrung() {
        let (nah, fern) = nah_fern();
        let grid = gitter(false, 320, 180, nah, fern);
        assert_eq!(kugel_pruefungen(&grid, &schwarm(200)), 20 * 12 * 4 * 200);
    }
}
