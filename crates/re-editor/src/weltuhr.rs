//! M18 Kiste 1 — die Weltuhr: die Welt hält Zeit.
//!
//! Die Roadmap verlangt *eine* deterministische Zeitfunktion, die Himmel,
//! Lichtwinkel, PCG-Farben und die M14-Wetterkiste speist. Dieser Kern
//! liefert sie als zustandslose Tür wie beim Meer und der Wetterbrücke:
//! jeder Aufruf backt die Weltlage aus `zeit` (Sekunden Weltzeit) und
//! dem Uhrsatz [`Satz`] selbst — zweimal gleiche Parameter, zweimal
//! bitgleiche Antwort. Kein Taktzähler, kein Zustand: die Zeit Achse
//! ist der Eingang, die Tür ist eine Funktion.
//!
//! Hauskonventionen dieser Kiste (wie in `meer` und `wetter`): alles
//! f64, Grundrechenarten plus `sqrt` und die Hausfunktionen aus
//! [`crate::meer`] (`sinus_kosinus`, `sinus`); kein libm, keine
//! Bibliotheks-Rundung. Der Sonnenvektor entsteht aus der Standard-
//! Drehung des Äquatorsystems in das Horizontsystem (Stundenwinkel ×
//! Deklination × Breite) — lauter Sinus- und Kosinusprodukte, keine
//! Umkehrfunktion nötig. Der Vektor ist per Konstruktion einheitslang.
//!
//! Nahtlosigkeit ist Bauart, nicht Trick: Phasen laufen über
//! `rem_euclid` periodisch, Deklination und Wärme sind reine Sinus-
//! kurven über die Jahresphase, die Kleider-Gewichte sind Zelte, die
//! sich an den Saison-Grenzen zu genau 1 überlappen. Wo eine Phase
//! umrollt, treffen sich beide Enden bitgleich.
//!
//! Die Horizonte: die Uhr lebt in einem Schaltjahr-Fenster
//! (`ZEIT_MAX_S` = 366 Tage) — dieselbe Frist, die seit dieser Kiste
//! auch die Wetter-Türen tragen ([`crate::wetter::ZEIT_MAX_TAGE`]).
//! Jenseits klemmt [`weltzeit`] am Rand, statt stillzustehen: die Welt
//! altert nicht in NaN.

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

use crate::flachwasser::zahl;
use crate::meer::{sinus, sinus_kosinus, stempel};
use crate::pcg::hex16;
use crate::wetter::TAGE_SEK;

/// Sekunden im Schaltjahr — die Zeit-Achse der Uhr und ihrer Verbraucher.
pub const ZEIT_MAX_S: f64 = 366.0 * TAGE_SEK;
/// Sekunden eines halben Tages — Mittag der Uhr ist `tag_s / 2`.
const HALB_TAG: f64 = 0.5;

/// Der Uhrsatz: alles, was die Weltuhr über ihre Welt sagt. Wandert im
/// Projekt-Blatt unter [`SCHLUESSEL`] mit; ohneblatt keine Uhr (die
/// Basis-Pipeline malt dann bitgleich zur Zeit vor M18).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Satz {
    /// Länge eines Tages (Weltsekunden). Vorgabe 86 400.
    pub tag_s: f64,
    /// Tage eines Jahres. Vorgabe 360 — vier klare Viertel.
    pub jahres_tage: f64,
    /// Breite der Welt (Grad, +Nord). Vorgabe 52 — mitteleuropäisch.
    pub breite: f64,
    /// Achsneigung (Grad). Vorgabe 23.44 — die echte Erde.
    pub neigung: f64,
    /// Weltzeit zur Szene `now = 0` (Sekunden). Vorgabe 43 200 — Mittag.
    pub start_s: f64,
    /// Weltsekunden je wirklicher Sekunde (nur Speisung, nie Kern).
    /// Vorgabe 1.
    pub faktor: f64,
}

/// Reservierter Schlüssel im Projekt-Blatt (`project.cfg.*`).
pub const SCHLUESSEL: &str = "weltuhr.stellung";

impl Default for Satz {
    fn default() -> Self {
        Self {
            tag_s: TAGE_SEK,
            jahres_tage: 360.0,
            breite: 52.0,
            neigung: 23.44,
            start_s: 43_200.0,
            faktor: 1.0,
        }
    }
}

impl Satz {
    /// Güteprüfung des Satzes — jede Grenze mit Meldung.
    pub fn pruefen(&self) -> Result<(), String> {
        if !(self.tag_s.is_finite() && (1.0..=1_000_000.0).contains(&self.tag_s)) {
            return Err("weltuhr: tag_s muss zwischen 1 und 1e6 Sekunden liegen".into());
        }
        if !(self.jahres_tage.is_finite() && (1.0..=366.0).contains(&self.jahres_tage)) {
            return Err("weltuhr: jahres_tage muss zwischen 1 und 366 liegen".into());
        }
        if !(self.breite.is_finite() && self.breite.abs() <= 90.0) {
            return Err("weltuhr: breite muss zwischen -90 und 90 Grad liegen".into());
        }
        if !(self.neigung.is_finite() && (0.0..=45.0).contains(&self.neigung)) {
            return Err("weltuhr: neigung muss zwischen 0 und 45 Grad liegen".into());
        }
        if !(self.start_s.is_finite() && self.start_s.abs() <= ZEIT_MAX_S) {
            return Err(format!(
                "weltuhr: start_s muss zwischen -{ZEIT_MAX_S:.0} und {ZEIT_MAX_S:.0} Sekunden liegen"
            ));
        }
        if !(self.faktor.is_finite() && (0.0..=86_400.0).contains(&self.faktor)) {
            return Err("weltuhr: faktor muss zwischen 0 und 86400 liegen".into());
        }
        Ok(())
    }

