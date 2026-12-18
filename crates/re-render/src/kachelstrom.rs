//! Kachelstrom: Texturen seitenweise liefern statt resident halten
//! (M19, Kiste 5 — die andere Hälfte des schweren Pfads, docs/vram.md).
//!
//! Die RAM-Kopie ist die Authorität: eine [`Quelle`] hält je Ebene einer
//! Palette (oder einzelner Karte) die vollständige Mip-Pyramide — ihre
//! Bytes sind das Wort, das je Seite auf die Graphikkarte wandert. Der
//! [`Strom`] führt das zentrale Budget: er weiß, welche Seiten (Mip-
//! Ebene × Kachelraster) schon resident sind, welche der Rahmen braucht,
//! und was wohin darf. Die Graphikseite (Schritt 2, `re-wgpu`) ist ein
//! reiner Vollstrecker: sie holt [`Stromlauf`] ab und lädt/entlässt
//! genau diese Seiten — keine eigene Wahl, keine Überraschung.
//!
//! Hausvertrag (Parität mit dem M3b-Zell-Streamer, derselbe Geist):
//! * **Determinismus.** Jede Reihenfolge ist total sortiert
//!   ([`Seite`]-Schlüssel, Rahmenzähler); [`Strom::sorge`] liefert aus
//!   gleichen Meldungen immer denselben [`Stromlauf`]. Keine
//!   HashMap-Reihenfolge verlässt das Modul.
//! * **Pooling statt Entladen.** Unbeliebte Seiten bleiben resident,
//!   bis das Budget Druck macht; ein Wackler an der Nachfragekante
//!   kostet keinen Reload.
//! * **Verdrängung.** Gemeldete Seiten sind unantastbar; Opfer
//!   Sortierung: ungeliebteste zuerst (am längsten nicht gemeldet),
//!   bei Gleichstand die groben Ebenen vor den feinen (wie beim
//!   M3b-Zell-Streamer: erst das grobe Raster räumen), dann der
//!   Schlüssel.
//! * **Ein-Rahmen-Asynchronie.** Eine bestellte Seite wird
//!   frühestens im Folge-Rahmen resident — der Upload dauert einen
//!   Rahmen; doppelte Bestellungen derselben Seite gibt es nicht.
//!
//! Ohne Druck, ohne Meldung geschieht nichts — der Strom ist ein
//! Buchhalter, kein Wecker.

use std::collections::{HashMap, HashSet};

/// Kantenlänge einer Seite in Texel (Potenz 2 — Teilung bleibt exakt).
pub const KACHELKANTE: u32 = 64;

/// Eine Seite: Schublade × Mip-Ebene × Kachel im Ebenenraster.
/// Totale Ordnung über alle Felder — der Determinismus-Anker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Seite {
    /// Ebene der Quelle (Palette-Schicht), 0..lagen.
    pub lage: u32,
    /// Mip-Ebene innerhalb der Pyramide, 0 = Vollauflösung.
    pub ebene: u32,
    /// Kachelspalte/-zeile im Ebenenraster.
    pub sx: u32,
    pub sy: u32,
}

/// Kantenlänge der Mip-Ebene `e` aus `basis` (mindestens 1).
pub fn kante(basis: u32, e: u32) -> u32 {
    (basis >> e).max(1)
}

/// Zahl der Mip-Ebenen einer Achse: 1 + floor(log2(basis)).
pub fn ebenen(basis: u32) -> u32 {
    let mut n = 1;
    let mut k = basis;
    while k > 1 {
        k >>= 1;
        n += 1;
    }
    n
}

/// Zahl der Seitenkacheln je Achse einer Mip-Ebene.
pub fn seiten(basis: u32, e: u32) -> u32 {
    kante(basis, e).div_ceil(KACHELKANTE)
}

/// Nächste Mip-Ebene für eine Abtastdichte: `texel_pro_pixel` Texel
/// der Grundebene je Ziel-Pixel → `floor(log2(·))`, an die Ebenenzahl
/// geklemmt. Einfache f32-Rechnerei — bitgenau auf jeder Plattform.
pub fn wahle_ebene(texel_pro_pixel: f32, ebenen_max: u32) -> u32 {
    if texel_pro_pixel.is_nan() || texel_pro_pixel <= 1.0 {
        return 0;
    }
    let e = texel_pro_pixel.log2().floor();
    if e < 0.0 {
        return 0;
    }
    (e as u64).min((ebenen_max - 1) as u64) as u32
}

/// Naechster Texelindex mit Repeat: `floor(u * seite)` modulo seite —
/// Zug für Zug die Regel von [`crate::sichtpuffer::TextureArray::sample`]
/// (dieselbe f64-arme Ganzzahl-Rechnerei, dieselbe Klemmung).
fn wrap_floor(u: f32, seite: u32) -> u32 {
    let t = (u * seite as f32).floor();
    let ti = if t >= 2_147_483_000.0 {
        2_147_483_000i64
    } else if t <= -2_147_483_000.0 {
        -2_147_483_000i64
    } else {
        t as i64
    };
    let s = seite as i64;
    ((ti % s) + s) as u32 % seite
}

