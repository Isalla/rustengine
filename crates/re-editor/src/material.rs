//! Material-Editor (M11 Breite, Box W): Knotengraph als Dokument, der
//! zu einem WGSL-Variant-Programm kompiliert — mit CPU-Referenz-Kern
//! ueber die Naht (ADR-0007).
//!
//! Doppelte Adressierbarkeit: Was das Material-Panel knopft, ist als
//! `material.*`-Werkzeug adressierbar — Panel, Konsole und Agentin
//! nutzen denselben Weg durch die Registry. Strukturelle Editen
//! (Knoten anlegen/entfernen/setzen, Verketten, Ausgaenge, Demo,
//! Laden) laufen durch den Historien-Stapel und sind undo-sicher;
//! Prüfen, Auswerten und Kompilieren sind Anfragen und schreiben
//! bewusst keinen Historien-Eintrag.
//!
//! Paritaets-Doktrin: Der Interpreter (`MaterialDoc::werten`) und der
//! Codegenerator (`MaterialDoc::wgsl`) rechnen formelgleich — der Kern
//! benutzt fuer Mischung `a + (b - a) * alpha`, der Generator schreibt
//! genau diese Formel (kein WGSL-`mix`, dessen Spezifikation
//! `a*(1-t)+b*t` lautet und in Fliehkommazeigerotherm anders runden
//! koennte). Clamp gilt erst an den Ausgaengen, beide Zweige gleich.
//! Gleicher Graph, gleiches WGSL, gleiche Werte — in Test, CI und
//! Release auf jeder Plattform.
//!
//! Viewport-Bindung (Box AD) und Textur-/Kanal-Knoten (Box AE) sind
//! geliefert: Das Fenster spiegelt das Kompilat als Pipeline-Variante,
//! der Textur-Knoten ertastet die gebundene Albedo-Textur. Der CPU-Kern
//! tut das mit dem Referenz-Taster [`linear_tasten`] — lineares Filtern
//! auf Mip 0 nach der Kachel-Regel des GPU-Samplers `samp_kachel`
//! (Repeat: uv wickelt sich ein, sRGB->linear wie das
//! Rgba8UnormSrgb-Format der GPU-Textur): ein Referenzwert, kein
//! Bit-Versprechen ueber Treiber hinweg — Mip-Mischung und
//! Anisotropie bleiben Hardware. Ohne Abtastvorlage verweigert der
//! Kern die Textur-Auswertung ehrlich; Typpruefung und Kompilat
//! brauchen keine.
//!
//! Splat-Schichtung (M16 Kiste 6): `kachelung` zerlegt die Welt-xz-Lage
//! in meterfeste Kacheln (Terrain-Meshes haben keine Mesh-uv), `schicht`
//! mischt zwei Karten des am Viewport gebundenen Splat-Arrays nach einer
//! Maske — auf der GPU zwei Zapfen in `splats` durch `samp_kachel`, auf
//! der CPU `linear_tasten` auf den `kacheln`-Vorlagen des Tasters
//! (dieselbe Wickel- und Filterregel; Index ueber dem Set: die GPU
//! klemmt auf die letzte Schicht, die CPU verweigert ohne Vorlage
//! ehrlich). Ohne gebundenes Set haelt eine weisse 1×1-Schicht die
//! Bindung — die Basis-Pipeline ruehrt sie nie an.
//!
//! Sperr-Disziplin wie in [`crate::terrain`]: Dokument-Sperre immer
//! frei, ehe Stapel-Sperre genommen wird — die Reihenfolge bildet
//! keinen Zyklus.

use std::collections::BTreeMap;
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

// ── Kern: Werte, Quellen, Knoten (CPU-Referenz) ─────────────────────────

/// Ein Zwischenwert des Graphen: Farbe oder Zahl.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Wert {
    Farbe([f32; 4]),
    Zahl(f32),
}

impl Wert {
    /// Typname fuer Fehlermeldungen und Schema-Pruefung.
    fn typ(&self) -> &'static str {
        match self {
            Wert::Farbe(_) => "Farbe",
            Wert::Zahl(_) => "Zahl",
        }
    }
}

/// Eingang eines Knotens: feste Konstante oder Verkettung zu einem
/// anderen Knoten.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "typ", rename_all = "snake_case")]
pub enum Quelle {
    Direkt { wert: Wert },
    Verkettet { knoten: u32 },
}

/// Ein Knoten des Materialgraphen. Konstanten tragen ihren Wert,
/// Rechen-Knoten ihre Eingangsquellen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "art", rename_all = "snake_case")]
pub enum Knoten {
    Farbe {
        farbe: [f32; 4],
    },
    Zahl {
        wert: f32,
    },
    /// Textur-Tastwert (Box AE): tappt die gebundene Albedo-Textur am
    /// Oberflaechen-uv — auf der GPU hardware-linear, auf der CPU mit
    /// [`linear_tasten`] als Referenz (braucht eine Abtastvorlage).
    Textur {
        textur: String,
    },
    /// Zahl-Kanal einer Farbe (Box AE): statische Komponente 0..3 —
    /// der Generator schreibt fest `.x|.y|.z|.w`, formelgleich per
    /// Konstruktion.
    Kanal {
        a: Quelle,
        k: u32,
    },
    MalFarbe {
        a: Quelle,
        b: Quelle,
    },
    MalZahl {
        a: Quelle,
        b: Quelle,
    },
    Mischung {
        a: Quelle,
        b: Quelle,
        alpha: Quelle,
    },
    /// Kachelung im Weltraum (M16 Kiste 6): zerlegt die Welt-xz-Lage
    /// durch die Teilung — meterfeste Fliesen statt Mesh-uv, damit
    /// Terrain ohne eigene uv kacheln kann. Liefert Farbe
    /// `(welt.x / t, welt.z / t, 0, 1)`.
    Kachelung {
        teilung: Quelle,
    },
    /// Splat-Schichtung (M16 Kiste 6): mischt zwei Karten des am
    /// Viewport gebundenen Splat-Arrays nach einer Maske — GPU: zwei
    /// Zapfen in `splats` durch `samp_kachel`, CPU: die `kacheln`-
    /// Vorlagen des Tasters. Mischformel wie `Mischung` (paritaetsfest).
    Schicht {
        maske: Quelle,
        uv: Quelle,
        karte_a: u32,
        karte_b: u32,
    },
    /// Szenen-Eingang (M16 Kiste 4): position und uv liefern Farbe
    /// (vektoriell, kanalierbar), hoehe und steigung Zahlen. Auf der
    /// GPU liegen sie als Graph-Parameter an; die CPU tappt — wie beim
    /// Textur-Knoten — dieselben Quellen in der Abtastvorlage und
    /// verweigert ohne sie ehrlich.
    Eingang {
        quelle: Szeneingang,
    },
    /// Weicher Band-/Schwellen-Knoten (M16 Kiste 4): die Zahl steigt
    /// um `kante` herum über `breite` von 0 auf 1 (glätt t·t·(3−2t));
    /// `breite` 0 ist der harte Sprung. Reine f32-Kette — formelgleich
    /// in beiden Zweigen.
    Band {
        wert: Quelle,
        kante: f32,
        breite: f32,
    },
}

/// Die sieben Szenen-Eingänge (M16 Kiste 4, Neigung in Kiste 7,
/// Feuchte und Schaum in M17-B3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Szeneingang {
    /// Weltposition des Punktes (x, y, z, 1).
    Position,
    /// Relief-Höhe unter dem Punkt (Blatt-Wahrheit, beide Welten gleich).
    Hoehe,
    /// Hangneigung des Reliefblatts an der Stelle (Meter pro Meter).
    Steigung,
    /// Oberflächen-uv (u, v, 0, 1).
    Uv,
    /// Neigung der gezeichneten Flaeche selbst (M16 Kiste 7):
    /// `1 − |n · oben|` aus der Oberflaechennormale — flach 0,
    /// Wand 1. Anders als `steigung` zapft sie nicht das Reliefblatt,
    /// sondern die wirkliche Haut des Batches.
    Neigung,
    /// Feuchte-Matte (M17-B3): Wert der gebundenen Feuchte-Schicht an
    /// der Weltlage des Punktes — „Nasser Fels" legt damit eine
    /// Wasser-Ebene ueber die Basis. Die CPU zapft das `Wertblatt` in
    /// der Abtastvorlage und verweigert ohne es ehrlich; die GPU tappt
    /// dasselbe Raster bitgleich.
    Feuchte,
    /// Schaum-Feld (M17-B3): `duenst`-Schaum der Flachwasserkarte als
    /// Wertblatt an der Weltlage — Brandung auf dem Bildschirm.
    Schaum,
}

impl Szeneingang {
    /// Name fuer Fehlermeldungen und die Art-Liste der Werkzeug-Tuer.
    fn as_str(self) -> &'static str {
        match self {
            Self::Position => "position",
            Self::Hoehe => "hoehe",
            Self::Steigung => "steigung",
            Self::Uv => "uv",
            Self::Neigung => "neigung",
            Self::Feuchte => "feuchte",
            Self::Schaum => "schaum",
        }
    }
}

impl Knoten {
    /// Die Eingangsliste mit festen Namen und erwarteten Typen.
    fn eingange(&self) -> Vec<(&'static str, &'static str, &Quelle)> {
        match self {
            Knoten::Farbe { .. }
            | Knoten::Zahl { .. }
            | Knoten::Textur { .. }
            | Knoten::Eingang { .. } => Vec::new(),
            Knoten::Band { wert, .. } => vec![("wert", "Zahl", wert)],
            Knoten::Kanal { a, .. } => vec![("a", "Farbe", a)],
            Knoten::MalFarbe { a, b } => {
                vec![("a", "Farbe", a), ("b", "Farbe", b)]
            }
            Knoten::MalZahl { a, b } => vec![("a", "Zahl", a), ("b", "Zahl", b)],
            Knoten::Mischung { a, b, alpha } => {
                vec![
                    ("a", "Farbe", a),
                    ("b", "Farbe", b),
                    ("alpha", "Zahl", alpha),
                ]
            }
            Knoten::Kachelung { teilung } => vec![("teilung", "Zahl", teilung)],
            Knoten::Schicht { maske, uv, .. } => {
                vec![("maske", "Zahl", maske), ("uv", "Farbe", uv)]
            }
        }
    }

    /// Kurzname der Art fuer Abfragen und Panel.
    fn art(&self) -> &'static str {
        match self {
            Knoten::Farbe { .. } => "farbe",
            Knoten::Zahl { .. } => "zahl",
            Knoten::Textur { .. } => "textur",
            Knoten::Kanal { .. } => "kanal",
            Knoten::MalFarbe { .. } => "mal_farbe",
            Knoten::MalZahl { .. } => "mal_zahl",
            Knoten::Mischung { .. } => "mischung",
            Knoten::Kachelung { .. } => "kachelung",
            Knoten::Schicht { .. } => "schicht",
            Knoten::Eingang { quelle } => quelle.as_str(),
            Knoten::Band { .. } => "band",
        }
    }

    /// Eingangsname in eine Quellenreferenz uebersetzen (oder Fehler).
    fn eingang_mut(&mut self, name: &str) -> Option<&mut Quelle> {
        match self {
            Knoten::Farbe { .. }
            | Knoten::Zahl { .. }
            | Knoten::Textur { .. }
            | Knoten::Eingang { .. } => None,
            Knoten::Band { wert, .. } => match name {
                "wert" => Some(wert),
                _ => None,
            },
            Knoten::Kanal { a, .. } => match name {
                "a" => Some(a),
                _ => None,
            },
            Knoten::MalFarbe { a, b } | Knoten::MalZahl { a, b } => match name {
                "a" => Some(a),
                "b" => Some(b),
                _ => None,
            },
            Knoten::Mischung { a, b, alpha } => match name {
                "a" => Some(a),
                "b" => Some(b),
                "alpha" => Some(alpha),
                _ => None,
            },
            Knoten::Kachelung { teilung } => match name {
                "teilung" => Some(teilung),
                _ => None,
            },
            Knoten::Schicht { maske, uv, .. } => match name {
                "maske" => Some(maske),
                "uv" => Some(uv),
                _ => None,
            },
        }
    }
}

/// Ein Knoten mit seiner festen ID.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnotenEintrag {
    pub knoten: u32,
    pub graph: Knoten,
}

/// Die vier Kanalausgaenge eines Materials; unverkettet liefert der
/// Kanal seine Default-Werte (und im WGSL sein Default-Literal).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ausgaenge {
    pub basis: Option<u32>,
    pub metallisch: Option<u32>,
    pub rauh: Option<u32>,
    pub emissiv: Option<u32>,
}

/// Das ausgewertete Material: geclampte Kanalwerte.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Ausgabe {
    pub basis: [f32; 4],
    pub metallisch: f32,
    pub rauh: f32,
    pub emissiv: [f32; 4],
}

/// Abtastvorlage fuer Textur- und Szenen-Eingangs-Knoten: eine
/// Bildflaeche als RGBA8 mit Pfad (muss zum Knoten-Pfad passen) und
/// Oberflaechen-uv. Die Szenen-Eingaenge (M16 Kiste 4) lesen zusätzlich
/// die Weltlage des Punktes und — fuer hoehe/steigung — das Reliefblatt.
#[derive(Default)]
pub struct Taster {
    pub pfad: String,
    pub rgba: Vec<u8>,
    pub breite: u32,
    pub hoehe: u32,
    pub uv: [f32; 2],
    /// Weltkoordinaten des abgetasteten Punktes (x, y, z).
    pub welt: [f32; 3],
    /// Reliefblatt (M16 Kiste 4): `None` ohne Gelaende — dann
    /// verweigern die hoehenzapfenden Eingange ehrlich.
    pub blatt: Option<Reliefblatt>,
    /// Splat-Karten (M16 Kiste 6): die Schichten des gebundenen Arrays
    /// in Index-Reihenfolge — `schicht` zapft karte_a und karte_b hier.
    /// Leer ohne Set: dann verweigert der Schicht-Knoten ehrlich.
    pub kacheln: Vec<Kachelvorlage>,
    /// Neigung der gezeichneten Flaeche an diesem Punkt (M16 Kiste 7):
    /// `1 − |n · oben|`, wie die GPU sie aus der Oberflaechennormale
    /// liest. `None` ohne Vorlage — dann verweigert der
    /// Neigungs-Eingang ehrlich wie hoehe/steigung ohne Blatt.
    pub neigung: Option<f32>,
    /// Feuchte-Blatt (M17-B3): der `feuchte`-Eingang zapft diese
    /// Float-Matte — die GPU tappt dasselbe Raster via `bind_feuchte`.
    /// `None` ohne Matte: ehrliche Verweigerung wie beim Reliefblatt.
    pub feuchte: Option<Wertblatt>,
    /// Schaum-Blatt (M17-B3): der `schaum`-Eingang zapft das
    /// Flachwasser-Schaumfeld; `None` ohne Matte verweigert ehrlich.
    pub schaum: Option<Wertblatt>,
}

