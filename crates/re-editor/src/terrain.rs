//! Terrain-Editor (M11 Breite, Box T, Teil 1): Hoehtabelle als
//! Dokument, ein deterministischer Value-Noise-Kern mit Seed und
//! Pinsel-Edits ueber die Naht (ADR-0007).
//!
//! Doppelte Adressierbarkeit: Was das Terrain-Panel knopft, ist als
//! `terrain.*`-Werkzeug adressierbar — Panel, Konsole und Agentin nutzen
//! denselben Weg durch die Registry. Strukturelle Editen (Raster
//! anlegen, Rauschen fuellen, Pinsel, Einebnen, Demo, Laden) laufen
//! durch den Historien-Stapel und sind undo-sicher; Hoehen-Abfragen
//! sind Anfragen und schreiben bewusst keinen Historien-Eintrag.
//!
//! Der Kern ist reine CPU-Referenz (Paritaets-Doktrin): ein
//! SplitMix-artiger Ganzzahl-Hash auf Gitterpunkte, weiche
//! Zwischenwerte und fest definierte Faltung (fBm) — gleiche Zahlen in
//! Test, CI und Release-Bau auf jeder Plattform, ohne Geraet oder
//! Zufallsbibliothek. Gleicher Seed, gleiche Landschaft; das ist das
//! Versprechen der PCG-Seite (deterministic seeds).
//!
//! Die Viewport-Darstellung kam in Box AB nach: Dieselbe Hoehentabelle
//! vernetzt das Fenster als Relief-Mesh mit Farbblatt aus den
//! Farblayern (`gelaende_mesh`/`gelaende_textur`/`streu_buendel` —
//! Kerne, die `terrain.mesh` abliest); ein PCG-Graph fuer die Streu
//! (Regel-Knoten, LOD) bleibt als eigener Schritt gemerkt.
//!
//! Sperr-Disziplin wie in [`crate::audio`] und [`crate::nav`]:
//! Dokument-Sperre immer frei, ehe Stapel-Sperre genommen wird — die
//! Reihenfolge bildet keinen Zyklus.

use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::undo::{Command, CommandStack, SharedCommandStack};
use crate::workspace::Workspace;
use crate::{EditorState, SharedEditorState};

// ── Kern: Hash und Rauschen (CPU-Referenz) ─────────────────────────────

/// SplitMix64-Endstufe: bijekterer Integer-Mischer ohne Zustände.
fn mischen(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Deterministischer Gitterwert in [0, 1) fuer einen ganzzahligen
/// Gitterpunkt — die Basis des Value-Rauschens.
fn gitterwert(seed: u64, x: i64, y: i64) -> f32 {
    let gemischt = mischen(
        seed ^ (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F),
    );
    // Die oberen 24 Bit gleichmaessig auf [0, 1) bilden.
    ((gemischt >> 40) as f32) * (1.0 / 16_777_216.0)
}

/// Weiche Abstimmung ( smootherstep ): nimmt der Werteflaeche die
/// Kanten des geraden Gitters.
fn weiche(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Value-Rauschen einer Gitterposition in Einheitskoordinaten (0..1),
/// mit fester Zahl okaven (1..=6). Ergebnis in [-0.5, 0.5].
pub fn rauschen(seed: u64, okaven: u32, fx: f32, fz: f32) -> f32 {
    let okaven = okaven.clamp(1, 6);
    let mut summe = 0.0f32;
    let mut gewicht = 0.5f32;
    let mut normierung = 0.0f32;
    for o in 0..okaven {
        let skala = (1u32 << o) as f32;
        let gx = fx * skala * 8.0;
        let gz = fz * skala * 8.0;
        let ix = gx.floor();
        let iz = gz.floor();
        let tx = weiche(gx - ix);
        let tz = weiche(gz - iz);
        let a = gitterwert(seed, ix as i64, iz as i64);
        let b = gitterwert(seed, ix as i64 + 1, iz as i64);
        let c = gitterwert(seed, ix as i64, iz as i64 + 1);
        let d = gitterwert(seed, ix as i64 + 1, iz as i64 + 1);
        let oben = a + (b - a) * tx;
        let unten = c + (d - c) * tx;
        summe += (oben + (unten - oben) * tz - 0.5) * gewicht;
        normierung += gewicht;
        gewicht *= 0.5;
    }
    summe / normierung.max(1e-6)
}

// ── Dokument ────────────────────────────────────────────────────────────

/// Hoechstzahl Farblayer pro Relief.
const LAYER_MAX: usize = 8;
/// Hoechstzahl Streuregeln pro Relief.
const REGELN_MAX: usize = 16;
/// Hoechstzahl Punkte, die eine Regel annehmen darf.
const MENGE_MAX: u32 = 2048;
/// Wie viele Wuerfe eine Regel je gesuchten Punkt höchstens verbraucht
/// (Ablehnungsprobe bleibt damit begrenzt und endet immer).
const VERSUCHSFAKTOR: u32 = 16;

/// Ein Farblayer: eine Farbe plus Dichte (0..=1) je Stuetzpunkt —
/// dieselbe Zeilenordnung wie die Hoehtabelle. Die Panel-Karte mischt
/// alle sichtbaren Layer ueber einen weissen Untergrund.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FarbLayer {
    /// Eindeutiger Name im Dokument.
    pub name: String,
    /// RGBA, Komponenten in 0..=1.
    pub farbe: [f32; 4],
    /// Dichte je Stuetzpunkt (0..=1), seiten * seiten, wie die Hoehe.
    pub dichte: Vec<f32>,
    /// Unsichtbare Layer bleiben erhalten, mischen aber nicht mit.
    pub sichtbar: bool,
}

/// Eine Streuregel (PCG-artig): was in welchem Hoehenband und bis zu
/// welcher Hangneigung wie oft gestreut wird.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreuRegel {
    /// Eindeutiger Name (z. B. "Fichte").
    pub name: String,
    /// Seed dieser Regel — gleicher Seed, gleicher Punktewald.
    pub same: u64,
    /// Gewuenschte Punktzahl (1..=2048).
    pub menge: u32,
    /// Unterste erlaubte Hoehe.
    pub untere: f32,
    /// Oberste erlaubte Hoehe.
    pub obere: f32,
    /// Maximale Hangneigung als Achsenmaximum |dh|/dl (0..).
    pub max_neigung: f32,
    /// Grundskalierung der Punkte (Skala streut um +-25 %).
    pub skala: f32,
}

/// Ein gestreuter Punkt in Welteinheiten; `regel` zeigt auf den
/// Index in `TerrainDoc::regeln`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreuPunkt {
    pub regel: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub skala: f32,
    pub drehung: f32,
}

/// Das Terrain-Dokument: quadratische Hoehtabelle mit Masche und den
/// Parametern, aus denen sie gefuellt wurde (fuers Nachfahren der
/// Agentin). Rein datenhaltig, klonbar fuer Undo. Farblayer und
/// Streuung haengen als optionale Felder an — alte Dateien ohne sie
/// laden unveraendert (`serde(default)`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainDoc {
    /// Kantenlaenge des Rasters in Stuetzpunkten (1..=128).
    pub seiten: u32,
    /// Welteinheiten pro Stuetzpunkt.
    pub masche: f32,
    /// Seed des Fuell-Laufs (0 = noch nicht gefuellt).
    pub seed: u64,
    /// Oktaven des Fuell-Laufs.
    pub okaven: u32,
    /// Hoehe in Welteinheiten, die der Kern zuordnen soll.
    pub hoehe: f32,
    /// Stuetzpunkte zeilenweise (erst x, dann z), seiten * seiten.
    pub stoetzpunkte: Vec<f32>,
    /// Farblayer in Mischreihenfolge (unten zuerst).
    #[serde(default)]
    pub farblayer: Vec<FarbLayer>,
    /// Streuregeln in Auswertungsreihenfolge.
    #[serde(default)]
    pub regeln: Vec<StreuRegel>,
    /// Letzte Streuausgabe (leer = nie gestreut oder geloescht).
    #[serde(default)]
    pub streupunkte: Vec<StreuPunkt>,
    /// Bodenregel des Viewport-Splattierungs-Programms (M16 Kiste 7):
    /// kuratierte Standardregel, ueber `terrain.splat` verstellbar.
    /// Alte Dateien ohne dieses Feld bekommen den kuratierten Stand.
    #[serde(default)]
    pub splat: SplatRegel,
}

impl Default for TerrainDoc {
    fn default() -> Self {
        Self {
            seiten: 0,
            masche: 1.0,
            seed: 0,
            okaven: 4,
            hoehe: 0.0,
            stoetzpunkte: Vec::new(),
            farblayer: Vec::new(),
            regeln: Vec::new(),
            streupunkte: Vec::new(),
            splat: SplatRegel::default(),
        }
    }
}

/// Bodenregel des Viewport-Splattierungs-Programms (M16 Kiste 7): aus
/// ihr baut [`boden_graph`] den Kuraten-Grundriss — `kachelung` tappt
/// die Welt-xz-Lage, die Oberflaechen`neigung` maskeert ueber `band`
/// Gras auf Flaehe und Fels an Haenge, `schicht` mischt die beiden
/// Schichten des gebundenen Splat-Sets. Das Fenster bindet das
/// Kompilat als Terrain-Programm; `an` == false stellt die Antwort auf
/// das alte Farbblatt zurueck.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplatRegel {
    /// Splattierung aktiv — sonst malt der Grund das Farbblatt-Sprite.
    pub an: bool,
    /// Meter pro Kachel des `kachelung`-Knotens (eine Kartenkante).
    pub teilung: f32,
    /// Mitte des `band`-Uebergangs in Neigungsmassen (0..=1, Kosinus).
    pub kante: f32,
    /// Weiche des Uebergangs (0 = harter Sprung).
    pub breite: f32,
    /// Konstanter Rauhwert des Bodenmaterials (0..=1).
    pub rauh: f32,
}

impl Default for SplatRegel {
    fn default() -> Self {
        Self {
            an: true,
            // Kuratierter Grundriss (Kiste 6): 25 cm Weltkacheln,
            // Rauhwert 0.82 wie im Entwurf. Die Bandwerte wirken in
            // Neigungsmaßen (1 − |n · oben|): 0,04..0,20 entspricht
            // ca. 16°..36° Haengung — Flaehe bleiben Gras, Haenge
            // werden Fels.
            teilung: 0.25,
            kante: 0.12,
            breite: 0.16,
            rauh: 0.82,
        }
    }
}

/// Der kuratierte Boden-Grundriss als Dokument (M16 Kiste 7): derselbe
/// Bau, den die Schmiede in Kiste 6 bewies — nur zapft die Maske die
/// Oberflaechen`neigung` (Haut des gezeichneten Reliefs) statt der
/// Blatt-`steigung`, damit das Gras↔Fels-Band an den sichtbaren
/// Haengen sitzt und nicht an der Welt-Relief-Funktion. Schicht 0 ist
/// die Gras-, Schicht 1 die Felskarte des gebundenen Sets.
pub fn boden_graph(regel: &SplatRegel) -> crate::material::MaterialDoc {
    use crate::material::{
        Ausgaenge, Knoten, KnotenEintrag, MaterialDoc, Quelle, Szeneingang, Wert,
    };
    MaterialDoc {
        knoten: vec![
            KnotenEintrag {
                knoten: 1,
                graph: Knoten::Kachelung {
                    teilung: Quelle::Direkt {
                        wert: Wert::Zahl(regel.teilung),
                    },
                },
            },
            KnotenEintrag {
                knoten: 2,
                graph: Knoten::Eingang {
                    quelle: Szeneingang::Neigung,
                },
            },
            KnotenEintrag {
                knoten: 3,
                graph: Knoten::Band {
                    wert: Quelle::Verkettet { knoten: 2 },
                    kante: regel.kante,
                    breite: regel.breite,
                },
            },
            KnotenEintrag {
                knoten: 4,
                graph: Knoten::Schicht {
                    maske: Quelle::Verkettet { knoten: 3 },
                    uv: Quelle::Verkettet { knoten: 1 },
                    karte_a: 0,
                    karte_b: 1,
                },
            },
            KnotenEintrag {
                knoten: 5,
                graph: Knoten::Zahl { wert: regel.rauh },
            },
        ],
        naechste_id: 6,
        ausgaenge: Ausgaenge {
            basis: Some(4),
            metallisch: None,
            rauh: Some(5),
            emissiv: None,
        },
    }
}

impl TerrainDoc {
    /// Zahl der Stuetzpunkte.
    pub fn punkte(&self) -> usize {
        self.stoetzpunkte.len()
    }

    /// Fuelle die Tabelle aus Seed und Oktaven (Determinismus-Punkt).
    pub fn fuellen(&mut self) {
        if self.seiten == 0 || self.hoehe == 0.0 {
            self.stoetzpunkte = vec![0.0; (self.seiten * self.seiten) as usize];
            return;
        }
        let n = self.seiten;
        // Copy-Werte vorab lösen — die Iteratoren dürfen nicht `self`
        // selbst einfangen (FnMut-Verschiebung).
        let (seed, okaven, hoehe) = (self.seed, self.okaven, self.hoehe);
        self.stoetzpunkte = (0..n)
            .flat_map(move |cz| {
                (0..n).map(move |cx| {
                    let fx = cx as f32 / (n - 1).max(1) as f32;
                    let fz = cz as f32 / (n - 1).max(1) as f32;
                    rauschen(seed, okaven, fx, fz) * 2.0 * hoehe
                })
            })
            .collect();
    }

    /// Min, Max und Mittelwert — feste Iterationsordnung, damit die
    /// Zahlen plattformstabil bleiben.
    pub fn statistiken(&self) -> (f32, f32, f32) {
        if self.stoetzpunkte.is_empty() {
            return (0.0, 0.0, 0.0);
        }
        let mut min = f32::INFINITY;
        let mut max = f32::NEG_INFINITY;
        let mut summe = 0.0f64;
        for &h in &self.stoetzpunkte {
            if h < min {
                min = h;
            }
            if h > max {
                max = h;
            }
            summe += h as f64;
        }
        (min, max, (summe / self.stoetzpunkte.len() as f64) as f32)
    }

    /// Hoehe an einer Welt-Position (naechster Stuetzpunkt); `None`
    /// ausserhalb der Tabelle oder ohne Relief.
    pub fn hoehe_an(&self, punkt: [f32; 2]) -> Option<f32> {
        if self.seiten == 0 || self.masche <= 0.0 {
            return None;
        }
        let fx = (punkt[0] / self.masche).round();
        let fz = (punkt[1] / self.masche).round();
        if fx < 0.0 || fz < 0.0 || fx >= self.seiten as f32 || fz >= self.seiten as f32 {
            return None;
        }
        self.stoetzpunkte
            .get(fz as usize * self.seiten as usize + fx as usize)
            .copied()
    }