/// Die Authorität: eine Karte (RGBA8) mit vollständiger Mip-Pyramide.
/// Die Pyramide wird ganzzahlig geboxfiltert — `(a + b + c + d + 2) >> 2`,
/// Randachsen ungrader Größe klammern an die letzte Zeile/Spalte.
/// Dieser Bytesatz ist DAS Wort für alle Uploads; die GPU erfindet
/// keine eigenen Mips.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pyramide {
    pub width: u32,
    pub height: u32,
    /// Ebene 0 zuerst; je Ebene Zeilen-major RGBA8.
    pub stufen: Vec<Vec<u8>>,
}

impl Pyramide {
    /// Baumt die Pyramide aus rohem RGBA8 (Größenprüfung inklusive).
    pub fn neu(texel: &[u8], width: u32, height: u32) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("Pyramide braucht Masse > 0".into());
        }
        if texel.len() != (width * height * 4) as usize {
            return Err(format!(
                "Texelsatz {} Bytes, erwartet {}",
                texel.len(),
                width * height * 4
            ));
        }
        let mut stufen = vec![texel.to_vec()];
        let (mut w, mut h) = (width, height);
        while w > 1 || h > 1 {
            let (nw, nh) = (kante(w, 1), kante(h, 1));
            let vorher = stufen.last().expect("Ebene 0 liegt");
            let mut next = vec![0u8; (nw * nh * 4) as usize];
            for y in 0..nh {
                for x in 0..nw {
                    for k in 0..4 {
                        let mut summe = 0u32;
                        for dy in 0..2 {
                            for dx in 0..2 {
                                // Ungrade Achsen: die letzte Zeile/Spalte
                                // vertritt sich selbst (Klemmung).
                                let sx = (2 * x + dx).min(w - 1);
                                let sy = (2 * y + dy).min(h - 1);
                                summe += vorher[((sy * w + sx) as usize) * 4 + k] as u32;
                            }
                        }
                        next[((y * nw + x) as usize) * 4 + k] = ((summe + 2) >> 2) as u8;
                    }
                }
            }
            stufen.push(next);
            w = nw;
            h = nh;
        }
        Ok(Self {
            width,
            height,
            stufen,
        })
    }

    /// Zahl der Seiten je Achse (x, y) einer Mip-Ebene.
    pub fn seitenraster(&self, ebene: u32) -> (u32, u32) {
        (seiten(self.width, ebene), seiten(self.height, ebene))
    }

    /// Kantenlängen (x, y) der Mip-Ebene.
    pub fn ebenen_kante(&self, ebene: u32) -> (u32, u32) {
        (kante(self.width, ebene), kante(self.height, ebene))
    }

    /// Größe einer Seite in Bytes (Rechteck, am Ebenenrand beschnitten).
    pub fn seiten_groesse(&self, ebene: u32, sx: u32, sy: u32) -> usize {
        self.seiten_bytes_inhalt(ebene, sx, sy).len()
    }

    /// Die rohen Bytes einer Seite — der Upload-Inhalt (Zeilen-major,
    /// beschnittene Breite je Zeile).
    pub fn seiten_bytes_inhalt(&self, ebene: u32, sx: u32, sy: u32) -> Vec<u8> {
        let stufe = &self.stufen[ebene as usize];
        let (kx, ky) = self.ebenen_kante(ebene);
        let x0 = sx * KACHELKANTE;
        let y0 = sy * KACHELKANTE;
        if x0 >= kx || y0 >= ky {
            return Vec::new();
        }
        let bw = KACHELKANTE.min(kx - x0);
        let bh = KACHELKANTE.min(ky - y0);
        let mut out = Vec::with_capacity((bw * bh * 4) as usize);
        for dy in 0..bh {
            let y = y0 + dy;
            let i0 = ((y * kx + x0) as usize) * 4;
            out.extend_from_slice(&stufe[i0..i0 + (bw * 4) as usize]);
        }
        out
    }

    /// Naechster Texel der Ebene bei `uv` — dieselbe floor-Wrap-Regel
    /// wie [`crate::sichtpuffer::TextureArray::sample`] auf Ebene 0.
    pub fn prob(&self, ebene: u32, uv: [f32; 2]) -> [u8; 4] {
        let (kx, ky) = self.ebenen_kante(ebene);
        let tx = wrap_floor(uv[0], kx);
        let ty = wrap_floor(uv[1], ky);
        let i = ((ty * kx + tx) as usize) * 4;
        let s = &self.stufen[ebene as usize];
        [s[i], s[i + 1], s[i + 2], s[i + 3]]
    }
}

/// Mehrere Pyramiden unter einem Strom (die bindless-artige Palette).
#[derive(Clone, Debug)]
pub struct Quelle {
    pub karten: Vec<Pyramide>,
}

