//! M14 Kiste 5d — Wetterbrücke: die Wetterkarte treibt den Sturm.
//!
//! **Ehrliche Bilanz vorab:** die Roadmap-Box verlangt, dass M12-Wetterkarten
//! den Sturm-Parametersatz treiben. Ein M12-Wetterkarten-Kern existiert
//! NICHT (re-world kennt Terrain/PCG/Clipmap, kein Wetterfeld). Diese Kiste
//! landet deshalb die BRUECKE: eine deterministische, synthetische Wetterkarte
//! (Same statt Weltenzeugung) plus die geschlossenen Lösungen
//! Karte→Wind→Sturm→Meer-Parametersatz. Die Folge-Box 5d ist ebenfalls
//! gelandet: die Karte→Schiff-Driftkette (`karte_schiff_kette`, Tür
//! `meer.wetter_drift`) — `see_schwimmen` mit zeitveränderlichem Wind,
//! die Wetterkarte steuert die Lesestufe je Intervall durch
//! Blatt-Neuverbereitung. Und das Schiff fährt jetzt selbst: die
//! Segelkette [`karte_segl_kette`] mit Segelpolare [`segel_kraft`] —
//! scheinbarer Wind, No-Go-Zone, Kiel und Wasserwiderstand statt
//! vorgespieltem Schub (Tür-Block `segl`). Mit dem `autosteur`-Block
//! wird der Kurs zum Zustand: [`kreuz_soll`] wählt je Takt den
//! Zweckkurs und, hoch am Wind, den Am-Wind-Kreuzzug — das Ruder hält
//! den Bug mit [`Autopilot::steuergang`] drauf, und das Schiff kreuzt
//! Schläge um Schläge gegen den Wind. Und der Wind selbst wechselt:
//! [`WindWechsel`] (Tür-Block `wind_wechsel`) dreht den gelesenen Wind
//! langsam mit der Weltuhr — langsam genug, dass ein Seemann reagieren
//! kann — und spannt eine Grundschicht darunter: Höhe wird zu Wind,
//! Zeit wird zu Wetter. Die reine Tür `meer.wetter_wind` ist der
//! Windmesser: wie der Wind später weht und wie er über die Höhen
//! steht. Der DAUER-Box „Wetterkarte als Welt-
//! beschreibung" ist der erste Schlag gelandet: der optionale
//! `welt`-Block am Kartenrahmen (Weltatlas [`WeltAtlas`]) liest das
//! Klima aus der Feature-Regel der Weltenzeugung — demselben
//! Rauschfeld `pcg::feld`, das die Schichtsait aus dem Weltdokument
//! koellt — statt aus gesaeter Synthetik; die vier `meer.wetter*`-
//! Tueren speisen sich davon ohne weitere Umwege. Seit dem zweiten
//! Schlag ist der Atlas mehrschichtig (`welt.schichten`: Regeln mit
//! eigenem Keim und Klima-Gewicht) und die echte M12-Kartenregel hat
//! Autoritaet: referenziert eine Schichtregel eine Karte, herrscht
//! ihre Zelle innerhalb des Kartenumfangs; draußen und ohne Karte
//! weiter das Rauschfeld. Die Gischt-/
//! Naesse-Speisung aus 5b/5c-Daten bleibt als Nachfolge-Kasten
//! registriert.
//!
//! Hauskonventionen dieser Kiste: alles f64, Grundrechenarten plus `sqrt`
//! und die Hausfunktionen [`crate::meer`] (`sinus_kosinus`, `kosinus`,
//! `exponentiell`, `sturm_setzung`); Zeilenmajor; misch-Hash fuer das
//! Wert-Rauschen. Die Türen sind zustandslos wie das Meer — jeder Aufruf
//! backt seine Wetterlage selbst, zweimal gleiche Parameter, zweimal
//! bitgleiche Ausgabe.
//!
//! Vereinfachungen, bewusst und dokumentiert:
//! * Kartendrift gradlinig in −x mit `zug` m/s (Mitt-Breiten-Doktrin —
//!   keine Erddrehung: Drift statt Coriolis-Kraft);
//! * Wind aus dem Druckgradienten via 90°-Drehung (`rot4`) mit
//!   Halbkugel-Vorzeichen — vereinfachte geostrophische Naeherung, die
//!   Isobarenparallele ohne Reibung;
//! * Ziel-Hs = HS_FAKTOR·u²/g (Phillips-Skalierung hs ∝ u²/g, Hausfaktor
//!   0.021 — grobe-See-Naeherung in geschlossener Form);
//! * die Tiefdruckzelle der Autoren-Tuer ist eine echte Gauß-Glocke
//!   (Haus-`exponentiell`), ihre Amplitude loest die Gradienten-Kette
//!   in geschlossener Form (Quadratische Wurzel) gegen den vorhandenen
//!   Hintergrundwind.

use re_agent::capability::ToolSpec;
use re_plugin::Seam;
use serde_json::{json, Value};

use crate::flachwasser::{ganzzahl, zahl, G, SCHRITTE_MAX};
use crate::meer::{exponentiell, see_abtasten, spektral_kachel, stempel, sturm_setzung, POS_MAX};
use crate::pcg::{feld, hex16, quant, schicht_keim};
use crate::schwimmen::{
    mitreißen, DriftErgebnis, RHO_WASSER, SENK_KOEFF, STROM_FAKTOR, ZIEH_KOEFF,
};
use re_physics::{Body, World, WorldCfg};
use re_render::clouds::CloudLayer;
use re_render::wolkenform::{wolken_bild, Wirbel, Wolkenwind};

/// Mittlerer Luftdruck der Karte (Pa) — die Normalatmosphaere.
pub const DRUCK_GRUND: f64 = 101_325.0;
/// Rausch-Ausschlag ums Grundmittel (Pa); das Ergebnis bleibt in
/// [Grund − Ampl, Grund + Ampl], normiert auf die Oktavengewichte.
pub const DRUCK_AMPL: f64 = 2_400.0;
/// Gewicht der feinen Oktave (Gitterabstand = Kart MASCHE).
pub const OKAW_FEIN_GEWEICHT: f64 = 0.35;
/// Saatversatz der feinen Oktave — dieselbe Saat, anderes Mischpult.
const SAAT_FEIN: u64 = 0x9E37_79B9_7F4A_7C15;
/// Eichung Druckgradient → Wind (m/s pro Pa/m), festgenagelt aus dem
/// ersten ehrlichen Lauf: das Standardfeld (kanten 16, laenge 2048,
/// samen 0x5ea1, zeit 0) mittelt damit 10,00 m/s (gemessen 2026-12-13:
/// 6,996327 m/s bei K_WIND 2,0 — lineares Hochziehen auf den Sollwert).
pub const K_WIND: f64 = 2.8586;
/// Kappungsgrenze des Windes (m/s) — Guard plus Klemmung mit Meldung.
pub const WIND_MAX: f64 = 40.0;
/// Phillips-Faktor der groben See: ziel_hs = HS_FAKTOR·u²/g.
pub const HS_FAKTOR: f64 = 0.021;
/// Kappungsgrenze der Ziel-Hs (Meter) — Grenze der Sturm-Tuer.
pub const HS_MAX: f64 = 20.0;
/// Vorgegebene Kartendrift (m/s in −x, Mitte-Breiten-Doktrin).
pub const ZUG_VORGABE: f64 = -8.0;
/// Halbausschlag des Welt-Klimabeitrags (Pa): das weltenfeste
/// Feature-Feld der Weltenzeugung neigt den Druck linear um
/// ±`K_KLIMA` — hohe Feldwerte (Gebirge) vertiefen das Tief,
/// tiefe (Meer) bauen Hoch. Bewusst vereinfachte Mittel-Regel
/// ohne Sonne und Jahreszeiten, als solche dokumentiert; die
/// Eichung (Halbausschlag 600 Pa) mittelt auf der Standardkarte
/// 7,8 m/s Klima-Wind (gemessen 2026-12-23, Raster 16×16 à 128 m,
/// ruhe 0) — handelbar im Band der K_WIND-Kalibrierung.
pub const K_KLIMA: f64 = 600.0;
/// Vorgabe-Atlas-Schicht — die Regel, aus der die Weltenzeugung
/// ihr Gelaende quellt.
pub const ATLAS_SCHICHT: &str = "gelaende";
/// Vorgabe-Oktaven des Atlasfelds (1..=6, wie `pcg::feld` sie nimmt).
pub const ATLAS_OKAVEN: u32 = 4;
/// Vorgabe-Anteil des driftenden Synthetik-Wetters, das auf dem
/// Klima reitet (0..=1) — 0 meint reine Welt, 1 das Feld von jeher.
pub const ATLAS_RUHE: f64 = 0.35;
/// Deckel der Schichtzahl im Mehrschicht-Atlas (zweiter Schlag der
/// DAUER-Box) — Autorenzahl, nicht Naturgesetz.
pub const ATLAS_MAX_SCHICHTEN: usize = 8;
/// Betrag-Kappe des Klima-Gewichts einer Atlas-Schicht — wie
/// `MAX_FAKTOR` der Dichte-Rezepte darf ein Autor maessig nachhelfen,
/// nicht umdekreten; negativ kehrt das Vorzeichen (Schicht als Hoch).
pub const ATLAS_GEWEICHT_MAX: f64 = 8.0;
/// Kraftfaktor der Segelfläche: `kraft = SEGEL_FAKTOR·flaeche·aw²·pol`
/// (≈ ½·ρ_Luft·C, als Hausfaktor zusammengefasst, dokumentierte
/// Mittel-Regel ohne aufwendige Aerodynamik).
pub const SEGEL_FAKTOR: f64 = 1.2;
/// Kosinus-Grenze der No-Go-Zone: bei `c >= SEGEL_NOGO` (Wind von
/// vorn, ca. 35°) lufft das Segel — keine Kraft. Gleiches gilt bei
/// `c <= −1` (Wind direkt von achtern), wo die Polare auf Null
/// ausläuft; der Gipfel liegt knapp hinter dem Raumwind.
pub const SEGEL_NOGO: f64 = 0.82;
/// Quadratischer Wasserwiderstand `reib = WASSER_REIB·v_rel²` (1/m) —
/// begrenzt die Fahrt auf etwa `sqrt(antrieb/WASSER_REIB)`.
pub const WASSER_REIB: f64 = 0.03;
/// Dämpfungsrate (1/s) des Kielforms: seitliche Fahrt RELATIV ZUM
/// Wasser wird mit dieser Rate herausgezogen (Mitreißer-Kern),
/// vorwärts darf sie stehen bleiben — das ist der Kiel.
pub const KIEL_SEITLICH: f64 = 8.0;
/// Wieviel der Seegang (Lesestufe 0..=1) von der Segelwirkung
/// schluckt (0..=1) — bei Stufe 1 ist das Segel gerefft.
pub const SEEGANG_DAMPF: f64 = 0.6;
/// Kosinus und Sinus des Kreuzwinkels (45°): `KREUZ_KOS = cos 45°`,
/// dieselbe Zahl für beide — die Am-Wind-Kurse entstehen durch eine
/// 45°-Drehung des reinen Vor-Wind-Kurses, also ohne jeden
/// Transzendenten (nur `+ - *`, die Wurzel steckt in der Konstante).
pub const KREUZ_KOS: f64 = std::f64::consts::FRAC_1_SQRT_2;
/// Marge, mit der ein Kreuzzug gehalten wird: erst wenn der andere
/// Bug den Zweck um mehr als diesen Kosinus-Vorteil besser bedient,
/// wird gewendet. Ohne Marge dithyrambisiert das Schiff auf der
/// Winkelhalbierenden des Ziels genau hin und her.
pub const KREUZ_MARGE: f64 = 0.05;
/// Vorgabe des Steuergangs (1/s): wie schnell das Ruder den Bug zum
/// Zweckkurs zieht — Blendfaktor je Sekunde, `kurs + gang·dt·(soll−kurs)`.
pub const STEUERGANG_VORGABE: f64 = 0.6;
/// Obergrenze der Drehrate (rad/s): 0.02 rad/s sind rund 69° pro Minute —
/// eine Seeänderung, die dem Seemann Zeit zum Reffen lässt. Die Drehung
/// hängt an der Weltuhr: alle auf demselben Meer sehen zur selben Zeit
/// denselben Wind. Vorzeichen: positiv dreht gegen den Uhrzeiger im
/// (x,z)-Plan.
pub const DREHRATE_MAX: f64 = 0.02;
/// Untergrenze des Bodenanteils: dicht überm Wasser muss der Wind noch
/// wehen (Spanne 0.05..=1) — die Reibung raubt der Grundschicht, nimmt
/// ihr aber nicht alles.
pub const BODENANTEIL_MIN: f64 = 0.05;
/// Vorgabe-Bodenanteil: 1 lässt den Wind ungeschwächt — der Wechsel tut
/// nur, was der Aufrufer ihm aufgibt (Wahl-Block-Doktrin).
pub const BODENANTEIL_VORGABE: f64 = 1.0;
/// Untergrenze der Grenzhöhe (m) — unter 10 m kann eine Grundschicht
/// nicht enden.
pub const GRAENZHOEHE_MIN: f64 = 10.0;
/// Obergrenze der Grenzhöhe (m) — höher als 5000 m reicht kein Segler.
pub const GRAENZHOEHE_MAX: f64 = 5000.0;
/// Vorgabe-Grenzhöhe (m), darüber bläst der volle Wind.
pub const GRAENZHOEHE_VORGABE: f64 = 500.0;
/// Kappe der Verdrehung (rad ≈ 69°): so weit darf der Wind zwischen
/// Wasser und Grenzhöhe zusätzlich drehen (Ekman-Verdrehung, vereinfacht).
pub const VERDREHUNG_MAX: f64 = 1.2;
/// Druck-Schwelle (Pa): unter ihr fängt die Karte an zu regnen —
/// die M17-Regenregel der Kopplung (Kiste 3, „Nasser Fels").
pub const REGEN_SCHWELLE: f64 = DRUCK_GRUND - 600.0;
/// Spanne von der Schwelle bis zum vollen Regen (Pa) — lineare Rampe
/// mit Klemmung nach oben und unten.
pub const REGEN_SPANNE: f64 = 1_200.0;
/// Sekunden eines Tages — die Zeit der Wetter-Türen läuft in Tagen.
pub const TAGE_SEK: f64 = 86_400.0;
/// Ober Grenze der Zeit-Achse (Tage). M18 Kiste 1 hob die Kappe von
/// 30 auf das Schaltjahr: die Weltuhr isst die Wetterkarte über volle
/// Jahreszeiten — nahtlos, ohne Zeit-Rolluick.
pub const ZEIT_MAX_TAGE: f64 = 366.0;
/// Gauß-Sigma der Tiefdruckzelle (Meter); ihre Mitte liegt genau
/// eine Sigma-Laenge oestlich des Ortes, dort steigt ihr Gradient am
/// staerksten — dort sitzt auch die Nachlese.
pub const ZELL_SIGMA: f64 = 200_000.0;
/// Eichkachel der Sturm-Lösung an jeder Satzstelle (wie bei
/// `meer.sturm`, nur kleiner — die Brücke rechnet an vielen Stellen).
const EICH_KANTEN: usize = 16;
/// Laenge der Eichkachel (Meter).
const EICH_LAENGE: f64 = 200.0;
/// Hochstzahl Schritte einer Parametersatz-Historie.
pub const SCHRITTE_REIHE_MAX: u64 = 4_096;
/// Traif-Soll der Autoren-Tuer (relative Abweichung).
pub const TRAIF_GRENZE: f64 = 0.1;
/// Vorgabe-Saat der Wetterkarte (wie beim Meer).
const SAMEN_VORGABE: u64 = 0x5ea1;

// ── Das Wert-Rauschen — misch-Hash auf grobem Gitter ─────────────────

