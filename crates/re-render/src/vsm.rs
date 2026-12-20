//! Virtuelle Schattenkarten — der Nachfolger der Kaskadenschatten
//! (M18, Kiste 5).
//!
//! Die Kaskade teilt ihre Map gleichmäßig über eine dichte Kugel um die
//! Kamera — nah am Rand des nahen Kegels verschwendet sie Texel, tief
//! hinten reichen ihr nie welche. Die virtuelle Karte dreht das um: Die
//! Licht-Projektion wird in ein *virtuelles* Seitenraster zerlegt
//! (kanten × kanten Seiten à `seite` Texel), gebraucht wird nur, was ein
//! Primitiv oder ein Empfänger wirklich schneidet; ein kleiner
//! *physischer Pool* hält die zuletzt scharf gestellten Seiten und
//! vertreibt nach Alter (LRU, Index bricht Gleichheit). Die Auflösung
//! pro Quadratmeter ist damit konstant — die Nachfolge-Eigenschaft, die
//! der Kaskade fehlt ([`dichte_kaskade`] gegen [`dichte_karte`]).
//!
//! Wie beim Cluster-Kern ist dies die backend-neutrale CPU-Seite:
//! Seitenraster und Licht-UV-Adressierung, Bereiche aus projezierten
//! Primitiv-Hüllen, der deterministische Einzug ([`Seitentabelle::einziehen`])
//! und die Seiten-PCF gegen den Pool. Der Zug-für-Zug-Spiegel für die
//! zustandslosen Stücke — Adressierung und Sichtbarkeit — lebt in
//! `re-wgpu/vsm.wgsl` (`VsmGpu`); der Einzug mit seiner Reihenfolge
//! bleibt Sache des Kerns (die GPU-Produktion stellt die Reihenfolge
//! durch Raster-Prioritäten her, nicht durch Wettlauf).

use glam::{Mat4, Vec3};

/// Der Markierer einer virtuellen Seite ohne physischen Platz.
pub const VERLETZT: u32 = u32::MAX;

/// Eine virtuelle Schattenkarte: Seitenraster über der Licht-Projektion
/// plus physischer Pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtuelleKarte {
    /// Seitenkante des Seiteninhalts in Texeln.
    pub seite: u32,
    /// Bleed-Rand je Seite in Texeln (Pool-Kachelkante = seite + 2·rand).
    pub rand: u32,
    /// Kantenlänge des virtuellen Rasters (Seiten je Achse).
    pub kanten: u32,
    /// Zahl der physischen Pool-Kacheln.
    pub pool: usize,
}

impl VirtuelleKarte {
    /// Kantenlänge einer Pool-Kachel in Texeln (Inhalt + beidrandeter
    /// Bleed).
    pub fn kachel(&self) -> u32 {
        self.seite + 2 * self.rand
    }

    /// Gesamtzahl virtueller Seiten.
    pub fn virtuelle_seiten(&self) -> usize {
        self.kanten as usize * self.kanten as usize
    }

    /// Texel des physischen Pools (flache Map, Zeile für Zeile).
    pub fn pool_texel(&self) -> usize {
        let k = self.kachel() as usize;
        self.pool * k * k
    }

    /// Validiert die Maße — falsche Größenordnung ist hier ein Fehler,
    /// keine Runde nach unten.
    pub fn pruefen(&self) -> Result<(), String> {
        if !(8..=1024).contains(&self.seite) {
            return Err("vsm: 'seite' muss zwischen 8 und 1024 liegen".into());
        }
        if self.rand > self.seite / 2 {
            return Err("vsm: 'rand' darf die halbe Seitenkante nicht ueberschreiten".into());
        }
        if !(2..=256).contains(&self.kanten) {
            return Err("vsm: 'kanten' muss zwischen 2 und 256 liegen".into());
        }
        if self.pool == 0 || self.pool > 65_536 {
            return Err("vsm: 'pool' muss zwischen 1 und 65536 liegen".into());
        }
        Ok(())
    }

    /// Virtuelle Seite für eine Licht-UV (0..1; der Randwert 1.0 liegt
    /// außerhalb). `None` außerhalb der Karte.
    pub fn seite_fuer_uv(&self, uv: [f32; 2]) -> Option<u32> {
        if !(0.0..1.0).contains(&uv[0]) || !(0.0..1.0).contains(&uv[1]) {
            return None;
        }
        let x = ((uv[0] * self.kanten as f32) as u32).min(self.kanten - 1);
        let y = ((uv[1] * self.kanten as f32) as u32).min(self.kanten - 1);
        Some(y * self.kanten + x)
    }
}