    /// Satz aus einem Blatt-Wert (JSON-Objekt, alle Felder optional).
    pub fn aus_wert(wert: &Value) -> Result<Self, String> {
        let feld = |name: &str, default: f64| -> Result<f64, String> {
            match wert.get(name) {
                None => Ok(default),
                Some(v) => v
                    .as_f64()
                    .ok_or_else(|| format!("weltuhr: Feld '{name}' keine Zahl")),
            }
        };
        if !wert.is_object() {
            return Err("weltuhr: Stellung muss ein JSON-Objekt sein".into());
        }
        let s = Self {
            tag_s: feld("tag_s", TAGE_SEK)?,
            jahres_tage: feld("jahres_tage", 360.0)?,
            breite: feld("breite", 52.0)?,
            neigung: feld("neigung", 23.44)?,
            start_s: feld("start_s", 43_200.0)?,
            faktor: feld("faktor", 1.0)?,
        };
        s.pruefen()?;
        Ok(s)
    }

    /// Wertform für Blatt und Türen.
    pub fn wert(&self) -> Value {
        json!({
            "tag_s": self.tag_s,
            "jahres_tage": self.jahres_tage,
            "breite": self.breite,
            "neigung": self.neigung,
            "start_s": self.start_s,
            "faktor": self.faktor,
        })
    }
}

/// Die Speisung: reale Laufzeit `now` (Sekunden seit Szenenstart) auf
/// Weltzeit ziehen. Klemmt am Jahres-Rand — die Uhr steht dann still,
/// sie läuft nie aus dem Jahr heraus.
pub fn weltzeit(now: f64, s: &Satz) -> Result<f64, String> {
    s.pruefen()?;
    if !now.is_finite() {
        return Err("weltuhr: now ist nicht endlich".into());
    }
    let zeit = s.start_s + now * s.faktor;
    if !zeit.is_finite() {
        return Ok(ZEIT_MAX_S);
    }
    Ok(zeit.clamp(-ZEIT_MAX_S, ZEIT_MAX_S))
}

// ── Die Phasen — Tag und Jahr als rollende Bruchteile ─────────────────

/// Prüft die Zeit-Achse und liefert (Tag-Phase, Jahres-Phase) in [0, 1).
pub fn phasen(zeit_s: f64, s: &Satz) -> Result<(f64, f64), String> {
    s.pruefen()?;
    if !zeit_s.is_finite() || zeit_s.abs() > ZEIT_MAX_S {
        return Err(format!(
            "weltuhr: Zeit muss zwischen -{ZEIT_MAX_S:.0} und {ZEIT_MAX_S:.0} Sekunden liegen"
        ));
    }
    let tage = zeit_s / s.tag_s;
    let tag_phase = tage.rem_euclid(1.0);
    let jahre = zeit_s / (s.tag_s * s.jahres_tage);
    let jahres_phase = jahre.rem_euclid(1.0);
    Ok((tag_phase, jahres_phase))
}

/// Die Sonne an der Horizontkugel: Richtung (zum Licht hin, einheitslang,
/// x=Ost, y=Oben, z=Nord), Höhe als Sinus des Elevationswinkels und die
/// beiden Phasen, die sie gerade zeigt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sonne {
    pub richtung: [f64; 3],
    pub hoehe: f64,
    pub tag_phase: f64,
    pub jahres_phase: f64,
}

impl Sonne {
    /// Tag ist, wenn die Sonne über dem Horizont steht.
    pub fn tag(&self) -> bool {
        self.hoehe > 0.0
    }
}

/// Standard-Drehung des Äquatorsystems ins Horizontsystem — nur Sinus-
/// und Kosinusprodukte der drei Winkel (keine Umkehrfunktion, kein libm):
///
/// ```text
/// ost  = −cos δ · sin H
/// noerd = sin δ · cos φ − cos δ · cos H · sin φ
/// oben = sin δ · sin φ + cos δ · cos H · cos φ
/// ```
///
/// mit Stundenwinkel `H = 2π·(Tag-Phase − ½)` (Mittag bei ½), Deklination
/// `δ = ε · sin(2π·Jahres-Phase)` (Frühjahrs-Tagundnachtgleiche bei 0)
/// und Breite `φ`. Das Ergebnis ist ein Einheitsvektor.
pub fn sonne(zeit_s: f64, s: &Satz) -> Result<Sonne, String> {
    let (tag_p, jahre_p) = phasen(zeit_s, s)?;
    let stunden = std::f64::consts::TAU * (tag_p - HALB_TAG);
    let dekl = s.neigung.to_radians() * sinus(std::f64::consts::TAU * jahre_p)?;
    let (sin_h, cos_h) = sinus_kosinus(stunden)?;
    let (sin_d, cos_d) = sinus_kosinus(dekl)?;
    let (sin_b, cos_b) = sinus_kosinus(s.breite.to_radians())?;
    let ost = -(cos_d * sin_h);
    let noerd = sin_d * cos_b - cos_d * cos_h * sin_b;
    let oben = sin_d * sin_b + cos_d * cos_h * cos_b;
    Ok(Sonne {
        richtung: [ost, oben, noerd],
        hoehe: oben,
        tag_phase: tag_p,
        jahres_phase: jahre_p,
    })
}