/// Eine Splat-Karte als Abtastvorlage (M16 Kiste 6): RGBA8 mit
/// Kantenlaengen. Der Array-Index des Knotens ist der Index in
/// `Taster::kacheln` — dieselbe Reihenfolge, die `bind_splats` legt.
#[derive(Default)]
pub struct Kachelvorlage {
    pub rgba: Vec<u8>,
    pub breite: u32,
    pub hoehe: u32,
}

/// Das Reliefblatt (M16 Kiste 4): das hohere Raster, das der
/// Gelaendebaech zugrunde liegt — Texel (Spalte = +x, Zeile = +z),
/// Weltlage des Texels (0, 0) in `origin`, Meter pro Texel in `step`.
/// Es ist dieselbe Textur, die `fs_graph` per `textureLoad` tappt;
/// CPU und GPU teilen die eine Wahrheit bitgenau, weil beide dieselbe
/// Ganzzahl-Regel anwenden: naechster Texel mit Randklemme, kein Filter.
#[derive(Clone, Debug, PartialEq)]
pub struct Reliefblatt {
    pub origin: [f32; 2],
    pub step: f32,
    pub seite: u32,
    pub werte: Vec<f32>,
}

impl Reliefblatt {
    /// Texel-Achse: naechster Ganzzahl-Index, gequetscht auf 0..seite-1.
    /// Wortgleich die Kette aus `shader.wgsl` (`relief_achse`).
    fn achse(&self, w: f32, ursprung: f32) -> u32 {
        let t = ((w - ursprung) / self.step + 0.5).floor();
        (t.clamp(0.0, self.seite as f32 - 1.0)) as u32
    }

    fn texel(&self, ix: u32, iz: u32) -> f32 {
        self.werte[(iz * self.seite + ix) as usize]
    }

    /// Relief-Hoehe an einer Weltlage (x, z) — naechster Texel.
    pub fn hoehe(&self, xz: [f32; 2]) -> f32 {
        let ix = self.achse(xz[0], self.origin[0]);
        let iz = self.achse(xz[1], self.origin[1]);
        self.texel(ix, iz)
    }

    /// Hangmasse (Meter pro Meter): mittlere Differenz in x und z.
    /// Dieselbe expandierte f32-Kette wie `relief_steigung` im Shader.
    pub fn steigung(&self, xz: [f32; 2]) -> f32 {
        let rand = self.seite - 1;
        let ix = self.achse(xz[0], self.origin[0]);
        let iz = self.achse(xz[1], self.origin[1]);
        let dx = self.texel((ix + 1).min(rand), iz) - self.texel(ix.saturating_sub(1), iz);
        let dz = self.texel(ix, (iz + 1).min(rand)) - self.texel(ix, iz.saturating_sub(1));
        (dx * dx + dz * dz).sqrt() / (2.0 * self.step)
    }
}

/// Das Wertblatt (M17-B3): eine einstellige Float-Schicht ueber einem
/// Texelraster in Weltmetern — wie das Reliefblatt, ohne Gelaende-
/// semantik; `feuchte` und `schaum` zapfen es. Die Tastregel ist die
/// Relief-Regel: naechster Texel mit Randklemme, kein Filter — CPU und
/// GPU (WGSL `wert_achse`/`blatt_wert`) lesen bitgleiche Mattenwerte.
#[derive(Clone, Debug, PartialEq)]
pub struct Wertblatt {
    pub origin: [f32; 2],
    pub step: f32,
    pub seite: u32,
    pub werte: Vec<f32>,
}

impl Wertblatt {
    /// Texel-Achse: naechster Ganzzahl-Index, gequetscht auf 0..seite-1.
    /// Wortgleich `Reliefblatt::achse` und der Kette aus `shader.wgsl`
    /// (`wert_achse`).
    fn achse(&self, w: f32, ursprung: f32) -> u32 {
        let t = ((w - ursprung) / self.step + 0.5).floor();
        (t.clamp(0.0, self.seite as f32 - 1.0)) as u32
    }

    /// Der Mattenwert an einer Weltlage (x, z) — naechster Texel.
    pub fn wert(&self, xz: [f32; 2]) -> f32 {
        let ix = self.achse(xz[0], self.origin[0]);
        let iz = self.achse(xz[1], self.origin[1]);
        self.werte[(iz * self.seite + ix) as usize]
    }
}

/// Band-Rechnung (M16 Kiste 4): die Zahl steigt um `kante` herum ueber
/// `breite` von 0 auf 1 (Softstep t·t·(3−2t)); `breite` 0 ist der harte
/// Sprung bei `kante`. Formelgleich mit dem Generator-Arm — keine
/// Builtin-Kurve, reine expandierte f32-Kette.
pub fn band_rechnen(x: f32, kante: f32, breite: f32) -> f32 {
    if breite <= 0.0 {
        return if x >= kante { 1.0 } else { 0.0 };
    }
    let unter = kante - breite * 0.5;
    let t = ((x - unter) / breite).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// sRGB-Einzelwert -> linear, exakt die Kurve, die die GPU bei
/// `Rgba8UnormSrgb` beim Sampeln anwendet.
fn srgb_nach_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// CPU-Referenz-Taster (Box AE, Kachel-Regel seit M16 Kiste 5): tastet
/// eine RGBA8-Flaeche linear auf Mip 0 — Texel-Mitten bei (i+0.5)/Kante,
/// bilineare Gewichte, uv wickelt sich kachelweise ein (Repeat wie der
/// GPU-Sampler `samp_kachel` — ueber die Naht greift der Nachbar auf der
/// Gegenseite), RGB linearisiert (Alpha bleibt roh). Das spiegelt die
/// Adressier-Regel des Kachel-Samplers; Mip-Mischung und Anisotropie
/// bleiben Hardware und gehoren nicht zur Referenz. Ehrlich als
/// Referenz deklariert: Hardware-Filter darf ueber Treiber hinweg
/// anders runden — verlangt wird keine Bitgleichheit, sondern dieselbe
/// Rechenregel.
pub fn linear_tasten(rgba: &[u8], breite: u32, hoehe: u32, u: f32, v: f32) -> [f32; 4] {
    let (b, h) = (breite.max(1) as f32, hoehe.max(1) as f32);
    let x = u * b - 0.5;
    let y = v * h - 0.5;
    let (x0, y0) = (x.floor() as i64, y.floor() as i64);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let (bw, hw) = (breite.max(1) as i64, hoehe.max(1) as i64);
    let texel = |ix: i64, iy: i64| -> [f32; 4] {
        // Einwickeln statt Klemmen: Repeat-Adressierung, Naht an Naht.
        let cx = ix.rem_euclid(bw) as usize;
        let cy = iy.rem_euclid(hw) as usize;
        let i = (cy * breite as usize + cx) * 4;
        let roh = |k: usize| rgba.get(i + k).copied().unwrap_or(255) as f32 / 255.0;
        [
            srgb_nach_linear(roh(0)),
            srgb_nach_linear(roh(1)),
            srgb_nach_linear(roh(2)),
            roh(3),
        ]
    };
    let misch = |a: [f32; 4], c: [f32; 4], g: f32| {
        [
            a[0] + (c[0] - a[0]) * g,
            a[1] + (c[1] - a[1]) * g,
            a[2] + (c[2] - a[2]) * g,
            a[3] + (c[3] - a[3]) * g,
        ]
    };
    let oben = misch(texel(x0, y0), texel(x0 + 1, y0), fx);
    let unten = misch(texel(x0, y0 + 1), texel(x0 + 1, y0 + 1), fx);
    misch(oben, unten, fy)
}

/// Erste Textur-Pfadangabe im Graph (Box AE): der Fenster-Spiegel
/// meldet sie im Bindungs-Log — die GPU tappt ohnehin die gebundene
/// Batch-Albedo, die CPU-Referenz vergleicht ihren Pfad gegen die
/// Abtastvorlage.
fn erste_textur(knoten: &[KnotenEintrag]) -> Option<String> {
    knoten.iter().find_map(|e| match &e.graph {
        Knoten::Textur { textur } => Some(textur.clone()),
        _ => None,
    })
}

/// Obergrenze fuer Knoten — haelt Graphen (und Rekursion) klein.
pub const KNOTEN_MAX: usize = 256;

/// Die Kanalnamen in fester Reihenfolge (Prüfung, Kompilat, Ausgabe).
const KANAELE: [(&str, &str); 4] = [
    ("basis", "Farbe"),
    ("metallisch", "Zahl"),
    ("rauh", "Zahl"),
    ("emissiv", "Farbe"),
];

/// Der Materialgraph als Dokument: Knotenliste, ID-Vergabe und die
/// verknuepften Ausgaenge. Rein datenhaltig, klonbar fuer Undo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialDoc {
    pub knoten: Vec<KnotenEintrag>,
    pub naechste_id: u32,
    pub ausgaenge: Ausgaenge,
}

impl Default for MaterialDoc {
    fn default() -> Self {
        Self {
            knoten: Vec::new(),
            naechste_id: 1,
            ausgaenge: Ausgaenge::default(),
        }
    }
}

/// Beispielgraph: eine angehellte Grundfarbe, glatt — der Demo-Knopf
/// und die Referenz der Kompilat-Goldprobe.
pub fn demo_doc() -> MaterialDoc {
    let weiss = Wert::Farbe([1.0, 1.0, 1.0, 1.0]);
    MaterialDoc {
        knoten: vec![
            KnotenEintrag {
                knoten: 1,
                graph: Knoten::Farbe {
                    farbe: [0.85, 0.12, 0.08, 1.0],
                },
            },
            KnotenEintrag {
                knoten: 2,
                graph: Knoten::Zahl { wert: 0.35 },
            },
            KnotenEintrag {
                knoten: 3,
                graph: Knoten::Mischung {
                    a: Quelle::Verkettet { knoten: 1 },
                    b: Quelle::Direkt { wert: weiss },
                    alpha: Quelle::Verkettet { knoten: 2 },
                },
            },
            KnotenEintrag {
                knoten: 4,
                graph: Knoten::MalZahl {
                    a: Quelle::Verkettet { knoten: 2 },
                    b: Quelle::Verkettet { knoten: 2 },
                },
            },
        ],
        naechste_id: 5,
        ausgaenge: Ausgaenge {
            basis: Some(3),
            metallisch: None,
            rauh: Some(4),
            emissiv: None,
        },
    }
}

fn typname(w: &Wert) -> &'static str {
    w.typ()
}

impl MaterialDoc {
    fn find(&self, id: u32) -> Option<&Knoten> {
        self.knoten
            .iter()
            .find(|e| e.knoten == id)
            .map(|e| &e.graph)
    }

    /// Den Wert eines Knoten auswerten (CPU-Referenz). Zyklus- und
    /// Typfehler kommen als ehrliche Meldung zurueck.
    /// Erste Textur-Pfadangabe im Graph (Box AE) — gemerkt fuer
    /// Referenzabtastung und Doku; die GPU tappt die Batch-Albedo.
    pub fn erste_textur(&self) -> Option<String> {
        erste_textur(&self.knoten)
    }

    pub fn werten(&self, id: u32) -> Result<Wert, String> {
        let mut pfad = Vec::new();
        self.werten_mit(id, &mut pfad, None)
    }

    /// Mit Abtastvorlage werten (Box AE): Textur-Knoten finden darin
    /// ihre Referenz-Tastwerte; ohne passende Vorlage verweigern sie
    /// ehrlich.
    pub fn werten_getastet(&self, id: u32, tast: &Taster) -> Result<Wert, String> {
        let mut pfad = Vec::new();
        self.werten_mit(id, &mut pfad, Some(tast))
    }