// ── Bereiche: Primitiv-Hüllen in Licht-UV ──────────────────────────────

/// Ein Rechteck virtueller Seiten, das eine projezierte Hülle berührt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bereich {
    /// Erste betroffene Seite x (inklusive).
    pub x0: u32,
    /// Erste betroffene Seite y (inklusive).
    pub y0: u32,
    /// Letzte betroffene Seite x (inklusive).
    pub x1: u32,
    /// Letzte betroffene Seite y (inklusive).
    pub y1: u32,
}

impl Bereich {
    /// Zahl der Seiten im Rechteck.
    pub fn seiten(&self) -> usize {
        (self.x1 - self.x0 + 1) as usize * (self.y1 - self.y0 + 1) as usize
    }

    /// Reihenweises Abblättern der Seiten (x zuerst — dieselbe
    /// Sprechweise wie der Seitenindex).
    pub fn seiten_index(&self, kanten: u32) -> Vec<u32> {
        let mut out = Vec::with_capacity(self.seiten());
        for y in self.y0..=self.y1 {
            for x in self.x0..=self.x1 {
                out.push(y * kanten + x);
            }
        }
        out
    }
}

/// Die Licht-UV-Hülle einer Welt-AABB unter einer Licht-Projektion
/// (dieselbe Konvention wie [`crate::shadow::project_shadow`]: 8 Ecken,
/// Min/Max in uv). `None`, wenn die Hülle vollständig außerhalb 0..1
/// liegt.
pub fn huelle(
    karte: &VirtuelleKarte,
    light_view_proj: &Mat4,
    min: Vec3,
    max: Vec3,
) -> Option<Bereich> {
    let mut lo = [f32::MAX; 2];
    let mut hi = [f32::MIN; 2];
    for i in 0..8 {
        let c = Vec3::new(
            if i & 1 == 0 { min.x } else { max.x },
            if i & 2 == 0 { min.y } else { max.y },
            if i & 4 == 0 { min.z } else { max.z },
        );
        let h = *light_view_proj * c.extend(1.0);
        let n = h.truncate() / h.w;
        let uv = [(n.x + 1.0) * 0.5, (n.y + 1.0) * 0.5];
        lo[0] = lo[0].min(uv[0]);
        lo[1] = lo[1].min(uv[1]);
        hi[0] = hi[0].max(uv[0]);
        hi[1] = hi[1].max(uv[1]);
    }
    if hi[0] < 0.0 || lo[0] > 1.0 || hi[1] < 0.0 || lo[1] > 1.0 {
        return None;
    }
    let k = karte.kanten;
    let seite = |u: f32| -> u32 { ((u.clamp(0.0, 1.0) * k as f32) as u32).min(k - 1) };
    Some(Bereich {
        x0: seite(lo[0]),
        y0: seite(lo[1]),
        x1: seite(hi[0]),
        y1: seite(hi[1]),
    })
}

// ── Die Seitentabelle und ihr Einzug (LRU) ─────────────────────────────

/// Tabellenzustand: Je virtueller Seite der physische Poolplatz
/// ([`VERLETZT`] = nicht gestellt) und je Poolplatz das Alter — der
/// letzte Tritt, auf dem die Anfrage ihn berührte.
#[derive(Clone, Debug, PartialEq)]
pub struct Seitentabelle {
    /// Physischer Platz je virtueller Seite.
    pub platz: Vec<u32>,
    /// Alter je Poolplatz (0 = nie benutzt).
    pub alter: Vec<u32>,
    /// Laufender Takt.
    pub schritt: u32,
}

/// Was ein Einzug tat: neu geladene Seiten und die Vertriebenen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Austausch {
    /// (virtuelle Seite, neuer physischer Platz) der Nachzüge.
    pub geladen: Vec<(u32, u32)>,
    /// (physischer Platz, vertriebene virtuelle Seite) der Räume, die
    /// der Einzug freischnitt.
    pub vertrieben: Vec<(u32, u32)>,
}