impl Quelle {
    /// Aus einer Palette: jede Schicht wird eine Pyramide.
    pub fn aus_palette(pal: &crate::sichtpuffer::TextureArray) -> Result<Self, String> {
        let mut karten = Vec::with_capacity(pal.layers.len());
        for (i, l) in pal.layers.iter().enumerate() {
            karten.push(
                Pyramide::neu(l, pal.width, pal.height).map_err(|e| format!("Schicht {i}: {e}"))?,
            );
        }
        Ok(Self { karten })
    }

    /// Einzelne Karte (kein Paletten-Zwang für kleine Konsumenten).
    pub fn aus_karte(texel: &[u8], width: u32, height: u32) -> Result<Self, String> {
        Ok(Self {
            karten: vec![Pyramide::neu(texel, width, height)?],
        })
    }

    /// Bytes, die eine Seite auf der Karte kosten würde.
    pub fn seiten_bytes(&self, s: &Seite) -> u64 {
        self.karten[s.lage as usize].seiten_groesse(s.ebene, s.sx, s.sy) as u64
    }

    /// Der Upload-Content einer Seite.
    pub fn inhalt(&self, s: &Seite) -> Vec<u8> {
        self.karten[s.lage as usize].seiten_bytes_inhalt(s.ebene, s.sx, s.sy)
    }

    /// Referenz-Texel: Schicht + Ebene + UV → RGBA8 (Paritätsmaß des
    /// GPU-Tors, Schritt 2).
    pub fn prob(&self, lage: u32, ebene: u32, uv: [f32; 2]) -> [u8; 4] {
        self.karten[lage as usize].prob(ebene, uv)
    }

    /// Alle Seiten einer Mip-Ebene, die ein UV-Rechteck streift —
    /// Meldehelfer der Konsumenten. Spannt die Achse eine ganze
    /// Wiederholung (>= 1.0), ist die Lage in dieser Achse voll im
    /// Bedarf; kuerzere Rechtecke werden auf eine Wiederholung
    /// gewickelt (wrap_floor beider Enden).
    pub fn bedarf_rechteck(
        &self,
        lage: u32,
        ebene: u32,
        uv_min: [f32; 2],
        uv_max: [f32; 2],
    ) -> Vec<Seite> {
        let k = &self.karten[lage as usize];
        let (kx, ky) = k.ebenen_kante(ebene);
        let (gx, gy) = self.seitenraster(lage, ebene);
        // Die Oberkante soll noch ins letzte Texel fallen: ein ULP nach
        // innen, dann floor-Wrap.
        let (sx0, sx1) = if uv_max[0] - uv_min[0] >= 1.0 {
            (0, gx - 1)
        } else {
            (
                wrap_floor(uv_min[0], kx) / KACHELKANTE,
                wrap_floor(ulp_einwaerts(uv_max[0]), kx) / KACHELKANTE,
            )
        };
        let (sy0, sy1) = if uv_max[1] - uv_min[1] >= 1.0 {
            (0, gy - 1)
        } else {
            (
                wrap_floor(uv_min[1], ky) / KACHELKANTE,
                wrap_floor(ulp_einwaerts(uv_max[1]), ky) / KACHELKANTE,
            )
        };
        let mut out = Vec::new();
        for sy in sy0..=sy1 {
            for sx in sx0..=sx1 {
                out.push(Seite {
                    lage,
                    ebene,
                    sx,
                    sy,
                });
            }
        }
        out
    }

    /// Seitenraster (x, y) einer Schicht auf einer Mip-Ebene.
    pub fn seitenraster(&self, lage: u32, ebene: u32) -> (u32, u32) {
        let k = &self.karten[lage as usize];
        k.seitenraster(ebene)
    }
}

/// Naechster darstellbarer Wert in Richtung 0 (ein ULP einwaerts) —
/// fuer nichtnegative, endliche UV. Bei endlichen positiven Werten
/// zaehlt das Bitmuster mit dem Wert, das Dekrement ist der ULP.
fn ulp_einwaerts(u: f32) -> f32 {
    if u <= 0.0 || !u.is_finite() {
        return u;
    }
    f32::from_bits(u.to_bits() - 1)
}

/// Was [`Strom::sorge`] einem Rahmen empfiehlt: hochladen, entlassen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stromlauf {
    /// Diese Seiten haben in diesem Rahmen die Karte erreicht.
    pub laden: Vec<Seite>,
    /// Diese Seiten dürfen die Karte verlassen (die RAM-Kopie bleibt).
    pub entlassen: Vec<Seite>,
}

/// Der Buchhalter. Synchron aufrufbar, deterministisch, GPU-frei.
pub struct Strom {
    quelle: Quelle,
    budget_bytes: u64,
    /// Bestellungen je Rahmen (Decke).
    ladegrenze: usize,
    /// Hoechstzahl residenter + unterwegs-Seiten (Slot-Decke der
    /// Graphikseite; Standard: unbegrenzt).
    kapazitaet: usize,
    /// Seiten, die der laufende Rahmen gemeldet hat.
    gemeldet: HashSet<Seite>,
    /// resident: Seite → letzter Rahmen ihrer Meldung.
    resident: HashMap<Seite, u32>,
    bytes_resident: u64,
    /// unterwegs: Seite → Rahmen, in dem sie resident wird.
    unterwegs: HashMap<Seite, u32>,
    bytes_unterwegs: u64,
    /// Zähler für die Statistik (Beweise, Panel).
    ramen: u32,
    pub hochgeladen: u64,
    pub entlassen_gesamt: u64,
}