// ── Die Jahreszeit — Name, Phase, Wärme ───────────────────────────────

/// Die vier Namen in Uhrreihenfolge (index 0..3).
pub const NAMEN: [&str; 4] = ["fruehling", "sommer", "herbst", "winter"];

/// Der Stand im Jahr: Viertel-Index, Phase innerhalb des Viertels und
/// die Wärme −1..=1 (Sinus über die Jahresphase: 0 am Frühjahrs-Anfang,
/// +1 zur Sommersonnenwende, −1 zur Wintersonnenwende).
#[derive(Clone, Copy, Debug)]
pub struct Zeichen {
    pub index: u32,
    pub name: &'static str,
    pub phase: f64,
    pub waerme: f64,
    pub jahres_phase: f64,
}

pub fn jahreszeit(zeit_s: f64, s: &Satz) -> Result<Zeichen, String> {
    let (_, jahre_p) = phasen(zeit_s, s)?;
    let viertel = jahre_p * 4.0;
    let index = (viertel.floor() as i64).clamp(0, 3) as u32;
    let phase = viertel - index as f64;
    let waerme = sinus(std::f64::consts::TAU * jahre_p)?;
    Ok(Zeichen {
        index,
        name: NAMEN[index as usize],
        phase,
        waerme,
        jahres_phase: jahre_p,
    })
}

// ── Das Kleid — vier Zeltgewichte, nahtlos überlappend ────────────────

/// Die saisonale Einfärbung: je Saison ein Zelt-Gewicht (Dreieck über
/// die eigene Viertels-Mitte, an den Grenzen teilt die Nachbardose
/// exakt — die Gewichte summieren sich immer zu 1), dazu Wärme und
/// Index. Alles reine Addition, Subtraktion, Multiplikation.
#[derive(Clone, Copy, Debug)]
pub struct Kleid {
    pub gewichte: [f64; 4],
    pub waerme: f64,
    pub index: u32,
}

pub fn kleid(zeit_s: f64, s: &Satz) -> Result<Kleid, String> {
    let z = jahreszeit(zeit_s, s)?;
    let jp = z.jahres_phase;
    let mut gewichte = [0.0; 4];
    for (i, slot) in gewichte.iter_mut().enumerate() {
        let mitte = (i as f64 + 0.5) * 0.25;
        let abstand = (jp - mitte).abs();
        let abstand = if abstand > 0.5 {
            1.0 - abstand
        } else {
            abstand
        };
        let w = 1.0 - 4.0 * abstand;
        *slot = if w > 0.0 { w } else { 0.0 };
    }
    Ok(Kleid {
        gewichte,
        waerme: z.waerme,
        index: z.index,
    })
}

// ── Der Himmel — Farbe aus Sonnenhöhe und Jahreswärme ─────────────────

/// Weiche Treppeneinblendung `3a² − 2a³` (dieselbe Hauskurve wie beim
/// Wert-Rauschen der Wetterkarte).
fn glatte(a: f64) -> f64 {
    a * a * (3.0 - 2.0 * a)
}