    fn werten_mit(
        &self,
        id: u32,
        pfad: &mut Vec<u32>,
        tast: Option<&Taster>,
    ) -> Result<Wert, String> {
        if pfad.contains(&id) {
            return Err(format!("Zyklus ueber Knoten {id}"));
        }
        let knoten = self
            .find(id)
            .ok_or_else(|| format!("Knoten {id} fehlt im Graph"))?;
        pfad.push(id);
        let wert = match knoten {
            Knoten::Farbe { farbe } => Wert::Farbe(*farbe),
            Knoten::Zahl { wert } => Wert::Zahl(*wert),
            Knoten::Textur { textur } => {
                let Some(t) = tast else {
                    return Err(format!(
                        "Knoten {id}: Textur '{textur}' ist ohne Abtastvorlage nicht auswertbar"
                    ));
                };
                if t.pfad != *textur {
                    return Err(format!(
                        "Knoten {id}: Abtastvorlage '{}' passt nicht zur Textur '{textur}'",
                        t.pfad
                    ));
                }
                let erwartet = t.breite as usize * t.hoehe as usize * 4;
                if t.rgba.len() < erwartet {
                    return Err(format!(
                        "Abtastvorlage '{}' hat {} Byte, erwartet {erwartet}",
                        t.pfad,
                        t.rgba.len()
                    ));
                }
                Wert::Farbe(linear_tasten(&t.rgba, t.breite, t.hoehe, t.uv[0], t.uv[1]))
            }
            Knoten::Kanal { a, k } => {
                if *k > 3 {
                    return Err(format!("Knoten {id}: Kanal-Index {k} ist außerhalb 0..3"));
                }
                let Wert::Farbe(f) = self.quellenwert(a, "a", id, pfad, tast)? else {
                    unreachable!("quellenwert prueft Typen")
                };
                Wert::Zahl(f[*k as usize])
            }
            Knoten::MalFarbe { a, b } => {
                let x = self.quellenwert(a, "a", id, pfad, tast)?;
                let y = self.quellenwert(b, "b", id, pfad, tast)?;
                let (Wert::Farbe(p), Wert::Farbe(q)) = (x, y) else {
                    unreachable!("quellenwert prueft Typen")
                };
                Wert::Farbe([p[0] * q[0], p[1] * q[1], p[2] * q[2], p[3] * q[3]])
            }
            Knoten::MalZahl { a, b } => {
                let x = self.quellenwert(a, "a", id, pfad, tast)?;
                let y = self.quellenwert(b, "b", id, pfad, tast)?;
                let (Wert::Zahl(p), Wert::Zahl(q)) = (x, y) else {
                    unreachable!("quellenwert prueft Typen")
                };
                Wert::Zahl(p * q)
            }
            Knoten::Mischung { a, b, alpha } => {
                let x = self.quellenwert(a, "a", id, pfad, tast)?;
                let y = self.quellenwert(b, "b", id, pfad, tast)?;
                let t = self.quellenwert(alpha, "alpha", id, pfad, tast)?;
                let (Wert::Farbe(p), Wert::Farbe(q), Wert::Zahl(f)) = (x, y, t) else {
                    unreachable!("quellenwert prueft Typen")
                };
                // Formelgleich mit dem Generator — kein mix().
                Wert::Farbe([
                    p[0] + (q[0] - p[0]) * f,
                    p[1] + (q[1] - p[1]) * f,
                    p[2] + (q[2] - p[2]) * f,
                    p[3] + (q[3] - p[3]) * f,
                ])
            }
            Knoten::Kachelung { teilung } => {
                let Some(t) = tast else {
                    return Err(format!(
                        "Knoten {id}: Kachelung ist ohne Abtastvorlage nicht auswertbar"
                    ));
                };
                let Wert::Zahl(s) = self.quellenwert(teilung, "teilung", id, pfad, tast)? else {
                    unreachable!("quellenwert prueft Typen")
                };
                if !s.is_finite() || s == 0.0 {
                    return Err(format!("Knoten {id}: 'teilung' muss endlich und != 0 sein"));
                }
                Wert::Farbe([t.welt[0] / s, t.welt[2] / s, 0.0, 1.0])
            }
            Knoten::Schicht {
                maske,
                uv,
                karte_a,
                karte_b,
            } => {
                let Some(t) = tast else {
                    return Err(format!(
                        "Knoten {id}: Splat-Karten sind ohne Abtastvorlage nicht auswertbar"
                    ));
                };
                let Wert::Zahl(m) = self.quellenwert(maske, "maske", id, pfad, tast)? else {
                    unreachable!("quellenwert prueft Typen")
                };
                let Wert::Farbe(u) = self.quellenwert(uv, "uv", id, pfad, tast)? else {
                    unreachable!("quellenwert prueft Typen")
                };
                let zapfen = |k: u32| -> Result<[f32; 4], String> {
                    let Some(bild) = t.kacheln.get(k as usize) else {
                        return Err(format!(
                            "Knoten {id}: Schicht {k} hat keine Vorlage \
                             (das Set traegt {} Karten)",
                            t.kacheln.len()
                        ));
                    };
                    let erwartet = bild.breite as usize * bild.hoehe as usize * 4;
                    if bild.rgba.len() < erwartet {
                        return Err(format!(
                            "Splat-Vorlage {k} hat {} Byte, erwartet {erwartet}",
                            bild.rgba.len()
                        ));
                    }
                    Ok(linear_tasten(
                        &bild.rgba,
                        bild.breite,
                        bild.hoehe,
                        u[0],
                        u[1],
                    ))
                };
                let p = zapfen(*karte_a)?;
                let q = zapfen(*karte_b)?;
                // Dieselbe Mischformel wie Mischung und Generator.
                Wert::Farbe([
                    p[0] + (q[0] - p[0]) * m,
                    p[1] + (q[1] - p[1]) * m,
                    p[2] + (q[2] - p[2]) * m,
                    p[3] + (q[3] - p[3]) * m,
                ])
            }
            Knoten::Eingang { quelle } => {
                let Some(t) = tast else {
                    return Err(format!(
                        "Knoten {id}: Szenen-Eingang '{}' ist ohne Abtastvorlage nicht auswertbar",
                        quelle.as_str()
                    ));
                };
                match quelle {
                    Szeneingang::Position => Wert::Farbe([t.welt[0], t.welt[1], t.welt[2], 1.0]),
                    Szeneingang::Uv => Wert::Farbe([t.uv[0], t.uv[1], 0.0, 1.0]),
                    Szeneingang::Hoehe => {
                        let Some(b) = t.blatt.as_ref() else {
                            return Err(format!(
                                "Knoten {id}: hoehenzapfender Eingang braucht ein Reliefblatt"
                            ));
                        };
                        Wert::Zahl(b.hoehe([t.welt[0], t.welt[2]]))
                    }
                    Szeneingang::Steigung => {
                        let Some(b) = t.blatt.as_ref() else {
                            return Err(format!(
                                "Knoten {id}: hoehenzapfender Eingang braucht ein Reliefblatt"
                            ));
                        };
                        Wert::Zahl(b.steigung([t.welt[0], t.welt[2]]))
                    }
                    Szeneingang::Neigung => {
                        let Some(n) = t.neigung else {
                            return Err(format!(
                                "Knoten {id}: Neigungs-Eingang braucht die Neigungs-Vorlage"
                            ));
                        };
                        Wert::Zahl(n)
                    }
                    Szeneingang::Feuchte => {
                        let Some(b) = t.feuchte.as_ref() else {
                            return Err(format!(
                                "Knoten {id}: feuchte-Eingang braucht ein Feuchte-Blatt"
                            ));
                        };
                        Wert::Zahl(b.wert([t.welt[0], t.welt[2]]))
                    }
                    Szeneingang::Schaum => {
                        let Some(b) = t.schaum.as_ref() else {
                            return Err(format!(
                                "Knoten {id}: schaum-Eingang braucht ein Schaum-Blatt"
                            ));
                        };
                        Wert::Zahl(b.wert([t.welt[0], t.welt[2]]))
                    }
                }
            }
            Knoten::Band {
                wert,
                kante,
                breite,
            } => {
                let x = self.quellenwert(wert, "wert", id, pfad, tast)?;
                let Wert::Zahl(x) = x else {
                    unreachable!("quellenwert prueft Typen")
                };
                Wert::Zahl(band_rechnen(x, *kante, *breite))
            }
        };
        pfad.pop();
        Ok(wert)
    }

    fn quellenwert(
        &self,
        quelle: &Quelle,
        eingang: &str,
        id: u32,
        pfad: &mut Vec<u32>,
        tast: Option<&Taster>,
    ) -> Result<Wert, String> {
        match quelle {
            Quelle::Direkt { wert } => Ok(*wert),
            Quelle::Verkettet { knoten: ziel } => {
                let erwartet = match self.find(id) {
                    Some(k) => k
                        .eingange()
                        .into_iter()
                        .find(|(name, _, _)| *name == eingang)
                        .map(|(_, typ, _)| typ)
                        .unwrap_or("?"),
                    None => "?",
                };
                let wert = self.werten_mit(*ziel, pfad, tast)?;
                if wert.typ() != erwartet {
                    return Err(format!(
                        "Knoten {id}: Eingang '{eingang}' braucht {erwartet}, aber \
                         Knoten {ziel} liefert {}",
                        typname(&wert)
                    ));
                }
                Ok(wert)
            }
        }
    }

    /// Alle vier Kanäle auswerten; Clamp gilt erst hier (und nur hier).
    pub fn auswerten(&self) -> Result<Ausgabe, String> {
        let basis = self.kanal("basis")?;
        let metallisch = self.kanal("metallisch")?;
        let rauh = self.kanal("rauh")?;
        let emissiv = self.kanal("emissiv")?;
        let (Wert::Farbe(b), Wert::Zahl(m), Wert::Zahl(r), Wert::Farbe(e)) =
            (basis, metallisch, rauh, emissiv)
        else {
            unreachable!("kanal prueft die Kanaltypen")
        };
        Ok(Ausgabe {
            basis: [
                b[0].clamp(0.0, 1.0),
                b[1].clamp(0.0, 1.0),
                b[2].clamp(0.0, 1.0),
                b[3].clamp(0.0, 1.0),
            ],
            metallisch: m.clamp(0.0, 1.0),
            rauh: r.clamp(0.0, 1.0),
            emissiv: [
                e[0].clamp(0.0, 1.0),
                e[1].clamp(0.0, 1.0),
                e[2].clamp(0.0, 1.0),
                e[3].clamp(0.0, 1.0),
            ],
        })
    }

    fn kanal(&self, kanal: &str) -> Result<Wert, String> {
        let (id, erwartet) = KANAELE
            .iter()
            .find(|(name, _)| *name == kanal)
            .map(|(name, typ)| (self.ausgang_id(name), *typ))
            .ok_or_else(|| format!("unbekannter Kanal '{kanal}'"))?;
        let Some(id) = id else {
            return Ok(default_wert(kanal));
        };
        let wert = self.werten(id)?;
        if wert.typ() != erwartet {
            return Err(format!(
                "Ausgang '{kanal}' braucht {erwartet}, aber Knoten {id} liefert {}",
                typname(&wert)
            ));
        }
        Ok(wert)
    }

    fn ausgang_id(&self, kanal: &str) -> Option<u32> {
        match kanal {
            "basis" => self.ausgaenge.basis,
            "metallisch" => self.ausgaenge.metallisch,
            "rauh" => self.ausgaenge.rauh,
            "emissiv" => self.ausgaenge.emissiv,
            _ => None,
        }
    }

    /// Vollstaendige Fehlerliste: fehlende Verkettungen, Zyklen,
    /// Typfehler — an Knoten und Ausgaengen, in fester Reihenfolge,
    /// ohne Wiederholungen. Leere Liste heißt: der Graph ist gueltig.
    pub fn fehler(&self) -> Vec<String> {
        let mut liste: Vec<String> = Vec::new();
        let merke = |liste: &mut Vec<String>, f: String| {
            if !liste.contains(&f) {
                liste.push(f);
            }
        };
        // Zyklus- und Achsen-Pruefung zuerst — fest, ohne Auswertung.
        for eintrag in &self.knoten {
            let mut pfad = Vec::new();
            if let Some(id) = self.zyklus_ab(eintrag.knoten, &mut pfad) {
                merke(&mut liste, format!("Zyklus ueber Knoten {id}"));
            }
            if let Knoten::Kanal { k, .. } = &eintrag.graph {
                if *k > 3 {
                    merke(
                        &mut liste,
                        format!(
                            "Knoten {}: Kanal-Index {k} ist außerhalb 0..3",
                            eintrag.knoten
                        ),
                    );
                }
            }
        }
        for eintrag in &self.knoten {
            for (name, erwartet, quelle) in eintrag.graph.eingange() {
                if let Quelle::Verkettet { knoten: ziel } = quelle {
                    if self.find(*ziel).is_none() {
                        merke(
                            &mut liste,
                            format!(
                                "Knoten {}: Eingang '{name}' zeigt auf fehlenden Knoten {ziel}",
                                eintrag.knoten
                            ),
                        );
                        continue;
                    }
                    match self.typ_fest(*ziel) {
                        Some(t) if t == erwartet => {}
                        Some(t) => merke(
                            &mut liste,
                            format!(
                                "Knoten {}: Eingang '{name}' braucht {erwartet}, aber Knoten \
                                 {ziel} liefert {t}",
                                eintrag.knoten
                            ),
                        ),
                        None => merke(&mut liste, format!("Zyklus ueber Knoten {ziel}")),
                    }
                }
            }
        }
        for (kanal, erwartet) in KANAELE {
            let Some(id) = self.ausgang_id(kanal) else {
                continue;
            };
            if self.find(id).is_none() {
                merke(
                    &mut liste,
                    format!("Ausgang '{kanal}' zeigt auf fehlenden Knoten {id}"),
                );
                continue;
            }
            match self.typ_fest(id) {
                Some(t) if t == erwartet => {}
                Some(t) => merke(
                    &mut liste,
                    format!("Ausgang '{kanal}' braucht {erwartet}, aber Knoten {id} liefert {t}"),
                ),
                None => merke(&mut liste, format!("Zyklus ueber Knoten {id}")),
            }
        }
        liste
    }

    /// Erste Zyklus-ID im Verkettungsgeruest — fest, ohne Werte.
    fn zyklus_ab(&self, id: u32, pfad: &mut Vec<u32>) -> Option<u32> {
        if pfad.contains(&id) {
            return Some(id);
        }
        let knoten = self.find(id)?;
        pfad.push(id);
        let mut zyklus = None;
        for (_, _, quelle) in knoten.eingange() {
            if let Quelle::Verkettet { knoten: ziel } = quelle {
                if let Some(z) = self.zyklus_ab(*ziel, pfad) {
                    zyklus = Some(z);
                    break;
                }
            }
        }
        pfad.pop();
        zyklus
    }

    /// Statisch festliegender Liefer-Typ — Farbe-Knoten liefern Farbe
    /// (die Textur ertastet Farbe), Zahl-Knoten Zahl (der Kanal zapft
    /// eine Zahl ab). None nur bei fehlendem Knoten.
    fn typ_fest(&self, id: u32) -> Option<&'static str> {
        Some(match self.find(id)? {
            Knoten::Farbe { .. }
            | Knoten::MalFarbe { .. }
            | Knoten::Mischung { .. }
            | Knoten::Textur { .. }
            | Knoten::Kachelung { .. }
            | Knoten::Schicht { .. } => "Farbe",
            Knoten::Eingang { quelle } => match quelle {
                Szeneingang::Position | Szeneingang::Uv => "Farbe",
                Szeneingang::Hoehe
                | Szeneingang::Steigung
                | Szeneingang::Neigung
                | Szeneingang::Feuchte
                | Szeneingang::Schaum => "Zahl",
            },
            Knoten::Zahl { .. } | Knoten::MalZahl { .. } | Knoten::Kanal { .. } => "Zahl",
            Knoten::Band { .. } => "Zahl",
        })
    }

    /// Das Kompilat: ein WGSL-Programm mit dem ausgewaehlten Graphen.
    /// Deterministischer Text — gleicher Graph, Byte fuer Byte gleiches
    /// Kompilat. Ungueltige Graphen kompilieren nicht (ehrlicher
    /// Fehler mit der ersten Beanstandung).
    pub fn wgsl(&self) -> Result<String, String> {
        let fehler = self.fehler();
        if !fehler.is_empty() {
            return Err(format!("Graph ungueltig: {}", fehler[0]));
        }
        let mut generator = Generator {
            doc: self,
            var: BTreeMap::new(),
            zeilen: Vec::new(),
            pfad: Vec::new(),
        };
        let mut rueck = Vec::new();
        for (kanal, _) in KANAELE {
            let code = match self.ausgang_id(kanal) {
                Some(id) => generator.emittiere(id)?,
                None => default_literal(kanal).to_string(),
            };
            let geklemmt = if kanal == "metallisch" || kanal == "rauh" {
                format!("clamp({code}, 0.0, 1.0)")
            } else {
                format!(
                    "clamp({code}, vec4<f32>(0.0, 0.0, 0.0, 0.0), vec4<f32>(1.0, 1.0, 1.0, 1.0))"
                )
            };
            rueck.push(geklemmt);
        }
        let mut text = String::from(WGSL_KOPF);
        for zeile in &generator.zeilen {
            text.push_str("    ");
            text.push_str(zeile);
            text.push('\n');
        }
        text.push_str(&format!(
            "    return MaterialAus({}, {}, {}, {});\n}}\n",
            rueck[0], rueck[1], rueck[2], rueck[3]
        ));
        Ok(text)
    }
}