impl Strom {
    /// Ein Strom über der Quelle, dem zentralen VRAM-Budget (Bytes)
    /// und einer Bestelldecke je Rahmen.
    pub fn neu(quelle: Quelle, budget_bytes: u64, ladegrenze: usize) -> Self {
        Self {
            quelle,
            budget_bytes,
            ladegrenze: ladegrenze.max(1),
            kapazitaet: usize::MAX,
            gemeldet: HashSet::new(),
            resident: HashMap::new(),
            bytes_resident: 0,
            unterwegs: HashMap::new(),
            bytes_unterwegs: 0,
            ramen: 0,
            hochgeladen: 0,
            entlassen_gesamt: 0,
        }
    }

    pub fn quelle(&self) -> &Quelle {
        &self.quelle
    }

    /// Slot-Decke: hochstens n Seiten zugleich resident oder
    /// unterwegs — die Graphikseite hat nur n Slots. Bedarf jenseits
    /// der Decke wird nicht bestellt (und verdraengt niemanden):
    /// Ueberforderung bleibt stabil, statt zu schaukeln.
    pub fn mit_kapazitaet(mut self, n: usize) -> Self {
        self.kapazitaet = n.max(1);
        self
    }

    /// Vorbelegung: alle Seiten aller Schichten der Grundebene sofort
    /// resident buchen — der Vollvorrat, wenn das Budget die ganze
    /// Palette traegt. Der Aufrufer laedt die returneden Seiten
    /// synchron hoch (kein Rahmenverzug); die Buchfuehrung fuehrt sie
    /// ab diesem Rahmen als resident. Rueckgabe in Bestellreihenfolge.
    pub fn vorbelegung_voll(&mut self, rahmen: u32) -> Vec<Seite> {
        let mut alle = Vec::new();
        for lage in 0..self.quelle.karten.len() as u32 {
            let (gx, gy) = self.quelle.karten[lage as usize].seitenraster(0);
            for sy in 0..gy {
                for sx in 0..gx {
                    alle.push(Seite {
                        lage,
                        ebene: 0,
                        sx,
                        sy,
                    });
                }
            }
        }
        alle.sort();
        for s in &alle {
            if !self.resident.contains_key(s) && !self.unterwegs.contains_key(s) {
                let b = self.quelle.seiten_bytes(s);
                self.resident.insert(*s, rahmen);
                self.bytes_resident += b;
                self.hochgeladen += 1;
            }
        }
        alle
    }

    /// Der Rahmen meldet: diese Seite wird (voraussichtlich) getastet.
    pub fn melde(&mut self, s: Seite) {
        self.gemeldet.insert(s);
    }

    /// Bequem: ganzer Bedarfsschub auf einmal.
    pub fn melde_all(&mut self, seiten: &[Seite]) {
        self.gemeldet.extend(seiten.iter().copied());
    }

    /// Der Stand der Dinge (Beweise, Panel).
    pub fn bytes_resident(&self) -> u64 {
        self.bytes_resident
    }

    /// Zahl der residenten Seiten (Panel, Tore).
    pub fn resident_seiten(&self) -> u64 {
        self.resident.len() as u64
    }

    pub fn ist_resident(&self, s: &Seite) -> bool {
        self.resident.contains_key(s)
    }

    /// Rahmen abschließen: Ankömmlinge buchen, Bedarf bestellen, bei
    /// Druck verdrängen. Immer derselbe Ablauf für dieselben Meldungen
    /// — total sortiert, HashMap-Reihenfolge verlässt nichts.
    pub fn sorge(&mut self, rahmen: u32) -> Stromlauf {
        debug_assert!(rahmen >= self.ramen, "der Rahmen zählt vorwärts");
        self.ramen = rahmen;
        let mut lauf = Stromlauf::default();
        // 1) Ankunft: was diesen Rahmen erreicht, ist resident.
        let mut arrived: Vec<Seite> = self
            .unterwegs
            .iter()
            .filter(|(_, r)| **r <= rahmen)
            .map(|(s, _)| *s)
            .collect();
        arrived.sort();
        for s in arrived {
            self.unterwegs.remove(&s);
            let b = self.quelle.seiten_bytes(&s);
            self.bytes_unterwegs -= b;
            self.resident.insert(s, rahmen);
            self.bytes_resident += b;
            self.hochgeladen += 1;
            lauf.laden.push(s);
        }
        // 2) Liebe aktualisieren: gemeldete residente Seiten merken.
        let gemeldet: Vec<Seite> = {
            let mut v: Vec<Seite> = self.gemeldet.iter().copied().collect();
            v.sort();
            v
        };
        for s in &gemeldet {
            if let Some(last) = self.resident.get_mut(s) {
                *last = rahmen;
            }
        }
        // 3) Fehlenden Bedarf (feine Ebenen zuerst — sie tragen das
        //    Bild; totale Seite-Ordnung) in den Upload stellen.
        let fehlt: Vec<Seite> = gemeldet
            .iter()
            .copied()
            .filter(|s| !self.resident.contains_key(s) && !self.unterwegs.contains_key(s))
            .collect();
        // Räumung zuerst: Bedarf muß ins Budget passen, sonst verdrängt
        // er das Unbeliebteste.
        let vertriebene = self.freiraeumen(&fehlt, &gemeldet);
        lauf.entlassen = vertriebene;
        let mut grenze = self.ladegrenze;
        for s in fehlt {
            if grenze == 0 {
                break;
            }
            if self.resident.len() + self.unterwegs.len() >= self.kapazitaet {
                break; // Slot-Decke erreicht — Ueberforderung schaukelt nicht
            }
            let b = self.quelle.seiten_bytes(&s);
            if self.bytes_resident + self.bytes_unterwegs + b > self.budget_bytes {
                continue; // paßt nicht — kleinere Seiten könnten noch passen
            }
            self.unterwegs.insert(s, rahmen + 1);
            self.bytes_unterwegs += b;
            grenze -= 1;
        }
        // 4) Bedarf ist verbraucht.
        self.gemeldet.clear();
        self.entlassen_gesamt += lauf.entlassen.len() as u64;
        lauf
    }