impl Seitentabelle {
    /// Leere Tabelle zur Karte.
    pub fn neu(karte: &VirtuelleKarte) -> Self {
        Self {
            platz: vec![VERLETZT; karte.virtuelle_seiten()],
            alter: vec![0; karte.pool],
            schritt: 0,
        }
    }

    /// Physischer Platz der virtuellen Seite, wenn gestellt.
    pub fn abrufen(&self, seite: u32) -> Option<u32> {
        self.platz
            .get(seite as usize)
            .copied()
            .filter(|p| *p != VERLETZT)
    }

    /// Der Einzug: Seiten der Reihe nach. Treffer altern den Platz;
    /// Fehlstellen ziehen eine freie Poolkachel (kleinster freier
    /// Index) oder — wenn keine frei ist — die älteste (Alter zuerst,
    /// Index bricht Gleichheit). Die vertriebene Seite fällt offen auf
    /// [`VERLETZT`] zurück. Deterministisch, Zug für Zug nachspielbar;
    /// Seiten außerhalb der Karte werden ignoriert, nicht geraten.
    pub fn einziehen(&mut self, karte: &VirtuelleKarte, anforderungen: &[u32]) -> Austausch {
        let mut a = Austausch::default();
        self.schritt = self.schritt.wrapping_add(1);
        let eintritt = self.schritt;
        let mut belegt = vec![false; karte.pool];
        for &p in &self.platz {
            if p != VERLETZT {
                belegt[p as usize] = true;
            }
        }
        for &s in anforderungen {
            if s as usize >= self.platz.len() {
                continue; // außerhalb der Karte — rote Zahl, kein Bruch
            }
            let aktuell = self.platz[s as usize];
            if aktuell != VERLETZT {
                self.alter[aktuell as usize] = eintritt;
                continue;
            }
            let frei = (0..karte.pool).find(|i| !belegt[*i]);
            let platz = match frei {
                Some(i) => i as u32,
                None => {
                    // LRU-Vertreibung: kleinstes Alter, kleinster Index.
                    let mut opfer = 0usize;
                    let mut best = u32::MAX;
                    for i in 0..karte.pool {
                        if self.alter[i] < best {
                            best = self.alter[i];
                            opfer = i;
                        }
                    }
                    let vertriebene = self
                        .platz
                        .iter()
                        .position(|p| *p == opfer as u32)
                        .map(|v| v as u32);
                    if let Some(vs) = vertriebene {
                        self.platz[vs as usize] = VERLETZT;
                    }
                    a.vertrieben
                        .push((opfer as u32, vertriebene.unwrap_or(VERLETZT)));
                    opfer as u32
                }
            };
            self.platz[s as usize] = platz;
            self.alter[platz as usize] = eintritt;
            belegt[platz as usize] = true;
            a.geladen.push((s, platz));
        }
        a
    }

    /// Belegte Poolkacheln.
    pub fn belegung(&self) -> usize {
        let mut seen = vec![false; self.alter.len()];
        for &p in &self.platz {
            if p != VERLETZT {
                seen[p as usize] = true;
            }
        }
        seen.iter().filter(|&&b| b).count()
    }
}

// ── Adressierung und Sichtbarkeit ──────────────────────────────────────

/// Der adressierte Texel einer Licht-UV im physischen Pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Adresse {
    /// Virtuelle Seite.
    pub seite: u32,
    /// Physischer Poolplatz.
    pub platz: u32,
    /// Texel innerhalb der Pool-Kachel (Bleed mitgezählt, 0..kachel).
    pub texel: [u32; 2],
}

/// Seite + Texel für eine Licht-UV — `None`, wenn die Seite nicht
/// gestellt ist (der Empfänger sieht dann die Himmelskante: kein
/// Schatten, ehrlich gemeldet statt geraten).
pub fn adressieren(
    karte: &VirtuelleKarte,
    tabelle: &Seitentabelle,
    uv: [f32; 2],
) -> Option<Adresse> {
    let seite = karte.seite_fuer_uv(uv)?;
    let platz = tabelle.abrufen(seite)?;
    // Welt-Texel der Licht-UV, minus Seitenursprung -> Texel innerhalb
    // der Seite, plus Bleed-Rand -> Texel innerhalb der Pool-Kachel.
    let x = uv[0] * karte.kanten as f32 * karte.seite as f32;
    let y = uv[1] * karte.kanten as f32 * karte.seite as f32;
    let sx = seite % karte.kanten;
    let sy = seite / karte.kanten;
    let tx = ((x - sx as f32 * karte.seite as f32) as u32).min(karte.seite - 1) + karte.rand;
    let ty = ((y - sy as f32 * karte.seite as f32) as u32).min(karte.seite - 1) + karte.rand;
    Some(Adresse {
        seite,
        platz,
        texel: [tx, ty],
    })
}