/// Splitmix-Endstufe (Konstanten des Haus-`strom`) — bitwise, damit
/// jeder Kernel dasselbe Bitmuster sieht.
fn misch(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Knotenwert des Wert-Rauschens in [−1, 1] — reine Bitmischung,
/// kein libm, keine Plattform-Lune.
fn gitterwert(ix: i64, iz: i64, samen: u64) -> f64 {
    let gem = misch(
        samen
            ^ (ix as u64)
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .rotate_left(32)
            ^ (iz as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93),
    );
    (gem >> 11) as f64 * (2.0 / (1u64 << 53) as f64) - 1.0
}

/// Weiche Treppeneinblendung `3a² − 2a³` — macht das Gitter stoerfrei.
fn glatte(a: f64) -> f64 {
    a * a * (3.0 - 2.0 * a)
}

/// Wert-Rauschen in [−1, 1] bei Weltstelle (x, z) auf Gitterabstand
/// `raster` Meter: bilinear uber die vier Nachbarknoten, weich
/// eingewogen. Nur Division und Multiplikation — bitstabil.
fn wert_rauschen(x: f64, z: f64, raster: f64, samen: u64) -> f64 {
    let gx = x / raster;
    let gz = z / raster;
    let mut ix = gx as i64;
    let mut fx = gx - ix as f64;
    if fx < 0.0 {
        ix -= 1;
        fx += 1.0;
    }
    let mut iz = gz as i64;
    let mut fz = gz - iz as f64;
    if fz < 0.0 {
        iz -= 1;
        fz += 1.0;
    }
    let ax = glatte(fx);
    let az = glatte(fz);
    let n00 = gitterwert(ix, iz, samen);
    let n10 = gitterwert(ix + 1, iz, samen);
    let n01 = gitterwert(ix, iz + 1, samen);
    let n11 = gitterwert(ix + 1, iz + 1, samen);
    let un = n00 + (n10 - n00) * ax;
    let ob = n01 + (n11 - n01) * ax;
    un + (ob - un) * az
}

// ── Die Wetterlage — Druckfeld, Gradient, Wind, Ziel-Hs ──────────────

/// Der Kartenrahmen: alle Parameter, die waehrend eines Laufs gleich
/// bleiben (Raster, Saat, Drift, Halbkugel) — bindelt die Signaturen.
/// Mit `welt` liest das Feld das Klima aus der Feature-Regel der
/// Weltenzeugung statt aus gesaeter Synthetik (DAUER-Box „Wetterkarte
/// als Weltbeschreibung"); `None` laesst jede Zahl bitgleich zum
/// Stand vor dem Atlas.
#[derive(Clone, Debug)]
pub struct Rahmen {
    pub kanten: usize,
    pub laenge: f64,
    pub samen: u64,
    pub zug: f64,
    pub halbkugel: f64,
    /// Der optionale Regional-Atlas aus der Weltenzeugung.
    pub welt: Option<WeltAtlas>,
}

/// Die Karten-Herrschaft (zweiter Schlag der DAUER-Box „Wetterkarte
/// als Weltbeschreibung"): referenziert eine Schichtregel im Weltdoku
/// eine Steuerkarte (`karte`), so herrscht die Karte ueber das
/// Rauschfeld — innerhalb ihres Umfangs gilt ihr Zellwert, normiert
/// auf das Feldband [-0.5, 0.5] (derselbe Abtastweg wie das
/// Dichte-Rezept der Streusaat: naechste Zelle, scharfe Grenze).
/// Außerhalb des Umfangs liest weiter das Rauschfeld — die Karte
/// herrscht, wo sie Daten traegt, nicht ueber ihre Rander hinaus.
#[derive(Clone, Debug)]
pub struct KartenHerrschaft {
    leser: crate::pcg::KartenLeser,
    /// Normierungs-Spanne der Kartenwerte — Vorgabe: der eigene
    /// Wertevorrat der Karte; `norm` im Weltblock ueberschreibt.
    lo: f64,
    hi: f64,
}

impl KartenHerrschaft {
    /// Der normierte Wert an der Weltstelle — `None` außerhalb des
    /// Umfangs. Eine flache Karte (Spanne leer) meldet neutral 0.0:
    /// wo nichts zu unterscheiden ist, richtet die Schicht nichts aus.
    fn wert(&self, x: f64, z: f64) -> Option<f64> {
        let w = self.leser.abtast(x, z)? as f64;
        // Beide Randwerte sind endlich (Pruefung beim Aufbau) — eine
        // leere Spanne (flache Karte) richtet nichts aus: neutral 0.0.
        if self.hi <= self.lo {
            return Some(0.0);
        }
        Some(((w - self.lo) / (self.hi - self.lo) - 0.5).clamp(-0.5, 0.5))
    }
    /// Herrscht die Karte an dieser Stelle (liegt sie in ihrem Umfang)?
    fn herrscht(&self, x: f64, z: f64) -> bool {
        self.leser.abtast(x, z).is_some()
    }
}

/// Eine Schicht des Regional-Atlas: der Schicht-Keim der Weltenzeugung
/// mit eigenem Klima-Gewicht, und — wo die Schichtregel eine Karte
/// referenziert — die Karten-Herrschaft anstelle des Rauschfelds.
#[derive(Clone, Debug)]
pub struct AtlasSchicht {
    /// Der Schichtname im Weltdokument.
    pub name: String,
    /// Der Schicht-Keim der Weltenzeugung (`pcg::schicht_keim`).
    pub keim: u64,
    /// Oktaven des Feature-Felds (1..=6).
    pub okaven: u32,
    /// Beitrag des Feldwerts zur Klima-Summe (-8..=8); negativ kehrt
    /// das Vorzeichen — eine Schicht, die das Hoch baut statt des Tiefs.
    pub gewicht: f64,
    /// Die Karten-Herrschaft, wenn die Schichtregel eine Karte
    /// referenziert und die Autoritaet nicht abgeschaltet ist.
    pub karte: Option<KartenHerrschaft>,
}

impl AtlasSchicht {
    /// Der Feldwert der Schicht an der Weltstelle in [-0.5, 0.5]:
    /// innerhalb des Kartenumfangs aus der Karte, sonst aus dem
    /// Rauschfeld derselben Saat-Ableitung wie beim ersten Schlag.
    pub fn feld_wert(&self, x: f64, z: f64) -> Result<f64, String> {
        if let Some(h) = &self.karte {
            if let Some(v) = h.wert(x, z) {
                return Ok(v);
            }
        }
        feld(self.keim, self.okaven, x, z)
    }
}

/// Der Regional-Atlas (DAUER-Box „Wetterkarte als Weltbeschreibung"):
/// der Klima-Beitrag zum Druckfeld kommt aus den Feature-Regeln der
/// Weltenzeugung — demselben Rauschfeld [`crate::pcg::feld`], das die
/// generierte Welt liest, dessen Keim [`crate::pcg::schicht_keim`] aus
/// dem Weltdokument abgeleitet wird. Seit dem zweiten Schlag traegt der
/// Atlas eine Liste von Schichten (jeweils eigener Keim und Gewichte)
/// und laesst die echten M12-Kartenregeln herrschen. Das Feld steht
/// weltenfest (es driftet nicht); die driftende Synthetik reitet mit
/// dem Anteil `ruhe` darauf. Bewusste Vereinfachung der Klimaregel:
/// Feldwert hoch (= Gebirge) vertieft den Druck bis `K_KLIMA` Pa,
/// niedrig (= Meer) hoeht ihn — eine Mittelwert-Naeherung
/// (thermisches/orographisches Tief), keine Atmosphaerendynamik.
#[derive(Clone, Debug)]
pub struct WeltAtlas {
    /// Die Schichten des Atlas (1..=`ATLAS_MAX_SCHICHTEN`) — die
    /// Klima-Summe liest sie in Listenreihenfolge.
    pub schichten: Vec<AtlasSchicht>,
    /// Anteil des driftenden Synthetik-Wetters obenauf (0..=1).
    pub ruhe: f64,
}

impl WeltAtlas {
    /// Der Ein-Schicht-Atlas der alten Form — gewicht 1, keine
    /// Karten-Herrschaft, jede Zahl bitgleich zum ersten Schlag.
    pub fn eine_schicht(keim: u64, okaven: u32, ruhe: f64) -> Self {
        WeltAtlas {
            schichten: vec![AtlasSchicht {
                name: ATLAS_SCHICHT.to_string(),
                keim,
                okaven,
                gewicht: 1.0,
                karte: None,
            }],
            ruhe,
        }
    }
    /// Die Klima-Summe an der Weltstelle: die gewichteten Feldwerte der
    /// Schichten in Listenreihenfolge — bei einer Schicht vom Gewicht 1
    /// bitgleich zum Wert des ersten Schlags.
    pub fn klima(&self, x: f64, z: f64) -> Result<f64, String> {
        let mut summe = 0.0;
        for s in &self.schichten {
            summe += s.gewicht * s.feld_wert(x, z)?;
        }
        Ok(summe)
    }
}

/// Eine Tiefdruckzelle: Mittelpunkt und Amplitude (Pa) — die Glocke
/// hangt ortsfest, sie driftet nicht mit der Karte.
#[derive(Clone, Copy, Debug)]
pub struct Zelle {
    pub x: f64,
    pub z: f64,
    pub amp: f64,
}

/// Der Tiefdruck-Pegel einer Gauß-Glocke (Pa, negativer Beitrag):
/// −amp·exp(−r²/2σ²). Jenseits von drei Sigma Beitrag Null (Abbruch
/// der Naherung — dort liegt er unter jeder Nachweisgrenze).
fn zellen_beitrag(x: f64, z: f64, zelle: &Zelle) -> Result<f64, String> {
    let dx = x - zelle.x;
    let dz = z - zelle.z;
    let q = (dx * dx + dz * dz) / (2.0 * ZELL_SIGMA * ZELL_SIGMA);
    if q > 4.5 {
        return Ok(0.0);
    }
    Ok(-zelle.amp * exponentiell(-q)?)
}

/// Der Luftdruck (Pa) an der Weltstelle: zwei Oktaven Wert-Rauschen
/// (grob: acht Maschen pro Zelle des groben Gitters, fein: eine Masche,
/// Gewichte 1.0 / 0.35) ums Haus-Grundmittel; das Feld driftet mit
/// `zug` m/s in −x (Probe bei x − zug·zeit).
pub fn druck(x: f64, z: f64, zeit_s: f64, r: &Rahmen) -> Result<f64, String> {
    druck_voll(x, z, zeit_s, r, None).map(|t| t.0)
}

/// Druck samt Gradient (Pa, Pa/m) — central differenziert ueber eine
/// Masche; optional ueberlagert von einer Tiefdruckzelle.
fn druck_voll(
    x: f64,
    z: f64,
    zeit_s: f64,
    r: &Rahmen,
    zelle: Option<&Zelle>,
) -> Result<(f64, f64, f64), String> {
    let wert = probe(x, z, zeit_s, r, zelle)?;
    // Gradient: central auf der Maschenhalfte — background driftet mit,
    // die Zelle steht ortsfest (Autoren-Eingriff, keine Drift-Doktrin).
    let h = r.laenge / r.kanten as f64 * 0.5;
    let px1 = probe(x + h, z, zeit_s, r, zelle)?;
    let px0 = probe(x - h, z, zeit_s, r, zelle)?;
    let pz1 = probe(x, z + h, zeit_s, r, zelle)?;
    let pz0 = probe(x, z - h, zeit_s, r, zelle)?;
    let zwei_h = 2.0 * h;
    Ok((wert, (px1 - px0) / zwei_h, (pz1 - pz0) / zwei_h))
}

/// Der reine Druckwert (ohne Gradientenbuchhaltung): Ueberlagerung von
/// Hintergrund-Rauschen, optionalem Klima-Beitrag des Weltatlas und
/// optionalem Tiefdruck-Beitrag. Mit Atlas traegt die Synthetik nur
/// ihren Anteil `ruhe` bei (bei 0 faellt der Rauschterm ganz weg und
/// das Feld wird weltenfest); die Klima-Summe der Atlas-Schichten
/// (innerhalb eines Kartenumfangs herrscht die Karte) steht zuletzt
/// vor der Autoren-Zelle, damit der Weg ohne Atlas bitgleich zum alten
/// bleibt.
fn probe(x: f64, z: f64, zeit_s: f64, r: &Rahmen, zelle: Option<&Zelle>) -> Result<f64, String> {
    let xs = x - r.zug * zeit_s;
    let masche = r.laenge / r.kanten as f64;
    let n0 = wert_rauschen(xs, z, masche * 8.0, r.samen);
    let n1 = wert_rauschen(xs, z, masche, r.samen ^ SAAT_FEIN);
    let mut wert = DRUCK_GRUND
        + match &r.welt {
            None => DRUCK_AMPL * (n0 + OKAW_FEIN_GEWEICHT * n1) / (1.0 + OKAW_FEIN_GEWEICHT),
            Some(a) => {
                a.ruhe * DRUCK_AMPL * (n0 + OKAW_FEIN_GEWEICHT * n1) / (1.0 + OKAW_FEIN_GEWEICHT)
            }
        };
    if let Some(a) = &r.welt {
        wert -= 2.0 * K_KLIMA * a.klima(x, z)?;
    }
    if let Some(t) = zelle {
        wert += zellen_beitrag(x, z, t)?;
    }
    Ok(wert)
}

/// Der Wind (m/s) aus dem Druckgradienten: `wind = −K_WIND · rot4(grad)`
/// mit `rot4(vx, vz) = (halbkugel·vz, −halbkugel·vx)` — die 90°-Drehung
/// mit Vorzeichen (Nord-Kugel rechts, Sued-Kugel links): vereinfachte
/// geostrophische Naeherung, stromt parallel zu den Isobaren.
pub fn wind_aus_druck(gx: f64, gz: f64, halbkugel: f64) -> (f64, f64) {
    (-K_WIND * halbkugel * gz, K_WIND * halbkugel * gx)
}

/// Ziel-Hs (Meter) aus dem Windbetrag: HS_FAKTOR·u²/g, bei HS_MAX
/// gekappt (Phillips-Skalierung — Sturm macht Berge).
pub fn ziel_hs_aus_wind(wind_v: f64) -> f64 {
    let hs = HS_FAKTOR * wind_v * wind_v / G;
    if hs > HS_MAX {
        HS_MAX
    } else {
        hs
    }
}

/// Die ganze Wetterlage an einer Weltstelle: Wind (mit Kappungsmeldung)
/// und Ziel-Hs; `zelle` optional als Tiefdruck-Beitrag der Autoren-Tuer.
fn wetter_ort(
    x: f64,
    z: f64,
    zeit_s: f64,
    r: &Rahmen,
    zelle: Option<&Zelle>,
) -> Result<(f64, f64, f64, f64, f64, bool), String> {
    let (wert, gx, gz) = druck_voll(x, z, zeit_s, r, zelle)?;
    let (mut wx, mut wz) = wind_aus_druck(gx, gz, r.halbkugel);
    let roh = (wx * wx + wz * wz).sqrt();
    let gekappt = roh > WIND_MAX;
    if gekappt {
        let s = WIND_MAX / roh;
        wx *= s;
        wz *= s;
    }
    let v = (wx * wx + wz * wz).sqrt();
    Ok((wert, wx, wz, v, ziel_hs_aus_wind(v), gekappt))
}

/// Der Wind (m/s) an der Weltstelle — die M17-Tür: Der Szenen-Stapel
/// (`szene`) fragt pro Takt hier ab und führt sein Windfeld hinter der
/// Synoptik her. Kappung bei WIND_MAX wie im Sturm-Pfad; `zelle`
/// optional als Tiefdruck-Beitrag der Autoren-Tür.
pub fn wind(
    x: f64,
    z: f64,
    zeit_s: f64,
    r: &Rahmen,
    zelle: Option<&Zelle>,
) -> Result<(f64, f64), String> {
    let (_, wx, wz, _, _, _) = wetter_ort(x, z, zeit_s, r, zelle)?;
    Ok((wx, wz))
}

/// Die Regen-Staerke (0..=1) an der Weltstelle — die M17-Kopplungs-Tuer
/// (Kiste 3, „Nasser Fels"): je tiefer der Druck unter REGEN_SCHWELLE
/// liegt, desto voller der Regen; ueber REGEN_SPANNE Pa hinaus klemmt
/// die Rampe auf 1. Bewusste Vereinfachung: Regen haengt allein am
/// Druck — Warme, Luftfeuchte und Wolkenhautchen gibt diese Karte nicht.
pub fn regen(
    x: f64,
    z: f64,
    zeit_s: f64,
    r: &Rahmen,
    zelle: Option<&Zelle>,
) -> Result<f64, String> {
    let d = probe(x, z, zeit_s, r, zelle)?;
    let tiefe = REGEN_SCHWELLE - d;
    if tiefe <= 0.0 {
        return Ok(0.0);
    }
    let a = tiefe / REGEN_SPANNE;
    Ok(if a > 1.0 { 1.0 } else { a })
}

/// Die Sturm-Loesung an einer Satzstelle: Ziel-Hs und Wind in den
/// bestehenden Kern `sturm_setzung` — meldet Phillips-Staerke und
/// nachgepraegte, nachgemessene Hs.
fn sturm_dran(ziel_hs: f64, wind_x: f64, wind_z: f64, samen: u64) -> Result<(f64, f64), String> {
    let messung = sturm_setzung(ziel_hs, wind_x, wind_z, EICH_KANTEN, EICH_LAENGE, samen)?;
    let staerke = messung["staerke"]
        .as_f64()
        .ok_or("Sturm-Kern meldet keine Staerke")?;
    let hs_gemessen = messung["hs_gemessen"]
        .as_f64()
        .ok_or("Sturm-Kern meldet keine Mess-Hs")?;
    Ok((staerke, hs_gemessen))
}

// ── Karte→Schiff-Driftkette (Folge-Box 5d) ────────────────────────────

/// Eine Lesestufe: die Wetterkarte, wie das Schiff sie an der
/// Intervallgrenze gelesen hat — Wind, Lesestufe des Blattes,
/// Kappungsmeldung. Die Stufen sind die ehrliche Geschichte des Laufs.
#[derive(Clone, Copy, Debug)]
pub struct Stufe {
    /// Simulationszeit der Abfrage (Sekunden).
    pub zeit_s: f64,
    /// Weltstelle des Schiffes bei der Abfrage (m).
    pub ort: (f64, f64),
    /// Wind an dieser Stelle (m/s, bei WIND_MAX gekappt).
    pub wind: (f64, f64),
    /// Lesestufe des Blattes: Phillips-Staerke aus dem Sturm-Kern.
    pub staerke: f64,
    /// Wind bei WIND_MAX gekappt?
    pub gekappt: bool,
}

/// Ergebnis der Driftkette: die Drift aus Stufe 1 (Spur, Stempel,
/// Gleichlage, mittlere Drift, Endlage) plus die geebneten Stufen.
#[derive(Clone, Debug)]
pub struct KettenErgebnis {
    pub drift: DriftErgebnis,
    /// Die gelesenen Stufen — eine je Intervallgrenze.
    pub stufen: Vec<Stufe>,
}

/// Die Karte→Schiff-Driftkette: `see_schwimmen` mit zeitveränderlichem
/// Wind. Je `intervall` Schritte liest die Kette den Wind AN DER
/// SCHIFFSSTELLE aus der Wetterkarte (die Wettergeschichte!), leitet
/// daraus über den bestehenden Sturm-Kern die Lesestufe ab und
/// bereitet das Blatt NEU zu — Blatt-Neuverbereitung je Intervall.
/// Die Körperschleife ist dieselbe Rechnung wie in Stufe 1 (Auftrieb,
/// Mitreißer, Takt); der einzige Unterschied liegt im Schieben des
/// Blattes: das Intervall-Windfeld wird je Schritt aufaddiert
/// (`schieb += ein·schub·dt`) statt geschlossen `wind·schub·t` —
/// bei gleichem Windkurs läuft die Kette darum nicht bitgleich zu
/// `see_schwimmen`, und soll es nicht: sie ist die zeitveränderliche
/// Schwester, nicht dieselbe Tür.
///
/// Sturm-Doktrin wie im ganzen Haus: im Takt nur `+ - * / sqrt` und
/// Literale; die Blatt-Neuverbereitung (mit Eich-Back) geschieht an
/// der Intervall-Grenze, nie im Körpertakt. Windstille ist hier kein
/// Fehler — sie schiebt nichts und ebnet das flache Blatt.
///
/// Mit [`WindWechsel`] dreht der gelesene Wind langsam mit der Weltuhr
/// und tritt gedämpft aus der Grundschicht (Schiffsstelle: Höhe 0) —
/// ohne ihn bleibt die Kette bitbildgleich zur ersten Fassung.
#[allow(clippy::too_many_arguments)]
pub fn karte_schiff_kette(
    karten: &Rahmen,
    zelle: Option<&Zelle>,
    start_zeit_s: f64,
    blatt_kanten: usize,
    blatt_laenge: f64,
    blatt_samen: u64,
    schub: f64,
    start: (f64, f64, f64),
    radius: f64,
    dichte: f64,
    schritte: u64,
    intervall: u64,
    wechsel: Option<&WindWechsel>,
) -> Result<KettenErgebnis, String> {
    if !(2..=64).contains(&blatt_kanten) || blatt_kanten & blatt_kanten.saturating_sub(1) != 0 {
        return Err("kette: Blatt-Kantenlaenge muss Zweierpotenz 2..=64 sein".into());
    }
    if !(blatt_laenge.is_finite() && (10.0..=4096.0).contains(&blatt_laenge)) {
        return Err("kette: Blatt-Laenge muss zwischen 10 und 4096 Metern liegen".into());
    }
    if !(dichte.is_finite() && (50.0..=20000.0).contains(&dichte)) {
        return Err("kette: Koerper-dichte muss zwischen 50 und 20000 kg/m3 liegen".into());
    }
    if !(radius.is_finite() && (0.05..=10.0).contains(&radius)) {
        return Err("kette: Koerper-radius muss zwischen 0.05 und 10 Metern liegen".into());
    }
    if !(schub.is_finite() && (0.0..=60.0).contains(&schub)) {
        return Err("kette: Schub muss zwischen 0 und 60 m/s liegen".into());
    }
    if schritte > SCHRITTE_MAX {
        return Err(format!(
            "kette: {schritte} Schritte uebersteigen die Kappe von {SCHRITTE_MAX}"
        ));
    }
    if !(1..=SCHRITTE_MAX).contains(&intervall) {
        return Err(format!(
            "kette: Intervall muss zwischen 1 und {SCHRITTE_MAX} Schritten liegen"
        ));
    }
    for w in [start.0, start.1, start.2] {
        if !w.is_finite() || w.abs() > POS_MAX {
            return Err(format!(
                "kette: Startstelle jenseits von {POS_MAX} m oder nicht endlich"
            ));
        }
    }
    let mut welt = World::new(WorldCfg::default());
    let koerper = welt.add(Body::sphere(
        glam::Vec3::new(start.0 as f32, start.1 as f32, start.2 as f32),
        radius as f32,
        1.0,
    ));
    let dt = welt.cfg.fixed_dt as f64;
    let mut feld = vec![0.0; blatt_kanten * blatt_kanten];
    let mut strom = (0.0, 0.0);
    let mut ein = (0.0, 0.0);
    let mut schieb = (0.0, 0.0);
    let mut stufen: Vec<Stufe> = Vec::new();
    let mut spur: Vec<f64> = Vec::with_capacity(schritte as usize * 3);
    let mut tiefe_summe = 0.0_f64;
    let mut drift_summe = 0.0_f64;
    let mut fenster = 0_u64;
    for schritt in 0..schritte {
        if schritt % intervall == 0 {
            // Die Wettergeschichte an der Schiffsstelle lesen.
            let b = welt.body(koerper);
            let (px, pz) = (b.pos.x as f64, b.pos.z as f64);
            let zeit_s = start_zeit_s + schritt as f64 * dt;
            let (_, wx, wz, v, ziel_hs, gekappt) = wetter_ort(px, pz, zeit_s, karten, zelle)?;
            // Der Windwechsel: langsam gedreht mit der Weltuhr und
            // gedämpft aus der Grundschicht (Schiffsstelle: Höhe 0).
            let (wx, wz) = match wechsel {
                Some(w) => w.wind_am_ort((wx, wz), zeit_s, 0.0)?,
                None => (wx, wz),
            };
            // Lesestufe aus dem Sturm-Kern (closed form, kein Suchlauf).
            let staerke = if v <= 0.0 || ziel_hs <= 0.0 {
                0.0
            } else {
                let messung =
                    sturm_setzung(ziel_hs, wx, wz, blatt_kanten, blatt_laenge, blatt_samen)?;
                messung["staerke"]
                    .as_f64()
                    .ok_or("Sturm-Kern meldet keine Staerke")?
            };
            feld = spektral_kachel(
                blatt_kanten,
                blatt_laenge,
                wx,
                wz,
                staerke,
                blatt_samen,
                0.0,
            )?;
            strom = (wx * STROM_FAKTOR, wz * STROM_FAKTOR);
            // Der Einheitsvektor der Blatt-Drift: ohne Wechsel bitbild-
            // gleich zur ersten Fassung (Wind/V), mit ihm normiert auf
            // den gewechselten Wind — die Richtung dreht, nicht die Blattschub-Kraft.
            let el = match wechsel {
                Some(_) => (wx * wx + wz * wz).sqrt(),
                None => v,
            };
            ein = if v > 0.0 {
                (wx / el, wz / el)
            } else {
                (0.0, 0.0)
            };
            stufen.push(Stufe {
                zeit_s,
                ort: (px, pz),
                wind: (wx, wz),
                staerke,
                gekappt,
            });
        }
        // Koerpertakt — bitbildgleich zu Stufe 1, nur mit dem
        // aufaddierten Schiebevektor des laufenden Intervalls.
        let b = welt.body(koerper);
        let (px, py, pz) = (b.pos.x as f64, b.pos.y as f64, b.pos.z as f64);
        let hoehe = see_abtasten(
            &feld,
            blatt_kanten,
            blatt_laenge,
            schieb.0,
            schieb.1,
            px,
            pz,
        )?;
        let eintauch = hoehe - (py - radius);
        let v_anteil = if eintauch < 0.0 {
            0.0
        } else if eintauch > 2.0 * radius {
            1.0
        } else {
            eintauch / (2.0 * radius)
        };
        if eintauch > 0.0 {
            let b = welt.body_mut(koerper);
            b.sleeping = false;
        }
        let hub = (RHO_WASSER / dichte) * G * v_anteil;
        let b = welt.body_mut(koerper);
        let vy = b.lin.y as f64;
        let vx = b.lin.x as f64;
        let vz = b.lin.z as f64;
        b.lin.x = mitreißen(vx, strom.0, ZIEH_KOEFF * v_anteil, dt) as f32;
        b.lin.y = (mitreißen(vy, 0.0, SENK_KOEFF * v_anteil, dt) + hub * dt) as f32;
        b.lin.z = mitreißen(vz, strom.1, ZIEH_KOEFF * v_anteil, dt) as f32;
        welt.step();
        let b = welt.body(koerper);
        let (x, y, z) = (b.pos.x as f64, b.pos.y as f64, b.pos.z as f64);
        spur.extend_from_slice(&[x, y, z]);
        if schritt + 600 >= schritte {
            tiefe_summe += hoehe - y;
            drift_summe +=
                (b.lin.x as f64 * b.lin.x as f64 + b.lin.z as f64 * b.lin.z as f64).sqrt();
            fenster += 1;
        }
        // Das Blatt schieben: Stille schiebt nichts, sonst
        // Einheit·Schub·dt — dieselbe Formel wie in Stufe 1, hier
        // Schritt für Schritt aufaddiert statt geschlossen.
        schieb.0 += ein.0 * schub * dt;
        schieb.1 += ein.1 * schub * dt;
    }
    let (gl, md) = if fenster > 0 {
        (tiefe_summe / fenster as f64, drift_summe / fenster as f64)
    } else {
        (0.0, 0.0)
    };
    let end = if spur.is_empty() {
        let b = welt.body(koerper);
        [b.pos.x as f64, b.pos.y as f64, b.pos.z as f64]
    } else {
        [
            spur[spur.len() - 3],
            spur[spur.len() - 2],
            spur[spur.len() - 1],
        ]
    };
    Ok(KettenErgebnis {
        drift: DriftErgebnis {
            spur_stempel: stempel(&spur),
            spur,
            gleichlage: gl,
            mittlere_drift: md,
            end,
        },
        stufen,
    })
}

// ── Parameter-Leser — Gueter wie beim Meer ────────────────────────────

fn samen_aus(args: &Value) -> Result<u64, String> {
    match args.get("samen") {
        None => Ok(SAMEN_VORGABE),
        Some(v) => match v {
            Value::Number(n) => n
                .as_u64()
                .or_else(|| n.as_f64().map(|f| f as u64))
                .ok_or_else(|| "Parameter 'samen' keine Zahl".to_string()),
            Value::String(s) => u64::from_str_radix(s, 16)
                .map_err(|_| "Parameter 'samen' kein Hex-Wort".to_string()),
            _ => Err("Parameter 'samen' keine Zahl".into()),
        },
    }
}

fn karten_kanten(args: &Value) -> Result<usize, String> {
    let k = ganzzahl(args, "kanten", 16)?;
    if !(8..=64).contains(&k) || (k & (k - 1)) != 0 {
        return Err("wetter: Kantenlaenge muss Zweierpotenz 8..=64 sein".into());
    }
    Ok(k as usize)
}

fn karten_laenge(args: &Value) -> Result<f64, String> {
    let l = zahl(args, "laenge", 2048.0)?;
    if !(l.is_finite() && (256.0..=8192.0).contains(&l)) {
        return Err("wetter: Karten-laenge muss zwischen 256 und 8192 Metern liegen".into());
    }
    Ok(l)
}

/// Der optionale `welt`-Block der Tueren: Regional-Atlas aus der
/// Weltenzeugung. `dok` (Weltdokument) ist Pflicht, `ruhe` (0..=1,
/// Vorgabe 0.35) ist Guete; der Keim wird ehrlich durch dieselbe
/// Saat-Ableitung gewuerfelt (`pcg::schicht_keim`), die auch die
/// Kapitel der Generateurin traegt. Die alte Ein-Schicht-Form
/// (`schicht` Vorgabe „gelaende", `zaehler` Vorgabe 0, `okaven` 1..=6
/// Vorgabe 4) bleibt bitgleich; `schichten` (Liste 1..=8 von
/// `{'schicht', 'zaehler', 'okaven', 'gewicht' -8..=8 Vorgabe 1,
/// 'norm' [lo,hi] optional}) ersetzt sie durch den Mehrschicht-Atlas.
/// Wo eine Schichtregel im Dokument eine Karte (`karte`) referenziert,
/// herrscht die Karte ueber das Rauschfeld — `karte_herrscht: false`
/// schaltet die Autoritaet ab; eine krumme oder fehlende Karte sagt
/// ehrlich ab, bevor der erste Druckwert gelesen wird.
fn atlas_aus(args: &Value) -> Result<Option<WeltAtlas>, String> {
    let Some(w) = args.get("welt") else {
        return Ok(None);
    };
    if w.is_null() {
        return Ok(None);
    }
    let Some(dok) = w.get("dok") else {
        return Err("wetter: 'welt' braucht 'dok' (das Weltdokument)".into());
    };
    let ruhe = zahl(w, "ruhe", ATLAS_RUHE)?;
    if !(ruhe.is_finite() && (0.0..=1.0).contains(&ruhe)) {
        return Err("wetter: 'welt.ruhe' muss zwischen 0 und 1 liegen".into());
    }
    let herrscht = match w.get("karte_herrscht") {
        None | Some(Value::Null) => true,
        Some(v) => v
            .as_bool()
            .ok_or("wetter: 'welt.karte_herrscht' ist kein boolescher Wert")?,
    };
    let schichten = match w.get("schichten") {
        None | Some(Value::Null) => {
            let schicht = match w.get("schicht") {
                None => ATLAS_SCHICHT.to_string(),
                Some(v) => v
                    .as_str()
                    .ok_or("wetter: 'welt.schicht' ist keine Zeichenkette")?
                    .to_string(),
            };
            let zaehler = ganzzahl(w, "zaehler", 0)?;
            if zaehler < 0 {
                return Err("wetter: 'welt.zaehler' ist kleiner als 0".into());
            }
            let okaven = ganzzahl(w, "okaven", ATLAS_OKAVEN as i64)?;
            if !(1..=6).contains(&okaven) {
                return Err("wetter: 'welt.okaven' muss zwischen 1 und 6 liegen".into());
            }
            let norm = norm_aus(w.get("norm"))?;
            vec![atlas_schicht(
                dok,
                &schicht,
                zaehler as u64,
                okaven as u32,
                1.0,
                norm,
                herrscht,
            )?]
        }
        Some(liste) => {
            let eintraege = liste
                .as_array()
                .ok_or("wetter: 'welt.schichten' muss eine Liste von Objekten sein")?;
            if eintraege.is_empty() || eintraege.len() > ATLAS_MAX_SCHICHTEN {
                return Err(format!(
                    "wetter: 'welt.schichten' traegt {} Schichten (erlaubt 1..={})",
                    eintraege.len(),
                    ATLAS_MAX_SCHICHTEN
                ));
            }
            let mut bauen: Vec<AtlasSchicht> = Vec::with_capacity(eintraege.len());
            let mut namen: Vec<String> = Vec::with_capacity(eintraege.len());
            for e in eintraege {
                let name = e
                    .get("schicht")
                    .and_then(|v| v.as_str())
                    .ok_or("wetter: 'welt.schichten[]' braucht 'schicht' (Name)")?;
                if namen.iter().any(|n| n == name) {
                    return Err(format!("wetter: 'welt.schichten' fuehrt '{name}' zweimal"));
                }
                let zaehler = ganzzahl(e, "zaehler", 0)?;
                if zaehler < 0 {
                    return Err(format!(
                        "wetter: 'welt.schichten[].zaehler' ({name}) ist kleiner als 0"
                    ));
                }
                let okaven = ganzzahl(e, "okaven", ATLAS_OKAVEN as i64)?;
                if !(1..=6).contains(&okaven) {
                    return Err(format!(
                        "wetter: 'welt.schichten[].okaven' ({name}) muss zwischen 1 und 6 liegen"
                    ));
                }
                let gewicht = zahl(e, "gewicht", 1.0)?;
                if !(gewicht.is_finite() && gewicht.abs() <= ATLAS_GEWEICHT_MAX) {
                    return Err(format!(
                        "wetter: 'welt.schichten[].gewicht' ({name}) muss zwischen -{} und {} liegen",
                        ATLAS_GEWEICHT_MAX, ATLAS_GEWEICHT_MAX
                    ));
                }
                let norm = norm_aus(e.get("norm"))?;
                bauen.push(atlas_schicht(
                    dok,
                    name,
                    zaehler as u64,
                    okaven as u32,
                    gewicht,
                    norm,
                    herrscht,
                )?);
                namen.push(name.to_string());
            }
            bauen
        }
    };
    Ok(Some(WeltAtlas { schichten, ruhe }))
}

/// Die optionale Normierungs-Spanne `[lo, hi]` einer Schicht — zwei
/// endliche Zahlen mit lo <= hi.
fn norm_aus(v: Option<&Value>) -> Result<Option<(f64, f64)>, String> {
    let Some(v) = v else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    let a = v
        .as_array()
        .filter(|a| a.len() == 2)
        .ok_or("wetter: 'norm' muss [lo, hi] sein")?;
    let lo = a[0]
        .as_f64()
        .filter(|v| v.is_finite())
        .ok_or("wetter: 'norm[0]' muss eine endliche Zahl sein")?;
    let hi = a[1]
        .as_f64()
        .filter(|v| v.is_finite())
        .ok_or("wetter: 'norm[1]' muss eine endliche Zahl sein")?;
    if lo > hi {
        return Err("wetter: 'norm' braucht lo <= hi".into());
    }
    Ok(Some((lo, hi)))
}

/// Eine Atlas-Schicht aufbauen: Keim aus der Saat-Ableitung, und wo
/// die Schichtregel im Dokument eine Karte referenziert und die
/// Autoritaet gilt, deren Herrschaft — eine krumme oder fehlende Karte
/// sagt ehrlich ab, bevor der erste Druckwert gelesen wird. Ein
/// `norm` ohne Kartenreferenz ist ein Fehler, keine Verzierung.
fn atlas_schicht(
    dok: &Value,
    name: &str,
    zaehler: u64,
    okaven: u32,
    gewicht: f64,
    norm: Option<(f64, f64)>,
    herrscht: bool,
) -> Result<AtlasSchicht, String> {
    let keim = schicht_keim(dok, name, zaehler)?;
    let referenz = dok
        .get(name)
        .and_then(|reg| reg.get("karte"))
        .filter(|v| !v.is_null());
    let karte = match (herrscht, referenz) {
        (true, Some(v)) => {
            let kname = v.as_str().ok_or(format!(
                "wetter: Schichtregel '{name}' 'karte' ist keine Zeichenkette"
            ))?;
            let leser = crate::pcg::KartenLeser::lesen(dok, kname)?;
            let (lo, hi) = match norm {
                Some(n) => n,
                None => {
                    let (a, b) = leser.wertebereich();
                    (a as f64, b as f64)
                }
            };
            Some(KartenHerrschaft { leser, lo, hi })
        }
        (false, Some(_)) if norm.is_some() => {
            return Err(format!(
            "wetter: 'norm' ({name}) braucht eine herrschende Karte — 'karte_herrscht' ist false"
        ))
        }
        (_, Some(_)) => None,
        (_, None) if norm.is_some() => {
            return Err(format!(
                "wetter: 'norm' ({name}) braucht eine Kartenreferenz in der Schichtregel"
            ))
        }
        (_, None) => None,
    };
    Ok(AtlasSchicht {
        name: name.to_string(),
        keim,
        okaven,
        gewicht,
        karte,
    })
}

/// Der Kartenrahmen aus den Tür-Parametern (Raster, Saat, Drift,
/// Halbkugel, optionaler Weltatlas) — guetergeprueft; `wetter_basis`
/// und die Driftkette lesen ihn beide durch dasselbe Tor.
fn karten_rahmen(args: &Value) -> Result<Rahmen, String> {
    let kanten = karten_kanten(args)?;
    let laenge = karten_laenge(args)?;
    let samen = samen_aus(args)?;
    let zug = zahl(args, "zug", ZUG_VORGABE)?;
    if !(zug.is_finite() && zug.abs() <= 60.0) {
        return Err("wetter: Drift betragsmaessig bis 60 m/s".into());
    }
    let halbkugel = zahl(args, "halbkugel", 1.0)?;
    if halbkugel != 1.0 && halbkugel != -1.0 {
        return Err("wetter: Halbkugel nur +1 (rechts) oder -1 (links)".into());
    }
    Ok(Rahmen {
        kanten,
        laenge,
        samen,
        zug,
        halbkugel,
        welt: atlas_aus(args)?,
    })
}

/// Die gemeinsamen Wetter-Parameter: Ort, Zeit (Tage → Sekunden) und
/// der Kartenrahmen — guetergeprueft, wie es sich fuer Daten-Türen
/// gehoert.
fn wetter_basis(args: &Value) -> Result<(f64, f64, f64, Rahmen), String> {
    let x = zahl(args, "x", 0.0)?;
    let z = zahl(args, "z", 0.0)?;
    if !(x.is_finite() && z.is_finite() && x.abs() <= POS_MAX && z.abs() <= POS_MAX) {
        return Err(format!("wetter: Weltstelle jenseits von {POS_MAX} m"));
    }
    let zeit = zahl(args, "zeit", 0.0)?;
    if !(zeit.is_finite() && (0.0..=ZEIT_MAX_TAGE).contains(&zeit)) {
        return Err(format!(
            "wetter: Zeit muss zwischen 0 und {ZEIT_MAX_TAGE} Tagen liegen"
        ));
    }
    Ok((x, z, zeit * TAGE_SEK, karten_rahmen(args)?))
}

// ── Die drei Türen ────────────────────────────────────────────────────

/// Haengt die Wetter-Bruecke an die Naht — zusammen mit dem Meer,
/// unter dessen Prefix sie wohnt (wie der Flachwasser-Loeser).
pub fn register_wetter_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "meer.wetterkarte",
            "Die synthetische Wetterkarte (Kiste 5d, die Bruecke): zwei Oktaven Wert-Rauschen als Luftdruckfeld ('kanten' Zweierpotenz 8..=64 Vorgabe 16, 'laenge' 256..=8192 m Vorgabe 2048, 'samen' Vorgabe 0x5ea1, Hex erlaubt), driftend mit 'zug' m/s in -x (Vorgabe -8, Mitte-Breiten-Doktrin); an der Weltstelle 'x'/'z' zur 'zeit' (Tage, 0..=366) meldet sie 'druck' (Pa), 'wind_x'/'wind_z' aus der geostrophischen Kurzfassung (-K·rot4(grad), Vorzeichen 'halbkugel' +1/-1) mit Kappungsmeldung bei 40 m/s, die Ziel-Hs (Phillips ∝ u²/g) UND den geschlossenen Sturm-Satz an DIESER Stelle: 'staerke' und 'hs_gemessen' aus dem bestehenden Sturm-Kern — die Bruecke von der Karte zum Meer! Dazu 'karten_stempel' ueber das gesampelte Feld und 'feld_hs_min'/'feld_hs_max' ueber die Karte — zweimal gleiche Parameter, zweimal bitgleiche Karte. Optional 'welt' (Regional-Atlas, DAUER-Box „Wetterkarte als Weltbeschreibung“): {'dok': Weltdokument, 'schicht' Vorgabe 'gelaende', 'zaehler' Vorgabe 0, 'okaven' 1..=6 Vorgabe 4, 'ruhe' 0..=1 Vorgabe 0.35} — das Klima kommt dann aus der Feature-Regel der Weltenzeugung (dasselbe Rauschfeld, dessen Keim dieselbe Saat-Ableitung wuerfelt), die Synthetik reitet mit 'ruhe' darauf; die Tuer meldet 'atlas' (Keim-Hex, okaven, ruhe, feld_wert) statt null. Ab dem zweiten Schlag mehrschichtig: 'schichten' (Liste 1..=8 von {'schicht' Name, 'zaehler' Vorgabe 0, 'okaven' 1..=6 Vorgabe 4, 'gewicht' -8..=8 Vorgabe 1 (negativ: die Schicht baut das Hoch), 'norm' [lo,hi] optional}) ersetzt 'schicht'/'zaehler'/'okaven'; wo eine Schichtregel im Dokument eine Steuerkarte ('karte') referenziert, herrscht die Karte innerhalb ihres Umfangs — ihre Zellwerte normiert aufs Feldband (Vorgabe-Norm: der eigene Wertevorrat der Karte, 'norm' ueberschreibt), draußen liest weiter das Rauschfeld; 'karte_herrscht': false schaltet die Karten-Autoritaet ab. 'atlas' meldet dann 'schichten' (Name, Keim-Hex, okaven, gewicht, quelle 'karte'/'feld', feld_wert je Schicht) und 'feld_wert' als Klima-Summe; die alte Ein-Schicht-Form meldet Keim, okaven und feld_wert bitgleich wie bisher",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "samen": {},
                "zug": { "typ": "number" },
                "halbkugel": { "typ": "number" },
                "zeit": { "typ": "number" },
                "welt": {},
                "x": { "typ": "number" },
                "z": { "typ": "number" }
            } }),
        ),
        |args| {
            let (x, z, zeit_s, r) = wetter_basis(&args)?;
            let (wert, wx, wz, v, ziel_hs, gekappt) = wetter_ort(x, z, zeit_s, &r, None)?;
            let (staerke, hs_gemessen) = sturm_dran(ziel_hs, wx, wz, r.samen)?;
            // Feld-Raster um die Weltstelle: hs je Zellenmittelpunkt.
            let masche = r.laenge / r.kanten as f64;
            let mut hs_min = f64::MAX;
            let mut hs_max = 0.0;
            let mut werte = Vec::with_capacity(r.kanten * r.kanten * 3);
            for iz in 0..r.kanten {
                for ix in 0..r.kanten {
                    let cx = x - r.laenge * 0.5 + (ix as f64 + 0.5) * masche;
                    let cz = z - r.laenge * 0.5 + (iz as f64 + 0.5) * masche;
                    let (_, fx, fz, _, hs, _) = wetter_ort(cx, cz, zeit_s, &r, None)?;
                    if hs < hs_min {
                        hs_min = hs;
                    }
                    if hs > hs_max {
                        hs_max = hs;
                    }
                    werte.push(quant(fx) as f64);
                    werte.push(quant(fz) as f64);
                    werte.push(quant(hs) as f64);
                }
            }
            let atlas_echo = match &r.welt {
                None => Value::Null,
                Some(a) => {
                    let schichten: Vec<Value> = a
                        .schichten
                        .iter()
                        .map(|s| -> Result<Value, String> {
                            Ok(json!({
                                "schicht": s.name,
                                "keim": hex16(s.keim),
                                "okaven": s.okaven,
                                "gewicht": s.gewicht,
                                "quelle": match &s.karte {
                                    Some(h) if h.herrscht(x, z) => "karte",
                                    _ => "feld",
                                },
                                "karte": s.karte.as_ref().map(|h| h.leser.name()),
                                "feld_wert": s.feld_wert(x, z)?,
                            }))
                        })
                        .collect::<Result<_, String>>()?;
                    let mut echo = json!({
                        "ruhe": a.ruhe,
                        "feld_wert": a.klima(x, z)?,
                        "schichten": schichten,
                    });
                    if a.schichten.len() == 1 && a.schichten[0].gewicht == 1.0 {
                        // Die alte Ein-Schicht-Meldung bleibt sitzen.
                        echo["keim"] = json!(hex16(a.schichten[0].keim));
                        echo["okaven"] = json!(a.schichten[0].okaven);
                    }
                    echo
                }
            };
            Ok(json!({
                "druck": wert,
                "wind_x": wx,
                "wind_z": wz,
                "wind_geschwindigkeit": v,
                "wind_gekappt": gekappt,
                "ziel_hs": ziel_hs,
                "staerke": staerke,
                "hs_gemessen": hs_gemessen,
                "feld_hs_min": hs_min,
                "feld_hs_max": hs_max,
                "atlas": atlas_echo,
                "karten_stempel": hex16(stempel(&werte)),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.wetter_koppel",
            "Die Parametersatz-Historie (Kiste 5d): die Wetterkarte an fester Weltstelle ('x'/'z', 'zeit' Start in Tagen) ueber 'bis' Sekunden (Vorgabe 3600, Kappe 86400) im 'takt' (1..=3600 s, Vorgabe 60, hochstens 4096 Schritte) abgetastet — je Schritt 'zeit', 'wind_x'/'wind_z', 'staerke', 'ziel_hs' aus der Sturm-Loesung (Staerke-Eichung am Standardwind 10 m/s wie bei `meer.sturm`, darum streng monoton); meldet 'historie_stempel' ueber die ganze Reihe, 'wind_max_je' (staerkster Wind der Reihe), 'monotonie_ok' (Staerke monoton zum Windbetrag — das Kerngesetz der Closed-Form) und 'hs_gemessen' der LASTEN Satzstelle (ein Nach-Back mit dem echten Wind, wie bei `meer.sturm`) — zweimal gleiche Parameter, zweimal bitgleiche Reihe. Mit optionalem 'welt'-Block (wie bei `meer.wetterkarte`) tastet sie den Regional-Atlas aus der Weltenzeugung ab",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "samen": {},
                "zug": { "typ": "number" },
                "halbkugel": { "typ": "number" },
                "zeit": { "typ": "number" },
                "welt": {},
                "x": { "typ": "number" },
                "z": { "typ": "number" },
                "bis": { "typ": "number" },
                "takt": { "typ": "number" }
            } }),
        ),
        |args| {
            let (x, z, zeit_s, r) = wetter_basis(&args)?;
            let bis = zahl(&args, "bis", 3600.0)?;
            if !(bis.is_finite() && (1.0..=86_400.0).contains(&bis)) {
                return Err("wetter: 'bis' muss zwischen 1 und 86400 Sekunden liegen".into());
            }
            let takt = ganzzahl(&args, "takt", 60)?;
            if !(1..=3600).contains(&takt) {
                return Err("wetter: 'takt' muss zwischen 1 und 3600 Sekunden liegen".into());
            }
            let schritte = (bis as u64) / (takt as u64);
            if schritte == 0 {
                return Err("wetter: Reihe zu kurz — 'bis' groesser als 'takt'".into());
            }
            if schritte > SCHRITTE_REIHE_MAX {
                return Err(format!(
                    "wetter: Reihe zu lang — hochstens {SCHRITTE_REIHE_MAX} Schritte (bis/takt)"
                ));
            }
            let mut reihe = Vec::with_capacity(schritte as usize);
            let mut werte = Vec::with_capacity(schritte as usize * 5);
            let mut wind_max = 0.0;
            let mut paare: Vec<(f64, f64)> = Vec::with_capacity(schritte as usize);
            let mut letzter = (0.0, 0.0, 0.0, 0.0);
            for schritt in 1..=schritte {
                let t = zeit_s + schritt as f64 * takt as f64;
                let (_, wx, wz, v, ziel_hs, _) = wetter_ort(x, z, t, &r, None)?;
                // Staerke-Eichung am Standardwind 10 m/s (wie die
                // Vorgabe von `meer.sturm`): damit ist staerke streng
                // proportional zu ziel_hs² — ein monotoniesicheres
                // Kerngesetz der Closed-Form. Der echte Kartenwind
                // steckt in wind_x/wind_z und in der Nachpraegung.
                let (staerke, _) = sturm_dran(ziel_hs, 10.0, 0.0, r.samen)?;
                reihe.push(json!({
                    "zeit": t,
                    "wind_x": wx,
                    "wind_z": wz,
                    "staerke": staerke,
                    "ziel_hs": ziel_hs,
                }));
                werte.push(quant(wx) as f64);
                werte.push(quant(wz) as f64);
                werte.push(quant(ziel_hs) as f64);
                werte.push(quant(staerke) as f64);
                werte.push(quant(t) as f64);
                if v > wind_max {
                    wind_max = v;
                }
                paare.push((v, staerke));
                letzter = (t, wx, wz, ziel_hs);
            }
            // Nachpraegung der letzten Satzstelle: echter Wind, echter
            // Back — der Sturm-Tur-Beweis an der Reihe ihr Ende.
            let (_, hs_gemessen) = sturm_dran(letzter.3, letzter.1, letzter.2, r.samen)?;
            // Monotonie: Staerke darf mit dem Windbetrag nicht sinken.
            paare.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal));
            let mut monotonie_ok = true;
            for fenster in paare.windows(2) {
                if fenster[1].1 + 1e-9 < fenster[0].1 {
                    monotonie_ok = false;
                }
            }
            Ok(json!({
                "schritte": schritte,
                "takt": takt,
                "wind_max_je": wind_max,
                "monotonie_ok": monotonie_ok,
                "hs_gemessen": hs_gemessen,
                "zeit_letzte": letzter.0,
                "wind_x_letzte": letzter.1,
                "wind_z_letzte": letzter.2,
                "ziel_hs_letzte": letzter.3,
                "historie_stempel": hex16(stempel(&werte)),
                "reihe": reihe,
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.wetter_sturm",
            "Sturm setzen (Kiste 5d, Autoren-Tuer): ein Zielwind 'ziel_wind' (5..=35 m/s) an der Weltstelle 'x'/'z' zur 'zeit' (Tage) — kalibriert eine echte Gauß-Tiefdruckzelle (Haus-Exponentiell, 'sigma' Meter, Mitte eine Sigma-Laenge oestlich des Ortes), deren Amplitude die Gradienten-Kette in geschlossener Form gegen den vorhandenen Hintergrundwind loest (quadratische Wurzel, keine Iteration); meldet 'amplitude' (Pa), 'wind_grund' (vorher), 'wind_ist' (Nachlese mit Zelle, Kappung wie ueblich), 'abweichung_rel', 'traif' (Soll-Ist bei 10 % oder besser) und 'zellen_stempel' — ist der Hintergrundwind am Ort schon zu stark, sagt die Tuer ehrlich ab. Zweimal gleiche Parameter, zweimal bitgleiche Zelle. Mit optionalem 'welt'-Block (wie bei `meer.wetterkarte`) kalibriert die Tuer gegen den Regional-Atlas aus der Weltenzeugung",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "samen": {},
                "zug": { "typ": "number" },
                "halbkugel": { "typ": "number" },
                "zeit": { "typ": "number" },
                "welt": {},
                "x": { "typ": "number" },
                "z": { "typ": "number" },
                "ziel_wind": { "typ": "number" }
            } }),
        ),
        |args| {
            let (x, z, zeit_s, r) = wetter_basis(&args)?;
            let ziel = args
                .get("ziel_wind")
                .and_then(|v| v.as_f64())
                .ok_or("Parameter 'ziel_wind' (m/s) fehlt")?;
            if !(ziel.is_finite() && (5.0..=35.0).contains(&ziel)) {
                return Err("wetter: Zielwind muss zwischen 5 und 35 m/s liegen".into());
            }
            // Hintergrund ohne Zelle.
            let (_, gwx, gwz, _, _, _) = wetter_ort(x, z, zeit_s, &r, None)?;
            // Windbeitrag je Amplitude: Differenz der numerischen
            // Gradienten (Zelle einzeln, gleiche Sonde — exakte Kuerzung).
            let einheit = Zelle {
                x: x + ZELL_SIGMA,
                z,
                amp: 1.0,
            };
            let mit = wetter_ort(x, z, zeit_s, &r, Some(&einheit))?;
            let (uwx, uwz) = (mit.1 - gwx, mit.2 - gwz);
            let a2 = uwx * uwx + uwz * uwz;
            let gw = gwx * uwx + gwz * uwz;
            let c = gwx * gwx + gwz * gwz - ziel * ziel;
            let diskriminante = gw * gw - a2 * c;
            if diskriminante < 0.0 {
                return Err(
                    "wetter: Hintergrundwind zu stark — Ziel nicht treffbar, groesseren Zielwind \
                     oder andere Zeit/Ort waehlen"
                        .into(),
                );
            }
            let amp = (diskriminante.sqrt() - gw) / a2;
            if !(amp.is_finite() && amp >= 0.0) {
                return Err(
                    "wetter: Kalibrierung nicht treffbar — Hintergrundwind steht dem Ziel zu \
                     stark entgegen"
                        .into(),
                );
            }
            // Nachlese: ganze Lage mit der kalibrierten Zelle.
            let kalibriert = Zelle {
                x: einheit.x,
                z: einheit.z,
                amp,
            };
            let (druck_ist, wx, wz, v, _, _) = wetter_ort(x, z, zeit_s, &r, Some(&kalibriert))?;
            let abweichung_rel = (v - ziel) / ziel;
            let wind_grund = (gwx * gwx + gwz * gwz).sqrt();
            Ok(json!({
                "amplitude": amp,
                "mitte_x": einheit.x,
                "mitte_z": einheit.z,
                "druck_ist": druck_ist,
                "wind_grund": wind_grund,
                "wind_ist": v,
                "wind_x_ist": wx,
                "wind_z_ist": wz,
                "abweichung_rel": abweichung_rel,
                "traif": abweichung_rel.abs() <= TRAIF_GRENZE,
                "zellen_stempel": hex16(stempel(&[
                    quant(amp) as f64,
                    quant(einheit.x) as f64,
                    quant(einheit.z) as f64,
                    quant(zeit_s) as f64,
                ])),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.wetter_drift",
            "Karte->Schiff-Driftkette (Folge-Box 5d): `see_schwimmen` mit zeitveraenderlichem Wind — eine Kugel ('radius' 0.05..=10 m, 'dichte' 50..=20000 kg/m3 Vorgabe 500) startet bei 'x'/'z' ('y' Vorgabe 0) und faehrt 'schritte' (1..=4096, Vorgabe 240) Takte mit Blatt-Schub 'schub' m/s (0..=60, Vorgabe 4); je 'intervall' Schritte (1..=4096, Vorgabe 60) liest die Kette den Wind AN DER SCHIFFSSTELLE aus der Wetterkarte (Rahmen wie bei `meer.wetterkarte`: 'kanten'/'laenge'/'samen'/'zug'/'halbkugel', Start-'zeit' in Tagen; optional 'zelle_x'/'zelle_z'/'zelle_amp' als ortsfeste Tiefdruckzelle) und bestimmt ueber den Sturm-Kern die Lesestufe des Blattes — Blatt-Neuverbereitung je Intervall ('blatt_kanten' Zweierpotenz 2..=64 Vorgabe 16, 'blatt_laenge' 10..=4096 m Vorgabe 200, 'blatt_samen' Vorgabe = Karten-Samen). Meldet je Stufe 'zeit_s', Ort, Wind, 'staerke' und Kappung in 'stufen' (mit 'stufen_stempel' ueber der ganzen Geschichte) dazu 'spur_stempel', 'gleichlage', 'mittlere_drift' und 'end' wie bei `meer.schwimmen` — zweimal gleiche Parameter, zweimal bitgleiche Kette. Mit optionalem 'welt'-Block (wie bei `meer.wetterkarte`) liest die Kette ihren Intervall-Wind aus dem Regional-Atlas der Weltenzeugung. Mit 'segl'-Block ({'kurs': [x,z] Bugrichtung, 'flaeche' m² 0.5..=5000, 'verdraengung' kg 20..=2000000) fährt das Schiff aus dem WINDE statt aus dem Schub: scheinbarer Wind und Segelpolare (No-Go-Zone, Gipfel am Raumwind, Reffen im Seegang), Kiel und Wasserwiderstand treiben den Rumpf — 'schub' ist dann bedeutungslos, und die Tür meldet zusätzlich 'fahrt_stempel', 'mittlere_fahrt' (Log, relativ zum Wasser), 'hoechste_kraengung', 'ende_fahrt' und das 'segl'-Echo. Mit 'autosteur'-Block ({'ziel': [x,z] Zweck auf der Karte, 'steuergang' 1/s 0.005..=20 Vorgabe 0.6, 'naete' m 0.5..=1000 Vorgabe 10) wird der Kurs ZUSTAND: das Ruder folgt je Takt dem Zweck, und liegt er hoch am Wind, kreuzt das Schiff in Schlägen hinüber (Am-Wind-Kurs, Wende mit Marge) — gemeldet werden 'wenden', 'kurs_stempel', 'ende_kurs', 'end_distanz' und 'ziel_erreicht'. Ohne 'autosteur' bleibt der Kurs vorgespielt und die Kette bitbildgleich zur ersten Segelfassung. Mit dem optionalen 'wind_wechsel'-Block ({'drehrate' rad/s Kappe ±0.02 Vorgabe 0, 'bodenanteil' 0.05..=1 Vorgabe 1, 'graenzhoehe' 10..=5000 m Vorgabe 500, 'verdrehung' 0..=1.2 rad Vorgabe 0) dreht der gelesene Wind langsam mit der Weltuhr — langsam genug, dass ein Seemann reagieren kann — und legt sich eine Grundschicht unter die Höhe; die Stufen melden den gewechselten Wind, das Echo meldet 'dreh_summe' (der überstrichene Winkel der Fahrt). Windmessen ohne Kette: `meer.wetter_wind`",
            json!({ "typ": "object", "felder": {
                "x": { "typ": "number" },
                "z": { "typ": "number" },
                "y": { "typ": "number" },
                "zeit": { "typ": "number" },
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "samen": {},
                "zug": { "typ": "number" },
                "halbkugel": { "typ": "number" },
                "welt": {},
                "zelle_x": { "typ": "number" },
                "zelle_z": { "typ": "number" },
                "zelle_amp": { "typ": "number" },
                "blatt_kanten": { "typ": "number" },
                "blatt_laenge": { "typ": "number" },
                "blatt_samen": {},
                "radius": { "typ": "number" },
                "dichte": { "typ": "number" },
                "schub": { "typ": "number" },
                "segl": {},
                "autosteur": {},
                "wind_wechsel": {},
                "schritte": { "typ": "number" },
                "intervall": { "typ": "number" }
            } }),
        ),
        |args| {
            let (x, z, zeit_s, karten) = wetter_basis(&args)?;
            let y = zahl(&args, "y", 0.0)?;
            if !(y.is_finite() && y.abs() <= POS_MAX) {
                return Err(format!("drift: Starthoehe jenseits von {POS_MAX} m"));
            }
            let zelle = if args.get("zelle_amp").is_some() {
                Some(Zelle {
                    x: zahl(&args, "zelle_x", 0.0)?,
                    z: zahl(&args, "zelle_z", 0.0)?,
                    amp: zahl(&args, "zelle_amp", 0.0)?,
                })
            } else {
                None
            };
            let bk = ganzzahl(&args, "blatt_kanten", 16)?;
            if !(2..=64).contains(&bk) || (bk & (bk - 1)) != 0 {
                return Err("drift: Blatt-Kantenlaenge muss Zweierpotenz 2..=64 sein".into());
            }
            let blatt_samen = match args.get("blatt_samen") {
                None => karten.samen,
                Some(Value::Number(n)) => n
                    .as_u64()
                    .or_else(|| n.as_f64().map(|f| f as u64))
                    .ok_or_else(|| "Parameter 'blatt_samen' keine Zahl".to_string())?,
                Some(Value::String(s)) => u64::from_str_radix(s, 16)
                    .map_err(|_| "Parameter 'blatt_samen' kein Hex-Wort".to_string())?,
                _ => return Err("Parameter 'blatt_samen' keine Zahl".into()),
            };
            let schritte = ganzzahl(&args, "schritte", 240)?;
            if !(1..=SCHRITTE_MAX as i64).contains(&schritte) {
                return Err(format!(
                    "drift: Schritte muss zwischen 1 und {SCHRITTE_MAX} liegen"
                ));
            }
            let intervall = ganzzahl(&args, "intervall", 60)?;
            if !(1..=SCHRITTE_MAX as i64).contains(&intervall) {
                return Err(format!(
                    "drift: Intervall muss zwischen 1 und {SCHRITTE_MAX} liegen"
                ));
            }
            // Optionaler Segel-Block: Fahrt aus dem Wind statt Schub.
            let segel = match args.get("segl") {
                None | Some(Value::Null) => None,
                Some(Value::Object(_)) => {
                    let v = &args["segl"];
                    let kurs = v
                        .get("kurs")
                        .and_then(Value::as_array)
                        .filter(|a| a.len() == 2)
                        .ok_or("Parameter 'segl.kurs' braucht zwei Zahlen [x,z]")?;
                    Some(Segel::neu(
                        (
                            kurs[0]
                                .as_f64()
                                .ok_or("segl.kurs: keine Zahl")?,
                            kurs[1]
                                .as_f64()
                                .ok_or("segl.kurs: keine Zahl")?,
                        ),
                        v.get("flaeche")
                            .and_then(Value::as_f64)
                            .ok_or("Parameter 'segl.flaeche' keine Zahl")?,
                        v.get("verdraengung")
                            .and_then(Value::as_f64)
                            .ok_or("Parameter 'segl.verdraengung' keine Zahl")?,
                    )?)
                }
                Some(_) => return Err("Parameter 'segl' kein Objekt".into()),
            };
            let autosteur = match args.get("autosteur") {
                None | Some(Value::Null) => None,
                Some(Value::Object(_)) => {
                    if segel.is_none() {
                        return Err(
                            "Parameter 'autosteur' braucht ein 'segl' — ohne Segel kein Ruder"
                                .into(),
                        );
                    }
                    let v = &args["autosteur"];
                    let ziel = v
                        .get("ziel")
                        .and_then(Value::as_array)
                        .filter(|a| a.len() == 2)
                        .ok_or("Parameter 'autosteur.ziel' braucht zwei Zahlen [x,z]")?;
                    Some(Autopilot::neu(
                        (
                            ziel[0].as_f64().ok_or("autosteur.ziel: keine Zahl")?,
                            ziel[1].as_f64().ok_or("autosteur.ziel: keine Zahl")?,
                        ),
                        zahl(v, "steuergang", STEUERGANG_VORGABE)?,
                        zahl(v, "naete", 10.0)?,
                    )?)
                }
                Some(_) => return Err("Parameter 'autosteur' kein Objekt".into()),
            };
            // Optionaler Windwechsel: der Wind dreht mit der Weltuhr
            // und kennt eine Grundschicht.
            let wechsel = match args.get("wind_wechsel") {
                None | Some(Value::Null) => None,
                Some(Value::Object(_)) => {
                    let v = &args["wind_wechsel"];
                    Some(WindWechsel::neu(
                        zahl(v, "drehrate", 0.0)?,
                        zahl(v, "bodenanteil", BODENANTEIL_VORGABE)?,
                        zahl(v, "graenzhoehe", GRAENZHOEHE_VORGABE)?,
                        zahl(v, "verdrehung", 0.0)?,
                    )?)
                }
                Some(_) => return Err("Parameter 'wind_wechsel' kein Objekt".into()),
            };
            let (erg_drift, erg_stufen, segl_echo) = match &segel {
                Some(s) => {
                    let e = karte_segl_kette(
                        &karten,
                        zelle.as_ref(),
                        zeit_s,
                        bk as usize,
                        zahl(&args, "blatt_laenge", 200.0)?,
                        blatt_samen,
                        s,
                        autosteur.as_ref(),
                        wechsel.as_ref(),
                        (x, y, z),
                        zahl(&args, "radius", 0.5)?,
                        zahl(&args, "dichte", 500.0)?,
                        schritte as u64,
                        intervall as u64,
                    )?;
                    let mut echo = json!({
                        "fahrt_stempel": hex16(e.fahrt_stempel),
                        "mittlere_fahrt": e.mittlere_fahrt,
                        "hoechste_kraengung": e.hoechste_kraengung,
                        "ende_fahrt": [e.ende_fahrt.0, e.ende_fahrt.1],
                        "segel": {
                            "kurs": [s.kurs.0, s.kurs.1],
                            "flaeche": s.flaeche,
                            "verdraengung": s.verdraengung,
                        },
                    });
                    if let Some(steu) = autosteur {
                        echo["autosteur"] = json!({
                            "ziel": [steu.ziel.0, steu.ziel.1],
                            "steuergang": steu.steuergang,
                            "naete": steu.naete,
                            "wenden": e.wenden,
                            "kurs_stempel": hex16(e.kurs_stempel),
                            "ende_kurs": [e.ende_kurs.0, e.ende_kurs.1],
                            "end_distanz": e.end_distanz,
                            "ziel_erreicht": e.ziel_erreicht,
                        });
                    }
                    (e.drift, e.stufen, Some(echo))
                }
                None => {
                    let erg = karte_schiff_kette(
                        &karten,
                        zelle.as_ref(),
                        zeit_s,
                        bk as usize,
                        zahl(&args, "blatt_laenge", 200.0)?,
                        blatt_samen,
                        zahl(&args, "schub", 4.0)?,
                        (x, y, z),
                        zahl(&args, "radius", 0.5)?,
                        zahl(&args, "dichte", 500.0)?,
                        schritte as u64,
                        intervall as u64,
                        wechsel.as_ref(),
                    )?;
                    (erg.drift, erg.stufen, None)
                }
            };
            let mut werte = Vec::with_capacity(erg_stufen.len() * 6);
            let mut stufen = Vec::with_capacity(erg_stufen.len());
            for s in &erg_stufen {
                werte.push(quant(s.wind.0) as f64);
                werte.push(quant(s.wind.1) as f64);
                werte.push(quant(s.staerke) as f64);
                stufen.push(json!({
                    "zeit_s": s.zeit_s,
                    "x": s.ort.0,
                    "z": s.ort.1,
                    "wind_x": s.wind.0,
                    "wind_z": s.wind.1,
                    "staerke": s.staerke,
                    "gekappt": s.gekappt,
                }));
            }
            let mut antwort = json!({
                "stufenanzahl": erg_stufen.len(),
                "stufen": stufen,
                "stufen_stempel": hex16(stempel(&werte)),
                "spur_stempel": hex16(erg_drift.spur_stempel),
                "gleichlage": erg_drift.gleichlage,
                "mittlere_drift": erg_drift.mittlere_drift,
                "end": [erg_drift.end[0], erg_drift.end[1], erg_drift.end[2]],
            });
            if let Some(m) = segl_echo {
                if let Some(obj) = m.as_object() {
                    for (k, v) in obj {
                        antwort[k] = v.clone();
                    }
                }
            }
            if let Some(w) = &wechsel {
                let spanne = if erg_stufen.len() >= 2 {
                    erg_stufen[erg_stufen.len() - 1].zeit_s - erg_stufen[0].zeit_s
                } else {
                    0.0
                };
                antwort["wind_wechsel"] = json!({
                    "drehrate": w.drehrate,
                    "bodenanteil": w.bodenanteil,
                    "graenzhoehe": w.graenzhoehe,
                    "verdrehung": w.verdrehung,
                    "dreh_summe": w.drehrate * spanne,
                });
            }
            Ok(antwort)
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.wetter_wind",
            "Der Windmesser (Folge-Box 5d): gegeben ein Startwind 'start': [x,z] m/s (Karten- oder Logbuch-Wind), meldet die Tür den Wind zur Weltzeit 'zeit' (s, Vorgabe 0 — dieselbe Uhr wie in den Ketten) und in 'hoehe' (m, Vorgabe 0). Der Windwechsel ('drehrate' rad/s Kappe ±0.02 Vorgabe 0, 'bodenanteil' 0.05..=1 Vorgabe 1, 'graenzhoehe' 10..=5000 m Vorgabe 500, 'verdrehung' 0..=1.2 rad Vorgabe 0) dreht den Wind langsam mit der Weltuhr — positiv gegen den Uhrzeiger im (x,z)-Plan, langsam genug, dass ein Seemann reagieren kann — und lässt ihn mit der Wurzel der Höhe bis zur Grenzhöhe auf den vollen Wind anwachsen; die Verdrehung stellt ihn über die Grundschicht zusätzlich schräg. Meldet 'wind_x'/'wind_z', den überstrichenen Winkel 'winkel' (rad), den Stärke-Faktor 'faktor' und die Höhe-Tafel 0..3200 m in 'profil' (je Eintrag 'hoehe', 'faktor', 'wind_x'/'wind_z') — des Spielers Windbericht: wie der Wind später weht und wie er über den Höhen steht; die Ketten-Tür `meer.wetter_drift` speist denselben Block als 'wind_wechsel'. Zweimal gleiche Parameter, zweimal bitgleicher Wind",
            json!({ "typ": "object", "felder": {
                "start": {},
                "zeit": { "typ": "number" },
                "hoehe": { "typ": "number" },
                "drehrate": { "typ": "number" },
                "bodenanteil": { "typ": "number" },
                "graenzhoehe": { "typ": "number" },
                "verdrehung": { "typ": "number" }
            } }),
        ),
        |args| {
            let start = args
                .get("start")
                .and_then(Value::as_array)
                .filter(|a| a.len() == 2)
                .ok_or("wetter-wind: 'start' braucht zwei Zahlen [x,z]")?;
            let wind = (
                start[0].as_f64().ok_or("wetter-wind: start[0] keine Zahl")?,
                start[1].as_f64().ok_or("wetter-wind: start[1] keine Zahl")?,
            );
            let zeit = zahl(&args, "zeit", 0.0)?;
            let hoehe = zahl(&args, "hoehe", 0.0)?;
            let wechsel = WindWechsel::neu(
                zahl(&args, "drehrate", 0.0)?,
                zahl(&args, "bodenanteil", BODENANTEIL_VORGABE)?,
                zahl(&args, "graenzhoehe", GRAENZHOEHE_VORGABE)?,
                zahl(&args, "verdrehung", 0.0)?,
            )?;
            let (wx, wz) = wechsel.wind_am_ort(wind, zeit, hoehe)?;
            let mut profil = Vec::with_capacity(10);
            for h in [0.0, 10.0, 25.0, 50.0, 100.0, 200.0, 400.0, 800.0, 1600.0, 3200.0] {
                let (px, pz) = wechsel.wind_am_ort(wind, zeit, h)?;
                profil.push(json!({
                    "hoehe": h,
                    "faktor": wechsel.faktor(h),
                    "wind_x": px,
                    "wind_z": pz,
                }));
            }
            Ok(json!({
                "wind_x": wx,
                "wind_z": wz,
                "winkel": wechsel.winkel(zeit, hoehe),
                "faktor": wechsel.faktor(hoehe),
                "profil": profil,
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.wetter_wolken",
            "Der Wolkenwind (Wolkenkasten, erster Schlag): Wind formt die Wolkendecke. Gegeben ein Wind 'start': [x,z] m/s (Karten- oder Windmesser-Wind), verschiebt die Tür das Abtastfeld der Decke — die Huelle zieht mit 'zug' (0..=1 Vorgabe 0.6) der Windgeschwindigkeit mit der Weltzeit 'zeit' (s, Vorgabe 0), Raumwind walzt sie bei 'streckung' (0..=3 Vorgabe 1.2) quer zum Winde zu Strassen, und 'risse' (0..=1 Vorgabe 0) reisst Locher in die Decke: ein zweites, in Windlaenge gestrecktes Schwachstellen-Feld, das der Wind auffasert. Ein optionaler 'wirbel'-Block {'x','z' Kern m Vorgabe 0/0, 'staerke' ±3.2 rad Vorgabe 1.5, 'radius' 200..=50000 m Vorgabe 4000, 'auge' 0..=1 Vorgabe 0.9, 'trichter' 0..=1 Vorgabe 0} dreht die Decke zur Spiralarme-Zyklone: differentielle Scherung plus radiales Einlaufen, im Kern blendet das Auge die Bewoelkung blank, und ab 2.4 rad Drall traegt der Kern den Tornadowolken-Trichter. Die Schicht-Huelle kommt aus 'schicht' {'base_y' 18, 'top_y' 40, 'band' 6, 'coverage' 0.5, 'dichte' 0.8, 'scale' 90 m, 'samen' 7 — Zahlen wie im Kern}. Gemittelt an der Weltstelle 'x'/'z' zur Höhe 'hoehe' (Vorgabe 29 m) meldet die Tür den Abtastpunkt 'feld_x'/'feld_z', Drall, Riss-Blende 'loch', 'auge', 'trichter', die Bewoelkung 'bedeckung' samt 'bedeckung_roh' ohne Verformung und die Huellendichte 'dichte'; mit Wirbel dazu die Kern-Schnitttafel 'quer' (je Eintrag 'abstand', 'drall', 'auge', 'trichter', 'bedeckung') ueber ±1.2 Radius und den 'raster_stempel' ueber ein 16x16-Feld — zweimal gleiche Parameter, zweimal bitgleiche Decke. Der WGSL-Spiegel sitzt in `wolkenform.wgsl`; die Szene kennt den Wind als Verbraucher der Froxel-Wolken: `DeferredFroxel.wind` verformt die Zell-Dichte Zug-für-Zug wie der Kern (Parity-Tor `re-wgpu/tests/wolkenwind.rs`)",
            json!({ "typ": "object", "felder": {
                "start": {},
                "zeit": { "typ": "number" },
                "hoehe": { "typ": "number" },
                "zug": { "typ": "number" },
                "streckung": { "typ": "number" },
                "risse": { "typ": "number" },
                "wirbel": {},
                "schicht": {},
                "x": { "typ": "number" },
                "z": { "typ": "number" }
            } }),
        ),
        |args| {
            let start = args
                .get("start")
                .and_then(Value::as_array)
                .filter(|a| a.len() == 2)
                .ok_or("wetter-wolken: 'start' braucht zwei Zahlen [x,z]")?;
            let wx = start[0].as_f64().ok_or("wetter-wolken: start[0] keine Zahl")?;
            let wz = start[1].as_f64().ok_or("wetter-wolken: start[1] keine Zahl")?;
            let zeit = zahl(&args, "zeit", 0.0)?;
            let zieh = zahl(&args, "zug", 0.6)?;
            let streckung = zahl(&args, "streckung", 1.2)?;
            let risse = zahl(&args, "risse", 0.0)?;
            let mut wind = Wolkenwind::neu(
                wx as f32,
                wz as f32,
                zeit,
                zieh as f32,
                streckung as f32,
                risse as f32,
            )
            .map_err(|e| e.replace("wolkenform: ", "wetter-wolken: "))?;
            if let Some(w) = args.get("wirbel") {
                if !w.is_null() {
                    let wv = Wirbel::neu(
                        zahl(w, "x", 0.0)? as f32,
                        zahl(w, "z", 0.0)? as f32,
                        zahl(w, "staerke", 1.5)? as f32,
                        zahl(w, "radius", 4000.0)? as f32,
                        zahl(w, "auge", 0.9)? as f32,
                        zahl(w, "trichter", 0.0)? as f32,
                    )
                    .map_err(|e| e.replace("wolkenform: ", "wetter-wolken: "))?;
                    wind = wind.mit_wirbel(wv);
                }
            }
            let s = args.get("schicht").cloned().unwrap_or(Value::Null);
            let samen = match s.get("samen") {
                Some(_) => {
                    let v = samen_aus(&s)?;
                    u32::try_from(v).map_err(|_| "wetter-wolken: 'samen' ueber u32".to_string())?
                }
                None => 7,
            };
            let schicht = CloudLayer {
                base_y: zahl(&s, "base_y", 18.0)? as f32,
                top_y: zahl(&s, "top_y", 40.0)? as f32,
                band: zahl(&s, "band", 6.0)? as f32,
                coverage: zahl(&s, "coverage", 0.5)? as f32,
                density: zahl(&s, "dichte", 0.8)? as f32,
                scale: zahl(&s, "scale", 90.0)? as f32,
                g: 0.6,
                ms: 0.15,
                albedo: [1.0, 1.0, 1.0],
                seed: samen,
            };
            let x = zahl(&args, "x", 0.0)? as f32;
            let z = zahl(&args, "z", 0.0)? as f32;
            let hoehe = zahl(&args, "hoehe", 29.0)? as f32;
            let b = wolken_bild(&wind, &schicht, [x, hoehe, z])
                .map_err(|e| e.replace("wolkenform: ", "wetter-wolken: "))?;
            // Kern-Schnitt quer durch den Wirbel: 11 Proben ueber ±1.2 Radius.
            let mut quer = Vec::new();
            if let Some(wv) = wind.wirbel {
                for k in 0..11i32 {
                    let ab = (k - 5) as f32 * 0.24 * wv.radius;
                    let q = wolken_bild(&wind, &schicht, [wv.x + ab, hoehe, wv.z])
                        .map_err(|e| e.replace("wolkenform: ", "wetter-wolken: "))?;
                    quer.push(json!({
                        "abstand": ab,
                        "drall": q.drall as f64,
                        "auge": q.auge as f64,
                        "trichter": q.trichter as f64,
                        "bedeckung": q.bedeckung as f64,
                    }));
                }
            }
            // Raster-Stempel ueber der Decke um die Weltstelle.
            let masche = schicht.scale * 4.0;
            let mut werte = Vec::with_capacity(16 * 16);
            for iz in 0..16i32 {
                for ix in 0..16i32 {
                    let px = x + (ix as f32 - 7.5) * masche;
                    let pz = z + (iz as f32 - 7.5) * masche;
                    let r = wolken_bild(&wind, &schicht, [px, hoehe, pz])
                        .map_err(|e| e.replace("wolkenform: ", "wetter-wolken: "))?;
                    werte.push(quant(r.dichte as f64) as f64);
                }
            }
            Ok(json!({
                "feld_x": b.feld_x as f64,
                "feld_z": b.feld_z as f64,
                "drall": b.drall as f64,
                "loch": b.loch as f64,
                "auge": b.auge as f64,
                "trichter": b.trichter as f64,
                "bedeckung": b.bedeckung as f64,
                "bedeckung_roh": b.bedeckung_roh as f64,
                "dichte": b.dichte as f64,
                "quer": quer,
                "raster_stempel": hex16(stempel(&werte)),
            }))
        },
    );
}

// ── Segelkette: das Schiff fährt aus dem Wind ─────────────────────────

/// Die Segel-Ausrichtung des Schiffes (Segelkette, Folge-Box 5d):
/// Kurs (Vorwärts-Einheitsvektor, wird normiert aufgenommen),
/// Segelfläche (m²) und Verdrängung (kg). Alles `Copy` wie der Rest.
#[derive(Clone, Copy, Debug)]
pub struct Segel {
    /// Normierter Kurs-Vektor (x, z) — wohin der Bug zeigt.
    pub kurs: (f64, f64),
    /// Segelfläche (m²), 0.5..=5000.
    pub flaeche: f64,
    /// Verdrängung (kg), 20..=2_000_000.
    pub verdraengung: f64,
}

impl Segel {
    /// Nimmt Kurs, Fläche und Verdrängung ab — der Kurs wird
    /// normiert, die Güteprüfung hält Wächter.
    pub fn neu(kurs: (f64, f64), flaeche: f64, verdraengung: f64) -> Result<Self, String> {
        if !(kurs.0.is_finite() && kurs.1.is_finite()) {
            return Err("segl: Kurs ist nicht endlich".into());
        }
        let l2 = kurs.0 * kurs.0 + kurs.1 * kurs.1;
        if l2 < 1e-8 {
            return Err("segl: Kurs ist ein Punkt — kein Bug, keine Fahrt".into());
        }
        let l = l2.sqrt();
        if !(flaeche.is_finite() && (0.5..=5000.0).contains(&flaeche)) {
            return Err("segl: Segelflaeche muss zwischen 0.5 und 5000 m2 liegen".into());
        }
        if !(verdraengung.is_finite() && (20.0..=2_000_000.0).contains(&verdraengung)) {
            return Err("segl: Verdraengung muss zwischen 20 und 2000000 kg liegen".into());
        }
        Ok(Segel {
            kurs: (kurs.0 / l, kurs.1 / l),
            flaeche,
            verdraengung,
        })
    }
}

/// Der Autopilot der Segelkette: ein Zweck auf der Karte, ein
/// Steuergang und eine Nähe, ab der das Schiff als angekommen gilt.
/// Der Kurs wird damit ZUSTAND der Kette — das Ruder folgt ihm, und
/// [`kreuz_soll`] wählt je Takt den Bug, der dem Zweck am nächsten
/// kommt, notfalls über Kreuze gegen den Wind.
#[derive(Clone, Copy, Debug)]
pub struct Autopilot {
    /// Zielort (x, z) in Metern.
    pub ziel: (f64, f64),
    /// Steuergang (1/s, 0.005..=20): wie fest das Ruder hält.
    pub steuergang: f64,
    /// Nähe (Meter, 0.5..=1000): unter ihr gilt der Zweck als erreicht.
    pub naete: f64,
}

impl Autopilot {
    /// Nimmt Zweck, Steuergang und Nähe ab — mit Wächtern über
    /// Endlichkeit und Spannen.
    pub fn neu(ziel: (f64, f64), steuergang: f64, naete: f64) -> Result<Self, String> {
        if !(ziel.0.is_finite() && ziel.1.is_finite()) {
            return Err("autosteur: Ziel ist nicht endlich".into());
        }
        if !(steuergang.is_finite() && (0.005..=20.0).contains(&steuergang)) {
            return Err("autosteur: Steuergang muss zwischen 0.005 und 20 1/s liegen".into());
        }
        if !(naete.is_finite() && (0.5..=1000.0).contains(&naete)) {
            return Err("autosteur: Naehe muss zwischen 0.5 und 1000 Metern liegen".into());
        }
        Ok(Autopilot {
            ziel,
            steuergang,
            naete,
        })
    }
}

/// Der Windwechsel (Folge-Box 5d): der Wind dreht langsam mit der
/// Weltuhr und bläst mit der Höhe zu — die zwei Antworten, die der
/// Spieler sucht: dreht der Wind, sodass er reagieren kann, und bläst
/// es oben schneller als unten?
///
/// * `drehrate` (rad/s, |x| ≤ `DREHRATE_MAX` ≈ 69°/min): an der
///   WELTZEIT fest, nicht an der Fahrt — alle auf demselben Meer sehen
///   zur selben Zeit denselben Wind, und die Seeänderung kommt langsam
///   genug, um die Segel darauf einzustellen;
/// * `bodenanteil` (0.05..=1): Windanteil dicht überm Wasser — die
///   Reibung raubt der Grundschicht;
/// * `graenzhoehe` (10..=5000 m): darüber bläst der volle Wind;
/// * `verdrehung` (0..=1.2 rad): so weit steht der Wind zwischen
///   Wasser und Grenzhöhe zusätzlich schräg (Ekman-Verdrehung, als
///   Wurzel-Mischung vereinfacht).
///
/// Die Mischung über der Höhe ist `sqrt(hoehe/graenzhoehe)` — eine
/// Hauswurzel, ein Muster für Stärke und Richtung; die Drehung rechnet
/// mit der Hausfunktion [`crate::meer::sinus_kosinus`], nicht mit libm.
#[derive(Clone, Copy, Debug)]
pub struct WindWechsel {
    /// Drehrate (rad/s) an der Weltuhr.
    pub drehrate: f64,
    /// Windanteil (0..=1) dicht überm Wasser.
    pub bodenanteil: f64,
    /// Grenzhöhe (m) — darüber bläst der volle Wind.
    pub graenzhoehe: f64,
    /// Verdrehung (rad) zwischen Wasser und Grenzhöhe.
    pub verdrehung: f64,
}

impl WindWechsel {
    /// Nimmt Drehrate, Bodenanteil, Grenzhöhe und Verdrehung ab — die
    /// Wächter halten die Spannen und die Endlichkeit.
    pub fn neu(
        drehrate: f64,
        bodenanteil: f64,
        graenzhoehe: f64,
        verdrehung: f64,
    ) -> Result<Self, String> {
        if !(drehrate.is_finite() && drehrate.abs() <= DREHRATE_MAX) {
            return Err(format!(
                "wind_wechsel: Drehrate muss zwischen -{DREHRATE_MAX} und {DREHRATE_MAX} rad/s liegen"
            ));
        }
        if !(bodenanteil.is_finite() && (BODENANTEIL_MIN..=1.0).contains(&bodenanteil)) {
            return Err(format!(
                "wind_wechsel: Bodenanteil muss zwischen {BODENANTEIL_MIN} und 1 liegen"
            ));
        }
        if !(graenzhoehe.is_finite() && (GRAENZHOEHE_MIN..=GRAENZHOEHE_MAX).contains(&graenzhoehe))
        {
            return Err(format!(
                "wind_wechsel: Grenzhoehe muss zwischen {GRAENZHOEHE_MIN} und {GRAENZHOEHE_MAX} Metern liegen"
            ));
        }
        if !(verdrehung.is_finite() && (0.0..=VERDREHUNG_MAX).contains(&verdrehung)) {
            return Err(format!(
                "wind_wechsel: Verdrehung muss zwischen 0 und {VERDREHUNG_MAX} rad liegen"
            ));
        }
        Ok(WindWechsel {
            drehrate,
            bodenanteil,
            graenzhoehe,
            verdrehung,
        })
    }
    /// Der Mischanteil 0..=1 der Höhe — 0 am (und unter dem) Wasser,
    /// 1 über der Grenzhöhe, dazwischen die Wurzel des Höhenanteils.
    fn mischung(&self, hoehe: f64) -> f64 {
        if hoehe <= 0.0 {
            0.0
        } else if hoehe >= self.graenzhoehe {
            1.0
        } else {
            (hoehe / self.graenzhoehe).sqrt()
        }
    }
    /// Der Stärke-Faktor des Winds in Höhe `hoehe` — am Wasser der
    /// Bodenanteil, über der Grenzhöhe 1.
    pub fn faktor(&self, hoehe: f64) -> f64 {
        self.bodenanteil + (1.0 - self.bodenanteil) * self.mischung(hoehe)
    }
    /// Der Drehwinkel (rad) zur Weltzeit `zeit` (s) in Höhe `hoehe` —
    /// Uhr-Drehung plus Verdrehung mit der Höhe.
    pub fn winkel(&self, zeit: f64, hoehe: f64) -> f64 {
        self.drehrate * zeit + self.verdrehung * self.mischung(hoehe)
    }
    /// Der Wind zur Weltzeit `zeit` (s) in Höhe `hoehe`: der Grundwind,
    /// um [`winkel`](Self::winkel) gedreht und mit [`faktor`](Self::faktor)
    /// gestärkt. Nur Drehung und Skalierung — die Länge dreht nicht mit.
    pub fn wind_am_ort(
        &self,
        wind: (f64, f64),
        zeit: f64,
        hoehe: f64,
    ) -> Result<(f64, f64), String> {
        for w in [wind.0, wind.1, zeit, hoehe] {
            if !w.is_finite() {
                return Err(
                    "wind_wechsel: Wind-, Zeit- oder Höhen-Eingabe ist nicht endlich".into(),
                );
            }
        }
        let (s, c) = crate::meer::sinus_kosinus(self.winkel(zeit, hoehe))?;
        let f = self.faktor(hoehe);
        Ok((f * (c * wind.0 - s * wind.1), f * (s * wind.0 + c * wind.1)))
    }
}

/// Die Segelpolare als reine Datentür: gegeben wahrer Wind, Fahrt
/// über Grund, Strom, Kurs und Lesestufe meldet sie die Beschleunigung
/// (x, z m/s²) und die Krängungsskala 0..=1 (Quer-Kraft über Gewicht,
/// dokumentierter Skalar, kein Neigungswinkel).
///
/// Die Rechnung ist bewusst Volksschul-Arithmetik (`+ - * / sqrt`):
/// scheinbarer Wind `aw = wind − fahrt` (die Luft hängt am Grund);
/// `c = −(aw-Einheitsvektor · kurs)` ist der Kosinus des Anwindwinkels
/// (1 = Wind von vorn); die Polare `pol = (NOGO − c)·(c + 1)` auf dem
/// Band `−1 < c < NOGO` lufft in der No-Go-Zone und vor dem Wind,
/// ihr Gipfel liegt knapp achter dem Raumwind — eine dokumentierte
/// Mittel-Regel ohne Segel-Tricks. Der Kraftvektor steht senkrecht
/// auf die geschtzte Segelsehne (`n = aw-Hut + kurs-Hut`, normiert);
/// der Seegang refft die Fläche bei `SEEGANG_DAMPF·stufe`, und der
/// Wasserwiderstand `WASSER_REIB·v_rel²` bremst relativ zum Strom.
/// Der Kiel (seitliche Fahrt tilgen) ist Integrationswerk und lebt
/// in der Kette, nicht hier.
pub fn segel_kraft(
    wind: (f64, f64),
    fahrt: (f64, f64),
    strom: (f64, f64),
    segel: &Segel,
    stufe: f64,
) -> Result<(f64, f64, f64), String> {
    for w in [wind.0, wind.1, fahrt.0, fahrt.1, strom.0, strom.1, stufe] {
        if !w.is_finite() {
            return Err("segl: Kraft-Eingabe ist nicht endlich".into());
        }
    }
    let stufe_k = stufe.clamp(0.0, 1.0);
    // Scheinbarer Wind und sein Kosinus gegen den Bug.
    let (awx, awz) = (wind.0 - fahrt.0, wind.1 - fahrt.1);
    let aw2 = awx * awx + awz * awz;
    // Wasserwiderstand (immer, auch bei Flaute am Segel).
    let (relx, relz) = (fahrt.0 - strom.0, fahrt.1 - strom.1);
    let rel2 = relx * relx + relz * relz;
    let mut ax = 0.0;
    let mut az = 0.0;
    let mut kraengung = 0.0;
    if aw2 > 0.0 {
        let vaw = aw2.sqrt();
        let ux = awx / vaw;
        let uz = awz / vaw;
        let c = -(ux * segel.kurs.0 + uz * segel.kurs.1);
        if c < SEGEL_NOGO {
            let pol = (SEGEL_NOGO - c) * (c + 1.0);
            if pol > 0.0 {
                let wirk = segel.flaeche * (1.0 - SEEGANG_DAMPF * stufe_k);
                let kraft = SEGEL_FAKTOR * wirk * aw2 * pol;
                let beschl = kraft / segel.verdraengung;
                // Normale auf die Sehne: Summe der Einheitsvektoren.
                let nx = ux + segel.kurs.0;
                let nz = uz + segel.kurs.1;
                let nn = (nx * nx + nz * nz).sqrt();
                let (n_x, n_z) = (nx / nn, nz / nn);
                ax += beschl * n_x;
                az += beschl * n_z;
                // Krängungsskala: Queranteil der Kraft über Gewicht.
                let quer = (n_x * -segel.kurs.1 + n_z * segel.kurs.0).abs();
                let skala = kraft * quer / (segel.verdraengung * G);
                kraengung = if skala > 1.0 { 1.0 } else { skala };
            }
        }
    }
    if rel2 > 0.0 {
        let vrel = rel2.sqrt();
        let reib = WASSER_REIB * rel2 / vrel;
        ax -= reib * relx;
        az -= reib * relz;
    }
    Ok((ax, az, kraengung))
}

/// Der Zweckkurs des Autopiloten (Kreuzregel): gegeben wahrer Wind,
/// Bug, Richtung zum Zweck und die gehaltene Kreuzzug-Seite meldet die
/// Funktion den Kurs, den das Ruder anstrebt, die neue Seite und ob
/// eben gewendet wurde.
///
/// Liegt der Zweck außerhalb der No-Go-Zone (`wind·zum > −SEGEL_NOGO`,
/// mit dem wahren Wind als Näherung für den scheinbaren), läuft das
/// Schiff ihn direkt an. Liegt er hoch am Wind, wählt die Regel einen
/// der beiden Am-Wind-Kurse: 45°-Drehungen des reinen Vor-Wind-Kurses
/// [`KREUZ_KOS`] — zwei Kandidaten, beide jenseits der No-Go-Grenze,
/// und derjenige mit dem größeren Vorteil auf den Zweck gewinnt. Der
/// gehaltene Zug wird mit [`KREUZ_MARGE`] bevorzugt, sonst springt der
/// Bug auf der Winkelhalbierenden des Ziels hin und her; so entsteht
/// ein echter Schlag gegen den Wind: Kreuz um Kreuz, mit Wenden.
/// Volksschul-Arithmetik, keine Transzendenten.
pub fn kreuz_soll(
    wind: (f64, f64),
    kurs: (f64, f64),
    zum: (f64, f64),
    seite: i32,
) -> Result<((f64, f64), i32, bool), String> {
    for w in [wind.0, wind.1, kurs.0, kurs.1, zum.0, zum.1] {
        if !w.is_finite() {
            return Err("autosteur: Eingabe ist nicht endlich".into());
        }
    }
    let wl2 = wind.0 * wind.0 + wind.1 * wind.1;
    let zl2 = zum.0 * zum.0 + zum.1 * zum.1;
    if wl2 <= 0.0 || zl2 <= 0.0 {
        // Flaute oder Zweck auf dem Bugscheit: der Bug hält, was er hat.
        return Ok((kurs, seite, false));
    }
    let wl = wl2.sqrt();
    let (wx, wz) = (wind.0 / wl, wind.1 / wl);
    let zl = zl2.sqrt();
    let (zx, zz) = (zum.0 / zl, zum.1 / zl);
    if wx * zx + wz * zz > -SEGEL_NOGO {
        // Der Zweck ist frei: direkte Fahrt, kein Kreuzzug.
        return Ok(((zx, zz), 0, false));
    }
    // Die beiden Am-Wind-Kurse: Vor-Wind-Richtung (−wind) um ±45°.
    let (px, pz) = (KREUZ_KOS * (-wx + wz), KREUZ_KOS * (-wx - wz));
    let (mx, mz) = (KREUZ_KOS * (-wx - wz), KREUZ_KOS * (wx - wz));
    let dp = px * zx + pz * zz;
    let dm = mx * zx + mz * zz;
    let (gibt_x, gibt_z, neu) = match seite {
        1 => {
            if dp + KREUZ_MARGE >= dm {
                (px, pz, 1)
            } else {
                (mx, mz, -1)
            }
        }
        -1 => {
            if dm + KREUZ_MARGE >= dp {
                (mx, mz, -1)
            } else {
                (px, pz, 1)
            }
        }
        _ => {
            if dp >= dm {
                (px, pz, 1)
            } else {
                (mx, mz, -1)
            }
        }
    };
    Ok(((gibt_x, gibt_z), neu, seite != 0 && neu != seite))
}

/// Ergebnis der Segelkette: wie bei der Driftkette Spur und Stufen,
/// dazu Logbuch-Zahlen — Stempel über der Fahrt relativ zum Wasser je
/// Schritt, mittlere Fahrt (Fenster wie `mittlere_drift`), höchste
/// Krängung und Endfahrt.
#[derive(Clone, Debug)]
pub struct SegelErgebnis {
    pub drift: DriftErgebnis,
    /// Die gelesenen Stufen — eine je Intervallgrenze.
    pub stufen: Vec<Stufe>,
    /// Stempel über (fahrt_x, fahrt_z) je Schritt — das Logbuch.
    pub fahrt_stempel: u64,
    /// Mittlere Fahrt relativ zum Wasser über letzten 600 Schritte.
    pub mittlere_fahrt: f64,
    /// Höchste Krängungsskala über die ganze Kette.
    pub hoechste_kraengung: f64,
    /// Fahrt relativ zum Wasser beim letzten Schritt (x, z).
    pub ende_fahrt: (f64, f64),
    /// Stempel über dem Kurs (x, z) je Schritt — ohne Autopilot ein
    /// Standbild aus dem vorgespielten Kurs.
    pub kurs_stempel: u64,
    /// Wie oft der Autopilot wendete (Kreuzzug-Wechsel); 0 ohne ihn.
    pub wenden: u64,
    /// Hat der Autopilot seine Nähe unterschritten? Ohne ihn `false`.
    pub ziel_erreicht: bool,
    /// Luftlinie zum Zweck beim letzten Schritt; `f64::NAN` ohne Autopilot.
    pub end_distanz: f64,
    /// Bugrichtung beim letzten Schritt — ohne Autopilot der Vorgabenkurs.
    pub ende_kurs: (f64, f64),
}

/// Die Segelkette: die Driftkette mit SEGEL statt Schub. Je Intervall
/// liest sie Wind AN DER SCHIFFSSTELLE und verbereitet das Blatt neu
/// (Auftrieb, Mitreißer vertikal, Takt — dieselbe Rechnung wie in der
/// Driftkette; das Blatt liegt ortsfest, ohne Schiebe-Versatz);
/// der Vortrieb kommt aus `segel_kraft`: scheinbarer Wind, Polare,
/// Kiel (seitliche Fahrt relativ zum Wasser wird mit `KIEL_SEITLICH`
/// herausgezogen) und quadratischer Wasserwiderstand. Ohne Wind kein
/// Vortrieb, in der No-Go-Zone lufft es, und der Strom treibt das
/// Schiff trotzdem — Fahrphysik statt vorgespielter Schubvektor.
///
/// Mit [`Autopilot`] wird der Kurs zusätzlich ZUSTAND: je Takt steuert
/// das Ruder den Bug mit [`kreuz_soll`] auf den Zweck — liegt der Zweck
/// hoch am Wind, kreuzt das Schiff in Schlägen hinüber und zählt die
/// Wenden. Mit [`WindWechsel`] dreht dazu der Wind selbst langsam mit
/// der Weltuhr und tritt gedämpft aus der Grundschicht — das Segel
/// spürt jede Drehung am scheinbaren Wind. Ohne beide bleibt die Kette
/// bitbildgleich zur ersten Segelfassung.
#[allow(clippy::too_many_arguments)]
pub fn karte_segl_kette(
    karten: &Rahmen,
    zelle: Option<&Zelle>,
    start_zeit_s: f64,
    blatt_kanten: usize,
    blatt_laenge: f64,
    blatt_samen: u64,
    segel: &Segel,
    autosteur: Option<&Autopilot>,
    wechsel: Option<&WindWechsel>,
    start: (f64, f64, f64),
    radius: f64,
    dichte: f64,
    schritte: u64,
    intervall: u64,
) -> Result<SegelErgebnis, String> {
    if !(2..=64).contains(&blatt_kanten) || blatt_kanten & blatt_kanten.saturating_sub(1) != 0 {
        return Err("segl-kette: Blatt-Kantenlaenge muss Zweierpotenz 2..=64 sein".into());
    }
    if !(blatt_laenge.is_finite() && (10.0..=4096.0).contains(&blatt_laenge)) {
        return Err("segl-kette: Blatt-Laenge muss zwischen 10 und 4096 Metern liegen".into());
    }
    if !(dichte.is_finite() && (50.0..=20000.0).contains(&dichte)) {
        return Err("segl-kette: Koerper-dichte muss zwischen 50 und 20000 kg/m3 liegen".into());
    }
    if !(radius.is_finite() && (0.05..=10.0).contains(&radius)) {
        return Err("segl-kette: Koerper-radius muss zwischen 0.05 und 10 Metern liegen".into());
    }
    if schritte > SCHRITTE_MAX {
        return Err(format!(
            "segl-kette: {schritte} Schritte uebersteigen das Maximum {SCHRITTE_MAX}"
        ));
    }
    if intervall == 0 || intervall > SCHRITTE_MAX {
        return Err(format!(
            "segl-kette: Intervall muss zwischen 1 und {SCHRITTE_MAX} liegen"
        ));
    }
    let mut welt = World::new(WorldCfg::default());
    let koerper = welt.add(Body::sphere(
        glam::Vec3::new(start.0 as f32, start.1 as f32, start.2 as f32),
        radius as f32,
        1.0,
    ));
    let dt = welt.cfg.fixed_dt as f64;
    let mut feld = vec![0.0; blatt_kanten * blatt_kanten];
    let mut strom = (0.0, 0.0);
    let mut wind = (0.0, 0.0);
    let mut haltung = 0.0_f64;
    let mut stufen: Vec<Stufe> = Vec::new();
    let mut spur: Vec<f64> = Vec::with_capacity(schritte as usize * 3);
    let mut fahrt_log: Vec<f64> = Vec::with_capacity(schritte as usize * 2);
    let mut tiefe_summe = 0.0_f64;
    let mut drift_summe = 0.0_f64;
    let mut fahrt_summe = 0.0_f64;
    let mut fenster = 0_u64;
    let mut hoechste_k = 0.0_f64;
    // Der Kurs ist Zustand: ohne Autopilot die ganze Kette über die
    // vorgespielte Richtung (bitbildgleich zur ersten Segelfassung),
    // mit ihm folgt das Ruder dem Zweck.
    let mut segel = *segel;
    let mut kx = segel.kurs.0;
    let mut kz = segel.kurs.1;
    let mut seite = 0_i32;
    let mut wenden = 0_u64;
    let mut ziel_erreicht = false;
    let mut kurs_log: Vec<f64> = Vec::new();
    for schritt in 0..schritte {
        if schritt % intervall == 0 {
            // Die Wettergeschichte an der Schiffsstelle lesen —
            // bitbildgleich zur Driftkette.
            let b = welt.body(koerper);
            let (px, pz) = (b.pos.x as f64, b.pos.z as f64);
            let zeit_s = start_zeit_s + schritt as f64 * dt;
            let (_, wx, wz, v, ziel_hs, gekappt) = wetter_ort(px, pz, zeit_s, karten, zelle)?;
            // Der Windwechsel: langsam gedreht mit der Weltuhr und
            // gedämpft aus der Grundschicht (Schiffsstelle: Höhe 0).
            let (wx, wz) = match wechsel {
                Some(w) => w.wind_am_ort((wx, wz), zeit_s, 0.0)?,
                None => (wx, wz),
            };
            let staerke = if v <= 0.0 || ziel_hs <= 0.0 {
                0.0
            } else {
                let messung =
                    sturm_setzung(ziel_hs, wx, wz, blatt_kanten, blatt_laenge, blatt_samen)?;
                messung["staerke"]
                    .as_f64()
                    .ok_or("Sturm-Kern meldet keine Staerke")?
            };
            feld = spektral_kachel(
                blatt_kanten,
                blatt_laenge,
                wx,
                wz,
                staerke,
                blatt_samen,
                0.0,
            )?;
            strom = (wx * STROM_FAKTOR, wz * STROM_FAKTOR);
            wind = (wx, wz);
            haltung = staerke;
            stufen.push(Stufe {
                zeit_s,
                ort: (px, pz),
                wind: (wx, wz),
                staerke,
                gekappt,
            });
        }
        // Koerpertakt: Schwimmen wie in der Driftkette — nur die
        // wagrechte Bewegung kommt aus dem Segel statt aus dem Schub.
        let b = welt.body(koerper);
        let (px, py, pz) = (b.pos.x as f64, b.pos.y as f64, b.pos.z as f64);
        let hoehe = see_abtasten(&feld, blatt_kanten, blatt_laenge, 0.0, 0.0, px, pz)?;
        let eintauch = hoehe - (py - radius);
        let v_anteil = if eintauch < 0.0 {
            0.0
        } else if eintauch > 2.0 * radius {
            1.0
        } else {
            eintauch / (2.0 * radius)
        };
        if eintauch > 0.0 {
            let b = welt.body_mut(koerper);
            b.sleeping = false;
        }
        let hub = (RHO_WASSER / dichte) * G * v_anteil;
        let b = welt.body_mut(koerper);
        let vy = b.lin.y as f64;
        let vx = b.lin.x as f64;
        let vz = b.lin.z as f64;
        b.lin.y = (mitreißen(vy, 0.0, SENK_KOEFF * v_anteil, dt) + hub * dt) as f32;
        // Ruderstand je Takt (nur mit Autopilot): der Zweck gibt den
        // Sollkurs, hoch am Wind über Kreuze — und das Ruder dreht den
        // Bug mit dem Steuergang hin, bevor das Segel rechnet.
        if let Some(steu) = autosteur {
            let (zx, zz) = (steu.ziel.0 - px, steu.ziel.1 - pz);
            let abstand = (zx * zx + zz * zz).sqrt();
            if ziel_erreicht || abstand <= steu.naete {
                // Angekommen: das Ruder liegt bei, der Bug hält.
                ziel_erreicht = true;
            } else {
                let (soll, neue_seite, flip) = kreuz_soll(wind, (kx, kz), (zx, zz), seite)?;
                if flip {
                    wenden += 1;
                }
                seite = neue_seite;
                let gang = (steu.steuergang * dt).clamp(0.0, 1.0);
                let nx = kx + gang * (soll.0 - kx);
                let nz = kz + gang * (soll.1 - kz);
                let nl = (nx * nx + nz * nz).sqrt();
                if nl > 0.0 {
                    kx = nx / nl;
                    kz = nz / nl;
                    segel.kurs = (kx, kz);
                }
            }
            kurs_log.extend_from_slice(&[kx, kz]);
        }
        // Segel: Kraft, dann Kiel — seitliche Fahrt relativ zum
        // Wasser wird herausgezogen, vorwaerts bleibt stehen.
        let (ax, az, kraengung) = segel_kraft(wind, (vx, vz), strom, &segel, haltung)?;
        if kraengung > hoechste_k {
            hoechste_k = kraengung;
        }
        let vx = vx + ax * dt;
        let vz = vz + az * dt;
        let relx = vx - strom.0;
        let relz = vz - strom.1;
        let vor = relx * kx + relz * kz;
        let sx = mitreißen(relx - vor * kx, 0.0, KIEL_SEITLICH, dt);
        let sz = mitreißen(relz - vor * kz, 0.0, KIEL_SEITLICH, dt);
        b.lin.x = (strom.0 + vor * kx + sx) as f32;
        b.lin.z = (strom.1 + vor * kz + sz) as f32;
        welt.step();
        let b = welt.body(koerper);
        let (x, y, z) = (b.pos.x as f64, b.pos.y as f64, b.pos.z as f64);
        let (vx, vz) = (b.lin.x as f64, b.lin.z as f64);
        let (f_rx, f_rz) = (vx - strom.0, vz - strom.1);
        spur.extend_from_slice(&[x, y, z]);
        fahrt_log.extend_from_slice(&[f_rx, f_rz]);
        if schritt + 600 >= schritte {
            tiefe_summe += hoehe - y;
            drift_summe += (vx * vx + vz * vz).sqrt();
            fahrt_summe += (f_rx * f_rx + f_rz * f_rz).sqrt();
            fenster += 1;
        }
    }
    let (gl, md) = if fenster > 0 {
        (tiefe_summe / fenster as f64, drift_summe / fenster as f64)
    } else {
        (0.0, 0.0)
    };
    let mf = if fenster > 0 {
        fahrt_summe / fenster as f64
    } else {
        0.0
    };
    let end = if spur.is_empty() {
        let b = welt.body(koerper);
        [b.pos.x as f64, b.pos.y as f64, b.pos.z as f64]
    } else {
        [
            spur[spur.len() - 3],
            spur[spur.len() - 2],
            spur[spur.len() - 1],
        ]
    };
    let (ex, ez) = if fahrt_log.is_empty() {
        (0.0, 0.0)
    } else {
        (
            fahrt_log[fahrt_log.len() - 2],
            fahrt_log[fahrt_log.len() - 1],
        )
    };
    let end_distanz = match autosteur {
        None => f64::NAN,
        Some(steu) => {
            let dx = steu.ziel.0 - end[0];
            let dz = steu.ziel.1 - end[2];
            (dx * dx + dz * dz).sqrt()
        }
    };
    Ok(SegelErgebnis {
        drift: DriftErgebnis {
            spur_stempel: stempel(&spur),
            spur,
            gleichlage: gl,
            mittlere_drift: md,
            end,
        },
        stufen,
        fahrt_stempel: stempel(&fahrt_log),
        mittlere_fahrt: mf,
        hoechste_kraengung: hoechste_k,
        ende_fahrt: (ex, ez),
        kurs_stempel: stempel(&kurs_log),
        wenden,
        ziel_erreicht,
        end_distanz,
        ende_kurs: (kx, kz),
    })
}

// ── Tests ─────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn welt(name: &str) -> crate::EditorContext {
        let ordner = std::env::temp_dir().join(format!("re-wetter-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        crate::EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }

    fn karte_args() -> Value {
        json!({ "kanten": 16, "laenge": 2048.0, "samen": "5ea1", "zug": -8.0,
                "halbkugel": 1.0, "zeit": 0.0, "x": 250.0, "z": -600.0 })
    }

    #[test]
    fn karte_zwillinge_bitgleich() {
        // 1) dieselbe Tuer, zweimal gerufen — bitgleiche Ausgabe;
        // 2) Kern und Tuer treffen sich auf dasselbe Wort.
        let ctx = welt("5d-zwilling");
        let a = ctx.call("meer.wetterkarte", karte_args()).unwrap();
        let b = ctx.call("meer.wetterkarte", karte_args()).unwrap();
        assert_eq!(a, b, "Zwillinge mussten bitgleich sein");
        assert_eq!(a["karten_stempel"], b["karten_stempel"]);
    }

    #[test]
    fn wind_grenzen_endlich() {
        // Auf einem Raster: Wind immer endlich, nie ueber der Kappe,
        // und die Kappe meldet, wenn sie klemmt.
        let ctx = welt("5d-grenzen");
        for zeit in [0.0, 7.5, 30.0] {
            for x in [-4000.0, 0.0, 3500.0] {
                let a = json!({ "kanten": 16, "laenge": 2048.0, "zeit": zeit, "x": x, "z": 900.0 });
                let v = ctx.call("meer.wetterkarte", a.clone()).unwrap();
                let vx = v["wind_x"].as_f64().unwrap();
                let vz = v["wind_z"].as_f64().unwrap();
                let betrag = (vx * vx + vz * vz).sqrt();
                assert!(
                    betrag.is_finite() && betrag <= WIND_MAX + 1e-12,
                    "|wind| = {betrag}"
                );
                let gekappt = v["wind_gekappt"].as_bool().unwrap();
                assert!(
                    !gekappt || (betrag - WIND_MAX).abs() <= 1e-9,
                    "geklemmt, aber {betrag}"
                );
                let hs = v["ziel_hs"].as_f64().unwrap();
                assert!((0.0..=HS_MAX).contains(&hs), "ziel_hs = {hs}");
            }
        }
    }

    #[test]
    fn wind_orthogonal_zum_gradienten() {
        // Kerngesetz der geostrophischen Kurzfassung: der Wind steht
        // senkrecht auf dem Druckgradienten, und die Halbkugel kehrt
        // ihn bitgenau um.
        let rahmen = Rahmen {
            kanten: 16,
            laenge: 2048.0,
            samen: 0x5ea1,
            zug: -8.0,
            halbkugel: 1.0,
            welt: None,
        };
        let (wert, gx, gz) = druck_voll(1234.0, -4321.0, 3600.0, &rahmen, None).unwrap();
        assert!(wert > 90_000.0 && wert < 112_000.0, "Pa-Welt: {wert}");
        let (px, pz) = wind_aus_druck(gx, gz, 1.0);
        let (mx, mz) = wind_aus_druck(gx, gz, -1.0);
        assert_eq!(
            px.to_bits(),
            (-mx).to_bits(),
            "Halbkugel muss bitgenau kehren"
        );
        assert_eq!(pz.to_bits(), (-mz).to_bits());
        let skalar = px * gx + pz * gz;
        let lange = (px * px + pz * pz).sqrt() * (gx * gx + gz * gz).sqrt();
        assert!(
            skalar.abs() <= 1e-9 * lange + 1e-30,
            "Skalarprodukt {skalar}"
        );
    }

    #[test]
    fn hs_gesetz_verfuenffacht_sich() {
        // Phillips-Skalierung: doppelter Wind, vierfache Ziel-Hs —
        // im unverknappten Bereich auf 1e-9 genau.
        for w in [3.0, 7.5] {
            let einfach = ziel_hs_aus_wind(w);
            let doppelt = ziel_hs_aus_wind(2.0 * w);
            assert!(
                (doppelt - 4.0 * einfach).abs() <= 1e-9 * einfach,
                "{w} m/s: {doppelt} vs {}",
                4.0 * einfach
            );
        }
    }

    #[test]
    fn koppel_reihe_monoton() {
        let ctx = welt("5d-monoton");
        let v = ctx
            .call(
                "meer.wetter_koppel",
                json!({ "x": 250.0, "z": -600.0, "bis": 3600.0, "takt": 60.0 }),
            )
            .unwrap();
        assert_eq!(v["schritte"], json!(60));
        assert_eq!(v["reihe"].as_array().map(|r| r.len()), Some(60));
        assert_eq!(
            v["monotonie_ok"],
            json!(true),
            "Monotoniebruch der Closed-Form"
        );
        let wind_max = v["wind_max_je"].as_f64().unwrap();
        assert!(wind_max > 0.0 && wind_max <= WIND_MAX);
    }

    #[test]
    fn koppel_nachpraegung_im_band() {
        // Die Mess-Hs der letzten Satzstelle muss zur Ziel-Hs stehen
        // wie beim Sturm-Tor-Beweis: im Nachpraegeband [0.9, 1.15].
        let ctx = welt("5d-nachpraeg");
        let v = ctx
            .call(
                "meer.wetter_koppel",
                json!({ "x": -1000.0, "z": 500.0, "bis": 1800.0, "takt": 60.0 }),
            )
            .unwrap();
        let ziel = v["ziel_hs_letzte"].as_f64().unwrap();
        let gemessen = v["hs_gemessen"].as_f64().unwrap();
        assert!(
            gemessen >= 0.9 * ziel && gemessen <= 1.15 * ziel,
            "Mess-Hs {gemessen} rauscht ausserhalb des Bands um Ziel {ziel}"
        );
    }

    #[test]
    fn sturm_traif_seinen_zielwind() {
        let ctx = welt("5d-traif");
        let v = ctx
            .call(
                "meer.wetter_sturm",
                json!({ "x": 250.0, "z": -600.0, "zeit": 2.0, "ziel_wind": 15.0 }),
            )
            .unwrap();
        let ist = v["wind_ist"].as_f64().unwrap();
        assert!((ist - 15.0).abs() <= 1.5, "wind_ist = {ist}");
        assert_eq!(
            v["traif"],
            json!(true),
            "Abweichung {}",
            v["abweichung_rel"]
        );
        assert!(
            v["amplitude"].as_f64().unwrap() > 0.0,
            "die Zelle muss druecken"
        );
    }

    #[test]
    fn hueeter_wehren_unfug() {
        let ctx = welt("5d-hueter");
        assert!(ctx
            .call("meer.wetterkarte", json!({ "kanten": 7 }))
            .is_err());
        assert!(ctx
            .call("meer.wetterkarte", json!({ "kanten": 128 }))
            .is_err());
        assert!(ctx
            .call("meer.wetterkarte", json!({ "laenge": 128.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetterkarte", json!({ "samen": "nix16" }))
            .is_err());
        assert!(ctx
            .call("meer.wetterkarte", json!({ "zeit": 367.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetterkarte", json!({ "x": 2_000_000.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetterkarte", json!({ "halbkugel": 2.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetter_koppel", json!({ "bis": 86_401.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetter_koppel", json!({ "takt": 0.0 }))
            .is_err());
        assert!(ctx
            .call(
                "meer.wetter_koppel",
                json!({ "bis": 86_400.0, "takt": 1.0 })
            )
            .is_err()); // 86400 Schritte uebersteigen die Reihen-Kappe
        assert!(ctx
            .call("meer.wetter_sturm", json!({ "ziel_wind": 4.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetter_sturm", json!({ "ziel_wind": 36.0 }))
            .is_err());
        assert!(ctx.call("meer.wetter_sturm", json!({})).is_err());
    }

    #[test]
    fn tueren_parity_mit_dem_kern() {
        // Tuer == Kern, auf dasselbe Bit: Karte an fester Stelle und
        // die Sturm-Loesung daneben.
        let ctx = welt("5d-parity");
        let a = karte_args();
        let v = ctx.call("meer.wetterkarte", a.clone()).unwrap();
        let (wert, wx, wz, _, ziel_hs, _) = wetter_ort(
            250.0,
            -600.0,
            0.0,
            &Rahmen {
                kanten: 16,
                laenge: 2048.0,
                samen: 0x5ea1,
                zug: -8.0,
                halbkugel: 1.0,
                welt: None,
            },
            None,
        )
        .unwrap();
        assert_eq!(v["druck"].as_f64().unwrap().to_bits(), wert.to_bits());
        assert_eq!(v["wind_x"].as_f64().unwrap().to_bits(), wx.to_bits());
        assert_eq!(v["wind_z"].as_f64().unwrap().to_bits(), wz.to_bits());
        let (staerke, hs_gemessen) = sturm_dran(ziel_hs, wx, wz, 0x5ea1).unwrap();
        assert_eq!(v["staerke"].as_f64().unwrap().to_bits(), staerke.to_bits());
        assert_eq!(
            v["hs_gemessen"].as_f64().unwrap().to_bits(),
            hs_gemessen.to_bits()
        );
    }

    #[test]
    fn goldstempel_sitzen() {
        // Festgenagelt aus dem ersten ehrlichen Lauf dieser Maschine
        // (2026-12-13, x86_64): Karte, Reihe, Zelle — bitfur alle Zeiten.
        const GOLD_KARTE: &str = "6ad115f8e0daf223";
        const GOLD_REIHE: &str = "20a5cde942fee5df";
        const GOLD_ZELLE: &str = "6015f350cbe3ac6f";
        let ctx = welt("5d-gold");
        let karte = ctx.call("meer.wetterkarte", karte_args()).unwrap();
        assert_eq!(karte["karten_stempel"], json!(GOLD_KARTE));
        let reihe = ctx
            .call(
                "meer.wetter_koppel",
                json!({ "x": 250.0, "z": -600.0, "bis": 3600.0, "takt": 60.0 }),
            )
            .unwrap();
        assert_eq!(reihe["historie_stempel"], json!(GOLD_REIHE));
        let zelle = ctx
            .call(
                "meer.wetter_sturm",
                json!({ "x": 250.0, "z": -600.0, "zeit": 2.0, "ziel_wind": 15.0 }),
            )
            .unwrap();
        assert_eq!(zelle["zellen_stempel"], json!(GOLD_ZELLE));
    }

    // ── Karte→Schiff-Driftkette (Folge-Box 5d) ────────────────────────

    fn kette_args() -> Value {
        json!({
            "x": 300.0, "z": -500.0, "zeit": 1.0,
            "radius": 0.8, "dichte": 400.0, "schub": 5.0,
            "schritte": 120, "intervall": 20,
        })
    }

    #[test]
    fn kette_zwilling_bitgenau() {
        // Zweimal gleiche Parameter, zweimal bitgleiche Kette — die
        // Neuverbereitung je Intervall erbt die Hausdeterminismus-Regel.
        let ctx = welt("5d-kette-zwilling");
        let a = kette_args();
        let links = ctx.call("meer.wetter_drift", a.clone()).unwrap();
        let rechts = ctx.call("meer.wetter_drift", a).unwrap();
        assert_eq!(links, rechts);
        assert_eq!(links["stufenanzahl"], json!(6));
        // Zeitstempel sind absolute Simulationszeit: Start 'zeit' 1 Tag
        // plus Schritt·Takt — der Takt ist das f32-fixed_dt der Welt.
        let dt = (1.0f32 / 60.0) as f64;
        assert_eq!(links["stufen"][0]["zeit_s"].as_f64().unwrap(), 86_400.0);
        assert_eq!(
            links["stufen"][1]["zeit_s"].as_f64().unwrap(),
            86_400.0 + (20.0 * dt)
        );
    }

    #[test]
    fn kette_liesst_die_karte_am_ort() {
        // Die Kern-Aussage der Box: die Wettergeschichte steuert die
        // Lesestufe. Jede Stufe muss der direkten Kartenablesung an der
        // gemeldeten Stelle zur gemeldeten Zeit bitgleich sein — durch
        // dieselben Kerne, die auch `meer.wetterkarte` bedienen.
        let ctx = welt("5d-kette-lesung");
        let v = ctx
            .call(
                "meer.wetter_drift",
                json!({
                    "x": 250.0, "z": -600.0, "zeit": 2.0,
                    "schritte": 60, "intervall": 15, "schub": 3.0,
                    "zelle_x": 120.0, "zelle_z": -400.0, "zelle_amp": -2000.0,
                }),
            )
            .unwrap();
        let r = Rahmen {
            kanten: 16,
            laenge: 2048.0,
            samen: 0x5ea1,
            zug: -8.0,
            halbkugel: 1.0,
            welt: None,
        };
        let zelle = Zelle {
            x: 120.0,
            z: -400.0,
            amp: -2000.0,
        };
        let stufen = v["stufen"].as_array().unwrap();
        assert_eq!(stufen.len(), 4);
        for s in stufen {
            let zeit_s = s["zeit_s"].as_f64().unwrap();
            let x = s["x"].as_f64().unwrap();
            let z = s["z"].as_f64().unwrap();
            let (_, wx, wz, _, ziel_hs, _) = wetter_ort(x, z, zeit_s, &r, Some(&zelle)).unwrap();
            assert_eq!(s["wind_x"].as_f64().unwrap().to_bits(), wx.to_bits());
            assert_eq!(s["wind_z"].as_f64().unwrap().to_bits(), wz.to_bits());
            let (staerke, _) = sturm_dran(ziel_hs, wx, wz, 0x5ea1).unwrap();
            assert_eq!(s["staerke"].as_f64().unwrap().to_bits(), staerke.to_bits());
        }
    }

    #[test]
    fn kette_geschichte_steuert_blatt_und_drift() {
        // Eine Stufe je Intervall: bei intervall = schritte bleibt eine
        // einzige Ablesung (die ruhige Schwester von `see_schwimmen`);
        // eine ueberfahrene Tiefdruckzelle aendert Lesestufe und Spur,
        // und die Drift folgt dem am Schiff gelesenen Strom.
        let ctx = welt("5d-kette-geschichte");
        let ebene = ctx
            .call(
                "meer.wetter_drift",
                json!({ "x": 0.0, "z": 0.0, "schritte": 90, "intervall": 90 }),
            )
            .unwrap();
        assert_eq!(ebene["stufenanzahl"], json!(1));
        let sturm = ctx
            .call(
                "meer.wetter_drift",
                json!({
                    "x": 0.0, "z": 0.0, "schritte": 240, "intervall": 40,
                    "zelle_x": 40.0, "zelle_z": 0.0, "zelle_amp": -6000.0,
                }),
            )
            .unwrap();
        assert_eq!(sturm["stufenanzahl"], json!(6));
        assert_ne!(ebene["spur_stempel"], sturm["spur_stempel"]);
        assert_ne!(sturm["stufen"][0]["staerke"], sturm["stufen"][5]["staerke"]);
        // Die Drift folgt dem Strom: Endverschiebung skalar Wind der
        // letzten Stufe — das Vorzeichen muss stimmen.
        let wx = sturm["stufen"][5]["wind_x"].as_f64().unwrap();
        let wz = sturm["stufen"][5]["wind_z"].as_f64().unwrap();
        let end = sturm["end"].as_array().unwrap();
        let dx = end[0].as_f64().unwrap();
        let dz = end[2].as_f64().unwrap();
        assert!(dx * wx + dz * wz > 0.0, "Drift gegen den Wind?");
        assert!(sturm["mittlere_drift"].as_f64().unwrap() > 0.0);
    }

    #[test]
    fn kette_goldstempel_sitzen() {
        // Festgenagelt aus dem ersten ehrlichen Lauf dieser Maschine
        // (2026-12-23, x86_64): die ganze Driftkette — bitfur alle Zeiten.
        const GOLD_SPUR: &str = "b771e70a30a798f7";
        const GOLD_STUFEN: &str = "5f750439545448d3";
        let ctx = welt("5d-kette-gold");
        let v = ctx.call("meer.wetter_drift", kette_args()).unwrap();
        assert_eq!(v["spur_stempel"], json!(GOLD_SPUR));
        assert_eq!(v["stufen_stempel"], json!(GOLD_STUFEN));
        assert_eq!(v["end"][0].as_f64().unwrap(), 299.961_730_957_031_25);
        assert_eq!(v["end"][1].as_f64().unwrap(), -0.032_402_783_632_278_44);
        assert_eq!(v["end"][2].as_f64().unwrap(), -499.686_737_060_546_9);
        assert_eq!(
            v["mittlere_drift"].as_f64().unwrap(),
            0.157_872_040_716_498_77
        );
    }

    #[test]
    fn kette_gueter_wachsam() {
        let ctx = welt("5d-kette-gueter");
        assert!(ctx
            .call("meer.wetter_drift", json!({ "intervall": 0.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetter_drift", json!({ "schritte": 5000.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetter_drift", json!({ "blatt_kanten": 3.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetter_drift", json!({ "schub": 90.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetter_drift", json!({ "radius": 0.01 }))
            .is_err());
        assert!(ctx
            .call(
                "meer.wetter_drift",
                json!({ "zelle_amp": -6000.0, "x": 9e9 })
            )
            .is_err());
    }

    // ── Weltatlas (DAUER-Box „Wetterkarte als Weltbeschreibung", erster Schlag) ──

    /// Ein winziges Weltdokument, wie es die Weltenzeugung traegt:
    /// eine Schicht „gelaende" mit Regel-Parametern.
    fn atlas_dok() -> Value {
        json!({ "gelaende": { "amplitude": 40.0, "wellen": 3 } })
    }

    /// Die Karten-Tuer mit Weltblock: Klima aus der Feature-Regel,
    /// Synthetik-Anteil `ruhe` obenauf.
    fn atlas_args(ruhe: f64, x: f64, z: f64, zeit: f64) -> Value {
        json!({ "kanten": 16, "laenge": 2048.0, "samen": "5ea1", "zug": -8.0,
                "halbkugel": 1.0, "zeit": zeit, "x": x, "z": z,
                "welt": { "dok": atlas_dok(), "zaehler": 0, "okaven": 4, "ruhe": ruhe } })
    }

    /// Rahmen von Hand — fur Kern-Tests ohne den Tuerweg.
    fn atlas_rahmen(ruhe: f64) -> Rahmen {
        let keim = schicht_keim(&atlas_dok(), "gelaende", 0).unwrap();
        Rahmen {
            kanten: 16,
            laenge: 2048.0,
            samen: 0x5ea1,
            zug: -8.0,
            halbkugel: 1.0,
            welt: Some(WeltAtlas::eine_schicht(keim, 4, ruhe)),
        }
    }

    #[test]
    fn atlas_klima_liest_dieselbe_regel() {
        // Der Kern der Box: die Tuer meldet den Druck aus DERSSELBEN
        // Feature-Regel, die die Weltenzeugung liest — Hand-Aufbau aus
        // pcg::feld und den Haus-Koernen trifft bitgenau.
        let ctx = welt("atlas-paritaet");
        let keim = schicht_keim(&atlas_dok(), "gelaende", 0).unwrap();
        let samen = 0x5ea1u64;
        for (x, z, zeit) in [
            (250.0, -600.0, 0.0),
            (-800.0, 300.0, 4.5),
            (1400.0, 1400.0, 30.0),
        ] {
            let v = ctx
                .call("meer.wetterkarte", atlas_args(0.35, x, z, zeit))
                .unwrap();
            let zeit_s = zeit * TAGE_SEK;
            let xs = x - (-8.0) * zeit_s;
            let masche = 2048.0 / 16.0;
            let n0 = wert_rauschen(xs, z, masche * 8.0, samen);
            let n1 = wert_rauschen(xs, z, masche, samen ^ SAAT_FEIN);
            let synthetik =
                0.35 * DRUCK_AMPL * (n0 + OKAW_FEIN_GEWEICHT * n1) / (1.0 + OKAW_FEIN_GEWEICHT);
            let erwartet = (DRUCK_GRUND + synthetik) - 2.0 * K_KLIMA * feld(keim, 4, x, z).unwrap();
            assert_eq!(v["druck"].as_f64().unwrap(), erwartet, "bei {x}/{z}");
            assert_eq!(v["atlas"]["keim"], json!(hex16(keim)));
            assert_eq!(
                v["atlas"]["feld_wert"].as_f64().unwrap(),
                feld(keim, 4, x, z).unwrap()
            );
        }
    }

    #[test]
    fn atlas_berge_druecken_den_druck() {
        // Die Klimaregel ist sichtbar: wo die Feature-Regel Gebirge
        // quellt (Feldwert hoch), steht der Druck tiefer — ueber dem
        // ganzen Raster, Synthetik aus (ruhe 0).
        let r = atlas_rahmen(0.0);
        let keim = r.welt.as_ref().unwrap().schichten[0].keim;
        let mut hoechster = (f64::MIN, 0.0, 0.0); // (Feldwert, x, z)
        let mut tiefster = (f64::MAX, 0.0, 0.0);
        for iz in 0..16 {
            for ix in 0..16 {
                let x = -1024.0 + (ix as f64 + 0.5) * 128.0;
                let z = -1024.0 + (iz as f64 + 0.5) * 128.0;
                let k = feld(keim, 4, x, z).unwrap();
                if k > hoechster.0 {
                    hoechster = (k, x, z);
                }
                if k < tiefster.0 {
                    tiefster = (k, x, z);
                }
            }
        }
        assert!(hoechster.0 - tiefster.0 > 0.2, "Raster zu flaechen");
        let d_berg = druck(hoechster.1, hoechster.2, 0.0, &r).unwrap();
        let d_meer = druck(tiefster.1, tiefster.2, 0.0, &r).unwrap();
        assert!(
            d_berg < d_meer,
            "Gebirge muss das Tief druecken: {d_berg} vs {d_meer}"
        );
        // Der Klima-Gradient weht: irgendwo steht ein nennenswerter Wind.
        let mut wind_max = 0.0;
        for iz in 0..16 {
            for ix in 0..16 {
                let x = -1024.0 + (ix as f64 + 0.5) * 128.0;
                let z = -1024.0 + (iz as f64 + 0.5) * 128.0;
                let (_, wx, wz, v, _, _) = wetter_ort(x, z, 0.0, &r, None).unwrap();
                assert!(wx.is_finite() && wz.is_finite() && v <= WIND_MAX + 1e-12);
                if v > wind_max {
                    wind_max = v;
                }
            }
        }
        assert!(wind_max > 0.5, "Klima muss wehen, war {wind_max}");
    }

    #[test]
    fn atlas_welte_fest_zeit_frei() {
        // Das Klima steht weltenfest: mit ruhe 0 aendert keine Zeit
        // eine Zahl; mit voller Synthetik lebt das Feld weiter.
        let r = atlas_rahmen(0.0);
        for (x, z) in [(250.0, -600.0), (-1500.0, 700.0)] {
            let a = wetter_ort(x, z, 0.0, &r, None).unwrap();
            let b = wetter_ort(x, z, 30.0 * TAGE_SEK, &r, None).unwrap();
            assert_eq!(a, b, "weltenfestes Klima darf nicht altern");
        }
        let r1 = atlas_rahmen(1.0);
        let a = wetter_ort(250.0, -600.0, 0.0, &r1, None).unwrap();
        let b = wetter_ort(250.0, -600.0, 30.0 * TAGE_SEK, &r1, None).unwrap();
        assert_ne!(a.0, b.0, "Synthetik obenauf muss driftend altern");
    }

    #[test]
    fn atlas_zwei_welten_zwei_klimata() {
        // Anderer Welten-Zaehler, anderes Klima — und derselbe Keim
        // waehlt zweimal exakt dieselbe Welt.
        let keim0 = schicht_keim(&atlas_dok(), "gelaende", 0).unwrap();
        let keim1 = schicht_keim(&atlas_dok(), "gelaende", 1).unwrap();
        assert_ne!(keim0, keim1);
        let f0 = |x: f64| druck(x, 100.0, 0.0, &atlas_rahmen(0.0)).unwrap();
        let r1 = Rahmen {
            welt: Some(WeltAtlas::eine_schicht(keim1, 4, 0.0)),
            ..atlas_rahmen(0.0)
        };
        let f1 = |x: f64| druck(x, 100.0, 0.0, &r1).unwrap();
        let verschiedene = (0..6)
            .filter(|i| f0(*i as f64 * 257.0) != f1(*i as f64 * 257.0))
            .count();
        assert!(verschiedene >= 4, "zwei Welten, ein Klima? {verschiedene}");
        assert_eq!(f0(0.0), f0(0.0), "gleiche Welt, gleiche Zahl");
    }

    #[test]
    fn atlas_koppel_speist_die_bruecke() {
        // Die Bruecke laeuft auf dem Atlas: Zwillinge bitgleich,
        // Monotonie gesichert, und die Reihe unterscheidet sich von
        // der reinen Synthetik — der Atlas spricht, nicht der Same.
        let ctx = welt("atlas-koppel");
        let a = json!({ "kanten": 16, "laenge": 2048.0, "zeit": 2.0, "x": 300.0, "z": -200.0,
                        "bis": 600.0, "takt": 60.0,
                        "welt": { "dok": atlas_dok(), "ruhe": 0.5 } });
        let ohne = json!({ "kanten": 16, "laenge": 2048.0, "zeit": 2.0, "x": 300.0, "z": -200.0,
                           "bis": 600.0, "takt": 60.0 });
        let mit1 = ctx.call("meer.wetter_koppel", a.clone()).unwrap();
        let mit2 = ctx.call("meer.wetter_koppel", a).unwrap();
        let rein = ctx.call("meer.wetter_koppel", ohne).unwrap();
        assert_eq!(mit1, mit2, "Atlas-Reihe muss zwillingstreu sein");
        assert_eq!(mit1["monotonie_ok"], json!(true));
        assert_ne!(
            mit1["historie_stempel"], rein["historie_stempel"],
            "der Atlas muss durch die Reihe sprechen"
        );
    }

    #[test]
    fn atlas_goldstempel_sitzen() {
        // Festgenagelt aus dem ersten ehrlichen Lauf dieser Maschine
        // (2026-12-23, x86_64): Atlas-Karte und atlasgetriebene
        // Driftkette — bitfur alle Zeiten.
        let ctx = welt("atlas-gold");
        let v = ctx
            .call("meer.wetterkarte", atlas_args(0.35, 250.0, -600.0, 4.5))
            .unwrap();
        assert_eq!(v["druck"].as_f64().unwrap(), 101715.4305568972);
        assert_eq!(v["wind_x"].as_f64().unwrap(), -7.523099727145355);
        assert_eq!(v["wind_z"].as_f64().unwrap(), 7.192224060860935);
        assert_eq!(v["staerke"].as_f64().unwrap(), 3.962_479_171_843_899e-5);
        assert_eq!(v["karten_stempel"], json!("eee973247a3af69a"));
        assert_eq!(v["atlas"]["keim"], json!("ee26b5fd7939fcf9"));
        assert_eq!(
            v["atlas"]["feld_wert"].as_f64().unwrap(),
            -0.16123796999454498
        );
        let d = ctx
            .call("meer.wetter_drift", {
                let mut a = kette_args();
                a["welt"] = json!({ "dok": atlas_dok(), "ruhe": 0.5 });
                a
            })
            .unwrap();
        assert_eq!(d["spur_stempel"], json!("54bef969724ca9af"));
        assert_eq!(d["stufen_stempel"], json!("241c6224e38ec5e6"));
        assert_eq!(d["end"][0].as_f64().unwrap(), 299.8873291015625);
        assert_eq!(d["end"][1].as_f64().unwrap(), 0.06361453235149384);
        assert_eq!(d["end"][2].as_f64().unwrap(), -499.88104248046875);
        assert_eq!(d["mittlere_drift"].as_f64().unwrap(), 0.08198657017693198);
    }

    #[test]
    fn atlas_gueter_wachsam() {
        let ctx = welt("atlas-gueter");
        // 'dok' fehlt.
        assert!(ctx
            .call("meer.wetterkarte", json!({ "welt": { "ruhe": 0.5 } }))
            .is_err());
        // 'ruhe' jenseits von 0..=1.
        assert!(ctx
            .call(
                "meer.wetterkarte",
                json!({ "welt": { "dok": atlas_dok(), "ruhe": 1.5 } })
            )
            .is_err());
        // 'okaven' auerhalb 1..=6.
        assert!(ctx
            .call(
                "meer.wetterkarte",
                json!({ "welt": { "dok": atlas_dok(), "okaven": 0.0 } })
            )
            .is_err());
        // Steuerdaten sind keine Schicht — die Absage kommt ehrlich durch.
        assert!(ctx
            .call(
                "meer.wetterkarte",
                json!({ "welt": { "dok": atlas_dok(), "schicht": "karten" } })
            )
            .is_err());
        // 'welt': null ist ausdrueckliche Synthetik — und meldet atlas null.
        let v = ctx
            .call("meer.wetterkarte", json!({ "welt": Value::Null }))
            .unwrap();
        assert_eq!(v["atlas"], Value::Null);
    }

    // ── Mehrschicht-Atlas und Karten-Herrschaft (zweiter Schlag) ────────

    /// Weltdokument mit echter M12-Kartenregel: die Schicht „gelaende"
    /// referenziert die Karte „relief" (4×4 Zellen à 128 m, Werte 0..=15,
    /// Ursprung im Welt-Nullpunkt) — dieselbe Kartenform, die auch die
    /// Streusaat herrschen lässt.
    fn atlas_karten_dok() -> Value {
        json!({
            "gelaende": { "amplitude": 40.0, "wellen": 3, "karte": "relief" },
            "karten": { "relief": {
                "ursprung": [0.0, 0.0], "zelle": 128.0,
                "breite": 4, "hoehe": 4,
                "werte": [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]
            } },
        })
    }

    /// Karten-Tuer mit Weltblock von Hand (Rest bei Vorgaben).
    fn atlas_mehr_args(welt: Value, x: f64, z: f64) -> Value {
        json!({ "kanten": 16, "laenge": 2048.0, "samen": "5ea1", "zug": -8.0,
                "halbkugel": 1.0, "zeit": 0.0, "x": x, "z": z, "welt": welt })
    }

    #[test]
    fn atlas_liste_ist_bitgleich_zur_altform() {
        // Der Kern der Abwaerts-Kompatibilitaet: ein Listen-Eintrag mit
        // Vorgaben meldet dasselbe JSON wie die alte Ein-Schicht-Form —
        // Tuer-Ausgabe bitgleich, nicht nur sinngleich.
        let ctx = welt("atlas-liste-alt");
        let alt = ctx
            .call("meer.wetterkarte", atlas_args(0.35, 250.0, -600.0, 4.5))
            .unwrap();
        let neu = ctx
            .call(
                "meer.wetterkarte",
                json!({ "kanten": 16, "laenge": 2048.0, "samen": "5ea1", "zug": -8.0,
                        "halbkugel": 1.0, "zeit": 4.5, "x": 250.0, "z": -600.0,
                        "welt": { "dok": atlas_dok(), "ruhe": 0.35,
                                  "schichten": [{ "schicht": "gelaende" }] } }),
            )
            .unwrap();
        assert_eq!(alt, neu, "die Liste muss auf die alte Form zurueckfallen");
    }

    #[test]
    fn atlas_mehrschicht_summiert_gewichte() {
        // Zwei Karten-lose Schichten mit eigenen Gewichten: die Klima-
        // Summe ist die gewichtete Summe der Feldwerte — bitgenaue
        // Handablesung derselben Regeln.
        let dok = json!({
            "gelaende": { "amplitude": 40.0, "wellen": 3 },
            "bewaldung": { "dichte": 0.002 },
        });
        let ctx = welt("atlas-mehr-paritaet");
        let (x, z) = (250.0, -600.0);
        let v = ctx
            .call(
                "meer.wetterkarte",
                atlas_mehr_args(
                    json!({ "dok": dok, "ruhe": 0.0, "schichten": [
                        { "schicht": "gelaende", "okaven": 4 },
                        { "schicht": "bewaldung", "okaven": 3, "gewicht": -0.5 },
                    ] }),
                    x,
                    z,
                ),
            )
            .unwrap();
        let kg = schicht_keim(&dok, "gelaende", 0).unwrap();
        let kb = schicht_keim(&dok, "bewaldung", 0).unwrap();
        let mut summe = 0.0;
        summe += 1.0 * feld(kg, 4, x, z).unwrap();
        summe += -0.5 * feld(kb, 3, x, z).unwrap();
        assert_eq!(v["atlas"]["feld_wert"].as_f64().unwrap(), summe);
        assert_eq!(
            v["druck"].as_f64().unwrap(),
            DRUCK_GRUND - 2.0 * K_KLIMA * summe
        );
        let s = &v["atlas"]["schichten"];
        assert_eq!(s[0]["schicht"], json!("gelaende"));
        assert_eq!(s[0]["keim"], json!(hex16(kg)));
        assert_eq!(s[1]["gewicht"], json!(-0.5));
        assert_eq!(s[1]["quelle"], json!("feld"));
        assert_eq!(s[1]["karte"], Value::Null);
        // Die alte Ein-Schicht-Meldung sitzt nur bei einer Schicht.
        assert_eq!(v["atlas"]["keim"], Value::Null);
    }

    #[test]
    fn atlas_karte_herrscht_innerhalb_ihres_umfangs() {
        // Die echte M12-Regel spricht: innerhalb der Karte gilt ihr
        // Zellwert (normiert aufs Feldband), draußen weiter das
        // Rauschfeld — und die Tuer meldet, woher der Wert kam.
        let ctx = welt("atlas-karte-herrscht");
        let dok = atlas_karten_dok();
        let keim = schicht_keim(&dok, "gelaende", 0).unwrap();
        let welt_b = json!({ "dok": dok, "ruhe": 0.0 });
        // Zelle (0,0): Kartenwert 0 von 0..=15 → -0.5, gleichgueltig,
        // was das Rauschfeld dort will — die Karte hat das Wort.
        let innen = ctx
            .call(
                "meer.wetterkarte",
                atlas_mehr_args(welt_b.clone(), 64.0, 64.0),
            )
            .unwrap();
        assert_eq!(innen["atlas"]["schichten"][0]["quelle"], json!("karte"));
        assert_eq!(innen["atlas"]["schichten"][0]["karte"], json!("relief"));
        assert_eq!(innen["atlas"]["feld_wert"].as_f64().unwrap(), -0.5);
        assert_eq!(
            innen["druck"].as_f64().unwrap(),
            DRUCK_GRUND - 2.0 * K_KLIMA * -0.5
        );
        // Zelle (3,3): Wert 15 → +0.5 — das Hoch am andern Rand.
        let oben = ctx
            .call(
                "meer.wetterkarte",
                atlas_mehr_args(welt_b.clone(), 448.0, 448.0),
            )
            .unwrap();
        assert_eq!(oben["atlas"]["feld_wert"].as_f64().unwrap(), 0.5);
        // Außerhalb des Umfangs (Karte endet bei 512 m) liest das Feld.
        let aussen = ctx
            .call("meer.wetterkarte", atlas_mehr_args(welt_b, 600.0, 600.0))
            .unwrap();
        assert_eq!(aussen["atlas"]["schichten"][0]["quelle"], json!("feld"));
        assert_eq!(
            aussen["atlas"]["feld_wert"].as_f64().unwrap(),
            feld(keim, 4, 600.0, 600.0).unwrap()
        );
    }

    #[test]
    fn atlas_karte_mischt_mit_dem_feld() {
        // Eine Karten-Schicht und eine Feld-Schicht in einem Atlas:
        // die Summe folgt den Quellen je Schicht — bitgenaue Handprobe.
        let ctx = welt("atlas-karte-mischt");
        let mut dok = atlas_karten_dok();
        dok["bewaldung"] = json!({ "dichte": 0.002 });
        let kb = schicht_keim(&dok, "bewaldung", 0).unwrap();
        let v = ctx
            .call(
                "meer.wetterkarte",
                atlas_mehr_args(
                    json!({ "dok": dok, "ruhe": 0.0, "schichten": [
                        { "schicht": "gelaende" },
                        { "schicht": "bewaldung", "okaven": 2, "gewicht": 0.25 },
                    ] }),
                    64.0,
                    64.0,
                ),
            )
            .unwrap();
        let mut summe = 0.0;
        summe += 1.0 * -0.5; // Karte herrscht in Zelle (0,0).
        summe += 0.25 * feld(kb, 2, 64.0, 64.0).unwrap();
        assert_eq!(v["atlas"]["feld_wert"].as_f64().unwrap(), summe);
        assert_eq!(v["atlas"]["schichten"][0]["quelle"], json!("karte"));
        assert_eq!(v["atlas"]["schichten"][1]["quelle"], json!("feld"));
    }

    #[test]
    fn atlas_karte_norm_und_flach_karte_neutral() {
        // 'norm' ueberschreibt die Spanne und klemmt ehrlich; eine flache
        // Karte (ein einziger Wert) richtet nichts aus — Beitrag 0.
        let ctx = welt("atlas-karte-norm");
        let dok = atlas_karten_dok();
        // Zelle (1,1) haelt Wert 5: Vorgabe-Norm [0,15] → -0.166…;
        // explizite Norm [0,30] → exakt ein Drittel unter Mitte.
        let vorgabe = ctx
            .call(
                "meer.wetterkarte",
                atlas_mehr_args(json!({ "dok": dok.clone(), "ruhe": 0.0 }), 192.0, 192.0),
            )
            .unwrap();
        assert_eq!(
            vorgabe["atlas"]["feld_wert"].as_f64().unwrap(),
            5.0 / 15.0 - 0.5
        );
        let eng = ctx
            .call(
                "meer.wetterkarte",
                atlas_mehr_args(
                    json!({ "dok": dok.clone(), "ruhe": 0.0, "schichten": [
                        { "schicht": "gelaende", "norm": [0.0, 30.0] },
                    ] }),
                    192.0,
                    192.0,
                ),
            )
            .unwrap();
        assert_eq!(
            eng["atlas"]["feld_wert"].as_f64().unwrap(),
            5.0 / 30.0 - 0.5
        );
        // Klemmung: Norm [4,10] — Wert 0 liegt unter der Spanne und
        // wird auf -0.5 geklemmt (ruhe 0.5: die Nachbarschaft ist
        // unter dieser Spanne flach, die Synthetik haelt den Wind offen).
        let geklemmt = ctx
            .call(
                "meer.wetterkarte",
                atlas_mehr_args(
                    json!({ "dok": dok.clone(), "ruhe": 0.5, "schichten": [
                        { "schicht": "gelaende", "norm": [4.0, 10.0] },
                    ] }),
                    64.0,
                    64.0,
                ),
            )
            .unwrap();
        assert_eq!(geklemmt["atlas"]["feld_wert"].as_f64().unwrap(), -0.5);
        // Flache Karte: alle Zellen 5 → Spanne leer → neutral 0.0.
        // Die Synthetik (ruhe 0.5) haelt den Wind uber Null — eine
        // vollig flaechen Karte mit ruhe 0 meldete ehrlich Wind 0 ab.
        let mut flach = atlas_karten_dok();
        flach["karten"]["relief"]["werte"] = json!(vec![5i64; 16]);
        let (x, z) = (64.0, 64.0);
        let neutral = ctx
            .call(
                "meer.wetterkarte",
                atlas_mehr_args(json!({ "dok": flach, "ruhe": 0.5 }), x, z),
            )
            .unwrap();
        assert_eq!(neutral["atlas"]["feld_wert"].as_f64().unwrap(), 0.0);
        assert_eq!(neutral["atlas"]["schichten"][0]["quelle"], json!("karte"));
        let masche = 2048.0 / 16.0;
        let n0 = wert_rauschen(x, z, masche * 8.0, 0x5ea1);
        let n1 = wert_rauschen(x, z, masche, 0x5ea1 ^ SAAT_FEIN);
        let erwartet = DRUCK_GRUND
            + 0.5 * DRUCK_AMPL * (n0 + OKAW_FEIN_GEWEICHT * n1) / (1.0 + OKAW_FEIN_GEWEICHT);
        assert_eq!(neutral["druck"].as_f64().unwrap(), erwartet);
    }

    #[test]
    fn atlas_karten_herrschaft_abschaltbar() {
        // 'karte_herrscht': false — die Karte wirkt nur noch als Keim-
        // Zutat (wie vor dem zweiten Schlag): bitgleich zur Handablesung
        // des Rauschfelds, innerhalb wie außerhalb des Umfangs.
        let ctx = welt("atlas-karte-aus");
        let dok = atlas_karten_dok();
        let keim = schicht_keim(&dok, "gelaende", 0).unwrap();
        let welt_b = json!({ "dok": dok, "ruhe": 0.0, "karte_herrscht": false });
        for (x, z) in [(64.0, 64.0), (448.0, 448.0), (600.0, 600.0)] {
            let v = ctx
                .call("meer.wetterkarte", atlas_mehr_args(welt_b.clone(), x, z))
                .unwrap();
            assert_eq!(v["atlas"]["schichten"][0]["quelle"], json!("feld"));
            assert_eq!(v["atlas"]["schichten"][0]["karte"], Value::Null);
            assert_eq!(
                v["atlas"]["feld_wert"].as_f64().unwrap(),
                feld(keim, 4, x, z).unwrap()
            );
        }
    }

    #[test]
    fn atlas_mehrschicht_gueter_wachsam() {
        let ctx = welt("atlas-mehr-gueter");
        let dok = atlas_karten_dok();
        let karte = |welt: Value| ctx.call("meer.wetterkarte", json!({ "welt": welt }));
        // Form der Liste.
        assert!(karte(json!({ "dok": dok, "schichten": [] })).is_err());
        assert!(karte(json!({ "dok": dok, "schichten": "gelaende" })).is_err());
        let neun: Vec<Value> = (0..9).map(|_| json!({ "schicht": "gelaende" })).collect();
        assert!(karte(json!({ "dok": dok.clone(), "schichten": neun })).is_err());
        assert!(karte(json!({ "dok": dok.clone(), "schichten": [
            { "schicht": "gelaende" }, { "schicht": "gelaende" }] }))
        .is_err());
        assert!(karte(json!({ "dok": dok.clone(), "schichten": [{ "okaven": 3 }] })).is_err());
        // Gueter je Eintrag.
        assert!(karte(json!({ "dok": dok.clone(), "schichten": [
            { "schicht": "gelaende", "gewicht": 9.0 }] }))
        .is_err());
        assert!(karte(json!({ "dok": dok.clone(), "schichten": [
            { "schicht": "gelaende", "okaven": 7 }] }))
        .is_err());
        assert!(karte(json!({ "dok": dok.clone(), "schichten": [
            { "schicht": "gelaende", "zaehler": -1 }] }))
        .is_err());
        // Unbekannte Schicht — die Saat-Ableitung sagt ehrlich ab.
        assert!(karte(json!({ "dok": dok.clone(), "schichten": [
            { "schicht": "fehlend" }] }))
        .is_err());
        // 'norm' braucht eine herrschende Kartenreferenz und ordentliche Rander.
        assert!(karte(json!({ "dok": atlas_dok(), "schichten": [
            { "schicht": "gelaende", "norm": [0.0, 1.0] }] }))
        .is_err());
        assert!(karte(json!({ "dok": dok.clone(), "schichten": [
            { "schicht": "gelaende", "norm": [5.0, 1.0] }] }))
        .is_err());
        assert!(karte(json!({ "dok": dok.clone(), "schichten": [
            { "schicht": "gelaende", "norm": [1.0] }] }))
        .is_err());
        assert!(karte(
            json!({ "dok": dok.clone(), "karte_herrscht": false, "schichten": [
            { "schicht": "gelaende", "norm": [0.0, 1.0] }] })
        )
        .is_err());
        // 'karte_herrscht' muss ein Boolean sein.
        assert!(karte(json!({ "dok": dok.clone(), "karte_herrscht": "ja" })).is_err());
        // Krumme oder fehlende referenzierte Karte: Absage vor dem
        // ersten Druckwert.
        let mut kaputt = dok.clone();
        kaputt["karten"]["relief"]["werte"] = json!([1, 2]);
        assert!(karte(json!({ "dok": kaputt })).is_err());
        assert!(karte(json!({ "dok": json!({
            "gelaende": { "amplitude": 40.0, "karte": "nirgends" } }) }))
        .is_err());
    }

    #[test]
    fn atlas_mehrschicht_goldstempel() {
        // Festgenagelt aus dem ersten ehrlichen Lauf dieser Maschine
        // (2026-12-26, x86_64): Mehrschicht-Atlas mit Karten-Herrschaft
        // durch die Bruecke — bitfur alle Zeiten.
        let ctx = welt("atlas-mehr-gold");
        let mut dok = atlas_karten_dok();
        dok["bewaldung"] = json!({ "dichte": 0.002 });
        let args = |zeit: f64| {
            json!({ "kanten": 16, "laenge": 2048.0, "samen": "5ea1",
                "zug": -8.0, "halbkugel": 1.0, "zeit": zeit, "x": 64.0, "z": 64.0,
                "welt": { "dok": dok.clone(), "ruhe": 0.5, "schichten": [
                    { "schicht": "gelaende" },
                    { "schicht": "bewaldung", "okaven": 3, "gewicht": -0.25 },
                ] } })
        };
        let v = ctx.call("meer.wetterkarte", args(4.5)).unwrap();
        assert_eq!(v["druck"].as_f64().unwrap(), 102358.4630569913);
        assert_eq!(v["wind_x"].as_f64().unwrap(), 10.370458982528215);
        assert_eq!(v["wind_z"].as_f64().unwrap(), -3.473356309660571);
        assert_eq!(v["karten_stempel"], json!("c2d0a3a59c33048b"));
        assert_eq!(
            v["atlas"]["feld_wert"].as_f64().unwrap(),
            -0.5691646188497543
        );
        assert_eq!(
            v["atlas"]["schichten"][1]["feld_wert"].as_f64().unwrap(),
            0.27665847539901733
        );
        assert_eq!(v["atlas"]["schichten"][0]["quelle"], json!("karte"));
        assert_eq!(v["atlas"]["schichten"][1]["quelle"], json!("feld"));
        let d = ctx
            .call("meer.wetter_drift", {
                let mut a = kette_args();
                a["welt"] = json!({ "dok": dok.clone(), "ruhe": 0.5, "schichten": [
                        { "schicht": "gelaende" },
                        { "schicht": "bewaldung", "okaven": 3, "gewicht": -0.25 },
                    ] });
                a
            })
            .unwrap();
        assert_eq!(d["spur_stempel"], json!("120adedab0740b22"));
        assert_eq!(d["stufen_stempel"], json!("38b5f23a0eac4455"));
        assert_eq!(d["end"][0].as_f64().unwrap(), 299.9679870605469);
        assert_eq!(d["end"][1].as_f64().unwrap(), 0.05797744169831276);
        assert_eq!(d["end"][2].as_f64().unwrap(), -499.7925109863281);
        assert_eq!(d["mittlere_drift"].as_f64().unwrap(), 0.10492483308574761);
    }

    // ── Segelkette (Folge-Box 5d: das Schiff fährt aus dem Wind) ──

    /// Standard-Rahmen der Wetterkarte (wie `karte_args`).
    fn segel_karte() -> Rahmen {
        Rahmen {
            kanten: 16,
            laenge: 2048.0,
            samen: 0x5ea1,
            zug: -8.0,
            halbkugel: 1.0,
            welt: None,
        }
    }

    /// Wind an der Startstelle — damit die Kurse ehrlich zum Wetter
    /// gelegt werden koennen (Raumwind, No-Go, achterer Wind).
    fn start_wind() -> (f64, f64) {
        let (_, wx, wz, _, _, _) = wetter_ort(250.0, -600.0, 0.0, &segel_karte(), None).unwrap();
        (wx, wz)
    }

    /// Ein Kurs quer zum Wind (c = 0): die Einheitsvektoren stehn
    /// senkrecht auf dem Wind-Vektor.
    fn quer_kurs(wind: (f64, f64)) -> (f64, f64) {
        let w = (wind.0 * wind.0 + wind.1 * wind.1).sqrt();
        (-wind.1 / w, wind.0 / w)
    }

    fn segel_args(kurs: (f64, f64)) -> Value {
        json!({ "kanten": 16, "laenge": 2048.0, "samen": "5ea1", "zug": -8.0,
                "halbkugel": 1.0, "zeit": 0.0, "x": 250.0, "z": -600.0,
                "blatt_kanten": 16, "blatt_laenge": 200.0,
                "radius": 0.5, "dichte": 500.0,
                "schritte": 1200, "intervall": 60,
                "segl": { "kurs": [kurs.0, kurs.1], "flaeche": 20.0, "verdraengung": 2000.0 } })
    }

    /// Wie `segel_args`, aber mit wahlbarem Zug — fuer Tests auf einer
    /// im Ort stehenden Wetterkarte (`zug` 0) ohne Zeitdrift des Felds.
    fn segel_args_zug(kurs: (f64, f64), zug: f64) -> Value {
        let mut a = segel_args(kurs);
        a["zug"] = json!(zug);
        a
    }

    #[test]
    fn segl_polar_sitzt() {
        // Die Polare als Datentür: No-Go lufft, vor dem Wind lufft es
        // auch, am Raumwind steht Vortrieb — und der Gipfel liegt
        // knapp achter dem Raumwind. Nur Vektorarithmetik, kein Winkel.
        let s = Segel::neu((1.0, 0.0), 20.0, 2000.0).unwrap();
        // Wind von vorn (blaest gegen den Bug): c = 1.
        let (ax, az, k) = segel_kraft((-10.0, 0.0), (0.0, 0.0), (0.0, 0.0), &s, 0.0).unwrap();
        assert_eq!((ax, az, k), (0.0, 0.0, 0.0), "No-Go muss luffen");
        // Wind direkt von achtern: c = -1, Polare laeuft auf Null.
        let (ax, az, _) = segel_kraft((10.0, 0.0), (0.0, 0.0), (0.0, 0.0), &s, 0.0).unwrap();
        assert_eq!((ax, az), (0.0, 0.0), "vor dem Wind lufft es");
        // Wind querab: c = 0, Vortrieb vorwaerts und Leewardrift.
        let (ax, az, k) = segel_kraft((0.0, -10.0), (0.0, 0.0), (0.0, 0.0), &s, 0.0).unwrap();
        assert!(ax > 0.0, "Raumwind muss voranbringen, war {ax}");
        assert!(az < 0.0, "die Kraft muss auch lee-waerts druecken");
        assert!(k > 0.0 && k <= 1.0, " Kraengung im Band, war {k}");
        // Gipfel knapp achter dem Raumwind: u·kurs = +0.09 (c = −0.09)
        // traegt mehr vorwaerts als exakter Raumwind c = 0.
        let u = (0.09, -(1.0f64 - 0.09 * 0.09).sqrt());
        let (gx, _, _) =
            segel_kraft((10.0 * u.0, 10.0 * u.1), (0.0, 0.0), (0.0, 0.0), &s, 0.0).unwrap();
        assert!(
            gx > ax,
            "Gipfel muss hinter dem Raumwind liegen: {gx} vs {ax}"
        );
        // Mehr Fahrt im Wind laesst die Polare verduften: der
        // scheinbare Wind sinkt, der Zug bricht weg.
        let zug = |f: f64| {
            let (ax, _, _) = segel_kraft((0.0, -10.0), (0.0, -f), (0.0, 0.0), &s, 0.0).unwrap();
            ax
        };
        assert!(zug(5.0) < zug(1.0), "Fahrt im Wind muss den Zug mindern");
    }

    #[test]
    fn segl_raumwind_fahrt() {
        // Quer zum Wind gelegter Kurs auf ortsfester Karte (zug 0):
        // das Schiff faehrt — Logfahrt im bandaebigen Rahmen und
        // Raumgewinn entlang des Kurses.
        let wind = start_wind();
        let kurs = quer_kurs(wind);
        let ctx = welt("segl-raumwind");
        let v = ctx
            .call("meer.wetter_drift", segel_args_zug(kurs, 0.0))
            .unwrap();
        let fahrt = v["mittlere_fahrt"].as_f64().unwrap();
        assert!(fahrt > 2.0, "Raumwind muss Fahrt machen, war {fahrt}");
        assert!(fahrt < 12.0, "Fahrt muss im Rahmen bleiben, war {fahrt}");
        let end = &v["end"];
        let dx = end[0].as_f64().unwrap() - 250.0;
        let dz = end[2].as_f64().unwrap() + 600.0;
        assert!(
            dx * kurs.0 + dz * kurs.1 > 10.0,
            "Raumgewinn langs des Kurses fehlt: {dx},{dz}"
        );
        assert_eq!(v["segel"]["flaeche"], json!(20.0));
        assert!(v["fahrt_stempel"].as_str().unwrap().len() == 16);
        assert!(v["hoechste_kraengung"].as_f64().unwrap() > 0.0);
    }

    #[test]
    fn segl_no_go_stand_am_wind() {
        // Bug in den Wind: gelufft, keine Fahrt — nur der Strom treibt.
        let wind = start_wind();
        let w = (wind.0 * wind.0 + wind.1 * wind.1).sqrt();
        let kurs = (-wind.0 / w, -wind.1 / w); // gegen die Blastrichtung
        let ctx = welt("segl-nogo");
        let v = ctx.call("meer.wetter_drift", segel_args(kurs)).unwrap();
        let fahrt = v["mittlere_fahrt"].as_f64().unwrap();
        assert!(fahrt < 0.3, "No-Go darf nicht fahren, war {fahrt}");
        assert_eq!(v["ende_fahrt"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn segl_seegang_refft() {
        // Reffen als Kernel-Eigenschaft: hohere Stufe schlägt die
        // Segelwirkung linear nieder (SEEGANG_DAMPF), und Stufen
        // auerhalb 0..=1 werden geklemmt wie im Haus ueblich.
        let s = Segel::neu((1.0, 0.0), 20.0, 2000.0).unwrap();
        let zug = |stufe: f64| {
            let (ax, _, _) = segel_kraft((0.0, -10.0), (0.0, 0.0), (0.0, 0.0), &s, stufe).unwrap();
            ax
        };
        assert!(zug(0.5) < zug(0.0), "halbe Stufe muss drosseln");
        assert!(zug(1.0) < zug(0.5), "Stufe 1 muss staerker drosseln");
        assert!(zug(1.0) > 0.0, "gerefft segelt man weiter, man steht nicht");
        assert_eq!(zug(-3.0), zug(0.0), "Stufe wird bei 0 geklemmt");
        assert_eq!(zug(9.0), zug(1.0), "Stufe wird bei 1 geklemmt");
    }

    #[test]
    fn segl_tuer_spricht_dem_kern() {
        // Tuer und Kernel treffen sich bitgenau auf dieselben Zahlen.
        let kurs = quer_kurs(start_wind());
        let s = Segel::neu(kurs, 20.0, 2000.0).unwrap();
        let karten = segel_karte();
        let kern = karte_segl_kette(
            &karten,
            None,
            0.0,
            16,
            200.0,
            0x5ea1,
            &s,
            None,
            None,
            (250.0, 0.0, -600.0),
            0.5,
            500.0,
            1200,
            60,
        )
        .unwrap();
        let ctx = welt("segl-paritaet");
        let v = ctx.call("meer.wetter_drift", segel_args(kurs)).unwrap();
        assert_eq!(v["spur_stempel"], json!(hex16(kern.drift.spur_stempel)));
        assert_eq!(v["fahrt_stempel"], json!(hex16(kern.fahrt_stempel)));
        assert_eq!(v["mittlere_fahrt"].as_f64().unwrap(), kern.mittlere_fahrt);
        assert_eq!(
            v["mittlere_drift"].as_f64().unwrap(),
            kern.drift.mittlere_drift
        );
        assert_eq!(v["end"][0].as_f64().unwrap(), kern.drift.end[0]);
        assert_eq!(
            v["hoechste_kraengung"].as_f64().unwrap(),
            kern.hoechste_kraengung
        );
    }

    #[test]
    fn segl_zwillinge_bitgleich() {
        let ctx = welt("segl-zwilling");
        let args = segel_args(quer_kurs(start_wind()));
        let a = ctx.call("meer.wetter_drift", args.clone()).unwrap();
        let b = ctx.call("meer.wetter_drift", args).unwrap();
        assert_eq!(a, b, "Segel-Kette musste bitgleich zweifeln");
    }

    #[test]
    fn segl_gueter_wachsam() {
        let ctx = welt("segl-gueter");
        // Kurs als Punkt.
        assert!(ctx
            .call("meer.wetter_drift", segel_args((0.0, 0.0)))
            .is_err());
        // Flaeche unter der unteren Kante.
        let mut a = segel_args((1.0, 0.0));
        a["segl"]["flaeche"] = json!(0.1);
        assert!(ctx.call("meer.wetter_drift", a).is_err());
        // Verdraengung fehlt.
        let mut a = segel_args((1.0, 0.0));
        a["segl"].as_object_mut().unwrap().remove("verdraengung");
        assert!(ctx.call("meer.wetter_drift", a).is_err());
        // 'segl' kein Objekt.
        let mut a = segel_args((1.0, 0.0));
        a["segl"] = json!(5.0);
        assert!(ctx
            .call("meer.wetter_drift", {
                a["segl"] = json!("segel");
                a
            })
            .is_err());
        // 'segl': null ist ausdruecklicher Schubweg — ohne Segel-Echo.
        let mut a = segel_args((1.0, 0.0));
        a["segl"] = Value::Null;
        let v = ctx.call("meer.wetter_drift", a).unwrap();
        assert!(v.get("segl").is_none());
    }

    #[test]
    fn segl_goldstempel_sitzen() {
        // Festgenagelt aus dem ersten ehrlichen Lauf dieser Maschine
        // (2026-12-23, x86_64): Segelkette am Raumwind — bitfur alle Zeiten.
        let ctx = welt("segl-gold");
        let v = ctx
            .call("meer.wetter_drift", segel_args(quer_kurs(start_wind())))
            .unwrap();
        assert_eq!(v["spur_stempel"], json!("5c5f7922fa4945a0"));
        assert_eq!(v["fahrt_stempel"], json!("20c5e4fb5230ed58"));
        assert_eq!(v["stufen_stempel"], json!("4b5ef8dcca55403c"));
        assert_eq!(v["mittlere_fahrt"].as_f64().unwrap(), 1.4621172752512466);
        assert_eq!(v["end"][0].as_f64().unwrap(), 247.34095764160156);
        assert_eq!(v["end"][2].as_f64().unwrap(), -630.8975219726563);
    }

    // ── Autopilot und Kreuzen: der Kurs wird Zustand ─────────────────

    /// Zweck gerade gegen den Wind, 'steuergang' und 'naete' vorgegeben.
    fn kreuz_args(zweck_meter: f64, naete: f64, gang: f64) -> Value {
        let wind = start_wind();
        let wl = (wind.0 * wind.0 + wind.1 * wind.1).sqrt();
        let auf = (-wind.0 / wl, -wind.1 / wl);
        let mut a = segel_args_zug(quer_kurs(wind), 0.0);
        a["schritte"] = json!(4096);
        a["segl"]["flaeche"] = json!(120.0);
        a["segl"]["verdraengung"] = json!(1200.0);
        a["radius"] = json!(1.0);
        a["autosteur"] = json!({
            "ziel": [250.0 + zweck_meter * auf.0, -600.0 + zweck_meter * auf.1],
            "naete": naete,
            "steuergang": gang
        });
        a
    }

    #[test]
    fn kreuz_soll_am_wind_und_frei() {
        // Die Kursregel als reine Datentuer: 45°-Kreuze gegen den Wind,
        // direkte Fahrt, wenn der Zweck frei liegt, und die Wende-Marge.
        let wind = (0.0, -10.0);
        let auf = (0.0, 1.0);
        // Zweck genau hoch am Wind: Am-Wind-Kurs, 45° gegen den Wind.
        let (soll, seite, wende) = kreuz_soll(wind, (1.0, 0.0), auf, 0).unwrap();
        assert_ne!(seite, 0, "hoch am Wind muss ein Zug gewaehlt sein");
        assert!(!wende, "erster Zug ist keine Wende");
        // Der Wind blaest nach −z, darum ist |soll.z| sein Kosinus.
        let cos_wind = soll.1.abs();
        assert!(
            (cos_wind - KREUZ_KOS).abs() < 1e-12,
            "Am-Wind-Kurs muss 45° zum Wind stehen, war {cos_wind}"
        );
        assert!(
            soll.1 > 0.5,
            "der Kurs muss hoch am Wind gewinnen: {soll:?}"
        );
        assert_ne!(soll.0, 0.0, "ein Kreuzzug steht schraeg, nicht im Wind");
        // Zweck frei (vor dem Wind): direkte Fahrt, kein Zug.
        let (soll, seite, _) = kreuz_soll(wind, (1.0, 0.0), (0.0, -1.0), 0).unwrap();
        assert_eq!(seite, 0, "freier Zweck fahrt direkt");
        assert_eq!(soll, (0.0, -1.0));
        // Flaute: der Bug haelt, was er hat.
        let (soll, seite, wende) = kreuz_soll((0.0, 0.0), (0.6, 0.8), auf, 1).unwrap();
        assert_eq!(soll, (0.6, 0.8));
        assert_eq!((seite, wende), (1, false));
        // Marge: ein knapper Vorteil dreht nicht, ein deutlicher dreht.
        let (z, seite2, _) = kreuz_soll(wind, (1.0, 0.0), auf, 0).unwrap();
        let knauserig = (z.0 * 0.999 + 0.01, z.1);
        let (_, seite3, wende) = kreuz_soll(wind, z, knauserig, seite2).unwrap();
        assert!(!wende, "die Marge haelt den Zug: {seite2} -> {seite3}");
        // Deutlicher Vorteil auf dem anderen Zug: gewendet, und der
        // neue Zug ist der Am-Wind-Kurs der anderen Hand.
        let deutlich = (0.5, 1.0);
        let (soll4, seite4, wende) = kreuz_soll(wind, z, deutlich, seite2).unwrap();
        assert!(wende && seite4 != seite2, "deutlicher Vorteil wendet");
        assert!(soll4.0 > 0.0, "die andere Hand kreuzt nach +x: {soll4:?}");
    }

    #[test]
    fn segl_kreuz_aufwaerts() {
        // Der Hauptbeweis: der Zweck liegt GENAU gegen den Wind, wo ein
        // fest vorgegebener Kurs lufft. Der Autopilot kreuzt hin — mit
        // Wenden — und kommt in die Naehe.
        let ctx = welt("segl-kreuz");
        let v = ctx
            .call("meer.wetter_drift", kreuz_args(40.0, 8.0, 0.6))
            .unwrap();
        let a = &v["autosteur"];
        assert_eq!(a["wenden"].as_u64().unwrap(), 5);
        assert_eq!(a["ziel_erreicht"], json!(true));
        assert!(a["end_distanz"].as_f64().unwrap() <= 8.0);
        assert_eq!(a["kurs_stempel"].as_str().unwrap().len(), 16);
        // Der hoch-am-wind Gewinn: Zweckrichtung entlang gerechnet.
        let wind = start_wind();
        let wl = (wind.0 * wind.0 + wind.1 * wind.1).sqrt();
        let auf = (-wind.0 / wl, -wind.1 / wl);
        let dx = v["end"][0].as_f64().unwrap() - 250.0;
        let dz = v["end"][2].as_f64().unwrap() + 600.0;
        let gewinn = dx * auf.0 + dz * auf.1;
        assert!(
            gewinn > 20.0,
            "Kreuzen muss hoch am Wind gewinnen, war {gewinn}"
        );
        // Und der Bug steht schraeg zum Wind — kein direkter Weg.
        let kurs = (
            a["ende_kurs"][0].as_f64().unwrap(),
            a["ende_kurs"][1].as_f64().unwrap(),
        );
        let cos_wind = (kurs.0 * wind.0 + kurs.1 * wind.1) / wl;
        assert!(
            cos_wind.abs() < 0.9,
            "Kreuzkurs steht schraeg zum Wind, war {cos_wind}"
        );
    }

    #[test]
    fn segl_fester_kurs_kreuzt_nicht() {
        // Dieselbe Wetterlage, derselbe Zweck — aber ohne Autopilot und
        // mit Bug in den Wind: da lufft es, der Zweck wird nie erreicht.
        let wind = start_wind();
        let wl = (wind.0 * wind.0 + wind.1 * wind.1).sqrt();
        let auf = (-wind.0 / wl, -wind.1 / wl);
        let ctx = welt("segl-nogo-lang");
        let mut a = segel_args_zug(auf, 0.0);
        a["schritte"] = json!(4096);
        a["segl"]["flaeche"] = json!(120.0);
        a["segl"]["verdraengung"] = json!(1200.0);
        a["radius"] = json!(1.0);
        let v = ctx.call("meer.wetter_drift", a).unwrap();
        assert!(v.get("autosteur").is_none(), "ohne Block kein Ruder-Echo");
        let dx = v["end"][0].as_f64().unwrap() - 250.0;
        let dz = v["end"][2].as_f64().unwrap() + 600.0;
        assert!(
            dx * auf.0 + dz * auf.1 < 1.0,
            "ohne Ruder darf kein Weg gegen den Wind liegen"
        );
    }

    #[test]
    fn segl_autosteur_spricht_dem_kern() {
        // Tuer und Kern auf derselben Kreuzfahrt.
        let wind = start_wind();
        let wl = (wind.0 * wind.0 + wind.1 * wind.1).sqrt();
        let auf = (-wind.0 / wl, -wind.1 / wl);
        let s = Segel::neu(quer_kurs(wind), 120.0, 1200.0).unwrap();
        let steu = Autopilot::neu((250.0 + 40.0 * auf.0, -600.0 + 40.0 * auf.1), 0.6, 8.0).unwrap();
        // Dieselbe Karte wie die Tuer: ortsstehendes Feld ohne Zug.
        let karten = Rahmen {
            zug: 0.0,
            ..segel_karte()
        };
        let kern = karte_segl_kette(
            &karten,
            None,
            0.0,
            16,
            200.0,
            0x5ea1,
            &s,
            Some(&steu),
            None,
            (250.0, 0.0, -600.0),
            1.0,
            500.0,
            4096,
            60,
        )
        .unwrap();
        let ctx = welt("segl-kreuz-paritaet");
        let v = ctx
            .call("meer.wetter_drift", kreuz_args(40.0, 8.0, 0.6))
            .unwrap();
        assert_eq!(v["spur_stempel"], json!(hex16(kern.drift.spur_stempel)));
        let a = &v["autosteur"];
        assert_eq!(a["kurs_stempel"], json!(hex16(kern.kurs_stempel)));
        assert_eq!(a["wenden"].as_u64().unwrap(), kern.wenden);
        assert_eq!(a["end_distanz"].as_f64().unwrap(), kern.end_distanz);
        assert_eq!(
            a["ende_kurs"][0].as_f64().unwrap(),
            kern.ende_kurs.0,
            "Tuer und Kern divergieren im Bug"
        );
        assert_eq!(a["ende_kurs"][1].as_f64().unwrap(), kern.ende_kurs.1);
        assert_eq!(a["ziel_erreicht"].as_bool().unwrap(), kern.ziel_erreicht);
    }

    #[test]
    fn segl_autosteur_zwillinge_bitgleich() {
        let ctx = welt("segl-kreuz-zwilling");
        let args = kreuz_args(60.0, 8.0, 1.5);
        let a = ctx.call("meer.wetter_drift", args.clone()).unwrap();
        let b = ctx.call("meer.wetter_drift", args).unwrap();
        assert_eq!(a, b, "Kreuzkette musste bitgleich zweifeln");
        assert_eq!(
            a["autosteur"]["kurs_stempel"],
            b["autosteur"]["kurs_stempel"]
        );
    }

    #[test]
    fn segl_ohne_autosteur_bitbildgleich() {
        // Der Autopilot ist ein Anbau: 'autosteur': null laesst die Kette
        // bitbildgleich zur ersten Segelfassung laufen — Goldstempel hin.
        let ctx = welt("segl-ohne-rudder");
        let mut a = segel_args(quer_kurs(start_wind()));
        a["autosteur"] = Value::Null;
        let v = ctx.call("meer.wetter_drift", a).unwrap();
        assert_eq!(v["spur_stempel"], json!("5c5f7922fa4945a0"));
        assert_eq!(v["fahrt_stempel"], json!("20c5e4fb5230ed58"));
        assert!(v.get("autosteur").is_none());
    }

    #[test]
    fn segl_autosteur_gueter_wachsam() {
        let ctx = welt("segl-rudder-gueter");
        // Ziel fehlt.
        let mut a = kreuz_args(40.0, 8.0, 0.6);
        a["autosteur"].as_object_mut().unwrap().remove("ziel");
        assert!(ctx.call("meer.wetter_drift", a).is_err());
        // Ziel als Punktliste.
        let mut a = kreuz_args(40.0, 8.0, 0.6);
        a["autosteur"]["ziel"] = json!([1.0]);
        assert!(ctx.call("meer.wetter_drift", a).is_err());
        // Steuergang ueber der Kappe.
        assert!(ctx
            .call("meer.wetter_drift", kreuz_args(40.0, 8.0, 90.0))
            .is_err());
        // Naehe aus der Spanne.
        assert!(ctx
            .call("meer.wetter_drift", kreuz_args(40.0, 5e4, 0.6))
            .is_err());
        // 'autosteur' ohne 'segl' — kein Ruder am Rumpf ohne Segel.
        let mut a = segel_args(quer_kurs(start_wind()));
        a["autosteur"] = json!({ "ziel": [10.0, 10.0] });
        a.as_object_mut().unwrap().remove("segl");
        assert!(ctx.call("meer.wetter_drift", a).is_err());
        // Kein Objekt.
        let mut a = kreuz_args(40.0, 8.0, 0.6);
        a["autosteur"] = json!("steuer");
        assert!(ctx.call("meer.wetter_drift", a).is_err());
    }

    #[test]
    fn segl_kreuz_goldstempel_sitzen() {
        // Festgenagelt aus dem ersten ehrlichen Lauf dieser Maschine
        // (2026-12-23, x86_64): die Kreuzfahrt gegen den Wind — fuenf
        // Wenden bis in die Naehe des Zwecks.
        let ctx = welt("segl-kreuz-gold");
        let v = ctx
            .call("meer.wetter_drift", kreuz_args(40.0, 8.0, 0.6))
            .unwrap();
        let a = &v["autosteur"];
        assert_eq!(a["kurs_stempel"], json!("f0e7a40e3839d753"));
        assert_eq!(a["end_distanz"].as_f64().unwrap(), 5.903195747602928);
        assert_eq!(a["ende_kurs"][0].as_f64().unwrap(), 0.703275386257023);
        assert_eq!(v["spur_stempel"], json!("f4d78c30d93bac98"));
    }

    // ── Windwechsel: der Wind dreht und kennt Schichten ──────────────

    /// Die Kreuzfahrt-Argumente, aber der Wind selbst wechselt: volle
    /// Drehrate, gedämpfte Grundschicht, Verdrehung über die Höhe.
    fn wechsel_args() -> Value {
        let mut a = segel_args_zug(quer_kurs(start_wind()), 0.0);
        a["schritte"] = json!(1200);
        a["wind_wechsel"] = json!({
            "drehrate": 0.02,
            "bodenanteil": 0.8,
            "graenzhoehe": 500.0,
            "verdrehung": 0.3
        });
        a
    }

    #[test]
    fn wind_wechsel_kern_regeln() {
        // Die Wächter des Blocks.
        assert!(WindWechsel::neu(0.03, 1.0, 500.0, 0.0).is_err());
        assert!(WindWechsel::neu(-0.03, 1.0, 500.0, 0.0).is_err());
        assert!(WindWechsel::neu(0.0, 0.04, 500.0, 0.0).is_err());
        assert!(WindWechsel::neu(0.0, 1.5, 500.0, 0.0).is_err());
        assert!(WindWechsel::neu(0.0, 0.75, 5.0, 0.0).is_err());
        assert!(WindWechsel::neu(0.0, 0.75, 6000.0, 0.0).is_err());
        assert!(WindWechsel::neu(0.0, 0.75, 500.0, 1.5).is_err());
        assert!(WindWechsel::neu(f64::NAN, 1.0, 500.0, 0.0).is_err());
        // Drehung: Achtel-Umdrehung — die Hausfunktion trifft (10, 0).
        let w = WindWechsel::neu(0.01, 1.0, 500.0, 0.0).unwrap();
        let (x, z) = w
            .wind_am_ort((0.0, -10.0), 157.07963267948966, 0.0)
            .unwrap();
        assert!(
            (x - 10.0).abs() < 1e-6 && z.abs() < 1e-6,
            "Viertel Dreh: {x},{z}"
        );
        assert!(
            (x * x + z * z).sqrt() - 10.0 < 1e-6,
            "die Länge dreht nicht mit"
        );
        //RATE 0 und Anteil 1: die Identität, bitgenau.
        let i = WindWechsel::neu(0.0, 1.0, 500.0, 0.0).unwrap();
        assert_eq!(
            i.wind_am_ort((3.0, -4.0), 123.0, 42.0).unwrap(),
            (3.0, -4.0)
        );
        // Höhenprofil: am Wasser der Bodenanteil, drüber der volle Wind,
        // dazwischen die Wurzel — und negative Höhe zählt als Wasser.
        let p = WindWechsel::neu(0.0, 0.6, 400.0, 0.0).unwrap();
        assert_eq!(p.faktor(0.0), 0.6);
        assert_eq!(p.faktor(-5.0), 0.6);
        assert_eq!(p.faktor(400.0), 1.0);
        assert_eq!(p.faktor(5000.0), 1.0);
        assert!((p.faktor(100.0) - (0.6 + 0.4 * (0.25f64).sqrt())).abs() < 1e-12);
        // Verdrehung: über der Grenzhöhe steht der Wind schräger als am
        // Wasser — Winkel und Kreuzprodukt zeigen beide die Drehrichtung.
        let d = WindWechsel::neu(0.0, 1.0, 400.0, 0.5).unwrap();
        let (x0, z0) = d.wind_am_ort((0.0, -10.0), 0.0, 0.0).unwrap();
        let (x1, z1) = d.wind_am_ort((0.0, -10.0), 0.0, 400.0).unwrap();
        assert_eq!((x0, z0), (0.0, -10.0), "am Wasser dreht nur die Uhr");
        let cos = (x0 * x1 + z0 * z1) / 100.0;
        let kreuz = x0 * z1 - z0 * x1;
        let (s, c) = crate::meer::sinus_kosinus(0.5).unwrap();
        assert!(
            (cos - c).abs() < 1e-9,
            "Kosinus der Verdrehung: {cos} vs {c}"
        );
        assert!((kreuz - 100.0 * s).abs() < 1e-8, "Vorzeichen der Drehung");
        // Wächter über den Eingaben.
        assert!(d.wind_am_ort((f64::NAN, 1.0), 0.0, 0.0).is_err());
        assert!(d.wind_am_ort((1.0, 1.0), f64::INFINITY, 0.0).is_err());
        assert!(d.wind_am_ort((1.0, 1.0), 0.0, f64::NAN).is_err());
    }

    #[test]
    fn wind_wechsel_stufen_drehen() {
        // Die Segelkette imchangingen Wind: die Stufen melden den
        // gedrehten Wind — Betrag bleibt, Richtung folgt der Weltuhr.
        let ctx = welt("segl-wechsel");
        let v = ctx.call("meer.wetter_drift", wechsel_args()).unwrap();
        let stufen = v["stufen"].as_array().unwrap();
        assert!(stufen.len() >= 4, "zu wenige Stufen: {}", stufen.len());
        let a = (&stufen[0]["wind_x"], &stufen[0]["wind_z"]);
        let b = (
            &stufen[stufen.len() - 1]["wind_x"],
            &stufen[stufen.len() - 1]["wind_z"],
        );
        let (ax, az) = (a.0.as_f64().unwrap(), a.1.as_f64().unwrap());
        let (bx, bz) = (b.0.as_f64().unwrap(), b.1.as_f64().unwrap());
        let la = (ax * ax + az * az).sqrt();
        let lb = (bx * bx + bz * bz).sqrt();
        let zeit = stufen[stufen.len() - 1]["zeit_s"].as_f64().unwrap()
            - stufen[0]["zeit_s"].as_f64().unwrap();
        assert!(zeit > 10.0, "Fahrzeit zu kurz zum Drehen: {zeit}");
        let (s, c) = crate::meer::sinus_kosinus(0.02 * zeit).unwrap();
        let cos_ist = (ax * bx + az * bz) / (la * lb);
        assert!(
            (cos_ist - c).abs() < 0.05,
            "Drehwinkel der Stufen passt nicht: {cos_ist} vs {c}"
        );
        let kreuz = (ax * bz - az * bx) / (la * lb);
        assert!(
            (kreuz - s).abs() < 0.05,
            "die Drehung muss gegen den Uhrzeiger stehn: {kreuz} vs {s}"
        );
        // Das Echo zählt den überstrichenen Winkel der Fahrt.
        let w = &v["wind_wechsel"];
        assert_eq!(w["dreh_summe"].as_f64().unwrap(), 0.02 * zeit);
        assert_eq!(w["drehrate"].as_f64().unwrap(), 0.02);
        assert_eq!(w["bodenanteil"].as_f64().unwrap(), 0.8);
        // Und die Spur unterscheidet sich vom Ritt ohne Wechsel —
        // festgenagelt aus dem ersten ehrlichen Lauf dieser Maschine
        // (2026-12-23, x86_64): Wechselritt bitfur alle Zeiten.
        let o = ctx
            .call(
                "meer.wetter_drift",
                segel_args_zug(quer_kurs(start_wind()), 0.0),
            )
            .unwrap();
        assert_ne!(v["spur_stempel"], o["spur_stempel"]);
        assert_eq!(v["spur_stempel"], json!("f2c31d1014a6c79b"));
        assert_eq!(v["fahrt_stempel"], json!("136e5fa626a19642"));
    }

    #[test]
    fn wind_wechsel_spricht_dem_kern() {
        // Tür und Kern auf derselben Drehfahrt — und Zwillinge.
        let wind = start_wind();
        let s = Segel::neu(quer_kurs(wind), 20.0, 2000.0).unwrap();
        let w = WindWechsel::neu(0.02, 0.8, 500.0, 0.3).unwrap();
        let karten = Rahmen {
            zug: 0.0,
            ..segel_karte()
        };
        let kern = karte_segl_kette(
            &karten,
            None,
            0.0,
            16,
            200.0,
            0x5ea1,
            &s,
            None,
            Some(&w),
            (250.0, 0.0, -600.0),
            0.5,
            500.0,
            1200,
            60,
        )
        .unwrap();
        let ctx = welt("segl-wechsel-paritaet");
        let v = ctx
            .call("meer.wetter_drift", wechsel_args().clone())
            .unwrap();
        assert_eq!(v["spur_stempel"], json!(hex16(kern.drift.spur_stempel)));
        assert_eq!(v["fahrt_stempel"], json!(hex16(kern.fahrt_stempel)));
        let b = ctx.call("meer.wetter_drift", wechsel_args()).unwrap();
        assert_eq!(v, b, "Zwillinge divergierten im Wechselwind");
    }

    #[test]
    fn wind_wechsel_null_bitbildgleich() {
        // Der Wechsel ist ein Anbau: 'wind_wechsel': null lässt beide
        // Ketten bitbildgleich zur vorigen Fassung laufen.
        let ctx = welt("wind-null");
        let mut a = segel_args(quer_kurs(start_wind()));
        a["wind_wechsel"] = Value::Null;
        let v = ctx.call("meer.wetter_drift", a).unwrap();
        assert_eq!(v["spur_stempel"], json!("5c5f7922fa4945a0"));
        assert_eq!(v["fahrt_stempel"], json!("20c5e4fb5230ed58"));
        assert!(v.get("wind_wechsel").is_none());
        // Driftkette: null gegen gar keinen Block — bitgleiche Antwort.
        let karte = karte_args();
        let mut m = karte_args();
        m["wind_wechsel"] = Value::Null;
        let ohne = ctx.call("meer.wetter_drift", karte).unwrap();
        let null = ctx.call("meer.wetter_drift", m).unwrap();
        assert_eq!(ohne, null);
    }

    #[test]
    fn wetter_wind_tuer_misst() {
        // Der Windmesser: ohne Wechsel weht der Startwind bitgenau,
        // mit Drehrate dreht er, über der Grenzhöhe bläst der volle.
        let ctx = welt("windmesser");
        let i = ctx
            .call("meer.wetter_wind", json!({ "start": [3.0, -4.0] }))
            .unwrap();
        assert_eq!(i["wind_x"].as_f64().unwrap(), 3.0);
        assert_eq!(i["wind_z"].as_f64().unwrap(), -4.0);
        assert_eq!(i["faktor"].as_f64().unwrap(), 1.0);
        assert_eq!(i["winkel"].as_f64().unwrap(), 0.0);
        let d = ctx
            .call(
                "meer.wetter_wind",
                json!({ "start": [0.0, -10.0], "drehrate": 0.01, "zeit": 157.07963267948966 }),
            )
            .unwrap();
        assert!((d["wind_x"].as_f64().unwrap() - 10.0).abs() < 1e-6);
        assert!(d["wind_z"].as_f64().unwrap().abs() < 1e-6);
        assert!((d["winkel"].as_f64().unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-6);
        // Grundschicht: am Wasser der Bodenanteil, drüber der volle Wind,
        // die Tafel monoton — der Kern derselben Rechnung.
        let p = ctx
            .call(
                "meer.wetter_wind",
                json!({ "start": [0.0, -10.0], "bodenanteil": 0.5, "graenzhoehe": 500.0, "hoehe": 125.0 }),
            )
            .unwrap();
        assert!((p["faktor"].as_f64().unwrap() - 0.75).abs() < 1e-12);
        assert!((p["wind_z"].as_f64().unwrap() + 7.5).abs() < 1e-12);
        let tafel = p["profil"].as_array().unwrap();
        assert_eq!(tafel.len(), 10);
        assert_eq!(tafel[0]["faktor"].as_f64().unwrap(), 0.5);
        for e in tafel.windows(2) {
            let f0 = e[0]["faktor"].as_f64().unwrap();
            let f1 = e[1]["faktor"].as_f64().unwrap();
            assert!(f1 >= f0 - 1e-12, "Tafel nicht monoton: {f0} > {f1}");
        }
        assert_eq!(tafel[9]["faktor"].as_f64().unwrap(), 1.0);
        // Die ganze Rechnung (Drehung + Grundschicht + Verdrehung) an
        // einem Punkt festgenagelt — derselbe ehrliche Lauf.
        let g = ctx
            .call(
                "meer.wetter_wind",
                json!({ "start": [0.0, -10.0], "drehrate": 0.01,
                        "zeit": 157.07963267948966, "hoehe": 200.0,
                        "bodenanteil": 0.75, "graenzhoehe": 500.0,
                        "verdrehung": 0.4 }),
            )
            .unwrap();
        assert_eq!(g["wind_x"].as_f64().unwrap(), 8.792088932649408);
        assert_eq!(g["wind_z"].as_f64().unwrap(), 2.272939649803015);
        assert_eq!(g["winkel"].as_f64().unwrap(), 1.823778539608367);
        assert_eq!(g["faktor"].as_f64().unwrap(), 0.908113883008419);
        assert_eq!(g["profil"][0]["faktor"].as_f64().unwrap(), 0.75);
        assert_eq!(g["profil"][9]["faktor"].as_f64().unwrap(), 1.0);
        // Zwillinge.
        let q = ctx
            .call(
                "meer.wetter_wind",
                json!({ "start": [0.0, -10.0], "bodenanteil": 0.5, "graenzhoehe": 500.0, "hoehe": 125.0 }),
            )
            .unwrap();
        assert_eq!(p, q);
    }

    #[test]
    fn wind_wechsel_gueter_wachsam() {
        let ctx = welt("wind-gueter");
        // Drehrate über der Kappe.
        let mut a = wechsel_args();
        a["wind_wechsel"]["drehrate"] = json!(0.05);
        assert!(ctx.call("meer.wetter_drift", a).is_err());
        // Bodenanteil unter der Untergrenze.
        let mut a = wechsel_args();
        a["wind_wechsel"]["bodenanteil"] = json!(0.01);
        assert!(ctx.call("meer.wetter_drift", a).is_err());
        // Grenzhöhe außerhalb.
        let mut a = wechsel_args();
        a["wind_wechsel"]["graenzhoehe"] = json!(9000.0);
        assert!(ctx.call("meer.wetter_drift", a).is_err());
        // Verdrehung über der Kappe.
        let mut a = wechsel_args();
        a["wind_wechsel"]["verdrehung"] = json!(2.0);
        assert!(ctx.call("meer.wetter_drift", a).is_err());
        // Kein Objekt.
        let mut a = wechsel_args();
        a["wind_wechsel"] = json!("dreh");
        assert!(ctx.call("meer.wetter_drift", a).is_err());
        // Der Windmesser ohne Startwind, mit zu langer Punktliste, mit
        // Rate jenseits der Kappe.
        assert!(ctx.call("meer.wetter_wind", json!({})).is_err());
        assert!(ctx
            .call("meer.wetter_wind", json!({ "start": [1.0, 2.0, 3.0] }))
            .is_err());
        assert!(ctx
            .call(
                "meer.wetter_wind",
                json!({ "start": [1.0, 2.0], "drehrate": -0.5 })
            )
            .is_err());
    }

    /// Der Wolkenritt: dieselbe Sturm-Sonde wie im GPU-Tor — Wind,
    /// Drift, Dehnung, Risse und ein Wirbel mit vollem Trichter.
    fn wolkenritt() -> Value {
        json!({
            "start": [26.0, -14.0], "zeit": 25000.0, "zug": 0.8,
            "streckung": 2.4, "risse": 0.8,
            "wirbel": { "x": -400.0, "z": 250.0, "staerke": 2.9,
                        "radius": 5200.0, "auge": 0.9, "trichter": 1.0 },
            "x": 120.0, "z": -60.0, "hoehe": 29.0,
        })
    }

    #[test]
    fn wolken_wolken_tuer_kerntreu_und_blanker_wind() {
        let ctx = welt("wolkenwind");
        // Stiller Himmel: ohne Wind und Wirbel ist die gemeldete
        // Huellendichte BITGENAU die des Bestandskerns.
        let i = ctx
            .call(
                "meer.wetter_wolken",
                json!({ "start": [0.0, 0.0], "x": 300.0, "z": -111.0 }),
            )
            .unwrap();
        let l = CloudLayer {
            base_y: 18.0,
            top_y: 40.0,
            band: 6.0,
            coverage: 0.5,
            density: 0.8,
            scale: 90.0,
            g: 0.6,
            ms: 0.15,
            albedo: [1.0, 1.0, 1.0],
            seed: 7,
        };
        let soll = re_render::clouds::cloud_density(&l, [300.0, 29.0, -111.0]);
        assert_eq!(i["dichte"].as_f64().unwrap(), soll as f64);
        assert_eq!(i["feld_x"].as_f64().unwrap(), 300.0);
        assert_eq!(i["feld_z"].as_f64().unwrap(), -111.0);
        assert_eq!(i["quer"].as_array().unwrap().len(), 0);
        // Wolkenritt: die Tür meldet exakt, was der Kern rechnet.
        let args = wolkenritt();
        let g = ctx.call("meer.wetter_wolken", args.clone()).unwrap();
        let w = Wolkenwind::neu(26.0, -14.0, 25000.0, 0.8, 2.4, 0.8)
            .unwrap()
            .mit_wirbel(Wirbel::neu(-400.0, 250.0, 2.9, 5200.0, 0.9, 1.0).unwrap());
        let b = wolken_bild(&w, &l, [120.0, 29.0, -60.0]).unwrap();
        assert_eq!(g["feld_x"].as_f64().unwrap(), b.feld_x as f64);
        assert_eq!(g["drall"].as_f64().unwrap(), b.drall as f64);
        assert_eq!(g["bedeckung"].as_f64().unwrap(), b.bedeckung as f64);
        assert_eq!(g["dichte"].as_f64().unwrap(), b.dichte as f64);
        // Die Kern-Schnitttafel: 11 Proben, draussen ruhige Blenden,
        // am Kern Drall, Auge und — bei 2.9 rad — der Trichter.
        let quer = g["quer"].as_array().unwrap();
        assert_eq!(quer.len(), 11);
        assert_eq!(quer[0]["drall"].as_f64().unwrap(), 0.0);
        assert_eq!(quer[10]["drall"].as_f64().unwrap(), 0.0);
        let kern = &quer[5];
        assert_eq!(kern["abstand"].as_f64().unwrap(), 0.0);
        assert!(kern["auge"].as_f64().unwrap() > 0.8);
        // Bei 2.9 rad steht das Trichter-Tor auf (2.9−2.4)/0.8 = 0.625.
        assert!(kern["trichter"].as_f64().unwrap() > 0.6);
        // Einen Zug neben dem Kern (Singularitäts-Kappe bei r=0): Drall.
        assert!(quer[6]["drall"].as_f64().unwrap() > 0.0);
        assert_eq!(g["raster_stempel"].as_str().unwrap(), "c0cfc8bcaef850ef");
    }

    #[test]
    fn wolken_tuer_wchter_und_zwilling() {
        let ctx = welt("wolkenwacht");
        // Wächter: Wind über der Kappe, Radius unter der Sohle, Auge
        // über eins, drei Zahlen im Startvektor.
        assert!(ctx
            .call("meer.wetter_wolken", json!({ "start": [90.0, 0.0] }))
            .is_err());
        assert!(ctx
            .call(
                "meer.wetter_wolken",
                json!({ "start": [1.0, 2.0], "wirbel": { "radius": 100.0 } })
            )
            .is_err());
        assert!(ctx
            .call(
                "meer.wetter_wolken",
                json!({ "start": [1.0, 2.0], "wirbel": { "auge": 1.5 } })
            )
            .is_err());
        assert!(ctx
            .call("meer.wetter_wolken", json!({ "start": [1.0] }))
            .is_err());
        // Zwilling: zweimal gleiche Parameter, zweimal bitgleiche Decke.
        let a = ctx.call("meer.wetter_wolken", wolkenritt()).unwrap();
        let b = ctx.call("meer.wetter_wolken", wolkenritt()).unwrap();
        assert_eq!(a, b);
        // Ein null-Wirbel ist kein Wirbel.
        let mut m = wolkenritt();
        m["wirbel"] = Value::Null;
        let ohne = ctx.call("meer.wetter_wolken", m).unwrap();
        assert_eq!(ohne["quer"].as_array().unwrap().len(), 0);
        assert_eq!(ohne["trichter"].as_f64().unwrap(), 0.0);
    }
}