    /// Residente Seiten opfern, bis der Bedarf ins Budget paßt.
    /// Sortierung total: am längsten ungesehene zuerst, bei Gleichstand
    /// grobe Ebenen vor feinen (M3b-Regel), dann der Schlüssel.
    /// Gemeldete Seiten sind unantastbar. Liefert die Entlassenen in
    /// Opferreihenfolge.
    fn freiraeumen(&mut self, fehlt: &[Seite], gemeldet: &[Seite]) -> Vec<Seite> {
        let needed: HashSet<Seite> = fehlt.iter().chain(gemeldet.iter()).copied().collect();
        let need_bytes: u64 = fehlt.iter().map(|s| self.quelle.seiten_bytes(s)).sum();
        let frei = self
            .budget_bytes
            .saturating_sub(self.bytes_resident + self.bytes_unterwegs);
        let platz = self
            .kapazitaet
            .saturating_sub(self.resident.len() + self.unterwegs.len());
        if fehlt.is_empty() || (need_bytes <= frei && fehlt.len() <= platz) {
            return Vec::new();
        }
        let mut opfer: Vec<(u32, u32, Seite)> = self
            .resident
            .iter()
            .filter(|(s, _)| !needed.contains(s))
            .map(|(s, last)| (*last, u32::MAX - s.ebene, *s))
            .collect();
        // (last aufsteigend, Komplement der Ebene aufsteigend — also
        // ebene ABSTEIGEND: grobe zuerst —, Seite).
        opfer.sort();
        let zu_freien = need_bytes.saturating_sub(frei);
        let zahl_not = fehlt.len().saturating_sub(platz);
        let mut freigeworden = 0u64;
        let mut entlassen = Vec::new();
        for (_, _, s) in opfer {
            if freigeworden >= zu_freien && entlassen.len() >= zahl_not {
                break;
            }
            self.resident.remove(&s);
            let b = self.quelle.seiten_bytes(&s);
            self.bytes_resident -= b;
            freigeworden += b;
            entlassen.push(s);
        }
        entlassen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Farbverlauf 4×4: r = x·40, g = y·40, b = 0, a = 200.
    fn rampinette(w: u32, h: u32) -> Vec<u8> {
        let mut v = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                v.extend_from_slice(&[(x * 40) as u8, (y * 40) as u8, 0, 200]);
            }
        }
        v
    }

    #[test]
    fn pyramide_boxfilter_wort_getreu() {
        let p = Pyramide::neu(&rampinette(4, 4), 4, 4).expect("4×4");
        assert_eq!(p.stufen.len(), 3, "4 → 2 → 1");
        // Handgerechnet: r(0,0) = (0+40+0+40+2)>>2 = 20,
        // r(1,1) = (80+120+80+120+2)>>2 = 100.
        assert_eq!(&p.stufen[1][0..4], &[20, 20, 0, 200]);
        assert_eq!(&p.stufen[1][12..16], &[100, 100, 0, 200]);
        // Endstufe: (20+100+20+100+2)>>2 = 60 — der Rampen-Mittelwert.
        assert_eq!(p.stufen[2].len(), 4);
        assert_eq!(&p.stufen[2][0..4], &[60, 60, 0, 200]);
        // Alpha-Mittel bleibt exakt 200 (kein Drift über Stufen).
        assert_eq!(p.stufen[1][3], 200);
    }

    #[test]
    fn ungrade_achse_klemmt() {
        // 3×1: Stufe 1 hat kante(3,1)=1 Texel; die letzte Spalte
        // vertritt sich selbst (Klemmung): r = (0+40+0+40+2)>>2 = 20.
        let p = Pyramide::neu(&rampinette(3, 1), 3, 1).expect("3×1");
        assert_eq!(p.stufen.len(), 2, "3 → 1");
        assert_eq!(p.stufen[1].len(), 4);
        assert_eq!(&p.stufen[1][0..4], &[20, 0, 0, 200]);
    }

    #[test]
    fn seiten_rastern_und_rekonstruieren() {
        let p = Pyramide::neu(&rampinette(96, 64), 96, 64).expect("96×64");
        assert_eq!(p.seitenraster(0), (2, 1), "64er-Kacheln: 96 → 2, 64 → 1");
        assert_eq!(p.seitenraster(1), (1, 1), "48×32 paßt eine");
        assert_eq!(p.seitenraster(6), (1, 1), "die Endstufe 1×1");
        // Fuge an der Rechten Kante: die zweite Seite ist 32 breit.
        assert_eq!(p.seiten_groesse(0, 1, 0), (32 * 64 * 4) as usize);
        // Zug-um-Zug-Fuge: je Quellenzeile die Seiten von links nach
        // rechts — verschieden breite Seiten werden Zeile für Zeile
        // gefügt, nicht Block an Block.
        let mut rekon = Vec::new();
        for y in 0..64 {
            for sx in 0..2 {
                let inhalt = p.seiten_bytes_inhalt(0, sx, 0);
                let breite = inhalt.len() / (64 * 4);
                let off = y * breite * 4;
                rekon.extend_from_slice(&inhalt[off..off + breite * 4]);
            }
        }
        assert_eq!(rekon, p.stufen[0], "Seitenfüge = Quelle");
    }

    #[test]
    fn prob_folgt_der_palettenregel() {
        let pal = crate::sichtpuffer::TextureArray::new(
            96,
            64,
            vec![rampinette(96, 64), rampinette(96, 64)],
        )
        .expect("Palette");
        let q = Quelle::aus_palette(&pal).expect("Quelle");
        for uv in [
            [0.0f32, 0.0],
            [0.5, 0.25],
            [0.9999, 0.9999],
            [1.25, -0.25],
            [0.333, 2.75],
        ] {
            assert_eq!(q.prob(0, 0, uv), pal.sample(0, uv), "uv {uv:?}");
            assert_eq!(q.prob(1, 0, uv), pal.sample(1, uv), "uv {uv:?}");
        }
    }

    #[test]
    fn wahle_ebene_treppt_exakt() {
        assert_eq!(wahle_ebene(0.3, 8), 0);
        assert_eq!(wahle_ebene(1.0, 8), 0);
        assert_eq!(wahle_ebene(2.0, 8), 1);
        assert_eq!(wahle_ebene(3.9, 8), 1);
        assert_eq!(wahle_ebene(4.0, 8), 2);
        assert_eq!(wahle_ebene(1024.0, 8), 7, "gegen die Ebenenzahl geklemmt");
    }

    #[test]
    fn budget_haelt_und_verdraengt_ungeliebte() {
        // Eine 128×128-Karte: vier Seiten Ebene 0 à 16384 Bytes.
        // Budget = zwei Seiten. Die totale Seite-Ordnung vergleicht
        // sx vor sy — Reihenfolge: s00, s01, s10, s11.
        let texel = rampinette(128, 128);
        let q = Quelle::aus_karte(&texel, 128, 128).expect("Quelle");
        assert_eq!(
            q.seiten_bytes(&Seite {
                lage: 0,
                ebene: 0,
                sx: 0,
                sy: 0
            }),
            16384
        );
        let mut st = Strom::neu(q, 2 * 16384, 8);
        let s00 = Seite {
            lage: 0,
            ebene: 0,
            sx: 0,
            sy: 0,
        };
        let s01 = Seite {
            lage: 0,
            ebene: 0,
            sx: 0,
            sy: 1,
        };
        let s10 = Seite {
            lage: 0,
            ebene: 0,
            sx: 1,
            sy: 0,
        };
        let s11 = Seite {
            lage: 0,
            ebene: 0,
            sx: 1,
            sy: 1,
        };
        // Rahmen 0: alles melden — nur zwei finden den Upload.
        st.melde_all(&[s00, s01, s10, s11]);
        let lauf = st.sorge(0);
        assert!(lauf.laden.is_empty(), "Ankunft erst im Folge-Rahmen");
        assert_eq!(st.bytes_resident(), 0);
        // Rahmen 1: die zwei bestellten sind angekommen.
        st.melde_all(&[s00, s01, s10, s11]);
        let lauf = st.sorge(1);
        assert_eq!(lauf.laden, vec![s00, s01], "totale Ordnung: sx vor sy");
        assert_eq!(st.bytes_resident(), 2 * 16384);
        // s10 und s11 klopfen weiter an — niemand ungeliebt, niemand weicht.
        st.melde_all(&[s00, s01, s10]);
        let lauf = st.sorge(2);
        assert!(
            lauf.entlassen.is_empty(),
            "alles Gemeldete ist resident — niemand ist Opfer"
        );
        assert!(lauf.laden.is_empty());
        // s00 wird nicht mehr geliebt: s10 verdrängt es, Zug um Zug.
        st.melde_all(&[s10, s01]);
        let lauf = st.sorge(3);
        assert_eq!(lauf.entlassen, vec![s00], "am längsten ungesehen zuerst");
        assert_eq!(lauf.laden, Vec::new(), "s10 ist erst unterwegs");
        st.melde_all(&[s10, s01]);
        let lauf = st.sorge(4);
        assert_eq!(lauf.laden, vec![s10]);
        assert!(
            st.ist_resident(&s01) && st.ist_resident(&s10) && !st.ist_resident(&s00),
            "s00 ist gewichen, s11 kam nie hinein"
        );
        assert_eq!(st.bytes_resident(), 2 * 16384, "die Budgetdecke hält");
        assert_eq!(st.hochgeladen, 3);
        assert_eq!(st.entlassen_gesamt, 1);
        let _ = s11;
    }

    #[test]
    fn grobe_ebenen_weichen_zuerst() {
        // Zwei Seiten, gleich ungeliebt: eine grobe (Ebene 1) und eine
        // feine — die grobe muß dem Druck weichen, wie bei M3b.
        let texel = rampinette(128, 128);
        let q = Quelle::aus_karte(&texel, 128, 128).expect("Quelle");
        let mut st = Strom::neu(q, 16384, 8);
        let fein = Seite {
            lage: 0,
            ebene: 0,
            sx: 0,
            sy: 0,
        };
        let grob = Seite {
            lage: 0,
            ebene: 1,
            sx: 0,
            sy: 0,
        };
        st.melde_all(&[grob]);
        st.sorge(0);
        st.melde_all(&[grob]);
        let lauf = st.sorge(1);
        assert_eq!(lauf.laden, vec![grob], "die grobe Seite ist resident");
        // Ein Rahmen Pause für beide, dann ruft die feine Ebene.
        st.sorge(2);
        st.melde_all(&[fein]);
        let lauf = st.sorge(3);
        assert_eq!(lauf.entlassen, vec![grob], "grob weicht vor fein");
    }

    #[test]
    fn pooling_ohne_druck_bleibt_resident() {
        let texel = rampinette(128, 128);
        let q = Quelle::aus_karte(&texel, 128, 128).expect("Quelle");
        let mut st = Strom::neu(q, 4 * 16384, 8);
        let a = Seite {
            lage: 0,
            ebene: 0,
            sx: 0,
            sy: 0,
        };
        st.melde_all(&[a]);
        st.sorge(0);
        st.sorge(1);
        // drei Rahmen ohne jede Meldung: kein Entlassen, kein Reload.
        for r in 2..5 {
            let lauf = st.sorge(r);
            assert!(lauf.entlassen.is_empty() && lauf.laden.is_empty());
            assert!(st.ist_resident(&a), "Pooling statt Entladen");
        }
    }

    #[test]
    fn ladegrenze_trickelt() {
        let texel = rampinette(128, 128);
        let q = Quelle::aus_karte(&texel, 128, 128).expect("Quelle");
        let mut st = Strom::neu(q, 8 * 16384, 2);
        let s: Vec<Seite> = (0..2)
            .flat_map(|sy| {
                (0..2).map(move |sx| Seite {
                    lage: 0,
                    ebene: 0,
                    sx,
                    sy,
                })
            })
            .collect();
        // Der Bedarf bleibt über alle Rahmen bestehen — jeder Rahmen
        // meldet ihn neu (der Strom merkt sich keine Nachfrage).
        let mut rahmen = 0;
        let mut gesamt = Vec::new();
        while gesamt.len() < 4 {
            st.melde_all(&s);
            let lauf = st.sorge(rahmen);
            gesamt.extend(lauf.laden);
            rahmen += 1;
            assert!(rahmen < 9, "der Strom muß in endlicher Zeit liefern");
        }
        assert_eq!(gesamt.len(), 4, "alle vier Seiten sind angekommen");
        assert_eq!(st.hochgeladen, 4);
    }

    #[test]
    fn determinismus_gleicher_lauf_fuer_gleiche_meldungen() {
        let texel = rampinette(128, 128);
        let folge: Vec<Vec<Seite>> = vec![
            vec![Seite {
                lage: 0,
                ebene: 0,
                sx: 1,
                sy: 1,
            }],
            vec![
                Seite {
                    lage: 0,
                    ebene: 0,
                    sx: 0,
                    sy: 0,
                },
                Seite {
                    lage: 0,
                    ebene: 1,
                    sx: 0,
                    sy: 0,
                },
            ],
            vec![Seite {
                lage: 0,
                ebene: 1,
                sx: 0,
                sy: 0,
            }],
            vec![Seite {
                lage: 0,
                ebene: 0,
                sx: 1,
                sy: 0,
            }],
        ];
        let laeufe = || {
            let q = Quelle::aus_karte(&texel, 128, 128).expect("Quelle");
            let mut st = Strom::neu(q, 16384, 4);
            let mut out = Vec::new();
            for (i, meldung) in folge.iter().enumerate() {
                st.melde_all(meldung);
                out.push(st.sorge(i as u32));
            }
            out
        };
        assert_eq!(laeufe(), laeufe(), "derselbe Film, derselbe Strom");
    }

    #[test]
    fn slotdecke_begrenzt_trotz_byte_spielraum() {
        // Kante-Seiten sind kleiner als 16384 — das Byte-Budget
        // allein ließe mehr Seiten durch als Slots existieren. Die
        // Kapazitaetsdecke haelt dagegen, ohne zu schaukeln.
        let texel = rampinette(128, 128);
        let q = Quelle::aus_karte(&texel, 128, 128).expect("Quelle");
        let mut st = Strom::neu(q, 64 * 16384, 8).mit_kapazitaet(2);
        let s: Vec<Seite> = (0..2)
            .flat_map(|sy| {
                (0..2).map(move |sx| Seite {
                    lage: 0,
                    ebene: 0,
                    sx,
                    sy,
                })
            })
            .collect();
        st.melde_all(&s);
        st.sorge(0);
        let lauf = st.sorge(1);
        assert_eq!(lauf.laden.len(), 2, "nur zwei Slots");
        // Weiterer Bedarf, gleiche Meldung: niemand wird verdraengt,
        // die Ueberzahl bleibt unbestellt (stabil, kein Schaukeln).
        for r in 2..5 {
            st.melde_all(&s);
            let lauf = st.sorge(r);
            assert!(lauf.laden.is_empty() && lauf.entlassen.is_empty());
        }
        assert_eq!(st.bytes_resident(), 2 * 16384);
    }

    #[test]
    fn vollspanne_meldet_ganze_lage() {
        let texel = rampinette(256, 256);
        let q = Quelle::aus_karte(&texel, 256, 256).expect("Quelle");
        // Spanne > 1 Repeat in x: alle vier Spalten, Zeile 0.
        let b = q.bedarf_rechteck(0, 0, [-0.2, 0.0], [0.9, 0.01]);
        assert_eq!(b.len(), 4, "volle Breite, eine Seite hoch");
        assert!(b.iter().all(|s| s.sy == 0));
        // Volle Spanne in beiden Achsen = alle 16 Seiten.
        assert_eq!(q.bedarf_rechteck(0, 0, [-3.0, -3.0], [9.0, 9.0]).len(), 16);
        assert_eq!(q.seitenraster(0, 0), (4, 4));
    }

    #[test]
    fn vollvorrat_bucht_synchron_und_haelt() {
        // Vorbelegung bucht alle Grundebenen-Seiten sofort resident —
        // der Modus hinter dem Vollvorrat der Graphikseite.
        let texel = rampinette(128, 128);
        let q = Quelle::aus_karte(&texel, 128, 128).expect("Quelle");
        let total = 4 * 16384;
        let mut st = Strom::neu(q.clone(), total, 8).mit_kapazitaet(4);
        let alle = st.vorbelegung_voll(0);
        assert_eq!(alle.len(), 4);
        assert_eq!(st.bytes_resident(), total);
        assert!(alle.iter().all(|s| st.ist_resident(s)));
        // Gleicher Bedarf, weitere Rahmen: kein Upload, keine Entlaesstnis.
        for r in 1..4 {
            st.melde_all(&alle);
            let lauf = st.sorge(r);
            assert!(lauf.laden.is_empty() && lauf.entlassen.is_empty());
        }
        assert_eq!(st.hochgeladen, 4);
    }

    #[test]
    fn bedarf_rechteck_trifft_die_seiten() {
        let texel = rampinette(256, 256);
        let q = Quelle::aus_karte(&texel, 256, 256).expect("Quelle");
        // Halbe Breite, halbe Hoehe: Texel 0..127 in beiden Achsen —
        // beide Spalten, beide Zeilen.
        let b = q.bedarf_rechteck(0, 0, [0.0, 0.0], [0.5, 0.5]);
        assert_eq!(
            b,
            vec![
                Seite {
                    lage: 0,
                    ebene: 0,
                    sx: 0,
                    sy: 0,
                },
                Seite {
                    lage: 0,
                    ebene: 0,
                    sx: 1,
                    sy: 0,
                },
                Seite {
                    lage: 0,
                    ebene: 0,
                    sx: 0,
                    sy: 1,
                },
                Seite {
                    lage: 0,
                    ebene: 0,
                    sx: 1,
                    sy: 1,
                },
            ]
        );
        // Volle Fläche: 4×4 Seiten bei 256er Grundebene.
        assert_eq!(q.bedarf_rechteck(0, 0, [0.0, 0.0], [1.0, 1.0]).len(), 16);
        // Ein Texel am rechten Rand: Oberkante 1.0 zaehlt ins letzte Texel.
        let e = q.bedarf_rechteck(0, 0, [0.99, 0.0], [1.0, 0.01]);
        assert_eq!(
            e,
            vec![Seite {
                lage: 0,
                ebene: 0,
                sx: 3,
                sy: 0
            }]
        );
    }
}