fn misch(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Die lineare Himmelsfarbe (0..1 je Kanal) — Nachtpflaume, Dämmer-
/// rot am Horizontstreifen, Taghimmel zwischen kühler Winter- und
/// warmer Sommermischung. Die Rampen sitzen auf dem Sinus der
/// Sonnenhöhe, darum rollt der Übergang über Mitternacht und
/// Jahresende nahtlos.
pub fn himmelsfarbe(zeit_s: f64, s: &Satz) -> Result<[f64; 3], String> {
    let so = sonne(zeit_s, s)?;
    let waerme = sinus(std::f64::consts::TAU * so.jahres_phase)?;
    let tag = glatte(((so.hoehe + 0.12) / 0.30).clamp(0.0, 1.0));
    let daemmer = 1.0 - (so.hoehe.abs() / 0.12).clamp(0.0, 1.0);
    let kalt = [0.60, 0.66, 0.78];
    let warm = [0.47, 0.66, 0.88];
    let m = (waerme + 1.0) * 0.5;
    let nacht = [0.030, 0.045, 0.095];
    let rot = [0.82, 0.42, 0.24];
    let mut c = [0.0; 3];
    for k in 0..3 {
        let himmel = misch(kalt[k], warm[k], m);
        let grund = misch(nacht[k], himmel, tag);
        c[k] = misch(grund, rot[k], daemmer * (0.35 + 0.65 * tag) * 0.55);
    }
    for v in &mut c {
        *v = v.clamp(0.0, 1.0);
    }
    Ok(c)
}

// ── Das Farbkleid der PCG-Welt ────────────────────────────────────────

/// Mischgewichte der vier Saisons über ein Wertefeld (f32-Konstanten-
/// Satz je Saison), f64-Gewichte auf f32 gezogen — bitfeste Arithmetik.
fn mische_saison(gewichte: &[f64; 4], werte: [f32; 4]) -> f32 {
    let mut summe = 0.0f32;
    for i in 0..4 {
        summe += werte[i] * gewichte[i] as f32;
    }
    summe
}

/// Sättigung, Helligkeit und Kanal-Gewinne je Saison (Frühling, Sommer,
/// Herbst, Winter) — bewusst gesetzte Regie-Werte: Frühling frischt
/// auf, Sommer wärmt und hellt, Herbst färbt Gold, Winter bleicht kühl
/// aus. Alle Werte nahe 1 — das Kleid dämpft die Welt, es ersetzt sie
/// nicht.
const SATT: [f32; 4] = [1.04, 1.06, 1.00, 0.55];
const HELL: [f32; 4] = [1.00, 1.06, 0.98, 0.92];
const GR: [f32; 4] = [1.00, 1.03, 1.12, 0.94];
const GG: [f32; 4] = [1.08, 1.02, 0.95, 0.97];
const GB: [f32; 4] = [0.96, 0.94, 0.78, 1.08];

/// Lineares RGBA-Farbfeld (PCG-Layer, Streu-Palette, Blatt-Texel) im
/// Gewichte des Kleides neu anziehen: Entsättigung mischt gegen die
/// Luminanz, dann Kanal-Gewinn, dann Helligkeit — nur `+ - *`, auf
/// jeder Maschine bitgleich. Alpha bleibt, wie es war.
pub fn farbe_kleiden(farbe: [f32; 4], k: &Kleid) -> [f32; 4] {
    let saettigung = mische_saison(&k.gewichte, SATT);
    let helligkeit = mische_saison(&k.gewichte, HELL);
    let rot = mische_saison(&k.gewichte, GR);
    let gruen = mische_saison(&k.gewichte, GG);
    let blau = mische_saison(&k.gewichte, GB);
    let (r, g, b) = (farbe[0], farbe[1], farbe[2]);
    let grau = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let kleid = |base: f32, gewinn: f32| {
        let gemischt = grau + (base - grau) * saettigung;
        (gemischt * gewinn * helligkeit).clamp(0.0, 1.0)
    };
    [kleid(r, rot), kleid(g, gruen), kleid(b, blau), farbe[3]]
}

// ── Die Türen — zustandslos wie beim Meer ─────────────────────────────

fn satz_aus(args: &Value) -> Result<Satz, String> {
    let vorgabe = Satz::default();
    let s = Satz {
        tag_s: zahl(args, "tag_s", vorgabe.tag_s)?,
        jahres_tage: zahl(args, "jahres_tage", vorgabe.jahres_tage)?,
        breite: zahl(args, "breite", vorgabe.breite)?,
        neigung: zahl(args, "neigung", vorgabe.neigung)?,
        start_s: zahl(args, "start_s", vorgabe.start_s)?,
        faktor: vorgabe.faktor,
    };
    s.pruefen()?;
    Ok(s)
}

fn zeit_aus(args: &Value) -> Result<f64, String> {
    let zeit = zahl(args, "zeit", 0.0)?;
    if !zeit.is_finite() || zeit.abs() > ZEIT_MAX_S {
        return Err(format!(
            "weltuhr: Zeit muss zwischen -{ZEIT_MAX_S:.0} und {ZEIT_MAX_S:.0} Sekunden liegen"
        ));
    }
    Ok(zeit)
}

fn sonne_wert(so: &Sonne) -> Value {
    json!({
        "x": so.richtung[0],
        "y": so.richtung[1],
        "z": so.richtung[2],
        "hoehe": so.hoehe,
        "tag": so.hoehe > 0.0,
        "tag_phase": so.tag_phase,
        "jahres_phase": so.jahres_phase,
    })
}

/// Hängt die Weltuhr an die Naht — fünf Türen unter `weltuhr.`, alle
/// zustandslos, alle Zwillinge bitgleich.
pub fn register_weltuhr_tools(seam: &mut Seam) {
    let satz_schema = json!({ "typ": "object", "felder": {
        "zeit": { "typ": "number" },
        "tag_s": { "typ": "number" },
        "jahres_tage": { "typ": "number" },
        "breite": { "typ": "number" },
        "neigung": { "typ": "number" }
    } });
    seam.register(
        ToolSpec::new(
            "weltuhr.abfrage",
            "Die ganze Weltlage zur Zeit (M18 Kiste 1, die Weltuhr): 'zeit' (Weltsekunden, Betrag bis 366 Tage), Uhrsatz optional ueberschrieben ('tag_s' Sekunden je Tag Vorgabe 86400, 'jahres_tage' 1..=366 Vorgabe 360, 'breite' ±90 Grad Vorgabe 52, 'neigung' 0..=45 Grad Vorgabe 23.44) — meldet 'sonne' (Richtung x=Ost/y=Oben/z=Nord, einheitslang, zum Licht hin; 'hoehe' als Sinus der Erhebung; 'tag' ab Sonnenaufgang), 'jahreszeit' (index, name, phase, waerme −1..=1), 'himmel' (lineare Himmelsfarbe rot/gruen/blau) und 'kleid' (Gewichte der vier Saisons, summieren zu 1) samt 'stempel' ueber alle Zahlen — zustandslos wie das Meer: zweimal gleiche Parameter, zweimal bitgleiche Welt",
            satz_schema.clone(),
        ),
        |args| {
            let zeit = zeit_aus(&args)?;
            let s = satz_aus(&args)?;
            let so = sonne(zeit, &s)?;
            let z = jahreszeit(zeit, &s)?;
            let k = kleid(zeit, &s)?;
            let h = himmelsfarbe(zeit, &s)?;
            let werte = [
                so.richtung[0],
                so.richtung[1],
                so.richtung[2],
                so.hoehe,
                so.tag_phase,
                so.jahres_phase,
                z.phase,
                z.waerme,
                h[0],
                h[1],
                h[2],
                k.gewichte[0],
                k.gewichte[1],
                k.gewichte[2],
                k.gewichte[3],
            ];
            Ok(json!({
                "zeit": zeit,
                "satz": s.wert(),
                "sonne": sonne_wert(&so),
                "jahreszeit": {
                    "index": z.index, "name": z.name,
                    "phase": z.phase, "waerme": z.waerme,
                },
                "himmel": { "rot": h[0], "gruen": h[1], "blau": h[2] },
                "kleid": {
                    "fruehling": k.gewichte[0], "sommer": k.gewichte[1],
                    "herbst": k.gewichte[2], "winter": k.gewichte[3],
                },
                "stempel": hex16(stempel(&werte)),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "weltuhr.sonnenstand",
            "Nur der Sonnenstrahl der Weltuhr (M18 Kiste 1): Richtung (x=Ost, y=Oben, z=Nord, einheitslang, zum Licht hin), 'hoehe' als Sinus der Erhebung, 'tag' und die beiden Phasen — der Lichtwinkel, den Himmel und Schatten gemeinsam tragen; Argumente wie `weltuhr.abfrage`, zustandslos, Zwillinge bitgleich",
            satz_schema.clone(),
        ),
        |args| {
            let zeit = zeit_aus(&args)?;
            let s = satz_aus(&args)?;
            let so = sonne(zeit, &s)?;
            Ok(sonne_wert(&so))
        },
    );
    seam.register(
        ToolSpec::new(
            "weltuhr.jahreszeit",
            "Der Stand im Jahr der Weltuhr (M18 Kiste 1): 'index' 0..=3 (fruehling, sommer, herbst, winter), 'name', 'phase' im Viertel 0..=1, 'waerme' −1..=1 (Sinus der Jahresphase) und die vier 'kleid'-Gewichte, die sich an den Viertels-Grenzen zu 1 überlappen — Argumente wie `weltuhr.abfrage`, zustandslos, Zwillinge bitgleich",
            satz_schema.clone(),
        ),
        |args| {
            let zeit = zeit_aus(&args)?;
            let s = satz_aus(&args)?;
            let z = jahreszeit(zeit, &s)?;
            let k = kleid(zeit, &s)?;
            Ok(json!({
                "index": z.index, "name": z.name,
                "phase": z.phase, "waerme": z.waerme,
                "kleid": {
                    "fruehling": k.gewichte[0], "sommer": k.gewichte[1],
                    "herbst": k.gewichte[2], "winter": k.gewichte[3],
                },
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "weltuhr.himmelsfarbe",
            "Die lineare Himmelsfarbe der Weltuhr (M18 Kiste 1): rot/gruen/blau 0..=1 — Nachtpflaume, Dämmerrot am Horizontstreifen, Taghimmel zwischen kühler Winter- und warmer Sommermischung; Rampen auf dem Sonnenhöhen-Sinus, darum nahtlos über Mitternacht und Jahresende. Speist die Fenster-Klarfarbe, wenn das Projekt 'weltuhr.stellung' traegt. Argumente wie `weltuhr.abfrage`, zustandslos, Zwillinge bitgleich",
            satz_schema.clone(),
        ),
        |args| {
            let zeit = zeit_aus(&args)?;
            let s = satz_aus(&args)?;
            let h = himmelsfarbe(zeit, &s)?;
            Ok(json!({ "rot": h[0], "gruen": h[1], "blau": h[2] }))
        },
    );
    seam.register(
        ToolSpec::new(
            "weltuhr.farbkleid",
            "PCG-Farbe im Jahreskleid (M18 Kiste 1): 'farbe' als Liste dreier oder vier Zahlen 0..=1 (linear RGBA, Alpha bleibt) zur 'zeit' und im Uhrsatz — Entsättigung mischt gegen die Luminanz, Kanal-Gewinn und Helligkeit folgen, Winter bleicht kühl aus, Herbst faerbt Gold, nur `+ - *`, Zwillinge bitgleich. So erreicht die Weltuhr die Streu-Palette und das Farbblatt der Gelaende-Erzeugung",
            json!({ "typ": "object", "felder": {
                "farbe": {},
                "zeit": { "typ": "number" },
                "tag_s": { "typ": "number" },
                "jahres_tage": { "typ": "number" },
                "breite": { "typ": "number" },
                "neigung": { "typ": "number" }
            } }),
        ),
        |args| {
            let zeit = zeit_aus(&args)?;
            let s = satz_aus(&args)?;
            let liste = args
                .get("farbe")
                .and_then(|v| v.as_array())
                .ok_or("weltuhr: 'farbe' braucht eine Liste aus Zahlen")?;
            if liste.is_empty() || liste.len() > 4 {
                return Err("weltuhr: 'farbe' braucht drei oder vier Zahlen".into());
            }
            let mut rgba = [0.0f32; 4];
            for (wert, slot) in liste.iter().zip(rgba.iter_mut()) {
                let f = wert
                    .as_f64()
                    .ok_or("weltuhr: Farbkanal ist keine Zahl")?;
                if !f.is_finite() {
                    return Err("weltuhr: Farbkanal nicht endlich".into());
                }
                *slot = f as f32;
            }
            if liste.len() == 3 {
                rgba[3] = 1.0;
            }
            let k = kleid(zeit, &s)?;
            let [r, g, b, a] = farbe_kleiden(rgba, &k);
            Ok(json!({
                "farbe": [r, g, b, a],
                "index": k.index, "name": NAMEN[k.index as usize],
            }))
        },
    );
}

/// Der Deskriptor der Weltuhr-Stufe: alle Türen unter `weltuhr.`.
pub fn weltuhr_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-weltuhr".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "weltuhr.".into(),
        summary: "Deterministische Weltuhr: eine Zeitfunktion aus Weltsekunden \
                  backt Sonnenstrahl, Himmelsfarbe, Jahreszeit und PCG-Farbkleid \
                  — nahtlos über Tag, Nacht und Jahr, zustandslos wie das Meer, \
                  auf jeder Maschine bitgleich"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `weltuhr.*`-Türen. Reine
/// Rechnungen ohne eigenen Zustand — die Uhrstellung wandert im
/// Projekt-Blatt, die Türen sehen nur Zeit und Satz.
pub struct WeltuhrPlugin {
    desc: PluginDescriptor,
}

impl WeltuhrPlugin {
    pub fn new() -> Self {
        Self {
            desc: weltuhr_descriptor(),
        }
    }
}

impl Default for WeltuhrPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for WeltuhrPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_weltuhr_tools(&mut seam);
        // Kiste UE8: die Weltuhr bekommt ein Gesicht. Sie ist die einzige
        // lebig wirkende Look-Einstellung (Himmelsfarbe + Sonnenrichtung),
        // erreichbar über dieselben Türen wie die Agentin — keine neue Tür,
        // kein zweiter Wahrheitsweg (ADR-0001, ADR-0007).
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "weltuhr".into(),
                title: "Welt & Licht".into(),
                capabilities: vec![
                    "project.cfg.get".into(),
                    "project.cfg.set".into(),
                    "project.cfg.unset".into(),
                    "weltuhr.abfrage".into(),
                ],
                default_visible: false,
            },
        )?;
        Ok(())
    }
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn welt(name: &str) -> crate::EditorContext {
        let ordner = std::env::temp_dir().join(format!("re-weltuhr-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        crate::EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }

    fn vorlage() -> Satz {
        Satz::default()
    }

    fn jahreslaenge(s: &Satz) -> f64 {
        s.tag_s * s.jahres_tage
    }

    #[test]
    fn phasen_rollen_aufs_jahr_bitgenau() {
        // Wo die Jahresphase umrollt, treffen sich beide Enden exakt:
        // die Sonnenlage am Jahresanfang und nach einem vollen Jahr.
        let s = vorlage();
        let a = sonne(0.0, &s).unwrap();
        let b = sonne(jahreslaenge(&s), &s).unwrap();
        assert_eq!(a.richtung[0].to_bits(), b.richtung[0].to_bits());
        assert_eq!(a.richtung[1].to_bits(), b.richtung[1].to_bits());
        assert_eq!(a.richtung[2].to_bits(), b.richtung[2].to_bits());
        // Auch die Farbe und das Kleid kehren aufs gleiche Wort zurück.
        let fa = himmelsfarbe(0.0, &s).unwrap();
        let fb = himmelsfarbe(jahreslaenge(&s), &s).unwrap();
        for k in 0..3 {
            assert_eq!(fa[k].to_bits(), fb[k].to_bits(), "Kanal {k}");
        }
        let ka = kleid(0.0, &s).unwrap();
        let kb = kleid(jahreslaenge(&s), &s).unwrap();
        for i in 0..4 {
            assert_eq!(ka.gewichte[i].to_bits(), kb.gewichte[i].to_bits());
        }
    }

    #[test]
    fn sonnenweg_ist_stetig() {
        // Nahtlos heißt: zwischen zwei Sekunden bewegt sich der Strahl
        // kaum — nirgends darf die Kurve springen, auch nicht um
        // Mitternacht (Phase 0) und Jahresende.
        let s = vorlage();
        let jahre = jahreslaenge(&s);
        for start in [0.0, jahre / 2.0, jahre - 1.0] {
            let a = sonne(start, &s).unwrap();
            let b = sonne((start + 1.0) % jahre, &s).unwrap();
            let schritt = (a.richtung[0] - b.richtung[0]).abs()
                + (a.richtung[1] - b.richtung[1]).abs()
                + (a.richtung[2] - b.richtung[2]).abs();
            assert!(schritt < 5e-4, "Sprung {schritt} bei {start}");
        }
    }

    #[test]
    fn mittag_und_mitternacht_treffen_sich_nicht() {
        // Zur Tagundnachtgleiche (Jahresphase ~0) steht die Mittagssonne
        // auf 52° Breite bei rund 38° — sin = 0.616 — und Mitternacht
        // spiegelverkehrt darunter.
        let s = vorlage();
        let mittag = sonne(43_200.0, &s).unwrap();
        let mitternacht = sonne(86_400.0, &s).unwrap();
        assert!(
            (mittag.hoehe - 0.6157).abs() < 0.02,
            "Mittagshoehe {}",
            mittag.hoehe
        );
        assert!(
            mitternacht.hoehe < -0.5,
            "Mitternacht {}",
            mitternacht.hoehe
        );
        assert!(!mitternacht.tag(), "Mitternacht darf nicht Tag sein");
    }

    #[test]
    fn polartag_klemmt_die_sonne_ueber_den_horizont() {
        // 66.6° Breite (knapp jenseits des Polarkreises), Sommersonnenwende
        // (Jahresphase exakt ¼), Mitternacht: der Strahl bleibt knapp
        // über der Kante — die Geometrie der Drehung, nicht ein
        // gemogeltes Vorzeichen.
        let s = Satz {
            breite: 66.6,
            start_s: 0.0,
            ..vorlage()
        };
        let sommer_nacht = jahreslaenge(&s) * 0.25;
        let so = sonne(sommer_nacht, &s).unwrap();
        assert!(so.hoehe > 0.0, "Polartag: hoehe {}", so.hoehe);
        assert!(so.hoehe < 0.02, "nur knapp ueber der Kante: {}", so.hoehe);
    }

    #[test]
    fn kleid_gewichte_summieren_zu_eins() {
        // Zelt an Zelt: an jedem Punkt des Jahres — auch genau auf der
        // Viertelsgrenze — summiert sich das Kleid zu 1 (±1e-12).
        let s = vorlage();
        let jahre = jahreslaenge(&s);
        for i in 0..=256 {
            let zeit = jahre * i as f64 / 256.0;
            let k = kleid(zeit, &s).unwrap();
            let summe: f64 = k.gewichte.iter().sum();
            assert!(
                (summe - 1.0).abs() <= 1e-12,
                "Summe {summe} bei Schritt {i}"
            );
        }
    }

    #[test]
    fn himmel_traegt_seine_tageszeit() {
        // Mittag: blauer Himmel (Blau deutlich über Rot). Mitternacht
        // tief unter dem Horizont: Nacht, dunkel und blau lastig — die
        // Rampe haengt am Hoehen-Sinus, nicht an der Uhrzeit.
        let s = vorlage();
        let mittag = himmelsfarbe(43_200.0, &s).unwrap();
        assert!(mittag[2] - mittag[0] > 0.2, "Taghimmel {mittag:?}");
        let nacht = himmelsfarbe(0.0, &s).unwrap();
        assert!(nacht.iter().sum::<f64>() < 0.4, "Nacht {nacht:?}");
        assert!(nacht[2] > nacht[0], "Nachtblau {nacht:?}");
        // Daemmerung am Horizontstreifen waermt vor dem Tag.
        let graupel = Satz {
            breite: 52.0,
            ..vorlage()
        };
        let aufgang = sonne(6.0 * 3600.0, &graupel).unwrap();
        let farbe = himmelsfarbe(6.0 * 3600.0, &graupel).unwrap();
        if aufgang.hoehe.abs() < 0.05 {
            assert!(farbe[0] > nacht[0] * 2.0, "Daemmerrot {farbe:?}");
        }
    }

    #[test]
    fn winter_bleicht_was_sommer_maelt() {
        // Das Kleid muss zeigen, was es sagt: mitten im Winter ist die
        // Spreizung der Kanäle (die Farbe selbst) klar kleiner als
        // mitten im Sommer — Entsättigung, kein Zufall.
        let s = vorlage();
        let jahre = jahreslaenge(&s);
        let gruen = [0.18f32, 0.42, 0.16, 1.0];
        let sommer = farbe_kleiden(gruen, &kleid(jahre * 0.25 + 43_200.0, &s).unwrap());
        let winter = farbe_kleiden(gruen, &kleid(jahre * 0.75 + 43_200.0, &s).unwrap());
        let spreizung = |c: [f32; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        assert!(
            spreizung([winter[0], winter[1], winter[2]])
                < spreizung([sommer[0], sommer[1], sommer[2]]),
            "winter {winter:?} sommer {sommer:?}"
        );
        assert_eq!(winter[3], gruen[3], "das Kleid laesst Alpha in Ruh");
    }

    #[test]
    fn weltzeit_speist_und_klemmt_am_jahr() {
        let s = Satz {
            start_s: 0.0,
            faktor: 120.0,
            ..vorlage()
        };
        assert_eq!(weltzeit(60.0, &s).unwrap().to_bits(), 7200.0f64.to_bits());
        assert_eq!(weltzeit(1e12, &s).unwrap(), ZEIT_MAX_S);
        assert_eq!(weltzeit(-1e12, &s).unwrap(), -ZEIT_MAX_S);
        let kaputt = Satz {
            breite: 91.0,
            ..vorlage()
        };
        assert!(weltzeit(1.0, &kaputt).is_err());
    }

    #[test]
    fn satz_liest_das_blatt() {
        let s = Satz::aus_wert(&json!({ "breite": 10.0, "faktor": 4.0 })).unwrap();
        assert_eq!(s.breite, 10.0);
        assert_eq!(s.faktor, 4.0);
        assert_eq!(s.tag_s, TAGE_SEK, "unbenannte Felder bleiben Vorgabe");
        assert!(Satz::aus_wert(&json!({ "breite": "nordpol" })).is_err());
        assert!(Satz::aus_wert(&json!("keim objekt")).is_err());
        assert!(Satz::aus_wert(&json!({ "jahres_tage": 400.0 })).is_err());
    }

    #[test]
    fn tuer_zwillinge_bitgleich() {
        let ctx = welt("m18-zwilling");
        let a = json!({ "zeit": 5_000_000.0, "breite": 35.0 });
        let x = ctx.call("weltuhr.abfrage", a.clone()).unwrap();
        let y = ctx.call("weltuhr.abfrage", a).unwrap();
        assert_eq!(x, y, "Zwillinge mussten bitgleich sein");
        assert_eq!(x["stempel"], y["stempel"]);
    }

    #[test]
    fn tuer_parity_mit_dem_kern() {
        // Tür == Kern, auf dasselbe Bit.
        let ctx = welt("m18-parity");
        let s = vorlage();
        let zeit = 12_345_678.0;
        let v = ctx
            .call("weltuhr.sonnenstand", json!({ "zeit": zeit }))
            .unwrap();
        let so = sonne(zeit, &s).unwrap();
        assert_eq!(v["x"].as_f64().unwrap().to_bits(), so.richtung[0].to_bits());
        assert_eq!(v["y"].as_f64().unwrap().to_bits(), so.richtung[1].to_bits());
        assert_eq!(v["z"].as_f64().unwrap().to_bits(), so.richtung[2].to_bits());
        assert_eq!(v["hoehe"].as_f64().unwrap().to_bits(), so.hoehe.to_bits());
        let f = ctx
            .call("weltuhr.himmelsfarbe", json!({ "zeit": zeit }))
            .unwrap();
        let h = himmelsfarbe(zeit, &s).unwrap();
        assert_eq!(f["rot"].as_f64().unwrap().to_bits(), h[0].to_bits());
        assert_eq!(f["gruen"].as_f64().unwrap().to_bits(), h[1].to_bits());
        assert_eq!(f["blau"].as_f64().unwrap().to_bits(), h[2].to_bits());
        let k = ctx
            .call(
                "weltuhr.farbkleid",
                json!({ "zeit": zeit, "farbe": [0.18, 0.42, 0.16] }),
            )
            .unwrap();
        let kleid_ist = kleid(zeit, &s).unwrap();
        let erwartet = farbe_kleiden([0.18, 0.42, 0.16, 1.0], &kleid_ist);
        let bekommen = k["farbe"].as_array().unwrap().clone();
        for (ist, soll) in bekommen.iter().zip(erwartet) {
            assert_eq!(ist.as_f64().unwrap().to_bits(), (soll as f64).to_bits());
        }
    }

    #[test]
    fn hueeter_wehren_unfug() {
        let ctx = welt("m18-hueter");
        assert!(ctx
            .call("weltuhr.abfrage", json!({ "zeit": 31_622_401.0 }))
            .is_err());
        assert!(ctx
            .call("weltuhr.abfrage", json!({ "zeit": 1e300 }))
            .is_err());
        assert!(ctx
            .call("weltuhr.abfrage", json!({ "breite": 91.0 }))
            .is_err());
        assert!(ctx
            .call("weltuhr.abfrage", json!({ "neigung": 60.0 }))
            .is_err());
        assert!(ctx
            .call("weltuhr.abfrage", json!({ "tag_s": 0.0 }))
            .is_err());
        assert!(ctx
            .call("weltuhr.abfrage", json!({ "jahres_tage": 500.0 }))
            .is_err());
        assert!(ctx
            .call("weltuhr.abfrage", json!({ "zeit": "mittag" }))
            .is_err());
        assert!(ctx
            .call("weltuhr.farbkleid", json!({ "farbe": [] }))
            .is_err());
        assert!(ctx
            .call("weltuhr.farbkleid", json!({ "farbe": "gruen" }))
            .is_err());
        assert!(ctx
            .call(
                "weltuhr.farbkleid",
                json!({ "farbe": [0.1, 0.2, 0.3, 0.4, 0.5] })
            )
            .is_err());
        assert!(ctx
            .call("weltuhr.farbkleid", json!({ "farbe": [0.1, 0.2, "blau"] }))
            .is_err());
    }

    #[test]
    fn goldstempel_sitzen() {
        // Festgenagelt aus dem ersten ehrlichen Lauf dieser Maschine
        // (2026-12-17, x86_64): die Abfrage der Standardwelt um
        // Mitternacht an der Winterschwelle (Tag 270 von 360) — bitfür
        // alle Zeiten.
        const GOLD_ABFAGE: &str = "1ee9ac5b5347cf30";
        const GOLD_SONNE: &str = "928f3eee0f7fd91b";
        let ctx = welt("m18-gold");
        let v = ctx
            .call("weltuhr.abfrage", json!({ "zeit": 23_328_000.0 }))
            .unwrap();
        assert_eq!(v["stempel"].as_str().unwrap(), GOLD_ABFAGE);
        let s = sonne(23_328_000.0, &vorlage()).unwrap();
        let st = stempel(&[s.richtung[0], s.richtung[1], s.richtung[2], s.hoehe]);
        assert_eq!(hex16(st), GOLD_SONNE);
    }
}