/// Ausgabe-Clamp eines Einzelwerts auf [0, 1] — Kanal wie Ganzes.
fn klemme(w: Wert) -> Wert {
    match w {
        Wert::Farbe(f) => Wert::Farbe([
            f[0].clamp(0.0, 1.0),
            f[1].clamp(0.0, 1.0),
            f[2].clamp(0.0, 1.0),
            f[3].clamp(0.0, 1.0),
        ]),
        Wert::Zahl(v) => Wert::Zahl(v.clamp(0.0, 1.0)),
    }
}

/// Default-Wert eines unverketteten Kanals (CPU-Sicht).
fn default_wert(kanal: &str) -> Wert {
    match kanal {
        "basis" => Wert::Farbe([1.0, 1.0, 1.0, 1.0]),
        "metallisch" => Wert::Zahl(0.0),
        "rauh" => Wert::Zahl(0.5),
        _ => Wert::Farbe([0.0, 0.0, 0.0, 1.0]),
    }
}

/// Default-Literal desselben Kanals (Generator-Sicht) — paritaetsgleich
/// zu [`default_wert`].
fn default_literal(kanal: &str) -> &'static str {
    match kanal {
        "basis" => "vec4<f32>(1.0, 1.0, 1.0, 1.0)",
        "metallisch" => "0.0",
        "rauh" => "0.5",
        _ => "vec4<f32>(0.0, 0.0, 0.0, 1.0)",
    }
}

const WGSL_KOPF: &str = concat!(
    "struct MaterialAus {\n",
    "    basis: vec4<f32>,\n",
    "    metallisch: f32,\n",
    "    rauh: f32,\n",
    "    emissiv: vec4<f32>,\n",
    "}\n",
    "\n",
    "fn material_graph(uv: vec2<f32>, welt: vec3<f32>, hoehe: f32, steigung: f32, neigung: f32, feuchte: f32, schaum: f32) -> MaterialAus {\n",
);

/// Zahl als WGSL-Literal: Rost-Anzeige ist kurz-repraesentativ und
/// plattformstabil; ganze Zahlen brauchen den Dezimalpunkt.
fn wgsl_zahl(v: f32) -> String {
    let text = format!("{v}");
    if text.contains('.') || text.contains('e') || text.contains('E') {
        text
    } else {
        format!("{text}.0")
    }
}

fn wgsl_vec4(f: &[f32; 4]) -> String {
    format!(
        "vec4<f32>({}, {}, {}, {})",
        wgsl_zahl(f[0]),
        wgsl_zahl(f[1]),
        wgsl_zahl(f[2]),
        wgsl_zahl(f[3])
    )
}

/// Top-down-Generator: jeder Knoten wird genau einmal uebersetzt,
/// Besuchsreihenfolge ist die feste Eingangsreihenfolge der Ausgaenge.
struct Generator<'a> {
    doc: &'a MaterialDoc,
    var: BTreeMap<u32, String>,
    zeilen: Vec<String>,
    pfad: Vec<u32>,
}

impl Generator<'_> {
    fn emittiere(&mut self, id: u32) -> Result<String, String> {
        if let Some(var) = self.var.get(&id) {
            return Ok(var.clone());
        }
        if self.pfad.contains(&id) {
            return Err(format!("Zyklus ueber Knoten {id}"));
        }
        let knoten = self
            .doc
            .find(id)
            .ok_or_else(|| format!("Knoten {id} fehlt im Graph"))?;
        if let Knoten::Kanal { k, .. } = knoten {
            if *k > 3 {
                return Err(format!("Knoten {id}: Kanal-Index {k} ist außerhalb 0..3"));
            }
        }
        self.pfad.push(id);
        let zeile = match knoten {
            Knoten::Farbe { farbe } => {
                format!("let wgsl{id}: vec4<f32> = {};", wgsl_vec4(farbe))
            }
            Knoten::Zahl { wert } => format!("let wgsl{id}: f32 = {};", wgsl_zahl(*wert)),
            Knoten::Textur { .. } => {
                // Dieselbe Bindung, die fs_graph fuer die Batch-Farbe
                // sampelt — Mip 0, linear geklemmt wie der Sampler.
                // (Ein format!-Makro mit .to_string()-Ende haette das
                // {id} wortlich stehen lassen — lavapipe fand es als
                // reserviertes Wort.)
                format!("let wgsl{id}: vec4<f32> = textureSample(albedo, samp_kachel, uv);")
            }
            Knoten::Kanal { a, k } => {
                let av = self.quellcode(a)?;
                let buchstabe = ["x", "y", "z", "w"][*k as usize];
                format!("let wgsl{id}: f32 = {av}.{buchstabe};")
            }
            Knoten::MalFarbe { a, b } => {
                let av = self.quellcode(a)?;
                let bv = self.quellcode(b)?;
                format!("let wgsl{id}: vec4<f32> = {av} * {bv};")
            }
            Knoten::MalZahl { a, b } => {
                let av = self.quellcode(a)?;
                let bv = self.quellcode(b)?;
                format!("let wgsl{id}: f32 = {av} * {bv};")
            }
            Knoten::Mischung { a, b, alpha } => {
                let av = self.quellcode(a)?;
                let bv = self.quellcode(b)?;
                let tv = self.quellcode(alpha)?;
                // Exakt die Interpreter-Formel — paritaetsfest.
                format!("let wgsl{id}: vec4<f32> = {av} + ({bv} - {av}) * {tv};")
            }
            Knoten::Kachelung { teilung } => {
                let tv = self.quellcode(teilung)?;
                // Welt-xz durch Teilung — dieselbe Division wie der
                // Interpreter; die Wiederholung der Kachel uebernimmt
                // samp_kachel (Repeat), abgesichert wie beim Textur-Knoten.
                format!(
                    "let wgsl{id}: vec4<f32> = vec4<f32>(welt.x / ({tv}), welt.z / ({tv}), 0.0, 1.0);"
                )
            }
            Knoten::Schicht {
                maske,
                uv,
                karte_a,
                karte_b,
            } => {
                let mv = self.quellcode(maske)?;
                let uvv = self.quellcode(uv)?;
                // Beide Schichten durch denselben Kachel-Sampler; der
                // Index ist ein Literal, ueber dem Set klemmt die GPU
                // auf die letzte Schicht (die CPU verweigert ohne
                // Vorlage ehrlich — dokumentierte Grenze).
                format!(
                    "let wgsl{id}_ia: i32 = min({karte_a}i, i32(textureNumLayers(splats) - 1u));\n    \
                     let wgsl{id}_ib: i32 = min({karte_b}i, i32(textureNumLayers(splats) - 1u));\n    \
                     let wgsl{id}_ka: vec4<f32> = textureSample(splats, samp_kachel, vec2<f32>({uvv}.x, {uvv}.y), wgsl{id}_ia);\n    \
                     let wgsl{id}_kb: vec4<f32> = textureSample(splats, samp_kachel, vec2<f32>({uvv}.x, {uvv}.y), wgsl{id}_ib);\n    \
                     let wgsl{id}: vec4<f32> = wgsl{id}_ka + (wgsl{id}_kb - wgsl{id}_ka) * {mv};"
                )
            }
            Knoten::Eingang { quelle } => match quelle {
                // Die sieben Szenen-Eingaenge liegen `material_graph` als
                // Parameter an — die GPU zahlt dafuer nichts nach.
                Szeneingang::Position => {
                    format!("let wgsl{id}: vec4<f32> = vec4<f32>(welt, 1.0);")
                }
                Szeneingang::Uv => {
                    format!("let wgsl{id}: vec4<f32> = vec4<f32>(uv.x, uv.y, 0.0, 1.0);")
                }
                Szeneingang::Hoehe => format!("let wgsl{id}: f32 = hoehe;"),
                Szeneingang::Steigung => format!("let wgsl{id}: f32 = steigung;"),
                Szeneingang::Neigung => format!("let wgsl{id}: f32 = neigung;"),
                Szeneingang::Feuchte => format!("let wgsl{id}: f32 = feuchte;"),
                Szeneingang::Schaum => format!("let wgsl{id}: f32 = schaum;"),
            },
            Knoten::Band {
                wert,
                kante,
                breite,
            } => {
                let av = self.quellcode(wert)?;
                if *breite <= 0.0 {
                    // Harter Sprung — bitwise dieselbe Entscheidung wie
                    // `band_rechnen` (Gleichheit schlaegt nach oben).
                    format!(
                        "let wgsl{id}: f32 = select(0.0, 1.0, {av} >= {});",
                        wgsl_zahl(*kante)
                    )
                } else {
                    // Expandierte Softstep-Kette, Operand fuer Operand
                    // wie `band_rechnen`; `unter` ist vorausberechnet,
                    // damit beide Welten denselben gerundeten Wert sehen.
                    let unter = kante - breite * 0.5;
                    format!(
                        "let wgsl{id}_t: f32 = clamp(({av} - {}) / {}, 0.0, 1.0);\n    \
                         let wgsl{id}: f32 = wgsl{id}_t * wgsl{id}_t * (3.0 - 2.0 * wgsl{id}_t);",
                        wgsl_zahl(unter),
                        wgsl_zahl(*breite)
                    )
                }
            }
        };
        self.pfad.pop();
        self.var.insert(id, format!("wgsl{id}"));
        self.zeilen.push(zeile);
        Ok(format!("wgsl{id}"))
    }

    fn quellcode(&mut self, quelle: &Quelle) -> Result<String, String> {
        match quelle {
            Quelle::Direkt {
                wert: Wert::Farbe(f),
            } => Ok(wgsl_vec4(f)),
            Quelle::Direkt {
                wert: Wert::Zahl(v),
            } => Ok(wgsl_zahl(*v)),
            Quelle::Verkettet { knoten } => self.emittiere(*knoten),
        }
    }
}

// ── Shared-Handle und Sperre ─────────────────────────────────────────────

/// Shared-Handle fuer Panel, Werkzeuge und Workspace.
pub type SharedMaterialDoc = Arc<Mutex<MaterialDoc>>;

fn lock_doc(d: &SharedMaterialDoc) -> Result<MutexGuard<'_, MaterialDoc>, String> {
    d.lock()
        .map_err(|_| "Material-Sperre vergiftet".to_string())
}

fn lock_stack(
    k: &SharedCommandStack<EditorState>,
) -> Result<MutexGuard<'_, CommandStack<EditorState>>, String> {
    k.lock()
        .map_err(|_| "Historien-Sperre vergiftet".to_string())
}

// ── Undo-Befehl ──────────────────────────────────────────────────────────

/// Dokument von `vorher` auf `nachher` setzen (und zurueck).
pub struct MaterialEditCommand {
    doc: SharedMaterialDoc,
    vorher: Box<MaterialDoc>,
    nachher: Box<MaterialDoc>,
    beschreibung: String,
}

impl Command<EditorState> for MaterialEditCommand {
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
pub fn material_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-material-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "material.".into(),
        summary: "Material-Editor: Knotengraph mit CPU-Auswertung und \
                  WGSL-Kompilat"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `material.*`-Werkzeuge und das
/// Material-Panel ueber die Naht.
pub struct MaterialPlugin {
    desc: PluginDescriptor,
    doc: SharedMaterialDoc,
    workspace: Arc<Workspace>,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
}

impl MaterialPlugin {
    pub fn new(
        doc: SharedMaterialDoc,
        workspace: Arc<Workspace>,
        state: SharedEditorState,
        stack: SharedCommandStack<EditorState>,
    ) -> Self {
        Self {
            desc: material_descriptor(),
            doc,
            workspace,
            state,
            stack,
        }
    }
}

impl EnginePlugin for MaterialPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_material_tools(
            &mut seam,
            self.doc.clone(),
            self.workspace.clone(),
            self.state.clone(),
            self.stack.clone(),
        );
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "material".into(),
                title: "Material".into(),
                capabilities: vec![
                    "material.get".into(),
                    "material.demo".into(),
                    "material.eval".into(),
                ],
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
    doc: &SharedMaterialDoc,
    state: &SharedEditorState,
    stack: &SharedCommandStack<EditorState>,
    beschreibung: &str,
    was: impl FnOnce(&mut MaterialDoc) -> Result<Value, String>,
) -> Result<Value, String> {
    let vorher = lock_doc(doc)?.clone();
    let mut nachher = vorher.clone();
    let ergebnis = was(&mut nachher)?;
    execute(
        stack,
        state,
        MaterialEditCommand {
            doc: doc.clone(),
            vorher: Box::new(vorher),
            nachher: Box::new(nachher),
            beschreibung: beschreibung.into(),
        },
    )?;
    Ok(ergebnis)
}

/// Eine Konstante aus Werkzeug-Argumenten: {"typ": "farbe"|"zahl",
/// "wert": [r,g,b,a] | zahl}. Endlich und betragmaessig begrenzt.
fn konstante_aus(args: &Value) -> Result<Wert, String> {
    let typ = args.get("typ").and_then(|v| v.as_str()).unwrap_or("");
    let wert = args.get("wert").ok_or("'konstante.wert' fehlt")?;
    match typ {
        "farbe" => {
            let a = wert
                .as_array()
                .filter(|a| a.len() == 4)
                .ok_or("farbe braucht 4 Zahlen [r, g, b, a]")?;
            let mut f = [0.0f32; 4];
            for (slot, teil) in f.iter_mut().zip(a) {
                let v = teil.as_f64().ok_or("farbteil keine Zahl")? as f32;
                if !v.is_finite() || v.abs() > 16.0 {
                    return Err("farbteile müssen in [-16, 16] liegen".into());
                }
                *slot = v;
            }
            Ok(Wert::Farbe(f))
        }
        "zahl" => {
            let v = wert.as_f64().ok_or("zahl keine Zahl")? as f32;
            if !v.is_finite() || v.abs() > 16.0 {
                return Err("zahl muss in [-16, 16] liegen".into());
            }
            Ok(Wert::Zahl(v))
        }
        _ => Err("'konstante.typ' muss \"farbe\" oder \"zahl\" sein".into()),
    }
}