/// Pool-Koordinaten (zeilenmajor) eines Kachel-Texels.
pub fn pool_index(karte: &VirtuelleKarte, platz: u32, texel: [u32; 2]) -> usize {
    let k = karte.kachel() as usize;
    platz as usize * k * k + texel[1] as usize * k + texel[0] as usize
}

/// Die Position innerhalb der Seite (0..1), die zu einer Licht-UV
/// gehoert — der Untergrund, gegen den [`sichtbarkeit`] tappt.
pub fn uv_in_seite(karte: &VirtuelleKarte, uv: [f32; 2]) -> Option<[f32; 2]> {
    karte.seite_fuer_uv(uv)?;
    let fx = uv[0] * karte.kanten as f32;
    let fy = uv[1] * karte.kanten as f32;
    Some([fx - fx.floor(), fy - fy.floor()])
}

/// Ein bilinearer Depth-Compare innerhalb der Pool-Kachel — dieselbe
/// Gewichtung wie [`crate::shadow::pcf_box3x3`], nur an der Kachelgrenze
/// geklemmt: Der Bleed-Rand trägt den gültigen Nachbarn, die
/// Poolgrenze darf nie in eine fremde Kachel lesen. `uv` ist die
/// Seiten-UV (0..1 innerhalb der Seite).
fn vergleich_kachel(
    pool: &[f32],
    karte: &VirtuelleKarte,
    platz: u32,
    uv: [f32; 2],
    referenz: f32,
) -> f32 {
    let kant = karte.kachel().saturating_sub(1) as i64;
    let x = uv[0] * karte.seite as f32 + karte.rand as f32 - 0.5;
    let y = uv[1] * karte.seite as f32 + karte.rand as f32 - 0.5;
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let tap = |ix: f32, iy: f32| -> f32 {
        let cx = (ix as i64).clamp(0, kant) as usize;
        let cy = (iy as i64).clamp(0, kant) as usize;
        let k = karte.kachel() as usize;
        let idx = platz as usize * k * k + cy * k + cx;
        (referenz <= pool[idx]) as u8 as f32
    };
    let a = tap(x0, y0) * (1.0 - fx) + tap(x0 + 1.0, y0) * fx;
    let b = tap(x0, y0 + 1.0) * (1.0 - fx) + tap(x0 + 1.0, y0 + 1.0) * fx;
    a * (1.0 - fy) + b * fy
}

/// Seiten-PCF 3×3 gegen den Pool: neun bilineare Kachel-Vergleiche im
/// Texelschritt, gleichmäßig gemittelt — die Nachfolgerin der
/// Kaskaden-Box, aber kachelbegrenzt (kein Seitensprung). Eine
/// ungestellte Seite gilt als volle Helligkeit: kein Schatten.
pub fn sichtbarkeit(
    pool: &[f32],
    karte: &VirtuelleKarte,
    adresse: Option<&Adresse>,
    uv_in_seite: [f32; 2],
    referenz: f32,
) -> f32 {
    let Some(ad) = adresse else {
        return 1.0;
    };
    if pool.len() != karte.pool_texel() {
        return 1.0;
    }
    let t = 1.0 / karte.seite as f32;
    let mut sum = 0.0f32;
    for dy in -1i32..=1 {
        for dx in -1i32..=1 {
            let uv = [
                uv_in_seite[0] + dx as f32 * t,
                uv_in_seite[1] + dy as f32 * t,
            ];
            sum += vergleich_kachel(pool, karte, ad.platz, uv, referenz);
        }
    }
    (sum / 9.0).clamp(0.0, 1.0)
}

// ── Das Nachfolger-Maß: Texel pro Quadratmeter ─────────────────────────