    /// Prüfbericht ohne zu aendern.
    pub fn pruefe(&self) -> Vec<String> {
        let mut probleme = Vec::new();
        if self.seiten == 0 {
            probleme.push("kein Relief — erst terrain.new oder terrain.demo".into());
        }
        if self.seiten > 128 {
            probleme.push("Relief zu gross (max. 128 x 128 Stuetzpunkte)".into());
        }
        if self.stoetzpunkte.len() != (self.seiten * self.seiten) as usize {
            probleme.push(format!(
                "Stuetzpunkte ({}) passen nicht zur Kantenlaenge ({})",
                self.stoetzpunkte.len(),
                self.seiten
            ));
        }
        if self.masche <= 0.0 {
            probleme.push("Masche muss positiv sein".into());
        }
        if self.farblayer.len() > LAYER_MAX {
            probleme.push(format!("zu viele Farblayer (max. {LAYER_MAX})"));
        }
        let mut namen: Vec<&str> = Vec::new();
        for layer in &self.farblayer {
            if namen.contains(&layer.name.as_str()) {
                probleme.push(format!("Layer-Name '{}' ist zweimal vergeben", layer.name));
            }
            namen.push(&layer.name);
            if layer.dichte.len() != self.stoetzpunkte.len() {
                probleme.push(format!(
                    "Layer '{}': Dichte ({}) passt nicht zu {} Stuetzpunkten",
                    layer.name,
                    layer.dichte.len(),
                    self.stoetzpunkte.len()
                ));
            }
            if layer
                .farbe
                .iter()
                .chain(layer.dichte.iter())
                .any(|v| !(0.0..=1.0).contains(v))
            {
                probleme.push(format!(
                    "Layer '{}': Werte ausserhalb von 0..=1",
                    layer.name
                ));
            }
        }
        if self.regeln.len() > REGELN_MAX {
            probleme.push(format!("zu viele Streuregeln (max. {REGELN_MAX})"));
        }
        let mut regelnamen: Vec<&str> = Vec::new();
        for regel in &self.regeln {
            if regelnamen.contains(&regel.name.as_str()) {
                probleme.push(format!("Regel-Name '{}' ist zweimal vergeben", regel.name));
            }
            regelnamen.push(&regel.name);
            if regel.menge == 0 || regel.menge > MENGE_MAX {
                probleme.push(format!(
                    "Regel '{}': Menge muss 1..={MENGE_MAX} sein",
                    regel.name
                ));
            }
            if regel.obere < regel.untere {
                probleme.push(format!(
                    "Regel '{}': Oberkante unter der Unterkante",
                    regel.name
                ));
            }
            if regel.max_neigung < 0.0 || !regel.skala.is_finite() || regel.skala <= 0.0 {
                probleme.push(format!("Regel '{}': unbrauchbare Schwellen", regel.name));
            }
        }
        for punkt in &self.streupunkte {
            if punkt.regel as usize >= self.regeln.len() {
                probleme.push(format!(
                    "Streupunkt zeigt auf fehlende Regel {} (es gibt {})",
                    punkt.regel,
                    self.regeln.len()
                ));
                break;
            }
        }
        probleme
    }

    /// Index eines Farblayers beim Namen (oder Fehler).
    fn layer_index(&self, name: &str) -> Result<usize, String> {
        self.farblayer
            .iter()
            .position(|l| l.name == name)
            .ok_or_else(|| format!("Layer '{name}' fehlt (erst terrain.layer.add)"))
    }

    /// Hangneigung an einer Welt-Position als Achsenmaximum der
    /// zentralen Differenzen (Randpunkte klemmen auf gueltige
    /// Nachbarn). Nur Add/Sub/Mul/Div — plattformstabil wie die Hohe.
    pub fn neigung_an(&self, punkt: [f32; 2]) -> Option<f32> {
        let n = self.seiten as usize;
        if n < 2 || self.stoetzpunkte.len() != n * n || self.masche <= 0.0 {
            return None;
        }
        let kante = (n - 1) as f32 * self.masche;
        if !(0.0..=kante).contains(&punkt[0]) || !(0.0..=kante).contains(&punkt[1]) {
            return None;
        }
        let gx = punkt[0] / self.masche;
        let gz = punkt[1] / self.masche;
        let i = gx.round().clamp(0.0, (n - 1) as f32) as usize;
        let j = gz.round().clamp(0.0, (n - 1) as f32) as usize;
        let h = |x: usize, z: usize| self.stoetzpunkte[z * n + x];
        let (xl, xr) = (i.saturating_sub(1), (i + 1).min(n - 1));
        let (zu, zd) = (j.saturating_sub(1), (j + 1).min(n - 1));
        let dx = (xr - xl).max(1) as f32 * self.masche;
        let dz = (zd - zu).max(1) as f32 * self.masche;
        let dhx = (h(xr, j) - h(xl, j)).abs() / dx;
        let dhz = (h(i, zd) - h(i, zu)).abs() / dz;
        Some(dhx.max(dhz))
    }

    /// Gemischte Farbe eines Stuetzpunkts: weisser Untergrund, dann
    /// jeder sichtbare Layer per Ueber-blendung `c + (f - c) * dichte`
    /// — dieselbe Formel wie die Material-Mischung (Paritaet).
    pub fn mische_farbe(&self, punkt: usize) -> Option<[f32; 4]> {
        if punkt >= self.stoetzpunkte.len() {
            return None;
        }
        let mut mischung = [1.0f32, 1.0, 1.0, 1.0];
        for layer in &self.farblayer {
            if !layer.sichtbar || punkt >= layer.dichte.len() {
                continue;
            }
            let d = layer.dichte[punkt].clamp(0.0, 1.0);
            for (m, f) in mischung.iter_mut().zip(layer.farbe) {
                *m += (f - *m) * d;
            }
        }
        Some(mischung)
    }

    /// Stutzt alle Punkte der Regel mit Index `loesung` weg und raeumt
    /// die Indizes der folgenden Regeln nach (Invariante: Punkte zeigen
    /// immer auf eine lebende Regel).
    fn punkte_regel_entfernen(&mut self, loesung: usize) {
        self.streupunkte.retain(|p| p.regel as usize != loesung);
        for punkt in &mut self.streupunkte {
            if (punkt.regel as usize) > loesung {
                punkt.regel -= 1;
            }
        }
    }

    /// Alle Regeln neu abstreuen — derselbe Same liefert denselben
    /// Wald (Determinismus-Punkt der Agentin). Liefert (Versuche,
    /// Punkte); Ablehnungen durch Hohband oder Neigung sind normal.
    pub fn erzeugen_streu(&mut self) -> (usize, usize) {
        self.streupunkte.clear();
        if self.seiten < 2 || self.stoetzpunkte.is_empty() || self.masche <= 0.0 {
            return (0, 0);
        }
        let kante = (self.seiten - 1) as f32 * self.masche;
        let regeln = self.regeln.clone();
        let mut versuche = 0usize;
        let mut punkte = Vec::new();
        for (ri, regel) in regeln.iter().enumerate() {
            let mischungssamen = regel.same ^ (ri as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let ziel = (regel.menge as usize).min(MENGE_MAX as usize);
            let budget = ziel.saturating_mul(VERSUCHSFAKTOR as usize);
            let mut genommen = 0usize;
            let mut wurf = 0u64;
            while genommen < ziel && wurf < budget as u64 {
                wurf += 1;
                versuche += 1;
                let fx = gitterwert(mischungssamen, wurf as i64, 1);
                let fz = gitterwert(mischungssamen, wurf as i64, 2);
                let wx = fx * kante;
                let wz = fz * kante;
                let Some(h) = self.hoehe_an([wx, wz]) else {
                    continue;
                };
                if h < regel.untere || h > regel.obere {
                    continue;
                }
                let Some(neigung) = self.neigung_an([wx, wz]) else {
                    continue;
                };
                if neigung > regel.max_neigung {
                    continue;
                }
                let fs = gitterwert(mischungssamen, wurf as i64, 3);
                let fd = gitterwert(mischungssamen, wurf as i64, 4);
                punkte.push(StreuPunkt {
                    regel: ri as u32,
                    x: wx,
                    y: h,
                    z: wz,
                    skala: regel.skala * (0.75 + 0.5 * fs),
                    drehung: fd * std::f32::consts::TAU,
                });
                genommen += 1;
            }
        }
        self.streupunkte = punkte;
        (versuche, self.streupunkte.len())
    }
}

pub type SharedTerrainDoc = Arc<Mutex<TerrainDoc>>;

fn lock_doc(d: &SharedTerrainDoc) -> Result<MutexGuard<'_, TerrainDoc>, String> {
    d.lock().map_err(|_| "Terrain-Sperre vergiftet".to_string())
}

fn lock_stack(
    k: &SharedCommandStack<EditorState>,
) -> Result<MutexGuard<'_, CommandStack<EditorState>>, String> {
    k.lock()
        .map_err(|_| "Historien-Sperre vergiftet".to_string())
}

// ── Undo-Befehl ──────────────────────────────────────────────────────────

/// Dokument von `vorher` auf `nachher` setzen (und zurueck).
pub struct TerrainEditCommand {
    doc: SharedTerrainDoc,
    vorher: Box<TerrainDoc>,
    nachher: Box<TerrainDoc>,
    beschreibung: String,
}

impl Command<EditorState> for TerrainEditCommand {
    fn apply(&mut self, _t: &mut EditorState) -> Result<(), String> {
        *lock_doc(&self.doc)? = (*self.nachher).clone();
        Ok(())
    }
    fn undo(&mut self, _t: &mut EditorState) -> Result<(), String> {
        *lock_doc(&self.doc)? = (*self.vorher).clone();
        Ok(())
    }
    fn description(&self) -> &str {
        &self.beschreibung
    }
}

// ── Plugin und Werkzeuge ─────────────────────────────────────────────────

/// Die selbstauskunftende Naht fuer dieses Plugin (ADR-0007).
pub fn terrain_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-terrain-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "terrain.".into(),
        summary: "Terrain-Editor: Hoehtabelle mit deterministischem \
                  Value-Noise-Kern und Pinsel-Edits"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `terrain.*`-Werkzeuge und das
/// Terrain-Panel ueber die Naht.
pub struct TerrainPlugin {
    desc: PluginDescriptor,
    doc: SharedTerrainDoc,
    workspace: Arc<Workspace>,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
}

impl TerrainPlugin {
    pub fn new(
        doc: SharedTerrainDoc,
        workspace: Arc<Workspace>,
        state: SharedEditorState,
        stack: SharedCommandStack<EditorState>,
    ) -> Self {
        Self {
            desc: terrain_descriptor(),
            doc,
            workspace,
            state,
            stack,
        }
    }
}

impl EnginePlugin for TerrainPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_terrain_tools(
            &mut seam,
            self.doc.clone(),
            self.workspace.clone(),
            self.state.clone(),
            self.stack.clone(),
        );
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "terrain".into(),
                title: "Terrain".into(),
                capabilities: vec!["terrain.get".into(), "terrain.demo".into()],
                default_visible: true,
            },
        )
    }
}

/// Befehl ausfuehren und in die Historie eintragen.
fn execute(
    stack: &SharedCommandStack<EditorState>,
    state: &SharedEditorState,
    cmd: impl Command<EditorState> + 'static,
) -> Result<(), String> {
    let mut k = lock_stack(stack)?;
    let mut st = crate::lock(state)?;
    k.execute(Box::new(cmd), &mut st)
}

/// Strukturelles Edit: Vorher-Stand klonen, Aenderung auf dem
/// Nachbau anwenden, beide Stände als Historien-Befehl ausfuehren.
fn edit(
    doc: &SharedTerrainDoc,
    state: &SharedEditorState,
    stack: &SharedCommandStack<EditorState>,
    beschreibung: &str,
    was: impl FnOnce(&mut TerrainDoc) -> Result<Value, String>,
) -> Result<Value, String> {
    let vorher = lock_doc(doc)?.clone();
    let mut nachher = vorher.clone();
    let ergebnis = was(&mut nachher)?;
    execute(
        stack,
        state,
        TerrainEditCommand {
            doc: doc.clone(),
            vorher: Box::new(vorher),
            nachher: Box::new(nachher),
            beschreibung: beschreibung.into(),
        },
    )?;
    Ok(ergebnis)
}

/// Demo-Relief: 64 x 64 mit gutartiger Kuestenlandschaft, zwei
/// angepinselten Farblayern und einer Streuregel (feste Pinselzuege —
/// der Demo-Lauf ist damit vollstaendig deterministisch).
fn demo_doc() -> TerrainDoc {
    let mut doc = TerrainDoc {
        seiten: 64,
        masche: 2.0,
        seed: 20_261_206,
        okaven: 4,
        hoehe: 6.0,
        stoetzpunkte: Vec::new(),
        ..Default::default()
    };
    doc.fuellen();
    let raster = (doc.seiten * doc.seiten) as usize;
    doc.farblayer.push(FarbLayer {
        name: "Moos".into(),
        farbe: [0.25, 0.45, 0.22, 1.0],
        dichte: vec![0.0; raster],
        sichtbar: true,
    });
    let _ = farbpinsel(&mut doc, 0, 16, 20, 8, 0.8, None);
    let _ = farbpinsel(&mut doc, 0, 40, 44, 10, 0.6, None);
    doc.farblayer.push(FarbLayer {
        name: "Fels".into(),
        farbe: [0.50, 0.50, 0.55, 1.0],
        dichte: vec![0.0; raster],
        sichtbar: true,
    });
    let _ = farbpinsel(&mut doc, 1, 32, 10, 6, 1.0, None);
    doc.regeln.push(StreuRegel {
        name: "Fichte".into(),
        same: 777,
        menge: 24,
        untere: 0.5,
        obere: 8.0,
        max_neigung: 0.35,
        skala: 1.0,
    });
    doc.erzeugen_streu();
    doc
}

// ── Kiste UE9: Bereichs-Maske (Rechteck und freies Polygon) ───────────
//
// Ein Pinsel (Hoehe wie Farbe) kann auf eine Flaeche beschraenkt werden.
// Ohne Maske (`None`) wirken die Pinsel exakt wie vorher — die Rechenpfade
// bleiben bitgleich, nur mit Maske wird zusaetzlich je Stuetzpunkt
// gehalten, was innerhalb der Flaeche liegt. Die Maske ist reiner
// Rechenwert, den das Panel mit jedem Zug mitgibt; der Kern holt sich
// keinen dauernden Auswahl-Zustand (kein Zustand = keine neue Wahrheit).

/// Eine beschraenkte Flaeche in Stuetzpunkt-Koordinaten (ganzzahliges
/// Raster `0..seiten`). Beide Formen schliessen ihren Rand mit ein.
#[derive(Clone, Debug, PartialEq)]
pub enum Bereich {
    /// Achsengleiches Rechteck, inklusive beider Ecken.
    Rechteck { von: [u32; 2], bis: [u32; 2] },
    /// Frei gewaehlte Flaeche: mindestens drei Punkte, geschlossen ueber
    /// den letzten zum ersten (Even-Odd-Strahltest).
    Polygon { punkte: Vec<[f32; 2]> },
}

impl Bereich {
    /// Liegt der Stuetzpunkt (`x`, `z`) innerhalb dieser Flaeche?
    pub fn liegt_in(&self, x: u32, z: u32) -> bool {
        match self {
            Bereich::Rechteck { von, bis } => {
                let (x0, x1) = (von[0].min(bis[0]), von[0].max(bis[0]));
                let (z0, z1) = (von[1].min(bis[1]), von[1].max(bis[1]));
                (x0..=x1).contains(&x) && (z0..=z1).contains(&z)
            }
            Bereich::Polygon { punkte } => polygon_enthalt(punkte, x as f32, z as f32),
        }
    }
}