/// Kurzbeschreibung eines Knotens fuer Abfragen und Panel.
fn kurzinfo(k: &Knoten) -> String {
    match k {
        Knoten::Farbe { farbe } => {
            let f = farbe
                .iter()
                .map(|v| format!("{v}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("[{f}]")
        }
        Knoten::Zahl { wert } => format!("{wert}"),
        Knoten::Textur { textur } => format!("textur '{textur}'"),
        Knoten::Eingang { quelle } => format!("szene · {}", quelle.as_str()),
        Knoten::Band {
            wert,
            kante,
            breite,
        } => {
            format!("{} · band {kante}±{breite}", quellekurz(wert))
        }
        Knoten::Kanal { a, k } => format!("{} · achse {k}", quellekurz(a)),
        Knoten::MalFarbe { a, b } | Knoten::MalZahl { a, b } => {
            format!("{} · {}", quellekurz(a), quellekurz(b))
        }
        Knoten::Mischung { a, b, alpha } => {
            format!(
                "{} · {} · α {}",
                quellekurz(a),
                quellekurz(b),
                quellekurz(alpha)
            )
        }
        Knoten::Kachelung { teilung } => {
            format!("kachelung · {}", quellekurz(teilung))
        }
        Knoten::Schicht {
            maske,
            uv,
            karte_a,
            karte_b,
        } => {
            format!(
                "schicht {karte_a}↔{karte_b} · {} · {}",
                quellekurz(maske),
                quellekurz(uv)
            )
        }
    }
}

fn quellekurz(q: &Quelle) -> String {
    match q {
        Quelle::Direkt { .. } => "konstant".into(),
        Quelle::Verkettet { knoten } => format!("#{knoten}"),
    }
}

/// Haengt die Material-Werkzeuge an die Naht.
pub fn register_material_tools(
    seam: &mut Seam,
    doc: SharedMaterialDoc,
    workspace: Arc<Workspace>,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
) {
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple(
                "material.get",
                "Knotenliste (ID, Art, Kurzinfo), Ausgaenge und naechste \
                 Knoten-ID",
            ),
            move |_| {
                let doc = lock_doc(&d)?;
                let knoten: Vec<Value> = doc
                    .knoten
                    .iter()
                    .map(|e| {
                        json!({
                            "knoten": e.knoten,
                            "art": e.graph.art(),
                            "info": kurzinfo(&e.graph),
                        })
                    })
                    .collect();
                Ok(json!({
                    "knoten": knoten,
                    "naechste_id": doc.naechste_id,
                    "ausgaenge": {
                        "basis": doc.ausgaenge.basis,
                        "metallisch": doc.ausgaenge.metallisch,
                        "rauh": doc.ausgaenge.rauh,
                        "emissiv": doc.ausgaenge.emissiv,
                    },
                }))
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple("material.new", "Leeren Graph anlegen (undo-sicher)"),
            move |_| {
                edit(&d, &s, &k, "Materialgraph anlegen", |doc| {
                    *doc = MaterialDoc::default();
                    Ok(json!({ "leer": true }))
                })
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple(
                "material.demo",
                "Beispielgraph einsetzen (Demo-Knopf): angehellte Basis, \
                 zweifach genutzte Glaette",
            ),
            move |_| {
                let neuer = demo_doc();
                let knoten = neuer.knoten.len();
                edit(&d, &s, &k, "Demo-Graph einsetzen", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "knoten": knoten }))
                })
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple(
                "material.validate",
                "Graph pruefen: fehlende Verkettungen, Zyklen, Typfehler",
            ),
            move |_| {
                let liste = lock_doc(&d)?.fehler();
                Ok(json!({ "ok": liste.is_empty(), "fehler": liste }))
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "material.node.add",
                "Knoten anlegen (undo-sicher): 'art' = farbe|zahl|mal_farbe| \
                 mal_zahl|mischung|textur|kanal|eingang|band|kachelung|schicht, \
                 optional 'farbe' [r,g,b,a] bzw. 'wert'; 'textur' will 'textur' \
                 (Pfad), 'kanal' optional 'kanal' 0..3; 'eingang' will 'quelle' \
                 (position|hoehe|steigung|uv|neigung); 'band' optional 'kante' und \
                 'breite' (0 = harter Sprung); 'kachelung' optional 'teilung' \
                 (Meter pro Kachel, != 0); 'schicht' optional 'karte_a' und \
                 'karte_b' (Index ins Splat-Array, 0..15 — maske und uv werden \
                 verlinkt). Rechen-Knoten starten mit sinnvollen Konstanten.",
                json!({ "typ": "object", "felder": {
                    "art": { "typ": "string" },
                    "farbe": { "typ": "array" },
                    "wert": { "typ": "number" },
                    "textur": { "typ": "string" },
                    "kanal": { "typ": "integer" },
                    "quelle": { "typ": "string" },
                    "kante": { "typ": "number" },
                    "breite": { "typ": "number" },
                    "teilung": { "typ": "number" },
                    "karte_a": { "typ": "integer" },
                    "karte_b": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let art = args.get("art").and_then(|v| v.as_str()).unwrap_or("");
                let neu = match art {
                    "farbe" => {
                        let farbe = match args.get("farbe") {
                            Some(g) => {
                                let Wert::Farbe(f) = konstante_aus(&json!({
                                    "typ": "farbe", "wert": g
                                }))?
                                else {
                                    unreachable!()
                                };
                                f
                            }
                            None => [1.0, 1.0, 1.0, 1.0],
                        };
                        Knoten::Farbe { farbe }
                    }
                    "zahl" => {
                        let wert = match args.get("wert") {
                            Some(g) => {
                                let Wert::Zahl(v) = konstante_aus(&json!({
                                    "typ": "zahl", "wert": g
                                }))?
                                else {
                                    unreachable!()
                                };
                                v
                            }
                            None => 0.5,
                        };
                        Knoten::Zahl { wert }
                    }
                    "mal_farbe" => Knoten::MalFarbe {
                        a: Quelle::Direkt {
                            wert: Wert::Farbe([1.0, 1.0, 1.0, 1.0]),
                        },
                        b: Quelle::Direkt {
                            wert: Wert::Farbe([1.0, 1.0, 1.0, 1.0]),
                        },
                    },
                    "mal_zahl" => Knoten::MalZahl {
                        a: Quelle::Direkt {
                            wert: Wert::Zahl(1.0),
                        },
                        b: Quelle::Direkt {
                            wert: Wert::Zahl(1.0),
                        },
                    },
                    "mischung" => Knoten::Mischung {
                        a: Quelle::Direkt {
                            wert: Wert::Farbe([1.0, 1.0, 1.0, 1.0]),
                        },
                        b: Quelle::Direkt {
                            wert: Wert::Farbe([0.0, 0.0, 0.0, 1.0]),
                        },
                        alpha: Quelle::Direkt {
                            wert: Wert::Zahl(0.5),
                        },
                    },
                    "textur" => {
                        let textur = args
                            .get("textur")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .ok_or("'textur'-Knoten braucht 'textur' als Pfadangabe")?;
                        Knoten::Textur {
                            textur: textur.to_string(),
                        }
                    }
                    "kanal" => {
                        let k = args.get("kanal").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                        if k > 3 {
                            return Err("'kanal' muss 0..3 sein".into());
                        }
                        Knoten::Kanal {
                            a: Quelle::Direkt {
                                wert: Wert::Farbe([1.0, 1.0, 1.0, 1.0]),
                            },
                            k,
                        }
                    }
                    "eingang" => {
                        let quelle = match args
                            .get("quelle")
                            .and_then(|v| v.as_str())
                            .unwrap_or("hoehe")
                        {
                            "position" => Szeneingang::Position,
                            "hoehe" => Szeneingang::Hoehe,
                            "steigung" => Szeneingang::Steigung,
                            "uv" => Szeneingang::Uv,
                            "neigung" => Szeneingang::Neigung,
                            "feuchte" => Szeneingang::Feuchte,
                            "schaum" => Szeneingang::Schaum,
                            other => {
                                return Err(format!(
                                    "unbekannter Szenen-Eingang '{other}' \
                                     (position|hoehe|steigung|uv|neigung|feuchte|schaum)"
                                ))
                            }
                        };
                        Knoten::Eingang { quelle }
                    }
                    "band" => {
                        let kante = args
                            .get("kante")
                            .and_then(|v| v.as_f64())
                            .map(|v| v as f32)
                            .unwrap_or(0.5);
                        let breite = args
                            .get("breite")
                            .and_then(|v| v.as_f64())
                            .map(|v| v as f32)
                            .unwrap_or(0.2);
                        if !kante.is_finite() || !breite.is_finite() || breite < 0.0 {
                            return Err(
                                "'band' erwartet endliche 'kante' und 'breite' >= 0".into()
                            );
                        }
                        Knoten::Band {
                            wert: Quelle::Direkt {
                                wert: Wert::Zahl(0.5),
                            },
                            kante,
                            breite,
                        }
                    }
                    "kachelung" => {
                        let teilung = args
                            .get("teilung")
                            .and_then(|v| v.as_f64())
                            .map(|v| v as f32)
                            .unwrap_or(1.0);
                        if !teilung.is_finite() || teilung == 0.0 {
                            return Err(
                                "'kachelung' erwartet endliche, von 0 verschiedene 'teilung'"
                                    .into(),
                            );
                        }
                        Knoten::Kachelung {
                            teilung: Quelle::Direkt {
                                wert: Wert::Zahl(teilung),
                            },
                        }
                    }
                    "schicht" => {
                        let karte_a =
                            args.get("karte_a").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                        let karte_b =
                            args.get("karte_b").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
                        if karte_a > 15 || karte_b > 15 {
                            return Err("'karte_a'/'karte_b' müssen 0..=15 sein".into());
                        }
                        Knoten::Schicht {
                            maske: Quelle::Direkt {
                                wert: Wert::Zahl(0.5),
                            },
                            uv: Quelle::Direkt {
                                wert: Wert::Farbe([0.0, 0.0, 0.0, 1.0]),
                            },
                            karte_a,
                            karte_b,
                        }
                    }
                    other => {
                        return Err(format!(
                        "unbekannte Knotenart '{other}' (farbe|zahl|mal_farbe|mal_zahl|mischung|textur|kanal|eingang|band|kachelung|schicht)"
                    ))
                    }
                };
                let id = lock_doc(&d)?.naechste_id;
                let anzahl = lock_doc(&d)?.knoten.len();
                if anzahl >= KNOTEN_MAX {
                    return Err(format!("Hoechstzahl von {KNOTEN_MAX} Knoten erreicht"));
                }
                edit(&d, &s, &k, "Knoten anlegen", move |doc| {
                    doc.knoten.push(KnotenEintrag {
                        knoten: doc.naechste_id,
                        graph: neu.clone(),
                    });
                    doc.naechste_id += 1;
                    Ok(json!({ "anzahl": doc.knoten.len() }))
                })?;
                Ok(json!({ "knoten_id": id, "art": art }))
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "material.node.remove",
                "Knoten entfernen (undo-sicher). Ein Knoten, den noch Eingangs- \
             verketungen oder Ausgaenge referenzieren, wird ehrlich \
             abgewiesen; erst laesen, dann entfernen.",
                json!({ "typ": "object", "felder": { "knoten": { "typ": "integer" } } }),
            ),
            move |args| {
                let id = args
                    .get("knoten")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'knoten' fehlt")? as u32;
                // Referenzpruefung am aktuellen Stand — vor dem Edit.
                let doc = lock_doc(&d)?;
                let mut referenten: Vec<String> = Vec::new();
                for e in &doc.knoten {
                    for (name, _, quelle) in e.graph.eingange() {
                        if matches!(quelle, Quelle::Verkettet { knoten } if *knoten == id) {
                            referenten.push(format!("Knoten {}·{name}", e.knoten));
                        }
                    }
                }
                for (kanal, _) in KANAELE {
                    if doc.ausgang_id(kanal) == Some(id) {
                        referenten.push(format!("Ausgang '{kanal}'"));
                    }
                }
                if !referenten.is_empty() {
                    return Err(format!(
                        "Knoten {id} wird noch referenziert: {}",
                        referenten.join(", ")
                    ));
                }
                drop(doc);
                edit(&d, &s, &k, "Knoten entfernen", move |doc| {
                    let vor = doc.knoten.len();
                    doc.knoten.retain(|e| e.knoten != id);
                    if doc.knoten.len() == vor {
                        return Err(format!("Knoten {id} fehlt im Graph"));
                    }
                    Ok(json!({ "entfernt": id, "knoten": doc.knoten.len() }))
                })
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "material.node.set",
                "Konstanten-Knoten umschreiben (undo-sicher): 'knoten', \
                 dazu genau einer von 'farbe' [r,g,b,a], 'wert', 'textur' \
                 (Pfad) oder 'kanal' 0..3 — je nach Knotenart.",
                json!({ "typ": "object", "felder": {
                    "knoten": { "typ": "integer" },
                    "farbe": { "typ": "array" },
                    "wert": { "typ": "number" },
                    "textur": { "typ": "string" },
                    "kanal": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let id = args
                    .get("knoten")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'knoten' fehlt")? as u32;
                let farbe = match args.get("farbe") {
                    Some(g) => Some({
                        let Wert::Farbe(f) = konstante_aus(&json!({ "typ": "farbe", "wert": g }))?
                        else {
                            unreachable!()
                        };
                        f
                    }),
                    None => None,
                };
                let zahl = match args.get("wert") {
                    Some(g) => Some({
                        let Wert::Zahl(v) = konstante_aus(&json!({ "typ": "zahl", "wert": g }))?
                        else {
                            unreachable!()
                        };
                        v
                    }),
                    None => None,
                };
                let textur = match args.get("textur") {
                    Some(g) => Some(
                        g.as_str()
                            .filter(|s| !s.is_empty())
                            .ok_or("'textur' muss ein nichtleerer Pfadtext sein")?
                            .to_string(),
                    ),
                    None => None,
                };
                let achse = match args.get("kanal") {
                    Some(g) => {
                        let k = g.as_u64().ok_or("'kanal' muss eine Zahl 0..3 sein")? as u32;
                        if k > 3 {
                            return Err("'kanal' muss 0..3 sein".into());
                        }
                        Some(k)
                    }
                    None => None,
                };
                if [
                    farbe.is_some(),
                    zahl.is_some(),
                    textur.is_some(),
                    achse.is_some(),
                ]
                .iter()
                .filter(|b| **b)
                .count()
                    != 1
                {
                    return Err("genau einer von 'farbe'/'wert'/'textur'/'kanal' ist noetig".into());
                }
                edit(&d, &s, &k, "Konstante setzen", move |doc| {
                    let e = doc
                        .knoten
                        .iter_mut()
                        .find(|e| e.knoten == id)
                        .ok_or(format!("Knoten {id} fehlt im Graph"))?;
                    match (&mut e.graph, farbe, zahl, textur, achse) {
                        (Knoten::Farbe { farbe: alt }, Some(neu), None, None, None) => {
                            *alt = neu;
                        }
                        (Knoten::Zahl { wert: alt }, None, Some(neu), None, None) => {
                            *alt = neu;
                        }
                        (Knoten::Textur { textur: alt }, None, None, Some(neu), None) => {
                            *alt = neu;
                        }
                        (Knoten::Kanal { k: alt, .. }, None, None, None, Some(neu)) => {
                            *alt = neu;
                        }
                        (andere, ..) => {
                            return Err(format!(
                                "Knoten {id} ({}) passt nicht zum gesetzten Parameter",
                                andere.art()
                            ))
                        }
                    }
                    Ok(json!({ "gesetzt": id, "info": kurzinfo(&e.graph) }))
                })
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "material.link",
                "Eingang verketten oder entketten (undo-sicher): 'knoten', \
                 'eingang' = wert|a|b|alpha|teilung|maske|uv, dazu 'quelle' \
                 (Knoten-ID) oder 'konstante' {\"typ\": \"farbe\"|\"zahl\", \
                 \"wert\": …} (Konstante hat Vorrang); fehlt beides oder ist \
                 'quelle' null, setzt der Eingangs-Default.",
                json!({ "typ": "object", "felder": {
                    "knoten": { "typ": "integer" },
                    "eingang": { "typ": "string" },
                    "quelle": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let id = args
                    .get("knoten")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'knoten' fehlt")? as u32;
                let eingang = args.get("eingang").and_then(|v| v.as_str()).unwrap_or("");
                let quelle_arg = args.get("quelle");
                let konstante_arg = args.get("konstante");
                let neue_quelle = match (quelle_arg, konstante_arg) {
                    (_, Some(c)) => Quelle::Direkt {
                        wert: konstante_aus(c)?,
                    },
                    (Some(q), None) if !q.is_null() => {
                        let ziel = q.as_u64().ok_or("'quelle' muss eine Knoten-ID sein")? as u32;
                        Quelle::Verkettet { knoten: ziel }
                    }
                    // quelle fehlt oder ist null: Eingangs-Default der
                    // Knotenart (weiss bzw. 0,5).
                    (_, None) => {
                        let doc = lock_doc(&d)?;
                        let knoten = doc.find(id).ok_or(format!("Knoten {id} fehlt im Graph"))?;
                        let erwartet = knoten
                            .eingange()
                            .into_iter()
                            .find(|(name, _, _)| *name == eingang)
                            .map(|(_, typ, _)| typ)
                            .ok_or_else(|| format!("Knoten {id} hat keinen Eingang '{eingang}'"))?;
                        let wert = if erwartet == "Zahl" {
                            Wert::Zahl(0.5)
                        } else {
                            Wert::Farbe([1.0, 1.0, 1.0, 1.0])
                        };
                        Quelle::Direkt { wert }
                    }
                };
                // Typ-Treuepruefung gegen die Knotenart — vor dem Edit.
                {
                    let doc = lock_doc(&d)?;
                    let knoten = doc.find(id).ok_or(format!("Knoten {id} fehlt im Graph"))?;
                    let erwartet = knoten
                        .eingange()
                        .into_iter()
                        .find(|(name, _, _)| *name == eingang)
                        .map(|(_, typ, _)| typ)
                        .ok_or_else(|| format!("Knoten {id} hat keinen Eingang '{eingang}'"))?;
                    if let Quelle::Direkt { wert } = &neue_quelle {
                        if wert.typ() != erwartet {
                            return Err(format!(
                                "Eingang '{eingang}' von Knoten {id} braucht {erwartet}, \
                                 die Konstante ist {}",
                                typname(wert)
                            ));
                        }
                    }
                    if let Quelle::Verkettet { knoten: ziel } = &neue_quelle {
                        if doc.find(*ziel).is_none() {
                            return Err(format!("Knoten {ziel} fehlt im Graph"));
                        }
                    }
                }
                let id2 = id;
                edit(&d, &s, &k, "Eingang verketten", move |doc| {
                    let e = doc
                        .knoten
                        .iter_mut()
                        .find(|e| e.knoten == id2)
                        .ok_or(format!("Knoten {id2} fehlt im Graph"))?;
                    let slot = e
                        .graph
                        .eingang_mut(eingang)
                        .ok_or_else(|| format!("Knoten {id2} hat keinen Eingang '{eingang}'"))?;
                    *slot = neue_quelle.clone();
                    Ok(json!({ "knoten": id2, "eingang": eingang }))
                })
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "material.out",
                "Kanal-Ausgang verketten (undo-sicher): 'kanal' = basis| \
                 metallisch|rauh|emissiv, 'knoten' (ID) oder null zum \
                 Loesen; Typ des Knoten muss zum Kanal passen.",
                json!({ "typ": "object", "felder": {
                    "kanal": { "typ": "string" },
                    "knoten": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let kanal = args.get("kanal").and_then(|v| v.as_str()).unwrap_or("");
                let erwartet = KANAELE
                    .iter()
                    .find(|(name, _)| *name == kanal)
                    .map(|(_, typ)| *typ)
                    .ok_or("kanal muss basis|metallisch|rauh|emissiv sein")?;
                let id = match args.get("knoten") {
                    None | Some(Value::Null) => None,
                    Some(g) => {
                        Some(g.as_u64().ok_or("'knoten' muss eine ID oder null sein")? as u32)
                    }
                };
                if let Some(id) = id {
                    let doc = lock_doc(&d)?;
                    let knoten = doc.find(id).ok_or(format!("Knoten {id} fehlt im Graph"))?;
                    let liefert = match knoten {
                        Knoten::Farbe { .. }
                        | Knoten::MalFarbe { .. }
                        | Knoten::Mischung { .. }
                        | Knoten::Textur { .. }
                        | Knoten::Kachelung { .. }
                        | Knoten::Schicht { .. } => "Farbe",
                        Knoten::Eingang { quelle } => match quelle {
                            Szeneingang::Position | Szeneingang::Uv => "Farbe",
                            Szeneingang::Hoehe
                            | Szeneingang::Steigung
                            | Szeneingang::Neigung
                            | Szeneingang::Feuchte
                            | Szeneingang::Schaum => "Zahl",
                        },
                        Knoten::Zahl { .. } | Knoten::MalZahl { .. } | Knoten::Kanal { .. } => {
                            "Zahl"
                        }
                        Knoten::Band { .. } => "Zahl",
                    };
                    if liefert != erwartet {
                        return Err(format!(
                            "Ausgang '{kanal}' braucht {erwartet}, Knoten {id} liefert {liefert}"
                        ));
                    }
                }
                let id2 = id;
                edit(&d, &s, &k, "Ausgang setzen", move |doc| {
                    match kanal {
                        "basis" => doc.ausgaenge.basis = id2,
                        "metallisch" => doc.ausgaenge.metallisch = id2,
                        "rauh" => doc.ausgaenge.rauh = id2,
                        "emissiv" => doc.ausgaenge.emissiv = id2,
                        _ => unreachable!("Kanal wurde geprueft"),
                    }
                    Ok(json!({ "kanal": kanal, "knoten": id2 }))
                })
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::new(
                "material.eval",
                "Auswerten (Anfrage): 'kanal' basis|metallisch|rauh|emissiv \
                 oder weglassen — dann alle vier, geclamped auf [0, 1].",
                json!({ "typ": "object", "felder": { "kanal": { "typ": "string" } } }),
            ),
            move |args| {
                let doc = lock_doc(&d)?;
                match args.get("kanal").and_then(|v| v.as_str()) {
                    Some(kanal) => {
                        let wert = klemme(doc.kanal(kanal)?);
                        Ok(json!({ "kanal": kanal, "wert": wert }))
                    }
                    None => {
                        let a = doc.auswerten()?;
                        Ok(json!({
                            "basis": a.basis,
                            "metallisch": a.metallisch,
                            "rauh": a.rauh,
                            "emissiv": a.emissiv,
                        }))
                    }
                }
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple(
                "material.compile",
                "Zum WGSL-Variant kompilieren (Anfrage): deterministischer \
                 Programmtext; formelgleich zum CPU-Kern",
            ),
            move |_| {
                let text = lock_doc(&d)?.wgsl()?;
                let zeilen = text.lines().count();
                Ok(json!({ "wgsl": text, "zeilen": zeilen }))
            },
        );
    }
    {
        let (d, ws) = (doc.clone(), workspace.clone());
        seam.register(
            ToolSpec::new(
                "material.save",
                "Graph als JSON in den Workspace schreiben: 'path'",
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
        let (d, ws, s, k) = (doc.clone(), workspace.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "material.load",
                "Graph aus dem Workspace laden (ersetzt den Stand, undo-sicher): 'path'",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let text = std::fs::read_to_string(&pfad).map_err(|err| format!("lesen: {err}"))?;
                let neuer: MaterialDoc =
                    serde_json::from_str(&text).map_err(|err| format!("Materialgraph: {err}"))?;
                let knoten = neuer.knoten.len();
                edit(&d, &s, &k, "Materialgraph laden", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "knoten": knoten }))
                })
            },
        );
    }
}

// ── Tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;

    fn ctx() -> EditorContext {
        EditorContext::new(glam::Vec3::ZERO)
    }

    #[test]
    fn material_werkzeuge_sind_alle_da_und_audit_gruen() {
        let ctx = ctx();
        for name in [
            "material.get",
            "material.new",
            "material.demo",
            "material.validate",
            "material.node.add",
            "material.node.remove",
            "material.node.set",
            "material.link",
            "material.out",
            "material.eval",
            "material.compile",
            "material.save",
            "material.load",
        ] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"]
            .as_array()
            .unwrap()
            .contains(&json!("material")));
    }

    #[test]
    fn demo_rechnet_und_kompiliert_deterministisch() {
        let ctx = ctx();
        ctx.call("material.demo", json!({})).unwrap();
        let v = ctx.call("material.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(true), "{v}");
        // CPU-Kern: mischung 0.85 + (1.0 - 0.85) * 0.35, exakt so gerechnet.
        let e = ctx.call("material.eval", json!({})).unwrap();
        let erwart = 0.85f32 + (1.0f32 - 0.85f32) * 0.35f32;
        assert_eq!(e["basis"][0], json!(erwart));
        // Glatt = 0.35 * 0.35 (MalZahl aus zweimal derselben Zahl).
        assert_eq!(e["rauh"], json!(0.35f32 * 0.35f32));
        // Unverknuepfte Ausgaenge liefern Defaults.
        assert_eq!(e["metallisch"], json!(0.0));
        assert_eq!(e["emissiv"], json!([0.0, 0.0, 0.0, 1.0]));
        // Kompilat: Goldzeilen, formelgleich, kein mix().
        let c = ctx.call("material.compile", json!({})).unwrap();
        let text = c["wgsl"].as_str().unwrap();
        assert!(
            text.contains(
                "let wgsl3: vec4<f32> = wgsl1 + (vec4<f32>(1.0, 1.0, 1.0, 1.0) - wgsl1) * wgsl2;"
            ),
            "{text}"
        );
        assert!(text.contains("let wgsl4: f32 = wgsl2 * wgsl2;"), "{text}");
        assert!(!text.contains("mix("), "Generator darf kein mix() nutzen");
        assert!(
            text.contains("fn material_graph(uv: vec2<f32>, welt: vec3<f32>, hoehe: f32, steigung: f32, neigung: f32, feuchte: f32, schaum: f32) -> MaterialAus {"),
            "{text}"
        );
        // Determinismus: zweites Kompilat ist bytegleich.
        let c2 = ctx.call("material.compile", json!({})).unwrap();
        assert_eq!(c["wgsl"], c2["wgsl"]);
    }

    #[test]
    fn ausgabe_clamp_und_konstanten_edits() {
        let ctx = ctx();
        ctx.call("material.demo", json!({})).unwrap();
        // Ueberhohte Grundfarbe: ausgabe-seitig geclamped.
        ctx.call(
            "material.node.set",
            json!({ "knoten": 1, "farbe": [1.5, -0.2, 0.5, 1.0] }),
        )
        .unwrap();
        let e = ctx
            .call("material.eval", json!({ "kanal": "basis" }))
            .unwrap();
        // 1.5 + (1 - 1.5)*0.35 = 1.325 -> 1.0; -0.2 + 1.2*0.35 = 0.22.
        let wert = e["wert"].as_array().unwrap();
        assert_eq!(wert[0], json!(1.0));
        assert!((wert[1].as_f64().unwrap() - 0.22).abs() < 1e-5, "{e}");
        assert_eq!(wert[2], json!(0.5f32 + 0.5f32 * 0.35f32));
        // Kein Konstanten-Knoten: ehrliche Schranke.
        assert!(ctx
            .call("material.node.set", json!({ "knoten": 3, "wert": 1.0 }))
            .is_err());
    }

    #[test]
    fn pruefung_findet_zyklus_und_typfehler_ehrlich() {
        let ctx = ctx();
        ctx.call("material.new", json!({})).unwrap();
        let m1 = ctx
            .call("material.node.add", json!({ "art": "mischung" }))
            .unwrap();
        let m2 = ctx
            .call("material.node.add", json!({ "art": "mischung" }))
            .unwrap();
        let (a, b) = (&m1["knoten_id"], &m2["knoten_id"]);
        // Zyklus: m1.a <- m2, m2.a <- m1.
        ctx.call(
            "material.link",
            json!({ "knoten": a, "eingang": "a", "quelle": b }),
        )
        .unwrap();
        ctx.call(
            "material.link",
            json!({ "knoten": b, "eingang": "a", "quelle": a }),
        )
        .unwrap();
        ctx.call("material.out", json!({ "kanal": "basis", "knoten": a }))
            .unwrap();
        let v = ctx.call("material.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(false));
        assert!(
            v["fehler"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f.as_str().unwrap().contains("Zyklus")),
            "{v}"
        );
        assert!(ctx.call("material.compile", json!({})).is_err());
        assert!(ctx
            .call("material.eval", json!({ "kanal": "basis" }))
            .is_err());
        // Typfehler: zahl in Farb-Eingang.
        ctx.call("material.link", json!({ "knoten": b, "eingang": "a" }))
            .unwrap();
        let z = ctx
            .call("material.node.add", json!({ "art": "zahl", "wert": 0.25 }))
            .unwrap();
        ctx.call(
            "material.link",
            json!({ "knoten": a, "eingang": "a", "quelle": z["knoten_id"] }),
        )
        .unwrap();
        let v = ctx.call("material.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(false), "{v}");
        assert!(
            v["fehler"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f.as_str().unwrap().contains("braucht Farbe")),
            "{v}"
        );
        // Direkte Typ-Abweisung beim Verketten (konstante: zahl in a).
        assert!(ctx
            .call(
                "material.link",
                json!({ "knoten": a, "eingang": "a",
                        "konstante": { "typ": "zahl", "wert": 0.5 } })
            )
            .is_err());
        // Reparieren: weisse Konstante in a -> Graph wird gueltig.
        ctx.call(
            "material.link",
            json!({ "knoten": a, "eingang": "a",
                    "konstante": { "typ": "farbe", "wert": [1.0, 1.0, 1.0, 1.0] } }),
        )
        .unwrap();
        let v = ctx.call("material.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(true), "{v}");
        assert!(ctx.call("material.compile", json!({})).is_ok());
    }

    #[test]
    fn graph_edits_sind_undo_sicher() {
        let ctx = ctx();
        ctx.call("material.demo", json!({})).unwrap();
        let h = |ctx: &EditorContext| {
            ctx.call("editor.history", json!({})).unwrap()["anzahl"]
                .as_u64()
                .unwrap()
        };
        let vorher = h(&ctx);
        let neu = ctx
            .call(
                "material.node.add",
                json!({ "art": "farbe", "farbe": [0.1, 0.2, 0.3, 1.0] }),
            )
            .unwrap();
        let id = &neu["knoten_id"];
        ctx.call(
            "material.link",
            json!({ "knoten": 3, "eingang": "b", "quelle": id }),
        )
        .unwrap();
        ctx.call("material.node.remove", json!({ "knoten": id }))
            .unwrap_err(); // noch verketet -> ehrliche Abweisung
        ctx.call(
            "material.link",
            json!({ "knoten": 3, "eingang": "b",
                    "konstante": { "typ": "farbe", "wert": [1.0, 1.0, 1.0, 1.0] } }),
        )
        .unwrap();
        ctx.call("material.node.remove", json!({ "knoten": id }))
            .unwrap();
        assert_eq!(h(&ctx), vorher + 4, "vier Historien-Schritte");
        // Anfrage und Pruefung schreiben keine Historie.
        ctx.call("material.validate", json!({})).unwrap();
        ctx.call("material.eval", json!({})).unwrap();
        ctx.call("material.compile", json!({})).unwrap();
        assert_eq!(h(&ctx), vorher + 4, "Anfragen bleiben sauber");
        // Undo ueberspringt zurueck bis unters Demo.
        for _ in 0..4 {
            ctx.call("editor.undo", json!({})).unwrap();
        }
        let g = ctx.call("material.get", json!({})).unwrap();
        assert_eq!(g["knoten"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn speichern_und_laden_ist_verlustfrei() {
        let ctx = ctx();
        ctx.call("material.demo", json!({})).unwrap();
        ctx.call("material.node.add", json!({ "art": "mal_farbe" }))
            .unwrap();
        let vor = ctx.call("material.compile", json!({})).unwrap();
        let name = format!("material-test-{}.json", std::process::id());
        ctx.call("material.save", json!({ "path": &name })).unwrap();
        ctx.call("material.new", json!({})).unwrap();
        assert!(
            ctx.call("material.eval", json!({})).is_ok(),
            "Defaults bleiben auswertbar"
        );
        let out = ctx.call("material.load", json!({ "path": &name })).unwrap();
        assert_eq!(out["knoten"], json!(5));
        let nach = ctx.call("material.compile", json!({})).unwrap();
        assert_eq!(vor["wgsl"], nach["wgsl"], "verlustfreier Roundtrip");
        let pfad = ctx.workspace.resolve(&name).unwrap();
        let _ = std::fs::remove_file(&pfad);
    }

    #[test]
    fn linear_tasten_spiegelt_den_kachel_sampler() {
        // 2x2-Raster: rot, gruen / blau, weiss — rohe RGBA8-Werte.
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        // Texel-Mitte trifft genau — bilineare Gewichte sind null.
        let c = linear_tasten(&rgba, 2, 2, 0.25, 0.25);
        assert!((c[0] - 1.0).abs() < 1e-6 && c[1].abs() < 1e-6, "Texel rot");
        // Mustermitte: Mittel der vier Ecken (0 und 1 sind Fixpunkte
        // der sRGB-Kurve, Alpha bleibt roh).
        let m = linear_tasten(&rgba, 2, 2, 0.5, 0.5);
        assert!((m[0] - 0.5).abs() < 1e-6 && (m[1] - 0.5).abs() < 1e-6);
        assert!((m[2] - 0.5).abs() < 1e-6 && (m[3] - 1.0).abs() < 1e-6);
        // Kachel-Regel (Repeat seit M16 Kiste 5): ueber die Naht greift
        // der Nachbar auf der Gegenseite — u=0 und u=1 tasten gleich,
        // negative und ueberhohte uv wickeln sich ein.
        let a = linear_tasten(&rgba, 2, 2, 0.0, 0.5);
        let b = linear_tasten(&rgba, 2, 2, 1.0, 0.5);
        let n = linear_tasten(&rgba, 2, 2, -1.0, 0.5);
        for k in 0..4 {
            assert!(
                (a[k] - b[k]).abs() < 1e-6 && (a[k] - n[k]).abs() < 1e-6,
                "Naht tastet gleich: {a:?} {b:?} {n:?}"
            );
        }
        let f = linear_tasten(&rgba, 2, 2, 2.25, 0.25);
        assert!(
            (f[0] - c[0]).abs() < 1e-9 && (f[1] - c[1]).abs() < 1e-9,
            "u=2.25 == u=0.25 (eingewickelt)"
        );
        // sRGB-Kurve: roher Wert 128 -> rund 0.216 linear.
        let h = linear_tasten(&[128u8, 0, 0, 255], 1, 1, 0.5, 0.5);
        assert!((h[0] - 0.2158).abs() < 0.01, "sRGB 128: {}", h[0]);
    }

    #[test]
    fn textur_knoten_ohne_und_mit_vorlage() {
        let doc = MaterialDoc {
            knoten: vec![KnotenEintrag {
                knoten: 1,
                graph: Knoten::Textur {
                    textur: "a.png".into(),
                },
            }],
            naechste_id: 2,
            ausgaenge: Ausgaenge {
                basis: Some(1),
                ..Default::default()
            },
        };
        // Typpruefung und Kompilat brauchen keine Bildvorlage.
        assert!(doc.fehler().is_empty(), "Textur ist typfest Farbe");
        let text = doc.wgsl().expect("kompiliert ohne Vorlage");
        assert!(text.contains("textureSample(albedo, samp_kachel, uv)"));
        assert_eq!(doc.erste_textur().as_deref(), Some("a.png"));
        // CPU-Auswertung ohne Vorlage: ehrliche Weigerung.
        let leer = doc.werten(1).expect_err("ohne Vorlage keine Farbe");
        assert!(leer.contains("ohne Abtastvorlage"), "{leer}");
        // Passende Vorlage: ein gruenes 1x1-Bild.
        let tast = Taster {
            pfad: "a.png".into(),
            rgba: vec![0, 255, 0, 255],
            breite: 1,
            hoehe: 1,
            uv: [0.5, 0.5],
            ..Default::default()
        };
        let Wert::Farbe(f) = doc.werten_getastet(1, &tast).expect("getastet") else {
            unreachable!("textur liefert farbe")
        };
        assert!(f[1] > 0.99 && f[0] < 0.01 && (f[3] - 1.0).abs() < 1e-6);
        // Fremde Vorlage: ehrlicher Abbruch, keine erfundene Farbe.
        let falsch = Taster {
            pfad: "andere.png".into(),
            rgba: vec![0, 255, 0, 255],
            breite: 1,
            hoehe: 1,
            uv: [0.5, 0.5],
            ..Default::default()
        };
        let err = doc
            .werten_getastet(1, &falsch)
            .expect_err("pfad muss passen");
        assert!(err.contains("passt nicht"), "{err}");
    }

    #[test]
    fn kachelung_und_schicht_durch_den_kern() {
        // Graph: kachelung(0.5) speist die uv der schicht, maske 0.25,
        // basis haengt an der schicht.
        let doc = MaterialDoc {
            knoten: vec![
                KnotenEintrag {
                    knoten: 1,
                    graph: Knoten::Kachelung {
                        teilung: Quelle::Direkt {
                            wert: Wert::Zahl(0.5),
                        },
                    },
                },
                KnotenEintrag {
                    knoten: 2,
                    graph: Knoten::Schicht {
                        maske: Quelle::Direkt {
                            wert: Wert::Zahl(0.25),
                        },
                        uv: Quelle::Verkettet { knoten: 1 },
                        karte_a: 0,
                        karte_b: 1,
                    },
                },
            ],
            naechste_id: 3,
            ausgaenge: Ausgaenge {
                basis: Some(2),
                ..Default::default()
            },
        };
        // Typpruefung und Kompilat brauchen keine Vorlage.
        assert!(doc.fehler().is_empty(), "beide Knoten sind typfest Farbe");
        let text = doc.wgsl().expect("kompiliert ohne Vorlage");
        assert!(
            text.contains("vec4<f32>(welt.x / (0.5), welt.z / (0.5), 0.0, 1.0)"),
            "{text}"
        );
        assert!(text.contains("textureSample(splats, samp_kachel"), "{text}");
        assert!(text.contains("textureNumLayers(splats)"), "{text}");
        // Die Kachelung selbst: welt.xz (0.75, 1.0) durch 0.5 → (1.5, 2.0)
        // — ungewickelt; das Einwickeln geschieht erst am Texel (Taster).
        let tast = Taster {
            welt: [0.75, 3.0, 1.0],
            ..Default::default()
        };
        let Wert::Farbe(k) = doc.werten_getastet(1, &tast).expect("kachelung") else {
            unreachable!("kachelung liefert farbe")
        };
        assert!(
            (k[0] - 1.5).abs() < 1e-6 && (k[1] - 2.0).abs() < 1e-6,
            "{k:?}"
        );
        // CPU ohne Karten-Vorlagen: ehrliche Weigerung.
        let leer = doc
            .werten_getastet(2, &tast)
            .expect_err("ohne Set keine Farbe");
        assert!(leer.contains("keine Vorlage"), "{leer}");
        // Zwei einfarbige Schichten (rot, gruen) — uv egal, Maske 0.25:
        // mischungsgleich 0.75 rot / 0.25 gruen, 0 Blau.
        let mit = Taster {
            welt: [0.75, 3.0, 1.0],
            kacheln: vec![
                Kachelvorlage {
                    rgba: vec![255, 0, 0, 255],
                    breite: 1,
                    hoehe: 1,
                },
                Kachelvorlage {
                    rgba: vec![0, 255, 0, 255],
                    breite: 1,
                    hoehe: 1,
                },
            ],
            ..Default::default()
        };
        let Wert::Farbe(f) = doc.werten_getastet(2, &mit).expect("getappt") else {
            unreachable!("schicht liefert farbe")
        };
        assert!(
            (f[0] - 0.75).abs() < 1e-6 && (f[1] - 0.25).abs() < 1e-6 && f[2].abs() < 1e-6,
            "{f:?}"
        );
        // Index ueber dem Set: ehrliche Weigerung (GPU klemmt — Grenze).
        let knapp = Taster {
            kacheln: vec![Kachelvorlage {
                rgba: vec![255, 0, 0, 255],
                breite: 1,
                hoehe: 1,
            }],
            ..Default::default()
        };
        let err = doc
            .werten_getastet(2, &knapp)
            .expect_err("Schicht 1 hat keine Vorlage");
        assert!(err.contains("Schicht 1"), "{err}");
        // Teilung 0 verweigert der Kern ehrlich (GPU: Division, Autorenfehler).
        let null = MaterialDoc {
            knoten: vec![KnotenEintrag {
                knoten: 1,
                graph: Knoten::Kachelung {
                    teilung: Quelle::Direkt {
                        wert: Wert::Zahl(0.0),
                    },
                },
            }],
            naechste_id: 2,
            ausgaenge: Ausgaenge {
                basis: Some(1),
                ..Default::default()
            },
        };
        let err = null
            .werten_getastet(1, &tast)
            .expect_err("teilung 0 ist kein Muster");
        assert!(err.contains("teilung"), "{err}");
    }

    #[test]
    fn splat_knoten_durch_die_tueren() {
        let ctx = ctx();
        ctx.call("material.new", json!({})).unwrap();
        let ka = ctx
            .call(
                "material.node.add",
                json!({ "art": "kachelung", "teilung": 0.5 }),
            )
            .expect("kachelung durch die tuer");
        let sc = ctx
            .call(
                "material.node.add",
                json!({ "art": "schicht", "karte_a": 0, "karte_b": 2 }),
            )
            .expect("schicht durch die tuer");
        let u_id = ka["knoten_id"].as_u64().unwrap();
        let k_id = sc["knoten_id"].as_u64().unwrap();
        ctx.call(
            "material.link",
            json!({ "knoten": k_id, "eingang": "uv", "quelle": u_id }),
        )
        .unwrap();
        ctx.call("material.out", json!({ "kanal": "basis", "knoten": k_id }))
            .unwrap();
        let out = ctx.call("material.compile", json!({})).unwrap();
        assert!(out["wgsl"].as_str().unwrap().contains("splats"));
        // Indexgrenze: 15 ist erlaubt, 16 nicht.
        assert!(ctx
            .call(
                "material.node.add",
                json!({ "art": "schicht", "karte_a": 15 })
            )
            .is_ok());
        assert!(ctx
            .call(
                "material.node.add",
                json!({ "art": "schicht", "karte_a": 16 })
            )
            .is_err());
        // Kachelung mit teilung 0 weist die Tuer zurueck.
        assert!(ctx
            .call(
                "material.node.add",
                json!({ "art": "kachelung", "teilung": 0.0 })
            )
            .is_err());
    }

    #[test]
    fn kanal_knoten_tippfest_mit_achse() {
        let mut doc = MaterialDoc {
            knoten: vec![
                KnotenEintrag {
                    knoten: 1,
                    graph: Knoten::Farbe {
                        farbe: [0.25, 0.5, 0.75, 1.0],
                    },
                },
                KnotenEintrag {
                    knoten: 2,
                    graph: Knoten::Kanal {
                        a: Quelle::Verkettet { knoten: 1 },
                        k: 1,
                    },
                },
            ],
            naechste_id: 3,
            ausgaenge: Ausgaenge {
                metallisch: Some(2),
                ..Default::default()
            },
        };
        assert!(doc.fehler().is_empty());
        assert_eq!(doc.werten(2).unwrap(), Wert::Zahl(0.5));
        let text = doc.wgsl().expect("kompiliert");
        assert!(text.contains("let wgsl2: f32 = wgsl1.y;"), "{text}");
        // Zahl in Farb-Ausgang: struktur-typfest beanstandet.
        doc.ausgaenge.basis = Some(2);
        assert!(
            doc.fehler()
                .iter()
                .any(|f| f.contains("'basis' braucht Farbe")),
            "{:?}",
            doc.fehler()
        );
        // Achse außerhalb 0..3: Pruefung und Kompilat verweigern.
        doc.ausgaenge.basis = None;
        if let Knoten::Kanal { k, .. } = &mut doc.knoten[1].graph {
            *k = 7;
        }
        assert!(doc.fehler().iter().any(|f| f.contains("Kanal-Index 7")));
        assert!(doc.wgsl().is_err());
    }

    #[test]
    fn textur_kompilat_traegt_uv_und_bleibt_stabil() {
        let doc = MaterialDoc {
            knoten: vec![KnotenEintrag {
                knoten: 1,
                graph: Knoten::Textur {
                    textur: "w.png".into(),
                },
            }],
            naechste_id: 2,
            ausgaenge: Ausgaenge {
                basis: Some(1),
                ..Default::default()
            },
        };
        let a = doc.wgsl().expect("kompiliert");
        assert!(a.contains("fn material_graph(uv: vec2<f32>, welt: vec3<f32>, hoehe: f32, steigung: f32, neigung: f32, feuchte: f32, schaum: f32) -> MaterialAus {"));
        assert_eq!(a, doc.wgsl().unwrap(), "byte-stabil");
    }

    #[test]
    fn textur_und_kanal_durch_die_tueren() {
        let ctx = ctx();
        let aus = ctx
            .call(
                "material.node.add",
                json!({ "art": "textur", "textur": "gras.png" }),
            )
            .expect("textur-knoten");
        assert_eq!(aus["art"], "textur");
        let id = aus["knoten_id"].as_u64().unwrap();
        let info = ctx.call("material.get", json!({})).unwrap();
        assert!(info.to_string().contains("gras.png"));
        ctx.call(
            "material.node.set",
            json!({ "knoten": id, "textur": "stein.png" }),
        )
        .expect("pfad umschreiben");
        let info = ctx.call("material.get", json!({})).unwrap();
        assert!(info.to_string().contains("stein.png"));
        let kan = ctx
            .call("material.node.add", json!({ "art": "kanal", "kanal": 2 }))
            .expect("kanal-knoten");
        assert_eq!(kan["art"], "kanal");
        // Ohne Pfadangabe bzw. mit unzuessiger Achse verweigert die Tuer.
        assert!(ctx
            .call("material.node.add", json!({ "art": "textur" }))
            .is_err());
        assert!(ctx
            .call("material.node.add", json!({ "art": "kanal", "kanal": 9 }))
            .is_err());
    }

    #[test]
    fn band_rechnung_hart_und_weich_exakt() {
        // Harter Sprung (breite 0): Gleichheit an der Kante schlaegt nach oben.
        assert_eq!(band_rechnen(0.25, 0.5, 0.0), 0.0);
        assert_eq!(band_rechnen(0.5, 0.5, 0.0), 1.0);
        assert_eq!(band_rechnen(0.75, 0.5, 0.0), 1.0);
        // Weiches Band (Potenz-Zahlen: die ganze Kette faellt exakt):
        // unter = 0.5 − 0.5·0.5 = 0.25, t = (x − 0.25)/0.5, Softstep.
        assert_eq!(band_rechnen(0.25, 0.5, 0.5), 0.0);
        assert_eq!(band_rechnen(0.75, 0.5, 0.5), 1.0);
        assert_eq!(band_rechnen(0.5, 0.5, 0.5), 0.5);
        // Klemmen ausserhalb — die Kurve kennt nur 0..1.
        assert_eq!(band_rechnen(0.0, 0.5, 0.5), 0.0);
        assert_eq!(band_rechnen(1.0, 0.5, 0.5), 1.0);
    }

    #[test]
    fn reliefblatt_tastet_ganzzahl_regel_und_randklemme() {
        // 4×4-Blatt, 4 m Schritt, Werte 0..15 in Zeilen-major.
        let blatt = Reliefblatt {
            origin: [0.0, 0.0],
            step: 4.0,
            seite: 4,
            werte: (0..16).map(|i| i as f32).collect(),
        };
        // Naechster Texel: (2.1, 4.9) faellt in Texel (1, 1) → 5.
        assert_eq!(blatt.hoehe([2.1, 4.9]), 5.0);
        assert_eq!(blatt.hoehe([-1.9, 0.1]), 0.0);
        // Randklemme: weit ausserhalb bleibt ehrlicher Randwert.
        assert_eq!(blatt.hoehe([-100.0, 300.0]), 12.0);
        assert_eq!(blatt.hoehe([300.0, 300.0]), 15.0);
        // Steigung in (1,1): dx = texel(2,1)−texel(0,1) = 2,
        // dz = texel(1,2)−texel(1,0) = 8 — dieselbe Kette wie im Shader.
        let erwart = (2.0f32 * 2.0 + 8.0 * 8.0).sqrt() / (2.0 * 4.0);
        assert_eq!(blatt.steigung([2.1, 4.9]), erwart);
        // Flaches Stueck (Rand, beide Achsen geklemmt): Steigung 0.
        let flach = Reliefblatt {
            werte: vec![3.0; 16],
            ..blatt
        };
        assert_eq!(flach.steigung([300.0, 300.0]), 0.0);
        assert_eq!(flach.hoehe([10.0, 10.0]), 3.0);
    }

    #[test]
    fn szenen_eingaenge_werten_und_verweigern_ehrlich() {
        let doc = MaterialDoc {
            knoten: vec![
                KnotenEintrag {
                    knoten: 1,
                    graph: Knoten::Eingang {
                        quelle: Szeneingang::Hoehe,
                    },
                },
                KnotenEintrag {
                    knoten: 2,
                    graph: Knoten::Eingang {
                        quelle: Szeneingang::Position,
                    },
                },
            ],
            naechste_id: 3,
            ausgaenge: Ausgaenge {
                metallisch: Some(1),
                ..Default::default()
            },
        };
        let blatt = Reliefblatt {
            origin: [0.0, 0.0],
            step: 4.0,
            seite: 4,
            werte: (0..16).map(|i| i as f32).collect(),
        };
        //Ohne Vorlage: beide Eingange verweigern ehrlich.
        let leer = doc.werten(1).expect_err("ohne vorlage keine höhe");
        assert!(leer.contains("ohne Abtastvorlage"), "{leer}");
        let tast = Taster {
            welt: [2.1, 7.0, 4.9],
            blatt: Some(blatt.clone()),
            ..Default::default()
        };
        // Hoehe zapft das Blatt — bitgleich zu Reliefblatt::hoehe.
        assert_eq!(
            doc.werten_getastet(1, &tast).unwrap(),
            Wert::Zahl(blatt.hoehe([2.1, 4.9]))
        );
        // Position braucht kein Blatt, liefert (x, y, z, 1).
        assert_eq!(
            doc.werten_getastet(2, &tast).unwrap(),
            Wert::Farbe([2.1, 7.0, 4.9, 1.0])
        );
        // Blatt weggenommen: hoehe verweigert, position bleibt mueglich.
        let ohne = Taster {
            blatt: None,
            ..tast
        };
        let err = doc
            .werten_getastet(1, &ohne)
            .expect_err("ohne blatt keine höhe");
        assert!(err.contains("Reliefblatt"), "{err}");
        assert!(doc.werten_getastet(2, &ohne).is_ok());
    }

    #[test]
    fn szenen_eingaenge_kompilieren_formelgleich() {
        let doc = MaterialDoc {
            knoten: vec![
                KnotenEintrag {
                    knoten: 1,
                    graph: Knoten::Eingang {
                        quelle: Szeneingang::Steigung,
                    },
                },
                KnotenEintrag {
                    knoten: 2,
                    graph: Knoten::Band {
                        wert: Quelle::Verkettet { knoten: 1 },
                        kante: 0.5,
                        breite: 0.5,
                    },
                },
                KnotenEintrag {
                    knoten: 3,
                    graph: Knoten::Eingang {
                        quelle: Szeneingang::Uv,
                    },
                },
            ],
            naechste_id: 4,
            ausgaenge: Ausgaenge {
                rauh: Some(2),
                basis: Some(3),
                ..Default::default()
            },
        };
        let text = doc.wgsl().expect("kompiliert");
        // Der Eingang liegt als Parameter an — die GPU rechnet nichts nach.
        assert!(text.contains("let wgsl1: f32 = steigung;"), "{text}");
        assert!(text.contains("let wgsl3: vec4<f32> = vec4<f32>(uv.x, uv.y, 0.0, 1.0);"));
        // Expandierte Softstep-Kette, Operand fuer Operand wie band_rechnen;
        // `unter` ist vorausberechnet (0.25), damit beide Welten denselben
        // gerundeten Wert sehen. Builtin-Kurven sind tabu.
        assert!(
            text.contains("let wgsl2_t: f32 = clamp((wgsl1 - 0.25) / 0.5, 0.0, 1.0);"),
            "{text}"
        );
        assert!(
            text.contains("let wgsl2: f32 = wgsl2_t * wgsl2_t * (3.0 - 2.0 * wgsl2_t);"),
            "{text}"
        );
        assert!(
            !text.contains("smoothstep("),
            "Generator darf keine Builtin-Kurve nutzen"
        );
        // Harter Sprung: select statt Kette, Gleichheit schlaegt nach oben.
        let hart = MaterialDoc {
            knoten: vec![KnotenEintrag {
                knoten: 1,
                graph: Knoten::Band {
                    wert: Quelle::Direkt {
                        wert: Wert::Zahl(0.5),
                    },
                    kante: 0.5,
                    breite: 0.0,
                },
            }],
            naechste_id: 2,
            ausgaenge: Ausgaenge {
                rauh: Some(1),
                ..Default::default()
            },
        };
        let text = hart.wgsl().expect("kompiliert");
        assert!(
            text.contains("let wgsl1: f32 = select(0.0, 1.0, 0.5 >= 0.5);"),
            "{text}"
        );
        // Determinismus: zweites Kompilat bytegleich.
        assert_eq!(hart.wgsl().unwrap(), text);
    }

    #[test]
    fn eingang_und_band_durch_die_tuer() {
        let ctx = ctx();
        ctx.call("material.new", json!({})).unwrap();
        let ein = ctx
            .call(
                "material.node.add",
                json!({ "art": "eingang", "quelle": "hoehe" }),
            )
            .expect("eingang-knoten");
        assert_eq!(ein["art"], "eingang");
        let info = ctx.call("material.get", json!({})).unwrap();
        assert!(info.to_string().contains("szene · hoehe"), "{info}");
        let ban = ctx
            .call(
                "material.node.add",
                json!({ "art": "band", "kante": 12.0, "breite": 4.0 }),
            )
            .expect("band-knoten");
        assert_eq!(ban["art"], "band");
        ctx.call(
            "material.out",
            json!({ "kanal": "rauh", "knoten": ban["knoten_id"] }),
        )
        .unwrap();
        ctx.call(
            "material.link",
            json!({ "knoten": ban["knoten_id"], "eingang": "wert", "quelle": ein["knoten_id"] }),
        )
        .unwrap();
        let v = ctx.call("material.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(true), "{v}");
        //hoehe zapft Zahl — ein Farb-Eingang waehre ein Typfehler.
        ctx.call(
            "material.out",
            json!({ "kanal": "basis", "knoten": ein["knoten_id"] }),
        )
        .expect_err("hoehe liefert keine farbe");
        // Unbekannte Szene-Quelle bzw. negative Breite: ehrliche Schranke.
        assert!(ctx
            .call(
                "material.node.add",
                json!({ "art": "eingang", "quelle": "wind" })
            )
            .is_err());
        assert!(ctx
            .call(
                "material.node.add",
                json!({ "art": "band", "breite": -1.0 })
            )
            .is_err());
        // Round-trip durchs JSON: die neuen Knoten ueberleben Speichern.
        let eintrag = Knoten::Eingang {
            quelle: Szeneingang::Hoehe,
        };
        let text = serde_json::to_string(&eintrag).unwrap();
        assert!(text.contains("\"quelle\":\"hoehe\""), "{text}");
        assert_eq!(serde_json::from_str::<Knoten>(&text).unwrap(), eintrag);
        let band = Knoten::Band {
            wert: Quelle::Direkt {
                wert: Wert::Zahl(0.5),
            },
            kante: 12.0,
            breite: 4.0,
        };
        let text = serde_json::to_string(&band).unwrap();
        assert!(text.contains("\"art\":\"band\""), "{text}");
        assert_eq!(serde_json::from_str::<Knoten>(&text).unwrap(), band);
    }
}