/// Bodendichte einer Kaskade in Texel/m²: Die Map deckt die Kugel
/// `radius` (2r × 2r Quadrat) mit `map_size`² Texeln — diese Dichte
/// fällt mit dem Quadrat des Radius.
pub fn dichte_kaskade(map_size: u32, radius: f32) -> f32 {
    if radius <= 0.0 {
        return 0.0;
    }
    let m = 2.0 * radius;
    (map_size as f64 * map_size as f64 / (m as f64 * m as f64)) as f32
}

/// Bodendichte der virtuellen Karte: `seite²` Texel je Seitenfeld von
/// `meter_pro_seite`² m² — und diese Zahl ist über die ganze Karte
/// dieselbe, nah wie fern.
pub fn dichte_karte(seite: u32, meter_pro_seite: f32) -> f32 {
    if meter_pro_seite <= 0.0 {
        return 0.0;
    }
    (seite as f64 * seite as f64 / (meter_pro_seite as f64 * meter_pro_seite as f64)) as f32
}

/// Meter je Seitenfeld einer Karte unter einer Fit: Die Licht-UV 0..1
/// spannt das Kugelquadrat 2r × 2r über `kanten` Seiten.
pub fn meter_pro_seite(fit_radius: f32, kanten: u32) -> f32 {
    2.0 * fit_radius / kanten as f32
}