/// Even-Odd-Strahltest (Strahl nach +x): zaehlt die Kreuzungen einer
/// geschlossenen Punktfolge. Unter drei Punkten liegt nichts im Innern.
fn polygon_enthalt(punkte: &[[f32; 2]], px: f32, pz: f32) -> bool {
    let n = punkte.len();
    if n < 3 {
        return false;
    }
    let mut innen = false;
    let mut j = n - 1;
    for i in 0..n {
        let [xi, zi] = punkte[i];
        let [xj, zj] = punkte[j];
        let ueberquert = (zi > pz) != (zj > pz);
        if ueberquert {
            let x_schnitt = (xj - xi) * (pz - zi) / (zj - zi) + xi;
            if px < x_schnitt {
                innen = !innen;
            }
        }
        j = i;
    }
    innen
}

/// Liest den optionalen Parameter `bereich` aus einem Werkzeug-Satz.
/// Fehlt er, ist die Flaeche offen (`Ok(None)` — wie bisher). Erlaubt:
/// `{"typ":"rechteck","von":[x,z],"bis":[x,z]}` und
/// `{"typ":"polygon","punkte":[[x,z],…]}` (mind. 3 Punkte).
fn bereich_aus(args: &Value) -> Result<Option<Bereich>, String> {
    let Some(b) = args.get("bereich") else {
        return Ok(None);
    };
    if b.is_null() {
        return Ok(None);
    }
    let punkt = |v: &Value| -> Result<[f32; 2], String> {
        let a = v
            .as_array()
            .filter(|a| a.len() == 2)
            .ok_or("bereich: Punkt erwartet als [x, z]")?;
        let x = a[0].as_f64().ok_or("bereich: 'x' keine Zahl")? as f32;
        let z = a[1].as_f64().ok_or("bereich: 'z' keine Zahl")? as f32;
        if !x.is_finite() || !z.is_finite() {
            return Err("bereich: Punkt nicht endlich".into());
        }
        Ok([x, z])
    };
    match b.get("typ").and_then(|v| v.as_str()) {
        Some("rechteck") => {
            let von = punkt(b.get("von").ok_or("bereich.rechteck: 'von' fehlt")?)?;
            let bis = punkt(b.get("bis").ok_or("bereich.rechteck: 'bis' fehlt")?)?;
            Ok(Some(Bereich::Rechteck {
                von: [von[0].max(0.0) as u32, von[1].max(0.0) as u32],
                bis: [bis[0].max(0.0) as u32, bis[1].max(0.0) as u32],
            }))
        }
        Some("polygon") => {
            let rohe = b
                .get("punkte")
                .and_then(|v| v.as_array())
                .ok_or("bereich.polygon: 'punkte' fehlt")?;
            if rohe.len() < 3 {
                return Err("bereich.polygon: mindestens drei Punkte".into());
            }
            let punkte: Result<Vec<[f32; 2]>, String> = rohe.iter().map(punkt).collect();
            Ok(Some(Bereich::Polygon { punkte: punkte? }))
        }
        other => Err(format!(
            "bereich: unbekannter Typ {:?} (rechteck|polygon)",
            other
        )),
    }
}

/// Farb-Pinsel auf einen Layer: quadratischer Falloff (Tschebycheff,
/// kein sqrt — plattformstabil), Dichte waechst um staerke * falloff
/// und bleibt in 0..=1. Liefert die Zahl der beruehrten Stuetzpunkte.
/// Eine optionale Maske (`bereich`) beschraenkt die Wirkung auf eine
/// Flaeche; ohne Maske bleibt der Rechenweg bitgleich zu vorher.
fn farbpinsel(
    doc: &mut TerrainDoc,
    layer: usize,
    x: u32,
    z: u32,
    radius: u32,
    staerke: f32,
    bereich: Option<&Bereich>,
) -> Result<usize, String> {
    let n = doc.seiten;
    if n == 0 {
        return Err("kein Relief — erst terrain.new oder terrain.demo".into());
    }
    if x >= n || z >= n {
        return Err(format!(
            "Mittelpunkt ({x},{z}) liegt ausserhalb des Rasters ({n})"
        ));
    }
    let r = radius.max(1) as i64;
    let layer = &mut doc.farblayer[layer];
    let mut beruehrt = 0usize;
    for dz in -r..=r {
        for dx in -r..=r {
            let tx = x as i64 + dx;
            let tz = z as i64 + dz;
            if tx < 0 || tz < 0 || tx >= n as i64 || tz >= n as i64 {
                continue;
            }
            if let Some(b) = bereich {
                if !b.liegt_in(tx as u32, tz as u32) {
                    continue;
                }
            }
            let falloff = 1.0 - (dx.abs().max(dz.abs())) as f32 / r as f32;
            if falloff <= 0.0 {
                continue;
            }
            let i = (tz * n as i64 + tx) as usize;
            let alt = layer.dichte[i];
            layer.dichte[i] = (alt + staerke * falloff).clamp(0.0, 1.0);
            beruehrt += 1;
        }
    }
    Ok(beruehrt)
}

/// Pinsel auf die Tabelle: anheben, absenken oder mitteln innerhalb
/// eines Kreises; liefert die Zahl der beruehrten Stuetzpunkte.
fn pinsel(
    doc: &mut TerrainDoc,
    modus: &str,
    cx: u32,
    cz: u32,
    radius: u32,
    staerke: f32,
    bereich: Option<&Bereich>,
) -> Result<usize, String> {
    if doc.seiten == 0 {
        return Err("kein Relief — erst terrain.new oder terrain.demo".into());
    }
    if !(1..=32).contains(&radius) {
        return Err("Radius muss zwischen 1 und 32 liegen".into());
    }
    if !staerke.is_finite() || staerke <= 0.0 || staerke > 100.0 {
        return Err("Staerke muss in (0, 100] liegen".into());
    }
    if cx >= doc.seiten || cz >= doc.seiten {
        return Err(format!("Pinsel liegt ausserhalb des Reliefs ({cx},{cz})"));
    }
    let n = doc.seiten;
    let mut beruehrt = 0usize;
    let minx = cx.saturating_sub(radius);
    let maxx = (cx + radius).min(n - 1);
    let minz = cz.saturating_sub(radius);
    let maxz = (cz + radius).min(n - 1);
    // Vorher-Kopie fuers Mitteln (nicht in-place verfälschen).
    let vorher = doc.stoetzpunkte.clone();
    for z in minz..=maxz {
        for x in minx..=maxx {
            let dx = x as f32 - cx as f32;
            let dz = z as f32 - cz as f32;
            let rand = radius as f32;
            if (dx * dx + dz * dz).sqrt() > rand {
                continue;
            }
            if let Some(b) = bereich {
                if !b.liegt_in(x, z) {
                    continue;
                }
            }
            let i = (z * n + x) as usize;
            match modus {
                "anheben" => doc.stoetzpunkte[i] += staerke,
                "absenken" => doc.stoetzpunkte[i] -= staerke,
                "gleichen" => {
                    // Mittelwert der Nachbarschaft (Von-Neumann-Stern).
                    let mut summe = 0.0f64;
                    let mut nachbarn = 0u32;
                    for (ox, oz) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1), (0, 0)] {
                        let nx = x as i64 + ox;
                        let nz = z as i64 + oz;
                        if nx < 0 || nz < 0 || nx >= n as i64 || nz >= n as i64 {
                            continue;
                        }
                        summe += vorher[(nz * n as i64 + nx) as usize] as f64;
                        nachbarn += 1;
                    }
                    let mittel = (summe / nachbarn.max(1) as f64) as f32;
                    doc.stoetzpunkte[i] += (mittel - doc.stoetzpunkte[i]) * staerke.min(1.0);
                }
                other => {
                    return Err(format!(
                        "unbekannter Pinselmodus '{other}' (anheben|absenken|gleichen)"
                    ))
                }
            }
            beruehrt += 1;
        }
    }
    Ok(beruehrt)
}

// ── Box AB: Viewport-Meshing (Relief → Mesh, Farbblatt, Streu-Bündel) ──
//
// Reine CPU-Referenz (Paritaets-Doktrin): Das Fenster baut aus genau
// diesen Funktionen seinen Landscape-Batch — was die Agentin per
// `terrain.mesh` abliest, steht bitgleich auf der Grafikkarte.

/// Linearen 0..=1-Wert in sRGB-Bytes wandeln (Standard-Transferkurve).
/// Das Farbblatt liegt als `Rgba8UnormSrgb` auf der GPU und wird beim
/// Abtasten wieder dekodiert — gemischt wird linear, gespeichert hier.
pub fn linear_nach_srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5) as u8
}

/// Höhenfeld → indiziertes Dreiecksraster. Stützpunkt (x, z) liegt bei
/// Welt-(x·masche, höhe, z·masche); zwei Dreiecke je Zelle in derselben
/// Windung wie die Stream-Chunks des Fensters. Die UVs stehen auf
/// Texel-Mitten, damit die bilinear abgetastete Farbblatt-Textur an
/// jedem Scheitel exakt [`TerrainDoc::mische_farbe`] zeigt und zwischen
/// zwei Stützpunkten deren Mittel. Normalen aus zentralen Differenzen —
/// flaches Land zeigt kerzengerade nach +Y. `None` ohne Raster (unter
/// 2×2 oder mit fehlenden Stützpunkten).
pub fn gelaende_mesh(d: &TerrainDoc) -> Option<re_core::mesh::Mesh> {
    let s = d.seiten as usize;
    if s < 2 || d.stoetzpunkte.len() < s * s {
        return None;
    }
    let h = |x: usize, z: usize| d.stoetzpunkte[z * s + x];
    let mut positions = Vec::with_capacity(s * s);
    let mut normals = Vec::with_capacity(s * s);
    let mut uvs = Vec::with_capacity(s * s);
    for z in 0..s {
        for x in 0..s {
            positions.push([x as f32 * d.masche, h(x, z), z as f32 * d.masche]);
            let st = |a: usize, b: usize| -> f32 {
                if a == b {
                    0.0
                } else {
                    (a as f32 - b as f32) * d.masche
                }
            };
            let xp = (x + 1).min(s - 1);
            let xm = x.saturating_sub(1);
            let zp = (z + 1).min(s - 1);
            let zm = z.saturating_sub(1);
            let dx = (h(xp, z) - h(xm, z)) / st(xp, xm).abs().max(1e-6);
            let dz = (h(x, zp) - h(x, zm)) / st(zp, zm).abs().max(1e-6);
            normals.push(
                glam::Vec3::new(-dx, 1.0, -dz)
                    .normalize_or_zero()
                    .to_array(),
            );
            uvs.push([(x as f32 + 0.5) / s as f32, (z as f32 + 0.5) / s as f32]);
        }
    }
    let mut indices = Vec::with_capacity((s - 1) * (s - 1) * 6);
    for z in 0..s - 1 {
        for x in 0..s - 1 {
            let a = (z * s + x) as u32;
            let b = a + 1;
            let c = a + s as u32;
            let e = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, e]);
        }
    }
    Some(re_core::mesh::Mesh {
        name: "landscape".into(),
        positions,
        normals: Some(normals),
        uvs: Some(uvs),
        indices: Some(indices),
        skin: None,
        ..Default::default()
    })
}

/// Farbblatt: je Stützpunkt ein Texel aus [`TerrainDoc::mische_farbe`]
/// (endeckendes Übermischen der sichtbaren Layer), Alpha fest 255,
/// linear→sRGB-kodiert. Zeilenweise wie das Raster (Index z·seiten+x).
/// `None` ohne Stützpunkte.
pub fn gelaende_textur(d: &TerrainDoc) -> Option<Vec<u8>> {
    gelaende_textur_mit_kleid(d, None)
}

/// Das Farbblatt der Gelaende-Erzeugung im Jahreskleid (M18 Kiste 1):
/// dieselben Texel wie [`gelaende_textur`], doch jeder Punkt zieht vor
/// der sRGB-Kodierung das Kleid der Weltuhr an ([`crate::weltuhr`]).
/// `None`-Kleid malt bitgleich wie zuvor — [`gelaende_textur`]
/// delegiert genau so, die Türen bleiben unbewegt.
pub fn gelaende_textur_mit_kleid(
    d: &TerrainDoc,
    k: Option<&crate::weltuhr::Kleid>,
) -> Option<Vec<u8>> {
    let s = d.seiten as usize;
    if s == 0 || d.stoetzpunkte.len() < s * s {
        return None;
    }
    let mut blatt = Vec::with_capacity(s * s * 4);
    for punkt in 0..s * s {
        let [r, g, b, _] = d.mische_farbe(punkt)?;
        let [r, g, b, _] = match k {
            Some(k) => crate::weltuhr::farbe_kleiden([r, g, b, 1.0], k),
            None => [r, g, b, 1.0],
        };
        blatt.extend_from_slice(&[
            linear_nach_srgb(r),
            linear_nach_srgb(g),
            linear_nach_srgb(b),
            255,
        ]);
    }
    Some(blatt)
}

/// Bündel-Farben der Streu-Regeln (linear RGBA): saftig bis trocken,
/// festliche Mischung — Regel i nimmt Palette[i mod n], damit Regeln
/// unverwechselbar und Blätter bundelweise drawbar werden.
pub const STREU_PALETTE: [[f32; 4]; 5] = [
    [0.18, 0.42, 0.16, 1.0],
    [0.32, 0.52, 0.20, 1.0],
    [0.45, 0.40, 0.22, 1.0],
    [0.20, 0.34, 0.18, 1.0],
    [0.50, 0.42, 0.30, 1.0],
];

/// Ein Streu-Bündel: alle Blätter einer Regel in EINEM Mesh (das
/// Backend instanziert ohnehin pro Batch) und ihrer Bündelfarbe.
pub struct StreuBuendel {
    pub mesh: re_core::mesh::Mesh,
    pub farbe: [f32; 4],
}