// ── Beweise ────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn karte(kanten: u32, pool: usize) -> VirtuelleKarte {
        let k = VirtuelleKarte {
            seite: 16,
            rand: 2,
            kanten,
            pool,
        };
        k.pruefen().unwrap();
        k
    }

    /// Ortho-Fit wie `fit_cascade`: Kugelquadrat, Licht = Identität.
    fn licht_quad(radius: f32) -> Mat4 {
        Mat4::orthographic_rh(-radius, radius, -radius, radius, 0.0, 2.0 * radius)
    }

    #[test]
    fn hueter_wehren_unfug() {
        assert!(VirtuelleKarte {
            seite: 4,
            rand: 0,
            kanten: 4,
            pool: 4
        }
        .pruefen()
        .is_err());
        assert!(VirtuelleKarte {
            seite: 16,
            rand: 9,
            kanten: 4,
            pool: 4
        }
        .pruefen()
        .is_err());
        assert!(VirtuelleKarte {
            seite: 16,
            rand: 1,
            kanten: 1,
            pool: 4
        }
        .pruefen()
        .is_err());
        assert!(VirtuelleKarte {
            seite: 16,
            rand: 1,
            kanten: 4,
            pool: 0
        }
        .pruefen()
        .is_err());
    }

    #[test]
    fn seiten_adressieren_am_uv_rand() {
        let k = karte(8, 8);
        assert_eq!(k.seite_fuer_uv([0.0, 0.0]), Some(0));
        assert_eq!(k.seite_fuer_uv([0.5, 0.0]), Some(4));
        assert_eq!(k.seite_fuer_uv([0.999, 0.999]), Some(8 * 8 - 1));
        assert_eq!(
            k.seite_fuer_uv([1.0, 0.5]),
            None,
            "Randkante liegt ausserhalb"
        );
        assert_eq!(k.seite_fuer_uv([-0.1, 0.5]), None);
    }

    #[test]
    fn huelle_umfasst_bereich_der_ecken() {
        let k = karte(4, 4);
        let m = licht_quad(10.0);
        // Wuerfel in der Kartenmitte, ein Fuenftel des Felds je Achse:
        // uv 0.4..0.6 -> Seiten 1..2.
        let b = huelle(&k, &m, Vec3::new(-2.0, -2.0, 0.0), Vec3::new(2.0, 2.0, 0.0)).unwrap();
        assert_eq!((b.x0, b.y0, b.x1, b.y1), (1, 1, 2, 2));
        assert_eq!(b.seiten(), 4);
        assert_eq!(b.seiten_index(4), vec![5, 6, 9, 10]);
        // Huelle voll ausserhalb: None.
        assert!(huelle(&k, &m, Vec3::new(11.0, 0.0, 0.0), Vec3::new(20.0, 1.0, 1.0)).is_none());
    }

    #[test]
    fn einzug_ist_deterministisch_und_redlich() {
        let k = karte(4, 3);
        let mut t = Seitentabelle::neu(&k);
        // Pool 3, vier verschiedene Seiten: die vierte vertreibt die
        // aelteste (Seite 0 — gleicher Takt, kleinster Platzindex).
        let a = t.einziehen(&k, &[0, 1, 2, 3]);
        assert_eq!(a.geladen.len(), 4);
        assert_eq!(a.vertrieben, vec![(0, 0)], "aeltester Platz muss weichen");
        assert_eq!(t.abrufen(0), None, "Vertriebene faellt offen zurueck");
        assert_eq!(t.belegung(), 3);
        // Zweiter Einzug mit Seite 1: Treffer altern nur, kein Nachzug.
        let b = t.einziehen(&k, &[1]);
        assert!(b.geladen.is_empty() && b.vertrieben.is_empty());
        // Die Beruehrung schuetzt: Seite 3 (gleicher Alter wie Seite 2,
        // aber aelter als die frisch beruehrte 1) muss zuerst weichen.
        let c = t.einziehen(&k, &[4]);
        assert_eq!(c.vertrieben.len(), 1);
        assert_eq!(c.vertrieben[0].1, 3, "Seite 3 sass am aeltesten Platz");
        // Aussenforderungen: ignoriert, nicht geraten.
        let d = t.einziehen(&k, &[9999]);
        assert!(d.geladen.is_empty() && d.vertrieben.is_empty());
    }

    #[test]
    fn adressierung_trifft_kachel_texel_mit_bleed() {
        let k = karte(4, 4);
        let mut t = Seitentabelle::neu(&k);
        t.einziehen(&k, &[9]); // Seite (x=1, y=2)
        let uv = [0.375, 0.625]; // Seitenmitte: (1.5)/4 und (2.5)/4
        let a = adressieren(&k, &t, uv).expect("gestellt");
        assert_eq!(a.seite, 9);
        assert_eq!(a.texel, [k.rand + 8, k.rand + 8], "Mitte der 16er Seite");
        // Ungestellt -> None.
        assert_eq!(adressieren(&k, &t, [0.01, 0.01]), None);
    }

    #[test]
    fn sichtbarkeit_vergleicht_wie_die_kaskaden_box() {
        let k = karte(2, 4); // 16er Seiten, 20er Kacheln
        let mut t = Seitentabelle::neu(&k);
        t.einziehen(&k, &[0]);
        let mut pool = vec![0.0f32; k.pool_texel()];
        // Wand in der linken Haelfte der Kachel: Tiefe 0.2, sonst 0.9.
        let ko = k.kachel() as usize;
        for row in 0..ko {
            for col in 0..ko {
                let d = if col < ko / 2 { 0.2 } else { 0.9 };
                let i = pool_index(&k, 0, [col as u32, row as u32]);
                pool[i] = d;
            }
        }
        let a = adressieren(&k, &t, [0.05, 0.05]).expect("gestellt");
        // Vor der Wand (Referenz 0.1): beleuchtet.
        let hell = sichtbarkeit(&pool, &k, Some(&a), [0.05, 0.05], 0.1);
        assert!(hell > 0.99, "vor der Wand muss hell sein: {hell}");
        // Dahinter (Referenz 0.5): dunkel.
        let dunkel = sichtbarkeit(&pool, &k, Some(&a), [0.05, 0.05], 0.5);
        assert!(dunkel < 0.01, "hinter der Wand muss dunkel sein: {dunkel}");
        // Ungestellt = kein Schatten.
        assert_eq!(sichtbarkeit(&pool, &k, None, [0.5, 0.5], 0.5), 1.0);
    }

    #[test]
    fn nachfolger_rechnet_konstante_dichte() {
        // Kaskade: Dichte faellt mit dem Quadrat des Kugelradius.
        let nah = dichte_kaskade(2048, 10.0);
        let fern = dichte_kaskade(2048, 160.0);
        assert!(
            nah / fern > 200.0,
            "Kaskaden-Dichte faellt quadratisch: {nah}/{fern}"
        );
        // Karte: eine Seite von 2 m bei 128 Texeln — 4096 Texel/m²,
        // und diese Zahl ist ueberall dieselbe.
        assert_eq!(dichte_karte(128, 2.0), 4096.0);
        assert_eq!(meter_pro_seite(80.0, 16), 10.0);
        assert_eq!(
            dichte_karte(128, meter_pro_seite(80.0, 16)),
            (128 * 128) as f32 / 100.0
        );
    }
}