/// Gestreute Punkte → Bündel pro Regel: je Punkt ein vertikal
/// aufgestelltes, um `drehung` gegartes Quad (Breite 0,7·skala, Höhe
/// skala), Normalen nach +Y (kein Billingschatten auf Kreuzblättern).
/// Punkte auf Regeln außerhalb des Regelbands oder mit nicht positiver
/// Skala fallen ehrlich weg. Regeln ohne Punkte erzeugen kein Bündel.
pub fn streu_buendel(d: &TerrainDoc) -> Vec<StreuBuendel> {
    let mut bundel = Vec::new();
    for (ri, regel) in d.regeln.iter().enumerate() {
        let punkte: Vec<&StreuPunkt> = d
            .streupunkte
            .iter()
            .filter(|p| p.regel as usize == ri && p.skala > 0.0)
            .collect();
        if punkte.is_empty() {
            continue;
        }
        let mut positions = Vec::with_capacity(punkte.len() * 4);
        let mut normals = Vec::with_capacity(punkte.len() * 4);
        let mut uvs = Vec::with_capacity(punkte.len() * 4);
        let mut indices = Vec::with_capacity(punkte.len() * 6);
        for (i, p) in punkte.iter().enumerate() {
            let halbe = 0.35 * p.skala;
            let (sin_d, cos_d) = p.drehung.sin_cos();
            let (rx, rz) = (cos_d * halbe, -sin_d * halbe);
            let basis = (i * 4) as u32;
            for (sx, sy) in [(-1.0, 0.0), (1.0, 0.0), (1.0, 1.0), (-1.0, 1.0)] {
                positions.push([p.x + rx * sx, p.y + p.skala * sy, p.z + rz * sx]);
                normals.push([0.0, 1.0, 0.0]);
            }
            uvs.extend_from_slice(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
            indices.extend_from_slice(&[basis, basis + 1, basis + 2, basis, basis + 2, basis + 3]);
        }
        bundel.push(StreuBuendel {
            mesh: re_core::mesh::Mesh {
                name: format!("streu-{}", regel.name),
                positions,
                normals: Some(normals),
                uvs: Some(uvs),
                indices: Some(indices),
                skin: None,
                ..Default::default()
            },
            farbe: STREU_PALETTE[ri % STREU_PALETTE.len()],
        });
    }
    bundel
}

fn fnv_an(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= *b as u64;
        *h = h.wrapping_mul(0x100000001b3);
    }
}

/// FNV-1a-Stempel über alles, was das Blatt und die Bündel sichtbar
/// macht (Raster, Masche, Höhen, Layer inkl. Sichtbarkeit, Streupunkte):
/// Das Fenster erkennt damit Änderungen ohne JSON-Roundtrip — und die
/// Werkzeuge beweisen Determinismus. Nicht sichtbar bleiben seed,
/// okaven, hoehe (Rezept-Parameter, die erst über `fuellen` wirken).
pub fn dokumente_stempel(d: &TerrainDoc) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    fnv_an(&mut h, &d.seiten.to_le_bytes());
    fnv_an(&mut h, &d.masche.to_le_bytes());
    for v in &d.stoetzpunkte {
        fnv_an(&mut h, &v.to_le_bytes());
    }
    for l in &d.farblayer {
        fnv_an(&mut h, l.name.as_bytes());
        for f in &l.farbe {
            fnv_an(&mut h, &f.to_le_bytes());
        }
        fnv_an(&mut h, &[l.sichtbar as u8]);
        for v in &l.dichte {
            fnv_an(&mut h, &v.to_le_bytes());
        }
    }
    for p in &d.streupunkte {
        fnv_an(&mut h, &p.regel.to_le_bytes());
        for v in [p.x, p.y, p.z, p.skala, p.drehung] {
            fnv_an(&mut h, &v.to_le_bytes());
        }
    }
    fnv_an(&mut h, &[d.splat.an as u8]);
    for v in [d.splat.teilung, d.splat.kante, d.splat.breite, d.splat.rauh] {
        fnv_an(&mut h, &v.to_le_bytes());
    }
    h
}

/// Haengt die Terrain-Werkzeuge an die Naht.
pub fn register_terrain_tools(
    seam: &mut Seam,
    doc: SharedTerrainDoc,
    workspace: Arc<Workspace>,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
) {
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple(
                "terrain.get",
                "Relief-Parameter, Statistik und Problemliste",
            ),
            move |_| {
                let doc = lock_doc(&d)?;
                let (min, max, mittel) = doc.statistiken();
                // Miniaturprofil für die Panel-Karte: höchstens 48×48
                // Samples, auf [-1, 1] normiert; Amplitude daneben.
                let (raster, amplitude) = if doc.seiten == 0 || doc.stoetzpunkte.is_empty() {
                    (Vec::new(), 0.0f32)
                } else {
                    let n = doc.seiten.min(48);
                    let skala = doc
                        .stoetzpunkte
                        .iter()
                        .fold(0.0f32, |m, &h| m.max(h.abs()))
                        .max(1e-6);
                    let zeilen: Vec<Value> = (0..n)
                        .map(|j| {
                            let z = (j * doc.seiten) / n;
                            Value::Array(
                                (0..n)
                                    .map(|i| {
                                        let x = (i * doc.seiten) / n;
                                        json!(
                                            doc.stoetzpunkte[(z * doc.seiten + x) as usize] / skala
                                        )
                                    })
                                    .collect(),
                            )
                        })
                        .collect();
                    (zeilen, skala)
                };
                Ok(json!({
                    "seiten": doc.seiten,
                    "masche": doc.masche,
                    "seed": doc.seed,
                    "okaven": doc.okaven,
                    "hoehe": doc.hoehe,
                    "punkte": doc.punkte(),
                    "min": min,
                    "max": max,
                    "mittel": mittel,
                    "amplitude": amplitude,
                    "raster": raster,
                    "schichten": doc
                        .farblayer
                        .iter()
                        .map(|l| {
                            json!({
                                "name": l.name,
                                "farbe": l.farbe,
                                "sichtbar": l.sichtbar,
                                "deckung": if l.dichte.is_empty() {
                                    0.0
                                } else {
                                    l.dichte.iter().sum::<f32>() / l.dichte.len() as f32
                                },
                            })
                        })
                        .collect::<Vec<Value>>(),
                    "regeln": doc
                        .regeln
                        .iter()
                        .map(|r| json!({ "name": r.name, "menge": r.menge }))
                        .collect::<Vec<Value>>(),
                    "streupunkte": doc.streupunkte.len(),
                    "splat": {
                        "an": doc.splat.an,
                        "teilung": doc.splat.teilung,
                        "kante": doc.splat.kante,
                        "breite": doc.splat.breite,
                        "rauh": doc.splat.rauh,
                    },
                    "probleme": doc.pruefe(),
                }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.new",
                "Relief anlegen und fuellen: 'seiten' (1..=128), 'masche', 'seed', \
                 'okaven' (1..=6), 'hoehe'",
                json!({ "typ": "object", "felder": {
                    "seiten": { "typ": "integer" },
                    "masche": { "typ": "number" },
                    "seed": { "typ": "integer" },
                    "okaven": { "typ": "integer" },
                    "hoehe": { "typ": "number" }
                } }),
            ),
            move |args| {
                let seiten = args
                    .get("seiten")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'seiten' fehlt")? as u32;
                if !(1..=128).contains(&seiten) {
                    return Err("seiten muss zwischen 1 und 128 liegen".into());
                }
                let masche =
                    args.get("masche")
                        .and_then(|v| v.as_f64())
                        .filter(|v| *v > 0.0)
                        .ok_or("Parameter 'masche' fehlt (positiv)")? as f32;
                let seed = args.get("seed").and_then(|v| v.as_u64()).unwrap_or(0);
                let okaven = args.get("okaven").and_then(|v| v.as_u64()).unwrap_or(4) as u32;
                if !(1..=6).contains(&okaven) {
                    return Err("okaven muss zwischen 1 und 6 liegen".into());
                }
                let hoehe = args.get("hoehe").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                edit(&d, &st, &k, "Relief anlegen", move |doc| {
                    doc.seiten = seiten;
                    doc.masche = masche;
                    doc.seed = seed;
                    doc.okaven = okaven;
                    doc.hoehe = hoehe;
                    doc.fuellen();
                    let (min, max, _) = doc.statistiken();
                    Ok(json!({ "seiten": seiten, "punkte": doc.punkte(), "min": min, "max": max }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.fill",
                "Bestehendes Relief (neu) fuellen: optionale 'seed' und 'okaven'",
                json!({ "typ": "object", "felder": {
                    "seed": { "typ": "integer" },
                    "okaven": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let seed = args.get("seed").and_then(|v| v.as_u64());
                let okaven = args
                    .get("okaven")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32);
                if let Some(o) = okaven {
                    if !(1..=6).contains(&o) {
                        return Err("okaven muss zwischen 1 und 6 liegen".into());
                    }
                }
                edit(&d, &st, &k, "Relief fuellen", move |doc| {
                    if doc.seiten == 0 {
                        return Err("kein Relief — erst terrain.new oder terrain.demo".into());
                    }
                    if let Some(s) = seed {
                        doc.seed = s;
                    }
                    if let Some(o) = okaven {
                        doc.okaven = o;
                    }
                    doc.fuellen();
                    let (min, max, _) = doc.statistiken();
                    Ok(json!({ "seed": doc.seed, "min": min, "max": max }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.splat",
                "Bodenregel der Viewport-Splattierung: ohne Argumente lesen, \
                 mit ihnen setzen (undo-sicher): 'an' (bool), 'teilung' \
                 (Meter pro Kachel, > 0), 'kante' und 'breite' (Neigungsband, \
                 >= 0), 'rauh' (0..=1) — liefert die volle Regel",
                json!({ "typ": "object", "felder": {
                    "an": { "typ": "boolean" },
                    "teilung": { "typ": "number" },
                    "kante": { "typ": "number" },
                    "breite": { "typ": "number" },
                    "rauh": { "typ": "number" }
                } }),
            ),
            move |args| {
                let gelesen = {
                    let doc = lock_doc(&d)?;
                    doc.splat
                };
                if args.get("an").is_none()
                    && args.get("teilung").is_none()
                    && args.get("kante").is_none()
                    && args.get("breite").is_none()
                    && args.get("rauh").is_none()
                {
                    return Ok(json!({
                        "an": gelesen.an,
                        "teilung": gelesen.teilung,
                        "kante": gelesen.kante,
                        "breite": gelesen.breite,
                        "rauh": gelesen.rauh,
                    }));
                }
                let mut neu = gelesen;
                if let Some(v) = args.get("an").and_then(|v| v.as_bool()) {
                    neu.an = v;
                }
                if let Some(v) = args.get("teilung").and_then(|v| v.as_f64()) {
                    if !(v.is_finite() && v > 0.0) {
                        return Err("'teilung' muss endlich und > 0 sein".into());
                    }
                    neu.teilung = v as f32;
                }
                for (name, alt) in [("kante", &mut neu.kante), ("breite", &mut neu.breite)] {
                    if let Some(v) = args.get(name).and_then(|v| v.as_f64()) {
                        if !(v.is_finite() && v >= 0.0) {
                            return Err(format!("'{name}' muss endlich und >= 0 sein"));
                        }
                        *alt = v as f32;
                    }
                }
                if let Some(v) = args.get("rauh").and_then(|v| v.as_f64()) {
                    if !(0.0..=1.0).contains(&v) {
                        return Err("'rauh' muss 0..=1 sein".into());
                    }
                    neu.rauh = v as f32;
                }
                edit(&d, &st, &k, "Splattierung", move |doc| {
                    doc.splat = neu;
                    Ok(json!({
                        "an": neu.an,
                        "teilung": neu.teilung,
                        "kante": neu.kante,
                        "breite": neu.breite,
                        "rauh": neu.rauh,
                    }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.brush",
                "Pinsel: 'modus' (anheben|absenken|gleichen), 'x', 'z', 'radius', 'staerke'; \
                 optional 'bereich' beschraenkt die Wirkung auf eine Flaeche \
                 ({'typ':'rechteck','von':[x,z],'bis':[x,z]} oder \
                 {'typ':'polygon','punkte':[[x,z],…]}), sonst offenes Raster",
                json!({ "typ": "object", "felder": {
                    "modus": { "typ": "string" },
                    "x": { "typ": "integer" },
                    "z": { "typ": "integer" },
                    "radius": { "typ": "integer" },
                    "staerke": { "typ": "number" },
                    "bereich": { "typ": "object" }
                } }),
            ),
            move |args| {
                let modus = args
                    .get("modus")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'modus' fehlt")?
                    .to_string();
                let x = args
                    .get("x")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'x' fehlt")? as u32;
                let z = args
                    .get("z")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'z' fehlt")? as u32;
                let radius = args.get("radius").and_then(|v| v.as_u64()).unwrap_or(3) as u32;
                let staerke = args.get("staerke").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                if !matches!(modus.as_str(), "anheben" | "absenken" | "gleichen") {
                    return Err(format!(
                        "unbekannter Pinselmodus '{modus}' (anheben|absenken|gleichen)"
                    ));
                }
                let modus_kopie = modus.clone();
                let bereich = bereich_aus(&args)?;
                edit(&d, &st, &k, &format!("Pinsel {modus}"), move |doc| {
                    let beruehrt =
                        pinsel(doc, &modus_kopie, x, z, radius, staerke, bereich.as_ref())?;
                    let (min, max, mittel) = doc.statistiken();
                    Ok(json!({
                        "beruehrte_punkte": beruehrt,
                        "min": min,
                        "max": max,
                        "mittel": mittel,
                    }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple("terrain.flatten", "Relief auf Meereshöhe einebnen"),
            move |_| {
                edit(&d, &st, &k, "Relief einebnen", move |doc| {
                    doc.stoetzpunkte.fill(0.0);
                    Ok(json!({ "punkte": doc.punkte() }))
                })
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::new(
                "terrain.height",
                "Hoehe an Welt-Position 'punkt' [x, z] — aendert nichts",
                json!({ "typ": "object", "felder": { "punkt": { "typ": "array" } } }),
            ),
            move |args| {
                let v = args
                    .get("punkt")
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 2)
                    .ok_or("Parameter 'punkt' fehlt (erwartet [x, z])")?;
                let x = v[0].as_f64().ok_or("'punkt'[0] keine Zahl")? as f32;
                let z = v[1].as_f64().ok_or("'punkt'[1] keine Zahl")? as f32;
                let doc = lock_doc(&d)?;
                match doc.hoehe_an([x, z]) {
                    Some(h) => Ok(json!({ "hoehe": h })),
                    None => Ok(json!({ "hoehe": null, "hinweis": "ausserhalb oder kein Relief" })),
                }
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple("terrain.validate", "Relief pruefen — aendert nichts"),
            move |_| {
                let probleme = lock_doc(&d)?.pruefe();
                Ok(json!({ "ok": probleme.is_empty(), "probleme": probleme }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple(
                "terrain.demo",
                "Demo-Relief (64 x 64, fester Seed) einsetzen",
            ),
            move |_| {
                let neuer = demo_doc();
                let punkte = neuer.punkte();
                edit(&d, &st, &k, "Demo-Relief einsetzen", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                Ok(json!({ "punkte": punkte }))
            },
        );
    }
    {
        let d = doc.clone();
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "terrain.save",
                "Relief als JSON in den Workspace schreiben: 'path'",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let text = serde_json::to_string(&*lock_doc(&d)?)
                    .map_err(|err| format!("serialisieren: {err}"))?;
                std::fs::write(&pfad, text).map_err(|err| format!("schreiben: {err}"))?;
                Ok(json!({ "ok": true, "pfad": raw }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "terrain.load",
                "Relief aus dem Workspace laden (ersetzt den Stand, undo-sicher): 'path'",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let text = std::fs::read_to_string(&pfad).map_err(|err| format!("lesen: {err}"))?;
                let neuer: TerrainDoc =
                    serde_json::from_str(&text).map_err(|err| format!("parsen: {err}"))?;
                let probleme = neuer.pruefe();
                if !probleme.is_empty() {
                    return Err(format!("Datei ungueltig: {}", probleme.join(", ")));
                }
                let punkte = neuer.punkte();
                edit(&d, &st, &k, "Relief laden", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                Ok(json!({ "punkte": punkte }))
            },
        );
    }
    // ── Kiste 3: Höhenfeld roh rein, rohe raus (u16-LE, Graustufen-Bild) ──
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "terrain.raw.lade",
                "Höhenfeld ins Dokument laden: 'path' als .raw/.r16 (u16 little-endian, zeilenweise) \
                 oder als Bild (.png/.jpg/.jpeg/.bmp/.tga/.qoi — Helligkeit zählt); 'breite' (Rohe \
                 Pflicht), 'hoehe' (Rohe, Vorgabe: breite), 'seiten' (1..=128, Vorgabe 128; größere \
                 Felder nächster-Nachbar-decimiert), 'skala' (Vorgabe 1.0) — Wert mal skala wird \
                 Höhe; Layer, die nicht mehr zum Raster passen, entfallen und werden gemeldet",
                json!({ "typ": "object", "felder": {
                    "path": { "typ": "string" },
                    "breite": { "typ": "integer" },
                    "hoehe": { "typ": "integer" },
                    "seiten": { "typ": "integer" },
                    "skala": { "typ": "number" }
                } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let seiten = match args.get("seiten") {
                    Some(v) => v.as_u64().ok_or("'seiten' erwartet eine ganze Zahl")? as u32,
                    None => 128,
                };
                if !(1..=128).contains(&seiten) {
                    return Err(format!("'seiten' muss 1..=128 sein, ist {seiten}"));
                }
                let skala = match args.get("skala") {
                    Some(v) => {
                        let s = v.as_f64().ok_or("'skala' erwartet eine Zahl")?;
                        if !s.is_finite() {
                            return Err("'skala' muss endlich sein".to_string());
                        }
                        s
                    }
                    None => 1.0,
                };
                let endung = pfad
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let bytes = std::fs::read(&pfad).map_err(|err| format!("lesen: {err}"))?;
                // Rastermaß und Werte (0..=65535 als f64) — alles vor dem
                // ersten Blattgriff; ein abgelehnter Ruf hebt nichts auf.
                let (qb, qh, werte): (u32, u32, Vec<f64>) = match endung.as_str() {
                    "raw" | "r16" => {
                        let breite = args
                            .get("breite")
                            .and_then(|v| v.as_u64())
                            .ok_or("'breite' fehlt (Rohe: Zeilenlänge in Abtastpunkten)")?
                            as u32;
                        let hoehe = args
                            .get("hoehe")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(breite as u64) as u32;
                        if breite == 0 || hoehe == 0 {
                            return Err("'breite'/'hoehe' müssen positiv sein".to_string());
                        }
                        let erwartet = breite as usize * hoehe as usize * 2;
                        if bytes.len() != erwartet {
                            return Err(format!(
                                "Rohe-Datei: {erwartet} Byte erwartet ({breite}×{hoehe}×2), Datei hat {}",
                                bytes.len()
                            ));
                        }
                        let werte = bytes
                            .chunks_exact(2)
                            .map(|c| u16::from_le_bytes([c[0], c[1]]) as f64)
                            .collect();
                        (breite, hoehe, werte)
                    }
                    "png" | "jpg" | "jpeg" | "bmp" | "tga" | "qoi" => {
                        let bild =
                            re_io::decode_texture(&bytes).map_err(|err| format!("bild: {err}"))?;
                        let (breite, hoehe) = (bild.width, bild.height);
                        if breite == 0 || hoehe == 0 {
                            return Err("bild hat keine Pixel".to_string());
                        }
                        // Helligkeit (BT.601-Gewichte, ganzzahlig gerundet)
                        // auf den Rohe-Bereich 0..=65535 gebogen.
                        let werte = bild
                            .rgba
                            .chunks_exact(4)
                            .map(|p| {
                                (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114 + 500)
                                    / 1000
                            })
                            .map(|g| (g * 257) as f64)
                            .collect();
                        (breite, hoehe, werte)
                    }
                    other => {
                        return Err(format!(
                            "unbekannte endung '.{other}' — möglich: .raw/.r16 (u16-LE), \
                             .png/.jpg/.jpeg/.bmp/.tga/.qoi"
                        ))
                    }
                };
                // Nächster Nachbar auf seiten × seiten — reine
                // Ganzzahlrechnung, auf jeder Maschine gleich.
                let mut punkte: Vec<f32> = Vec::with_capacity((seiten * seiten) as usize);
                let (min, max) = werte
                    .iter()
                    .fold((f64::MAX, f64::MIN), |acc, v| (acc.0.min(*v), acc.1.max(*v)));
                for cz in 0..seiten {
                    for cx in 0..seiten {
                        let sx = if seiten == 1 {
                            0
                        } else {
                            cx as usize * (qb as usize - 1) / (seiten as usize - 1)
                        };
                        let sz = if seiten == 1 {
                            0
                        } else {
                            cz as usize * (qh as usize - 1) / (seiten as usize - 1)
                        };
                        punkte.push((werte[sz * qb as usize + sx] * skala) as f32);
                    }
                }
                let n = punkte.len();
                // Layer-Dichten hängen an der alten Punktzahl; passt sie
                // nicht mehr, entfallen die Layer — die Tür meldet es ehrlich.
                let verworfen = {
                    let dok = lock_doc(&d)?;
                    if dok.stoetzpunkte.len() == n {
                        0
                    } else {
                        dok.farblayer.len()
                    }
                };
                edit(&d, &st, &k, "Höhenfeld laden", move |dok| {
                    dok.seiten = seiten;
                    if dok.masche.is_nan() || dok.masche <= 0.0 {
                        dok.masche = 1.0;
                    }
                    if dok.stoetzpunkte.len() != n {
                        dok.farblayer.clear();
                    }
                    dok.stoetzpunkte = punkte;
                    Ok(json!({ "akzeptiert": true }))
                })?;
                Ok(json!({
                    "seiten": seiten,
                    "punkte": n,
                    "raster": [qb, qh],
                    "quelle": if matches!(endung.as_str(), "raw" | "r16") { "rohe-u16-le" } else { "bild" },
                    "min": (min * skala) as f32,
                    "max": (max * skala) as f32,
                    "layer_verworfen": verworfen,
                }))
            },
        );
    }
    {
        let d = doc.clone();
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "terrain.raw.schreibe",
                "Stützpunkte als Rohe-Datei in den Workspace schreiben (u16 little-endian, \
                 seiten × seiten): 'path' — Werte außerhalb von 0..=65535 (oder nicht endlich) \
                 klemmen und werden als 'geklemmt' gemeldet; Rohe → laden → schreiben ist bytegleich",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let dok = lock_doc(&d)?;
                let probleme = dok.pruefe();
                if !probleme.is_empty() {
                    return Err(format!("Dokument ungültig: {}", probleme.join(", ")));
                }
                let mut bytes = Vec::with_capacity(dok.stoetzpunkte.len() * 2);
                let mut geklemmt = 0usize;
                for h in &dok.stoetzpunkte {
                    let q = if h.is_finite() && (0.0..=65535.0).contains(h) {
                        (*h + 0.5) as u32
                    } else {
                        geklemmt += 1;
                        if h.is_finite() && *h > 0.0 {
                            65535
                        } else {
                            0
                        }
                    };
                    bytes.extend_from_slice(&(q as u16).to_le_bytes());
                }
                let seiten = dok.seiten;
                drop(dok);
                std::fs::write(&pfad, &bytes).map_err(|err| format!("schreiben: {err}"))?;
                Ok(json!({
                    "ok": true,
                    "pfad": raw,
                    "seiten": seiten,
                    "byte": bytes.len(),
                    "geklemmt": geklemmt,
                }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.layer.add",
                "Farblayer anlegen: 'name', optional 'farbe' [r,g,b,a] (0..=1, \
                 Default weiss) — Dichte startet ueberall 0",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "farbe": { "typ": "array" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let farbe = match args.get("farbe") {
                    Some(v) => {
                        let a = v
                            .as_array()
                            .filter(|a| a.len() == 4)
                            .ok_or("'farbe' erwartet [r, g, b, a]")?;
                        let k = |i: usize| -> Result<f32, String> {
                            let x = a[i].as_f64().ok_or(format!("'farbe'[{i}] keine Zahl"))? as f32;
                            if (0.0..=1.0).contains(&x) {
                                Ok(x)
                            } else {
                                Err(format!("'farbe'[{i}]={x} ausserhalb von 0..=1"))
                            }
                        };
                        [k(0)?, k(1)?, k(2)?, k(3)?]
                    }
                    None => [1.0, 1.0, 1.0, 1.0],
                };
                let name_anzeige = name.clone();
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Layer '{name_anzeige}' anlegen"),
                    move |doc| {
                        if doc.seiten == 0 {
                            return Err("kein Relief — erst terrain.new oder terrain.demo".into());
                        }
                        if doc.farblayer.len() >= LAYER_MAX {
                            return Err(format!("Hoechstzahl von {LAYER_MAX} Layern erreicht"));
                        }
                        if doc.farblayer.iter().any(|l| l.name == name) {
                            return Err(format!("Layer '{name}' gibt es schon"));
                        }
                        doc.farblayer.push(FarbLayer {
                            dichte: vec![0.0; doc.stoetzpunkte.len()],
                            name: name.clone(),
                            farbe,
                            sichtbar: true,
                        });
                        Ok(json!({ "schichten": doc.farblayer.len() }))
                    },
                )
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.layer.remove",
                "Farblayer entfernen (Dichte mit): 'name'",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let name_anzeige = name.clone();
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Layer '{name_anzeige}' entfernen"),
                    move |doc| {
                        let i = doc.layer_index(&name)?;
                        doc.farblayer.remove(i);
                        Ok(json!({ "schichten": doc.farblayer.len() }))
                    },
                )
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.layer.show",
                "Farblayer sichtbar machen oder blenden: 'name', 'sichtbar' (Default true)",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "sichtbar": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let sichtbar = args
                    .get("sichtbar")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                edit(&d, &st, &k, &format!("Layer '{name}' Blende"), move |doc| {
                    let i = doc.layer_index(&name)?;
                    doc.farblayer[i].sichtbar = sichtbar;
                    Ok(json!({ "sichtbar": sichtbar }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.paint",
                "Farb-Pinsel auf einen Layer: 'name', 'x', 'z' (Stuetzpunkt), \
                 'radius' (Default 3), 'staerke' (Default 0.5); quadratischer \
                 Falloff, Dichte klemmt auf 0..=1; optional 'bereich' \
                 beschraenkt den Zug auf eine Flaeche (siehe terrain.brush)",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "x": { "typ": "integer" },
                    "z": { "typ": "integer" },
                    "radius": { "typ": "integer" },
                    "staerke": { "typ": "number" },
                    "bereich": { "typ": "object" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let x = args
                    .get("x")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'x' fehlt")? as u32;
                let z = args
                    .get("z")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'z' fehlt")? as u32;
                let radius = args.get("radius").and_then(|v| v.as_u64()).unwrap_or(3) as u32;
                let staerke = args.get("staerke").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;
                if !(0.0..=1.0).contains(&staerke) {
                    return Err(format!("'staerke'={staerke} ausserhalb von 0..=1"));
                }
                let name_anzeige = name.clone();
                let bereich = bereich_aus(&args)?;
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Farb-Pinsel '{name_anzeige}'"),
                    move |doc| {
                        let i = doc.layer_index(&name)?;
                        let beruehrt = farbpinsel(doc, i, x, z, radius, staerke, bereich.as_ref())?;
                        Ok(json!({ "beruehrte_punkte": beruehrt }))
                    },
                )
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.layer.clear",
                "Dichte eines Farblayers ueberall auf 0: 'name'",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let name_anzeige = name.clone();
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Layer '{name_anzeige}' leeren"),
                    move |doc| {
                        let i = doc.layer_index(&name)?;
                        doc.farblayer[i].dichte.fill(0.0);
                        Ok(json!({ "akzeptiert": true }))
                    },
                )
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::new(
                "terrain.blend",
                "Gemischte Farbe eines Stuetzpunkts (Request, aendert nichts): \
                 'punkt' = Index; liefert weisser Grund plus alle sichtbaren Layer",
                json!({ "typ": "object", "felder": { "punkt": { "typ": "integer" } } }),
            ),
            move |args| {
                let i = args
                    .get("punkt")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'punkt' fehlt")? as usize;
                let doc = lock_doc(&d)?;
                let farbe = doc
                    .mische_farbe(i)
                    .ok_or(format!("Stuetzpunkt {i} liegt ausserhalb"))?;
                let schichten: Vec<Value> = doc
                    .farblayer
                    .iter()
                    .map(|l| json!({ "name": l.name, "dichte": l.dichte.get(i).copied() }))
                    .collect();
                Ok(json!({ "farbe": farbe, "schichten": schichten }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.scatter.add",
                "Streuregel anlegen: 'name', 'same', 'menge' (1..=2048), \
                 'untere'/'obere' (Höhband), 'max_neigung' (Default 0.35), \
                 'skala' (Default 1) — streut noch nicht",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "same": { "typ": "integer" },
                    "menge": { "typ": "integer" },
                    "untere": { "typ": "number" },
                    "obere": { "typ": "number" },
                    "max_neigung": { "typ": "number" },
                    "skala": { "typ": "number" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let same = args.get("same").and_then(|v| v.as_u64()).unwrap_or(1);
                let menge = args.get("menge").and_then(|v| v.as_u64()).unwrap_or(64) as u32;
                if menge == 0 || menge > MENGE_MAX {
                    return Err(format!("'menge' muss 1..={MENGE_MAX} sein"));
                }
                // Randwerte als ±1e9 (nicht ±inf — JSON kann kein inf
                // speichern, und kein echtes Relief reicht dahin).
                let untere = args
                    .get("untere")
                    .and_then(|v| v.as_f64())
                    .map_or(-1e9_f64, |v| v.clamp(-1e9, 1e9)) as f32;
                let obere = args
                    .get("obere")
                    .and_then(|v| v.as_f64())
                    .map_or(1e9_f64, |v| v.clamp(-1e9, 1e9)) as f32;
                if obere < untere {
                    return Err("'obere' liegt unter 'untere'".into());
                }
                let max_neigung = args
                    .get("max_neigung")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.35) as f32;
                if max_neigung < 0.0 {
                    return Err("'max_neigung' muss >= 0 sein".into());
                }
                let skala = args.get("skala").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                if !(0.01..=100.0).contains(&skala) {
                    return Err(format!("'skala'={skala} ausserhalb von 0.01..=100"));
                }
                let name_anzeige = name.clone();
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Streuregel '{name_anzeige}' anlegen"),
                    move |doc| {
                        if doc.regeln.len() >= REGELN_MAX {
                            return Err(format!("Hoechstzahl von {REGELN_MAX} Regeln erreicht"));
                        }
                        if doc.regeln.iter().any(|r| r.name == name) {
                            return Err(format!("Regel '{name}' gibt es schon"));
                        }
                        doc.regeln.push(StreuRegel {
                            name: name.clone(),
                            same,
                            menge,
                            untere,
                            obere,
                            max_neigung,
                            skala,
                        });
                        Ok(json!({ "regeln": doc.regeln.len() }))
                    },
                )
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.scatter.remove",
                "Streuregel entfernen — ihre Punkte gehen mit, die Indizes \
                 der folgenden Regeln ruecken nach: 'name'",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let name_anzeige = name.clone();
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Streuregel '{name_anzeige}' entfernen"),
                    move |doc| {
                        let i = doc
                            .regeln
                            .iter()
                            .position(|r| r.name == name)
                            .ok_or(format!("Regel '{name}' fehlt"))?;
                        doc.regeln.remove(i);
                        doc.punkte_regel_entfernen(i);
                        Ok(json!({
                            "regeln": doc.regeln.len(),
                            "streupunkte": doc.streupunkte.len(),
                        }))
                    },
                )
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple(
                "terrain.scatter",
                "Alle Regeln neu abstreuen (undo-sicher); gleicher Same, \
                 derselbe Punktewald. Zaehlt Versuche und Treffer.",
            ),
            move |_| {
                edit(&d, &st, &k, "Relief abstreuen", move |doc| {
                    if doc.seiten < 2 {
                        return Err("kein Relief — erst terrain.new oder terrain.demo".into());
                    }
                    if doc.regeln.is_empty() {
                        return Err("keine Streuregeln — erst terrain.scatter.add".into());
                    }
                    let (versuche, punkte) = doc.erzeugen_streu();
                    Ok(json!({ "versuche": versuche, "punkte": punkte }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple(
                "terrain.scatter.clear",
                "Gestreute Punkte loeschen (Regeln bleiben): aendert nichts an der Hoehe",
            ),
            move |_| {
                edit(&d, &st, &k, "Streuung leeren", move |doc| {
                    let vorher = doc.streupunkte.len();
                    doc.streupunkte.clear();
                    Ok(json!({ "geloescht": vorher }))
                })
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple(
                "terrain.mesh",
                "Meshing-Beweis (ohne Historie): Scheitel und Dreiecke des \\\n                 Relief-Meshes, Maß des Farbblatts, Streu-Buendel und \\\n                 -blaetter — dieselben Kerne, aus denen das Fenster zeichnet.",
            ),
            move |_| {
                let doc = lock_doc(&d)?;
                let mesh = gelaende_mesh(&doc);
                let blatt = gelaende_textur(&doc);
                let bundel = streu_buendel(&doc);
                Ok(json!({
                    "scheitel": mesh.as_ref().map_or(0, |m| m.positions.len()),
                    "dreiecke": mesh
                        .as_ref()
                        .and_then(|m| m.indices.as_ref())
                        .map_or(0, |v| v.len() / 3),
                    "farbblatt": if blatt.is_some() {
                        json!([doc.seiten, doc.seiten])
                    } else {
                        Value::Null
                    },
                    "stempel": dokumente_stempel(&doc),
                    "streu_buendel": bundel.len(),
                    "streu_blaetter": bundel
                        .iter()
                        .map(|b| b.mesh.positions.len() / 4)
                        .sum::<usize>(),
                }))
            },
        );
    }
}

// ── Tests ──────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;

    fn ctx() -> EditorContext {
        EditorContext::new(glam::Vec3::ZERO)
    }

    #[test]
    fn kern_produziert_gleichartigen_bereich_und_ist_deterministisch() {
        let a = demo_doc();
        let b = demo_doc();
        assert_eq!(
            a.stoetzpunkte, b.stoetzpunkte,
            "gleicher Seed, gleiche Tabelle"
        );
        let (min, max, _mittel) = a.statistiken();
        assert!(min < -1.0 && max > 1.0, "Reliefhoehe {min}..{max}");
        assert!(max <= a.hoehe + f32::EPSILON && min >= -a.hoehe - f32::EPSILON);
        // Rauschen bleibt stets im versprochenen Intervall.
        for i in 0..64u32 {
            for j in 0..64u32 {
                let v = rauschen(7, 5, i as f32 / 64.0, j as f32 / 64.0);
                assert!((-0.5..=0.5).contains(&v), "Rauschen {v} ausserhalb");
            }
        }
    }

    #[test]
    fn terrain_werkzeuge_sind_da_und_audit_kennt_das_panel() {
        let ctx = ctx();
        for name in [
            "terrain.get",
            "terrain.new",
            "terrain.fill",
            "terrain.brush",
            "terrain.flatten",
            "terrain.height",
            "terrain.validate",
            "terrain.demo",
            "terrain.save",
            "terrain.load",
            "terrain.raw.lade",
            "terrain.raw.schreibe",
            "terrain.layer.add",
            "terrain.layer.remove",
            "terrain.layer.show",
            "terrain.layer.clear",
            "terrain.paint",
            "terrain.blend",
            "terrain.scatter.add",
            "terrain.scatter.remove",
            "terrain.scatter",
            "terrain.scatter.clear",
            "terrain.mesh",
        ] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"]
            .as_array()
            .unwrap()
            .contains(&json!("terrain")));
    }

    #[test]
    fn anfragen_schreiben_keine_historie_und_undo_stellt_leer() {
        let ctx = ctx();
        ctx.call("terrain.demo", json!({})).unwrap();
        let h = ctx
            .call("terrain.height", json!({ "punkt": [2.0, 2.0] }))
            .unwrap();
        assert!(h["hoehe"].as_f64().is_some(), "{h}");
        let v = ctx.call("terrain.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(true), "{v}");
        // blend ist eine Request: sieht Farbe, schreibt aber nichts.
        let b = ctx.call("terrain.blend", json!({ "punkt": 16 })).unwrap();
        assert!(b["farbe"].as_array().is_some(), "{b}");
        // Nur das Demo-Edit steht in der Historie.
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(1), "{hist}");
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(
            ctx.call("terrain.get", json!({})).unwrap()["punkte"],
            json!(0)
        );
    }

    #[test]
    fn pinsel_wirkt_und_ist_undo_sicher() {
        let ctx = ctx();
        ctx.call(
            "terrain.new",
            json!({ "seiten": 16, "masche": 1.0, "seed": 9, "okaven": 3, "hoehe": 4.0 }),
        )
        .unwrap();
        let vorher = ctx.call("terrain.get", json!({})).unwrap();
        let out = ctx
            .call(
                "terrain.brush",
                json!({ "modus": "anheben", "x": 8, "z": 8, "radius": 2, "staerke": 3.0 }),
            )
            .unwrap();
        assert!(out["beruehrte_punkte"].as_u64().unwrap() > 0, "{out}");
        assert!(out["max"].as_f64().unwrap() > vorher["max"].as_f64().unwrap());
        ctx.call("editor.undo", json!({})).unwrap();
        let nach = ctx.call("terrain.get", json!({})).unwrap();
        assert_eq!(vorher["max"], nach["max"]);
    }

    #[test]
    fn bereich_maske_beschraenkt_pinselflaeche() {
        let ctx = ctx();
        ctx.call(
            "terrain.new",
            json!({ "seiten": 16, "masche": 1.0, "seed": 9, "okaven": 3, "hoehe": 4.0 }),
        )
        .unwrap();
        let hoehe = |x: f64, z: f64| {
            ctx.call("terrain.height", json!({ "punkt": [x, z] }))
                .unwrap()["hoehe"]
                .as_f64()
                .unwrap()
        };
        // Rechteck [0..2]x[0..2]: ein Zug um (3,3) darf (2,2) heben,
        // aber (3,3) — ausserhalb des Rechtecks — unberuehrt lassen.
        let (vor_22, vor_33) = (hoehe(2.0, 2.0), hoehe(3.0, 3.0));
        let rechteck = json!({"typ": "rechteck", "von": [0, 0], "bis": [2, 2]});
        let out = ctx
            .call(
                "terrain.brush",
                json!({
                    "modus": "anheben", "x": 3, "z": 3, "radius": 4,
                    "staerke": 3.0, "bereich": rechteck
                }),
            )
            .unwrap();
        assert!(out["beruehrte_punkte"].as_u64().unwrap() > 0, "{out}");
        assert!(
            hoehe(2.0, 2.0) > vor_22 + 2.0,
            "innhalb des Rechtecks gehoben"
        );
        assert_eq!(hoehe(3.0, 3.0), vor_33, "ausserhalb des Rechtecks ruhig");
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(hoehe(2.0, 2.0), vor_22, "Undo hebt die Maske mit zurück");

        // Polygon (Dreieck [0,0]-[8,0]-[0,8]): Zug mit grossem Radius hebt
        // einen Punkt im Innern, nicht aber einen ausserhalb.
        let polygon = json!({"typ": "polygon", "punkte": [[0, 0], [8, 0], [0, 8]]});
        let (vor_innen, vor_aussen) = (hoehe(2.0, 2.0), hoehe(6.0, 6.0));
        let out = ctx
            .call(
                "terrain.brush",
                json!({
                    "modus": "anheben", "x": 4, "z": 4, "radius": 6,
                    "staerke": 2.0, "bereich": polygon
                }),
            )
            .unwrap();
        assert!(out["beruehrte_punkte"].as_u64().unwrap() > 0, "{out}");
        assert!(hoehe(2.0, 2.0) > vor_innen, "im Polygon gehoben");
        assert_eq!(hoehe(6.0, 6.0), vor_aussen, "ausserhalb des Polygons ruhig");

        // Unwerte Maske: ehrlicher Fehler, keine Historie.
        let hist_vor = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        let schlecht = ctx.call(
            "terrain.brush",
            json!({
                "modus": "anheben", "x": 4, "z": 4, "radius": 3,
                "staerke": 1.0, "bereich": {"typ": "polygon", "punkte": [[1, 1], [2, 2]]}
            }),
        );
        assert!(schlecht.is_err(), "Polygon unter drei Punkten meckert");
        assert_eq!(
            ctx.call("editor.history", json!({})).unwrap()["anzahl"]
                .as_u64()
                .unwrap(),
            hist_vor,
            "fehlgeschlagene Maske schreibt keine Historie"
        );
    }

    #[test]
    fn pinsel_gleicht_aus_und_meckert_falsche_parameter() {
        let ctx = ctx();
        ctx.call("terrain.demo", json!({})).unwrap();
        let vorher = ctx.call("terrain.get", json!({})).unwrap();
        let aus = ctx
            .call(
                "terrain.brush",
                json!({ "modus": "gleichen", "x": 32, "z": 32, "radius": 30, "staerke": 1.0 }),
            )
            .unwrap();
        assert!(
            aus["max"].as_f64().unwrap() <= vorher["max"].as_f64().unwrap() + 1e-6,
            "Mitteln vergroessert den Extremwert nicht"
        );
        // Radius ausserhalb des Rahmens: ehrlicher Fehler, keine Historie.
        let hist_vor = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        let err = ctx.call(
            "terrain.brush",
            json!({ "modus": "anheben", "x": 0, "z": 0, "radius": 99, "staerke": 1.0 }),
        );
        assert!(err.is_err(), "{err:?}");
        let hist_nach = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        assert_eq!(
            hist_vor, hist_nach,
            "fehlgeschlagener Pinsel schreibt nicht"
        );
    }

    #[test]
    fn validierung_meldet_leeres_und_unpassendes_relief() {
        let ctx = ctx();
        let v = ctx.call("terrain.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(false));
        assert!(v["probleme"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p.as_str().unwrap().contains("kein Relief")));
    }

    #[test]
    fn fuellen_mit_neuem_seed_ist_anders_und_gleich_determiniert() {
        let ctx = ctx();
        ctx.call(
            "terrain.new",
            json!({ "seiten": 32, "masche": 1.0, "seed": 1, "okaven": 4, "hoehe": 5.0 }),
        )
        .unwrap();
        let a = ctx.call("terrain.get", json!({})).unwrap();
        ctx.call("terrain.fill", json!({ "seed": 2 })).unwrap();
        let b = ctx.call("terrain.get", json!({})).unwrap();
        assert_ne!(a["min"], b["min"], "neuer Seed, neues Relief");
        ctx.call("terrain.fill", json!({ "seed": 1 })).unwrap();
        let c = ctx.call("terrain.get", json!({})).unwrap();
        assert_eq!(a["min"], c["min"], "alter Seed, altes Relief");
    }

    #[test]
    fn speichern_und_laden_ist_verlustfrei() {
        let ctx = ctx();
        ctx.call(
            "terrain.new",
            json!({ "seiten": 24, "masche": 2.0, "seed": 42, "okaven": 5, "hoehe": 7.0 }),
        )
        .unwrap();
        ctx.call(
            "terrain.brush",
            json!({ "modus": "anheben", "x": 12, "z": 12, "radius": 4, "staerke": 2.0 }),
        )
        .unwrap();
        let vor = ctx.call("terrain.get", json!({})).unwrap();
        let name = format!("terrain-test-{}.json", std::process::id());
        ctx.call("terrain.save", json!({ "path": &name })).unwrap();
        ctx.call("terrain.flatten", json!({})).unwrap();
        assert_eq!(
            ctx.call("terrain.get", json!({})).unwrap()["max"],
            json!(0.0)
        );
        ctx.call("terrain.load", json!({ "path": &name })).unwrap();
        let nach = ctx.call("terrain.get", json!({})).unwrap();
        assert_eq!(vor["min"], nach["min"]);
        assert_eq!(vor["max"], nach["max"]);
        assert_eq!(vor["punkte"], nach["punkte"]);
        let pfad = ctx.workspace.resolve(&name).unwrap();
        let _ = std::fs::remove_file(&pfad);
    }

    #[test]
    fn rohe_umweg_ist_bytegleich_und_decimiert_naechster_nachbar() {
        let ctx = ctx();
        let name = format!("terrain-rohtest-{}.raw", std::process::id());
        let pfad = ctx.workspace.resolve(&name).unwrap();
        // 8×8 u16-LE mit bekanntem Muster; Wert 0 testet die Klemm-Grenze.
        let werte: Vec<u16> = (0..64).map(|i| ((i * 7919) % 65536) as u16).collect();
        let mut bytes = Vec::with_capacity(128);
        for w in &werte {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        std::fs::write(&pfad, &bytes).unwrap();
        let report = ctx
            .call(
                "terrain.raw.lade",
                json!({ "path": &name, "breite": 8, "hoehe": 8, "seiten": 8 }),
            )
            .unwrap();
        assert_eq!(report["quelle"], json!("rohe-u16-le"));
        assert_eq!(report["punkte"], json!(64));
        // Zurück schreiben: bytegleich mit der Quelle — die Rundreise verlustfrei.
        let raus = format!("terrain-rohtest-{}-out.raw", std::process::id());
        let report2 = ctx
            .call("terrain.raw.schreibe", json!({ "path": &raus }))
            .unwrap();
        assert_eq!(report2["byte"], json!(128));
        let aus = std::fs::read(ctx.workspace.resolve(&raus).unwrap()).unwrap();
        assert_eq!(aus, bytes, "Rohe -> Doku -> Rohe muss bytegleich sein");
        // Decimierung auf 4×4: nächster Nachbar, reine Ganzzahl-Schritte.
        ctx.call(
            "terrain.raw.lade",
            json!({ "path": &name, "breite": 8, "hoehe": 8, "seiten": 4 }),
        )
        .unwrap();
        let raus2 = format!("terrain-rohtest-{}-4.raw", std::process::id());
        ctx.call("terrain.raw.schreibe", json!({ "path": &raus2 }))
            .unwrap();
        let klein = std::fs::read(ctx.workspace.resolve(&raus2).unwrap()).unwrap();
        for cz in 0..4u32 {
            for cx in 0..4u32 {
                let sx = cx as usize * 7 / 3;
                let sz = cz as usize * 7 / 3;
                let idx = (cz as usize * 4 + cx as usize) * 2;
                let got = u16::from_le_bytes([klein[idx], klein[idx + 1]]) as usize;
                assert_eq!(got, werte[sz * 8 + sx] as usize, "Zelle ({cx},{cz})");
            }
        }
        for n in [&name, &raus, &raus2] {
            let _ = std::fs::remove_file(ctx.workspace.resolve(n).unwrap());
        }
    }

    #[test]
    fn hoehenbild_aufladung_und_ablehnungen_heben_nichts_auf() {
        let ctx = ctx();
        // Graustufen-PNG 16×16, Helligkeit = x — bekanntes Muster.
        let name = format!("terrain-bildtest-{}.png", std::process::id());
        let pfad = ctx.workspace.resolve(&name).unwrap();
        let mut rgba = Vec::with_capacity(16 * 16 * 4);
        for y in 0..16u32 {
            for x in 0..16u32 {
                let _ = y;
                rgba.extend_from_slice(&[x as u8, x as u8, x as u8, 255]);
            }
        }
        re_io::write_png_rgba8(&pfad, 16, 16, &rgba).unwrap();
        let report = ctx
            .call("terrain.raw.lade", json!({ "path": &name, "seiten": 4 }))
            .unwrap();
        assert_eq!(report["quelle"], json!("bild"));
        assert_eq!(report["raster"], json!([16, 16]));
        // cx 0..3 greift Spalten 0,5,10,15 → Helligkeiten 0,5,10,15.
        assert_eq!(report["min"], json!(0.0));
        assert_eq!(report["max"], json!(15.0 * 257.0));
        // Ablehnungen: falsche Dateigroesse, unbekannte Endung, seiten zu gross.
        ctx.call(
            "terrain.new",
            json!({ "seiten": 8, "masche": 1.0, "seed": 3, "okaven": 2, "hoehe": 2.0 }),
        )
        .unwrap();
        let vorher = ctx.call("terrain.get", json!({})).unwrap();
        let kaputt = format!("terrain-kaputt-{}.raw", std::process::id());
        std::fs::write(ctx.workspace.resolve(&kaputt).unwrap(), b"13 byte!").unwrap();
        let err = ctx
            .call("terrain.raw.lade", json!({ "path": &kaputt, "breite": 8 }))
            .unwrap_err()
            .to_string();
        assert!(err.contains("erwartet"), "{err}");
        let fremd = format!("terrain-fremd-{}.xyz", std::process::id());
        std::fs::write(ctx.workspace.resolve(&fremd).unwrap(), b"x").unwrap();
        assert!(ctx
            .call("terrain.raw.lade", json!({ "path": &fremd }))
            .unwrap_err()
            .to_string()
            .contains("unbekannte endung"));
        assert!(ctx
            .call("terrain.raw.lade", json!({ "path": &name, "seiten": 129 }))
            .unwrap_err()
            .to_string()
            .contains("seiten"));
        let nachher = ctx.call("terrain.get", json!({})).unwrap();
        assert_eq!(
            vorher["min"], nachher["min"],
            "abgelehnte Rufe lassen das Dokument unberuehrt"
        );
        for n in [&name, &kaputt, &fremd] {
            let _ = std::fs::remove_file(ctx.workspace.resolve(n).unwrap());
        }
    }

    #[test]
    fn farblayer_pinseln_mischen_und_blenden() {
        let ctx = ctx();
        // Demo bringt zwei Layer mit; im Moos-Mittelpunkt (16,20) steht
        // Dichte 0.8 — Ueberblendung rechnet der weisse Grund zum Moos.
        ctx.call("terrain.demo", json!({})).unwrap();
        let gemischt = ctx
            .call("terrain.blend", json!({ "punkt": 20 * 64 + 16 }))
            .unwrap();
        let farbe = gemischt["farbe"].as_array().unwrap();
        let erwartet: [f32; 3] = [
            1.0 + (0.25 - 1.0) * 0.8,
            1.0 + (0.45 - 1.0) * 0.8,
            1.0 + (0.22 - 1.0) * 0.8,
        ];
        for k in 0..3 {
            let got = farbe[k].as_f64().unwrap() as f32;
            assert!(
                (got - erwartet[k]).abs() < 1e-6,
                "Kanal {k}: {got} vs {}",
                erwartet[k]
            );
        }
        // Geblendet: weisser Grund bleibt uebrig.
        ctx.call(
            "terrain.layer.show",
            json!({ "name": "Moos", "sichtbar": false }),
        )
        .unwrap();
        let weiss = ctx
            .call("terrain.blend", json!({ "punkt": 20 * 64 + 16 }))
            .unwrap();
        assert_eq!(weiss["farbe"][0], json!(1.0));
        ctx.call("editor.undo", json!({})).unwrap();
        // Nach dem Rueckgang der Blende mischt Moos wieder mit.
        let wieder = ctx
            .call("terrain.blend", json!({ "punkt": 20 * 64 + 16 }))
            .unwrap();
        assert!((wieder["farbe"][0].as_f64().unwrap() - 0.4).abs() < 1e-6);
        // Nachpinseln klemmt bei 1: Mitte bleibt nach zweitem Strich 1.
        ctx.call(
            "terrain.paint",
            json!({ "name": "Moos", "x": 16, "z": 20, "radius": 4, "staerke": 1.0 }),
        )
        .unwrap();
        let rand = ctx
            .call(
                "terrain.paint",
                json!({ "name": "Moos", "x": 16, "z": 20, "radius": 4, "staerke": 1.0 }),
            )
            .unwrap();
        assert!(rand["beruehrte_punkte"].as_u64().unwrap() > 0);
        // Nach zwei vollen Strichen sitzt die Mitte bei Dichte 1 —
        // gemischt ist dann (bis Rundungsrauschen) exakt die Moosfarbe.
        let voll = ctx
            .call("terrain.blend", json!({ "punkt": 20 * 64 + 16 }))
            .unwrap();
        let moos = [0.25f32, 0.45, 0.22, 1.0];
        for k in 0..4 {
            let got = voll["farbe"][k].as_f64().unwrap() as f32;
            assert!(
                (got - moos[k]).abs() < 1e-6,
                "Kanal {k}: {got} statt Moos {}",
                moos[k]
            );
        }
        // Layer entfernen und Undo: Dichte ist wieder da.
        ctx.call("terrain.layer.remove", json!({ "name": "Fels" }))
            .unwrap();
        assert_eq!(
            ctx.call("terrain.get", json!({})).unwrap()["schichten"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(
            ctx.call("terrain.get", json!({})).unwrap()["schichten"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn streuung_bleibt_im_band_und_wiederholt_sich_exakt() {
        // Zwei frische Welten streuen byte-gleich (Determinismus-Punkt).
        let (a, b) = (ctx(), ctx());
        for c in [&a, &b] {
            c.call("terrain.demo", json!({})).unwrap();
        }
        let out_a = a.call("terrain.scatter", json!({})).unwrap();
        let out_b = b.call("terrain.scatter", json!({})).unwrap();
        assert_eq!(out_a["punkte"], out_b["punkte"], "gleicher Wald");
        assert_eq!(out_a["versuche"], out_b["versuche"], "gleiche Wuerfe");
        let punkte = out_a["punkte"].as_u64().unwrap();
        assert!(punkte > 0 && punkte <= 24, "Fichte: {punkte}");
        // Jeder Punkt sitzt im Hohband 0.5..=8 (Herkunft: terrain.height).
        let pfad = format!("streu-band-{}.json", std::process::id());
        a.call("terrain.save", json!({ "path": &pfad })).unwrap();
        let text = std::fs::read_to_string(a.workspace.resolve(&pfad).unwrap()).unwrap();
        let doc: TerrainDoc = serde_json::from_str(&text).unwrap();
        for p in &doc.streupunkte {
            assert!((0.5..=8.0).contains(&p.y), "Punkt bei {} ausser Band", p.y);
            assert!(p.skala > 0.0 && p.drehung >= 0.0 && p.drehung <= std::f32::consts::TAU);
        }
        let _ = std::fs::remove_file(a.workspace.resolve(&pfad).unwrap());
        // Regel entfernen: Invariante bleibt (validate meldet keine
        // Punkte auf fehlende Regeln), und Clear+Undo stellt den Wald her.
        a.call(
            "terrain.scatter.add",
            json!({ "name": "Birke", "menge": 8, "same": 3 }),
        )
        .unwrap();
        a.call("terrain.scatter", json!({})).unwrap();
        a.call("terrain.scatter.remove", json!({ "name": "Fichte" }))
            .unwrap();
        let v = a.call("terrain.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(true), "{v}");
        let hist = a.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        a.call("terrain.scatter.clear", json!({})).unwrap();
        assert_eq!(
            a.call("terrain.get", json!({})).unwrap()["streupunkte"],
            json!(0)
        );
        a.call("editor.undo", json!({})).unwrap();
        assert!(
            a.call("terrain.get", json!({})).unwrap()["streupunkte"]
                .as_u64()
                .unwrap()
                > 0,
            "Undo bringt den Wald zurueck"
        );
        // Clear war genau ein Historien-Eintrag (der nach Undo zaehlbar
        // bleibt — redo-faehig).
        assert_eq!(
            a.call("editor.history", json!({})).unwrap()["anzahl"]
                .as_u64()
                .unwrap(),
            hist + 1
        );
    }

    #[test]
    fn layer_und_regel_grenzen_melden_ehrlich() {
        let ctx = ctx();
        // Ohne Relief gibt es keine Layer-Flaeche.
        assert!(ctx
            .call("terrain.layer.add", json!({ "name": "Erde" }))
            .is_err());
        ctx.call("terrain.demo", json!({})).unwrap();
        // Doppelnamen bei Layer und Regel.
        assert!(ctx
            .call("terrain.layer.add", json!({ "name": "Moos" }))
            .is_err());
        assert!(ctx
            .call(
                "terrain.scatter.add",
                json!({ "name": "Fichte", "menge": 4 })
            )
            .is_err());
        // Layer-Kapazitaet: Demo bringt 2, bei 8 ist Schluss.
        for i in 3..=8 {
            ctx.call("terrain.layer.add", json!({ "name": format!("L{i}") }))
                .unwrap();
        }
        assert!(ctx
            .call("terrain.layer.add", json!({ "name": "Zuviel" }))
            .is_err());
        // Unbrauchbare Regelwerte.
        assert!(ctx
            .call("terrain.scatter.add", json!({ "name": "X", "menge": 0 }))
            .is_err());
        assert!(ctx
            .call(
                "terrain.scatter.add",
                json!({ "name": "X", "menge": 4, "untere": 5.0, "obere": 1.0 })
            )
            .is_err());
        assert!(ctx
            .call(
                "terrain.scatter.add",
                json!({ "name": "X", "menge": 4, "skala": -1.0 })
            )
            .is_err());
        // Farbvektor muss vier Zahlen in 0..=1 haben.
        assert!(ctx
            .call(
                "terrain.layer.add",
                json!({ "name": "Y", "farbe": [0.5, 0.5] })
            )
            .is_err());
        // blend ueber den Rand hinaus: ehrliche Antwort statt Panik.
        assert!(ctx
            .call("terrain.blend", json!({ "punkt": 999_999 }))
            .is_err());
        // Kein Eintrag der Fehlerlaeufe in der Historie (nur demo + 6 Layer).
        let hist = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        assert_eq!(hist, 7, "{hist}");
    }

    #[test]
    fn altformat_laedt_und_neues_ueberlebt_die_rundreise() {
        let ctx = ctx();
        // Alte Terrain-Datei ohne Farblayer/Streuung laedt unveraendert
        // (serde default haelt das Format abwaertskompatibel).
        let alt = json!({
            "seiten": 8,
            "masche": 1.0,
            "seed": 5,
            "okaven": 3,
            "hoehe": 2.0,
            "stoetzpunkte": vec![0.0f32; 64],
        });
        let pfad = format!("streu-alt-{}.json", std::process::id());
        std::fs::write(ctx.workspace.resolve(&pfad).unwrap(), alt.to_string()).unwrap();
        ctx.call("terrain.load", json!({ "path": &pfad })).unwrap();
        let leer = ctx.call("terrain.get", json!({})).unwrap();
        assert_eq!(leer["schichten"].as_array().unwrap().len(), 0);
        assert_eq!(leer["streupunkte"], json!(0));
        let _ = std::fs::remove_file(ctx.workspace.resolve(&pfad).unwrap());
        // Rundreise: Layer + Streuung bleiben byte-genau erhalten.
        ctx.call("terrain.demo", json!({})).unwrap();
        let vor = ctx.call("terrain.get", json!({})).unwrap();
        assert!(vor["streupunkte"].as_u64().unwrap() > 0);
        let name = format!("streu-rund-{}.json", std::process::id());
        ctx.call("terrain.save", json!({ "path": &name })).unwrap();
        ctx.call("terrain.scatter.clear", json!({})).unwrap();
        ctx.call("terrain.layer.clear", json!({ "name": "Moos" }))
            .unwrap();
        assert_eq!(
            ctx.call("terrain.get", json!({})).unwrap()["streupunkte"],
            json!(0)
        );
        ctx.call("terrain.load", json!({ "path": &name })).unwrap();
        let nach = ctx.call("terrain.get", json!({})).unwrap();
        assert_eq!(vor["schichten"], nach["schichten"]);
        assert_eq!(vor["streupunkte"], nach["streupunkte"]);
        assert_eq!(vor["min"], nach["min"]);
        let _ = std::fs::remove_file(ctx.workspace.resolve(&name).unwrap());
    }

    // ── Box AB: Viewport-Meshing ─────────────────────────────────────

    fn raster(seiten: u32, masche: f32, hoehen: Vec<f32>) -> TerrainDoc {
        TerrainDoc {
            seiten,
            masche,
            stoetzpunkte: hoehen,
            ..Default::default()
        }
    }

    #[test]
    fn linear_nach_srgb_paeckt_normgrenzen() {
        assert_eq!(linear_nach_srgb(0.0), 0);
        assert_eq!(linear_nach_srgb(1.0), 255);
        assert_eq!(linear_nach_srgb(-2.0), 0, "klemmt unter");
        assert_eq!(linear_nach_srgb(7.0), 255, "klemmt ueber");
        // Mitte der Kurve: 0,5 linear ≈ 188 sRGB — platformbedingtes
        // powf-Rauschen mit einem Toleranzband behandeln.
        let mitte = linear_nach_srgb(0.5) as i32;
        assert!((187..=189).contains(&mitte), "{mitte}");
    }

    #[test]
    fn gelaende_mesh_baut_raster_mit_texeluv_und_ehrlichen_normalen() {
        // 4×4 flach auf Höhe 2: 16 Scheitel, 18 Dreiecke, Ecken exakt.
        let d = raster(4, 2.0, vec![2.0; 16]);
        let m = gelaende_mesh(&d).expect("Raster");
        assert_eq!(m.positions.len(), 16);
        assert_eq!(m.indices.as_ref().unwrap().len() / 3, 18);
        assert_eq!(m.positions[0], [0.0, 2.0, 0.0]);
        assert_eq!(m.positions[15], [6.0, 2.0, 6.0]);
        for n in m.normals.as_ref().unwrap() {
            assert_eq!(*n, [0.0, 1.0, 0.0], "flaches Land zeigt nach +Y");
        }
        let uv = m.uvs.as_ref().unwrap();
        // Texel-Mitten: (k + 0.5) / seiten — Rand Scheitel sitzen
        // bei 1/8 und 7/8, nicht bei 0 und 1.
        assert_eq!(uv[0], [0.125, 0.125]);
        assert_eq!(uv[15], [0.875, 0.875]);
        // Determinismus: zweiter Bau bitgleich.
        let zweiter = gelaende_mesh(&d).unwrap();
        assert_eq!(m.positions, zweiter.positions);
        assert_eq!(m.indices, zweiter.indices);
        // Hang: Höhe steigt mit x -> Normale neigt sich gegen +X.
        let hang = raster(2, 1.0, vec![0.0, 1.0, 0.0, 1.0]);
        let hm = gelaende_mesh(&hang).unwrap();
        let n0 = hm.normals.as_ref().unwrap()[0];
        assert!(n0[0] < -0.5 && n0[1] > 0.5, "{n0:?}");
        // Rumpel-Raster wehren ehrlich mit None.
        assert!(gelaende_mesh(&raster(1, 1.0, vec![0.0])).is_none());
        assert!(gelaende_mesh(&raster(3, 1.0, vec![0.0; 5])).is_none());
        assert!(gelaende_mesh(&TerrainDoc::default()).is_none());
    }

    #[test]
    fn gelaende_textur_mischt_layers_und_kodiert_srgb() {
        // Ohne sichtbare Layer: weißes Blatt, Alpha fest 255.
        let d = raster(2, 1.0, vec![0.0; 4]);
        let b = gelaende_textur(&d).expect("Blatt");
        assert_eq!(b.len(), 4 * 4);
        assert_eq!(&b[0..4], &[255, 255, 255, 255]);
        // Volle Dichte Gruen-Layer: mischt Stuetzpunktfarbe ein.
        let mut g = d.clone();
        g.farblayer.push(FarbLayer {
            name: "moos".into(),
            farbe: [0.0, 0.5, 0.0, 1.0],
            dichte: vec![1.0; 4],
            sichtbar: true,
        });
        let bg = gelaende_textur(&g).unwrap();
        assert_eq!(&bg[0..4], &[0, linear_nach_srgb(0.5), 0, 255]);
        // Unsichtbarer Layer mischt nicht mit — Dichte 0,5 halbiert.
        let mut h = g.clone();
        h.farblayer[0].sichtbar = false;
        assert_eq!(&gelaende_textur(&h).unwrap()[0..4], &[255, 255, 255, 255]);
        let m = &mut g.farblayer[0];
        m.sichtbar = true;
        m.dichte = vec![0.5; 4];
        let bm = gelaende_textur(&g).unwrap();
        assert!(
            (bm[1] as i32 - linear_nach_srgb(0.75) as i32).abs() <= 1,
            "{:?}",
            &bm[0..4]
        );
        assert!(gelaende_textur(&TerrainDoc::default()).is_none());
    }

    #[test]
    fn kleid_blaettert_nur_mit_uhr() {
        // M18 Kiste 1: die Kleid-Delegation ohne Uhr malt bitgleich zum
        // alten Blatt (die Türen bleiben unberührt); das Winterkleid
        // ändert Texel, nicht Format.
        let d = demo_doc();
        let blanko = gelaende_textur(&d).unwrap();
        let delegiert = gelaende_textur_mit_kleid(&d, None).unwrap();
        assert_eq!(
            blanko, delegiert,
            "Delegation ohne Kleid muss bitgleich sein"
        );
        let winter = crate::weltuhr::Kleid {
            gewichte: [0.0, 0.0, 0.0, 1.0],
            waerme: -1.0,
            index: 3,
        };
        let gekleidet = gelaende_textur_mit_kleid(&d, Some(&winter)).unwrap();
        assert_eq!(gekleidet.len(), blanko.len());
        assert_ne!(gekleidet, blanko, "der Winter muss sichtbar ausbleichen");
        for i in (3..gekleidet.len()).step_by(4) {
            assert_eq!(gekleidet[i], 255, "Alpha bleibt fest bei 255");
        }
    }

    fn regel(name: &str, ri: u64) -> StreuRegel {
        StreuRegel {
            name: name.into(),
            same: ri,
            menge: 4,
            untere: -100.0,
            obere: 100.0,
            max_neigung: 10.0,
            skala: 1.0,
        }
    }

    fn punkt(ri: u32, x: f32, skala: f32) -> StreuPunkt {
        StreuPunkt {
            regel: ri,
            x,
            y: 0.0,
            z: 0.0,
            skala,
            drehung: 0.0,
        }
    }

    #[test]
    fn streu_buendel_fasert_punkte_pro_regel_zusammen() {
        let mut d = raster(2, 1.0, vec![0.0; 4]);
        d.regeln = vec![regel("A", 1), regel("B", 2)];
        d.streupunkte = vec![
            punkt(0, 0.0, 1.0),
            punkt(0, 1.0, 2.0),
            punkt(0, 2.0, 1.0),
            punkt(1, 3.0, 1.0),
            punkt(1, 4.0, 1.0),
            punkt(5, 9.0, 1.0),
            punkt(0, 8.0, 0.0),
        ];
        let b = streu_buendel(&d);
        assert_eq!(b.len(), 2, "ein Buendel je trefferreicher Regel");
        assert_eq!(b[0].mesh.positions.len(), 3 * 4, "drei Blaetter (skala>0)");
        assert_eq!(b[1].mesh.positions.len(), 2 * 4);
        assert_eq!(b[0].mesh.indices.as_ref().unwrap().len(), 3 * 6);
        assert_eq!(b[0].farbe, STREU_PALETTE[0]);
        assert_eq!(b[1].farbe, STREU_PALETTE[1]);
        assert_eq!(b[0].mesh.name, "streu-A");
        // Determinismus: zweiter Wurf bitgleich.
        let zweiter = streu_buendel(&d);
        assert_eq!(zweiter[0].mesh.positions, b[0].mesh.positions);
        // Regeln ohne Punkte: kein Buendel, leere Welt: leere Liste.
        assert!(streu_buendel(&raster(2, 1.0, vec![0.0; 4])).is_empty());
    }

    #[test]
    fn dokumente_stempel_zaehlt_nur_sichtbares() {
        let d = raster(2, 1.0, vec![0.0; 4]);
        assert_eq!(
            dokumente_stempel(&d),
            dokumente_stempel(&d),
            "träge wie der Kern"
        );
        // Rezept-Parameter (seed/okaven/hoehe) wirken erst ueber fuellen.
        let mut rezept = d.clone();
        rezept.seed = 77;
        rezept.okaven = 9;
        rezept.hoehe = 33.0;
        assert_eq!(dokumente_stempel(&rezept), dokumente_stempel(&d));
        let mut hoeher = d.clone();
        hoeher.stoetzpunkte[3] = 1.0;
        assert_ne!(dokumente_stempel(&hoeher), dokumente_stempel(&d));
        let mut breiter = d.clone();
        breiter.seiten = 3;
        assert_ne!(dokumente_stempel(&breiter), dokumente_stempel(&d));
        let mut gestreut = d.clone();
        gestreut.streupunkte.push(punkt(0, 1.0, 1.0));
        assert_ne!(dokumente_stempel(&gestreut), dokumente_stempel(&d));
        let mut unsichtbar = d.clone();
        unsichtbar.farblayer.push(FarbLayer {
            name: "ton".into(),
            farbe: [0.5, 0.3, 0.1, 1.0],
            dichte: vec![1.0; 4],
            sichtbar: false,
        });
        assert_ne!(dokumente_stempel(&unsichtbar), dokumente_stempel(&d));
    }

    #[test]
    fn terrain_mesh_werkzeug_misst_dasselbe_ohne_historie() {
        let ctx = ctx();
        // Leeres Dokument: ehrliche Nullen, kein Blatt.
        let leer = ctx.call("terrain.mesh", json!({})).unwrap();
        assert_eq!(leer["scheitel"], json!(0));
        assert!(leer["farbblatt"].is_null());
        ctx.call("terrain.demo", json!({})).unwrap();
        let vor = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        let voll = ctx.call("terrain.mesh", json!({})).unwrap();
        assert_eq!(voll["scheitel"], json!(64 * 64));
        assert_eq!(voll["dreiecke"], json!(63 * 63 * 2));
        assert_eq!(voll["farbblatt"], json!([64, 64]));
        ctx.call("terrain.scatter", json!({})).unwrap();
        let gestreut = ctx.call("terrain.mesh", json!({})).unwrap();
        assert!(
            gestreut["streu_blaetter"].as_u64().unwrap() > 0,
            "{gestreut}"
        );
        assert_eq!(gestreut["streu_buendel"], json!(1));
        // Der Beweis selbst schreibt keinen Historien-Eintrag.
        let nach = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        assert_eq!(nach - vor, 1, "nur scatter, terrain.mesh bleibt stumm");
        // Determinismus: zweiter Messtrip identisch (Stempel inklusive).
        assert_eq!(ctx.call("terrain.mesh", json!({})).unwrap(), gestreut);
    }

    // ── M16 Kiste 7: Splattierungs-Regel ────────────────────────────────

    #[test]
    fn splat_regel_kuratiert_und_rueckwaerts_kompatibel() {
        let r = SplatRegel::default();
        assert!(r.an);
        assert_eq!(
            (r.teilung, r.kante, r.breite, r.rauh),
            (0.25, 0.12, 0.16, 0.82)
        );
        // Erdachte Altdatei ohne das Feld: serde-Default haelt den
        // kuratierten Stand — Terrain-Dateien von vor Kiste 7 laden
        // unverdrossen und splattieren sofort.
        let mut wert = serde_json::to_value(TerrainDoc::default()).unwrap();
        wert.as_object_mut().unwrap().remove("splat");
        let alt: TerrainDoc = serde_json::from_value(wert).expect("Altdatei ladbar");
        assert_eq!(alt.splat, SplatRegel::default());
    }

    #[test]
    fn splat_tuer_liest_setzt_undo_und_wehrt_unwerte() {
        let ctx = ctx();
        let vor = ctx.call("terrain.splat", json!({})).unwrap();
        assert_eq!(vor["an"], json!(true));
        assert_eq!(vor["teilung"], json!(0.25));
        // Setzen liefert die volle, zusammengefuehrte Regel …
        let out = ctx
            .call("terrain.splat", json!({ "teilung": 0.5, "rauh": 0.4 }))
            .unwrap();
        let nahe = |v: &serde_json::Value, k: &str, z: f64| {
            (v[k].as_f64().unwrap_or(f64::NAN) - z).abs() < 1e-6
        };
        assert!(nahe(&out, "teilung", 0.5), "{out}");
        assert!(nahe(&out, "rauh", 0.4), "{out}");
        assert!(nahe(&out, "kante", 0.12), "{out}");
        // … und beide Wege — Tuer und Dokument — zeigen dasselbe (Paritaet).
        {
            let d = ctx.terrain.lock().unwrap();
            assert_eq!(d.splat.teilung, 0.5);
        }
        ctx.call("editor.undo", json!({})).unwrap();
        let nach = ctx.call("terrain.splat", json!({})).unwrap();
        assert!(nahe(&nach, "teilung", 0.25), "{nach}");
        assert!(nahe(&nach, "rauh", 0.82), "{nach}");
        // Aus und An sind undo-sicher und wandern in den Stempel.
        let stempel_vor = dokumente_stempel(&ctx.terrain.lock().unwrap());
        ctx.call("terrain.splat", json!({ "an": false })).unwrap();
        let stempel_aus = dokumente_stempel(&ctx.terrain.lock().unwrap());
        assert_ne!(stempel_vor, stempel_aus, "Regelwandel muss stempeln");
        ctx.call("terrain.splat", json!({ "an": true })).unwrap();
        assert_eq!(dokumente_stempel(&ctx.terrain.lock().unwrap()), stempel_vor);
        // Unwerte werden ehrlich abgewiesen, ohne jeden Historien-Fuss.
        let vor_eintrag = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        for arg in [
            json!({ "teilung": 0.0 }),
            json!({ "teilung": -1.0 }),
            json!({ "kante": -0.1 }),
            json!({ "breite": -0.5 }),
            json!({ "rauh": 2.0 }),
        ] {
            assert!(
                ctx.call("terrain.splat", arg.clone()).is_err(),
                "unwert {arg} muss fehlschlagen"
            );
        }
        let nach_eintrag = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        assert_eq!(
            vor_eintrag, nach_eintrag,
            "abgewiesene Edits schreiben nicht"
        );
    }

    #[test]
    fn boden_graph_kompiliert_und_tastet_gruen_ueber_fels() {
        use crate::material::{Kachelvorlage, Taster, Wert};
        let kachel = |c: [u8; 3]| Kachelvorlage {
            breite: 4,
            hoehe: 4,
            rgba: [[c[0], c[1], c[2], 255u8]; 16].concat(),
        };
        let tast = |neigung: f32| Taster {
            welt: [1.3, 0.0, 2.7],
            neigung: Some(neigung),
            kacheln: vec![kachel([255, 0, 0]), kachel([0, 255, 0])],
            ..Default::default()
        };
        let doc = boden_graph(&SplatRegel::default());
        let text = doc.wgsl().expect("kuratiertes Blatt kompiliert");
        assert!(
            text.contains("neigung"),
            "Kompilat zapft die Oberflaechenneigung"
        );
        assert!(
            text.contains("textureGather") || text.contains("textureSample"),
            "Schicht-Knoten muss das Splat-Array antasten: {text}"
        );
        // Flaeche (neigung 0) tappt Schicht 0 — die Gras- (hier rote)
        // Karte; die Wand (neigung 1) die Fels-Karte. Dasselbe Band
        // (kante 0,12, breite 0,16) entscheidet wie die GPU.
        let Wert::Farbe(flach) = doc.werten_getastet(4, &tast(0.0)).expect("flach") else {
            unreachable!("schicht liefert farbe")
        };
        let Wert::Farbe(wand) = doc.werten_getastet(4, &tast(1.0)).expect("wand") else {
            unreachable!("schicht liefert farbe")
        };
        assert!(
            flach[0] > 0.99 && flach[1] < 0.01,
            "flach → gras: {flach:?}"
        );
        assert!(wand[1] > 0.99 && wand[0] < 0.01, "wand → fels: {wand:?}");
        // Ohne Neigungs-Vorlage verweigert der Graph ehrlich — wie
        // hoehe/steigung ohne Reliefblatt.
        let ohne = Taster {
            neigung: None,
            ..tast(0.0)
        };
        assert!(
            doc.werten_getastet(4, &ohne).is_err(),
            "Neigung ohne Vorlage → Err"
        );
    }
}
