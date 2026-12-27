//! Belag-Türen — Blut, Ruß und Graffiti werden adressierbar
//! (M18, Kiste 7: „Decals: blood, scorch, graffiti — projected onto
//! the deferred path, readable and repairable through doors, shared
//! honestly by both profile tiers").
//!
//! Der Kern liegt in [`re_render::belag`]: eine kanonische Ziegelwand
//! (Albedo + Tiefe wie aus dem G-Buffer), Wurf-Boxen mit
//! Kantenblende, hash-getriebene Muster und die Zeit, die an der
//! Frische nagt. Beide Pfade des Kerns (`deckung_karte`, `abziehen`)
//! haben in `re-wgpu/belag.wgsl` (`BelagGpu`) einen Zug-für-Zug-
//! Spiegel; diese Türen rechnet der Kern vor, damit Agent und Maus
//! dieselbe Zelle lesen wie das Parität-Tor.
//!
//! * `belag.stufe` — die Treppe (Desktop texelfein/64, Browser
//!   halbzollig/16); `geteilt` bezeugt den einen Kernel, die
//!   Kappen-Zahlen (`gekappte_desktop/-browser`) die Hundelter-Probe;
//! * `belag.kanne` — der Projektor auf der Mauer: Trefferzahl,
//!   Gewicht, höchste Deckung, und der Lokalitätsbeweis (kein Texel
//!   außerhalb der Box rubert);
//! * `belag.abdruck` — die Mischung: Energie vorher/nachher,
//!   Verdunkelte und Hellere, heilige Texel;
//! * `belag.muster` — der Drei-Arten-Beweis: Blut, Ruß und Spray
//!   treffen verschieden viel, und die Dichte bleibt in 0..=1;
//! * `belag.alter` — die Zeit: Frische exakt, Gewichtsverfall, und
//!   vergangen heißt verschwunden (ohne jedes Raten);
//! * `belag.heilen` — die Reparatur: über dem kanonischen Neuner-Ring
//!   meldet die Tür, wie viele Würfe dem Heilkreis zum Opfer fallen.
//!
//! Alle sechs Türen sind zustandslos: zweimal gleiche Parameter,
//! zweimal bitgleiche Welt.

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_render::belag::{
    abziehen, deckung_karte, fuellen, gewicht, heilen, kanonwand, stufe_fuer, treffende, vergehen,
    Abdruck, Art, Wand,
};
use re_render::film::luma;
use serde_json::{json, Value};

use crate::flachwasser::zahl;
use crate::meer::stempel;
use crate::pcg::hex16;

// ── Helfer ────────────────────────────────────────────────────────────

/// Eine ganze Zahl mit Vorgabe und Hüterbereich.
fn ganzzahl(args: &Value, name: &str, vorgabe: f64, lo: f64, hi: f64) -> Result<u32, String> {
    let v = zahl(args, name, vorgabe)?;
    if !v.is_finite() || v.fract() != 0.0 || v < lo || v > hi {
        return Err(format!(
            "belag: '{name}' muss eine ganze Zahl zwischen {lo:.0} und {hi:.0} sein"
        ));
    }
    Ok(v as u32)
}

/// Eine Zahl mit Hüterbereich.
fn bereich(args: &Value, name: &str, vorgabe: f64, lo: f64, hi: f64) -> Result<f64, String> {
    let v = zahl(args, name, vorgabe)?;
    if !v.is_finite() || v < lo || v > hi {
        return Err(format!(
            "belag: '{name}' muss zwischen {lo} und {hi} liegen"
        ));
    }
    Ok(v)
}

/// Art-Auswahl per ASCII-Name (`blut`/`russ`/`spray`).
fn art_aus(args: &Value, vorgabe: &str) -> Result<Art, String> {
    let name = args
        .get("art")
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| "belag: 'art' muss ein Text sein".to_string())
        })
        .transpose()?
        .unwrap_or_else(|| vorgabe.to_owned());
    Art::aus_name(&name.to_ascii_lowercase())
        .ok_or_else(|| "belag: 'art' muss 'blut', 'russ' oder 'spray' sein".into())
}

/// Summen-Luma der Albedo — die Wand-Energie.
fn energie(w: &Wand) -> f64 {
    w.albedo.iter().map(|c| luma(*c) as f64).sum()
}

/// Wie viele Albedo-Texel bitgleich blieben?
fn heilig(a: &Wand, b: &Wand) -> usize {
    a.albedo
        .iter()
        .zip(&b.albedo)
        .filter(|(x, y)| x == y)
        .count()
}

/// Der kanonische Neuner-Ring (für Alter und Heilen).
fn neunerring(d: &Abdruck) -> Vec<Abdruck> {
    (-1i64..=1)
        .flat_map(|dy| {
            (-1i64..=1).map(move |dx| Abdruck {
                mittelpunkt: ((24 + dx * 8) as u32, (16 + dy * 8) as u32),
                ..*d
            })
        })
        .collect()
}

/// Deckung über einer Liste (Summe der Einzelkarten — als Maß,
/// nicht als Mischung).
fn liste_gewicht(w: &Wand, decals: &[Abdruck], teilung: u32) -> Result<f64, String> {
    let mut s = 0.0f64;
    for d in decals {
        s += gewicht(&deckung_karte(w, d, teilung)?);
    }
    Ok(s)
}

// ── Die sechs Türen (Werks) ───────────────────────────────────────────

/// `belag.stufe` — die Treppe des Belag-Kästchens.
fn stufe_werk(args: &Value) -> Result<Value, String> {
    let browser = ganzzahl(args, "browser", 0.0, 0.0, 1.0)? == 1;
    let s = stufe_fuer(browser);
    // Die Hundelter-Probe: ein Kernel, zwei Kappen — offen gemeldet.
    let w = kanonwand();
    let grund = Abdruck::kanon(Art::Spray);
    let hundert: Vec<Abdruck> = (0..100)
        .map(|i| Abdruck {
            mittelpunkt: (4 + (i % 40) as u32, 4 + (i / 40) as u32),
            ..grund
        })
        .collect();
    let (_, kap_d) = fuellen(&w, &hundert, 1.0, &stufe_fuer(false))?;
    let (_, kap_b) = fuellen(&w, &hundert, 1.0, &stufe_fuer(true))?;
    Ok(json!({
        "browser": browser,
        "muster_teilung": s.muster_teilung,
        "max_pro_wand": s.max_pro_wand,
        "gekappte_desktop": kap_d,
        "gekappte_browser": kap_b,
        "geteilt": true,
        "stempel": hex16(stempel(&[
            browser as u8 as f64,
            s.muster_teilung as f64,
            s.max_pro_wand as f64,
            kap_d as f64,
            kap_b as f64,
        ])),
    }))
}

/// `belag.kanne` — der Projektor auf der Mauer.
fn kanne_werk(args: &Value) -> Result<Value, String> {
    let art = art_aus(args, "blut")?;
    let rand = ganzzahl(args, "rand", 10.0, 1.0, 32.0)?;
    let saat = ganzzahl(args, "saat", 7.0, 0.0, 1000000.0)?;
    let tiefe = bereich(args, "tiefe", 0.5, 0.0, 1.0)? as f32;
    let teilung = ganzzahl(args, "teilung", 1.0, 1.0, 4.0)?;
    let w = kanonwand();
    let d = Abdruck {
        art,
        rand,
        saat,
        tiefe,
        ..Abdruck::kanon(art)
    };
    let k = deckung_karte(&w, &d, teilung)?;
    let hoechste = k.iter().fold(0.0f32, |a, &b| a.max(b));
    // Lokalität: kein Texel außerhalb der Box darf Deckung tragen.
    let sickert = k
        .iter()
        .enumerate()
        .filter(|(i, v)| {
            let x = (*i as u32) % w.breite;
            let y = (*i as u32) / w.breite;
            **v > 0.0
                && ((x as i64 - d.mittelpunkt.0 as i64).abs() > rand as i64
                    || (y as i64 - d.mittelpunkt.1 as i64).abs() > rand as i64)
        })
        .count();
    Ok(json!({
        "art": art_name(art),
        "rand": rand,
        "saat": saat,
        "tiefe": tiefe,
        "teilung": teilung,
        "treffende": treffende(&k),
        "gewicht": gewicht(&k),
        "hoechste": hoechste as f64,
        "sickert": sickert,
        "stempel": hex16(stempel(&[
            art_code(art) as f64,
            rand as f64,
            saat as f64,
            tiefe as f64,
            teilung as f64,
            treffende(&k) as f64,
        ])),
    }))
}

/// `belag.abdruck` — die Mischung auf die Albedo.
fn abdruck_werk(args: &Value) -> Result<Value, String> {
    let art = art_aus(args, "blut")?;
    let rand = ganzzahl(args, "rand", 10.0, 1.0, 32.0)?;
    let staeke = bereich(args, "staeke", 1.0, 0.0, 1.0)? as f32;
    let teilung = ganzzahl(args, "teilung", 1.0, 1.0, 4.0)?;
    let w = kanonwand();
    let d = Abdruck {
        art,
        rand,
        ..Abdruck::kanon(art)
    };
    let v = abziehen(&w, &d, staeke, teilung)?;
    let verdunkelt = w
        .albedo
        .iter()
        .zip(&v.albedo)
        .filter(|(a, b)| luma(**b) < luma(**a))
        .count();
    let heller = w
        .albedo
        .iter()
        .zip(&v.albedo)
        .filter(|(a, b)| luma(**b) > luma(**a))
        .count();
    Ok(json!({
        "art": art_name(art),
        "rand": rand,
        "staeke": staeke,
        "teilung": teilung,
        "energie_vor": energie(&w),
        "energie_nach": energie(&v),
        "verdunkelt": verdunkelt,
        "heller": heller,
        "heilig": heilig(&w, &v),
        "stempel": hex16(stempel(&[
            art_code(art) as f64,
            rand as f64,
            staeke as f64,
            teilung as f64,
            verdunkelt as f64,
            heilig(&w, &v) as f64,
        ])),
    }))
}

/// `belag.muster` — der Drei-Arten-Beweis.
fn muster_werk(args: &Value) -> Result<Value, String> {
    let art = art_aus(args, "blut")?;
    let saat = ganzzahl(args, "saat", 7.0, 0.0, 1000000.0)?;
    let w = kanonwand();
    let grund = Abdruck::kanon(Art::Blut);
    let karten: Vec<(Art, usize, f64)> = [Art::Blut, Art::Russ, Art::Spray]
        .iter()
        .map(|a| {
            let d = Abdruck {
                art: *a,
                saat,
                ..grund
            };
            let k = deckung_karte(&w, &d, 1).unwrap();
            let t = treffende(&k);
            (*a, t, gewicht(&k))
        })
        .collect();
    let eigene = karten.iter().find(|(a, ..)| *a == art).expect("eigene Art");
    let unterschied = karten
        .iter()
        .filter(|(a, ..)| *a != art)
        .map(|(_, t, _)| (*t as i64 - eigene.1 as i64).unsigned_abs() as usize)
        .min()
        .unwrap_or(0);
    let dichte = if eigene.1 > 0 {
        eigene.2 / eigene.1 as f64
    } else {
        0.0
    };
    Ok(json!({
        "art": art_name(art),
        "saat": saat,
        "treffende": eigene.1,
        "gewicht": eigene.2,
        "dichte": dichte,
        "abstand_zu_den_anderen": unterschied,
        "blut_treffende": karten[0].1,
        "russ_treffende": karten[1].1,
        "spray_treffende": karten[2].1,
        "stempel": hex16(stempel(&[
            art_code(art) as f64,
            saat as f64,
            eigene.1 as f64,
            unterschied as f64,
        ])),
    }))
}

/// `belag.alter` — die Zeit an der Kanne.
fn alter_werk(args: &Value) -> Result<Value, String> {
    let alter = bereich(args, "alter", 30.0, 0.0, 1000.0)? as f32;
    let lebensdauer = bereich(args, "lebensdauer", 60.0, 0.01, 1000.0)? as f32;
    let art = art_aus(args, "russ")?;
    let w = kanonwand();
    let frisch = Abdruck {
        art,
        alter: 0.0,
        lebensdauer,
        ..Abdruck::kanon(art)
    };
    let gealtert = Abdruck { alter, ..frisch };
    let kf = deckung_karte(&w, &frisch, 1)?;
    let ka = deckung_karte(&w, &gealtert, 1)?;
    let verschwunden = vergehen(&frisch, alter).is_none();
    Ok(json!({
        "art": art_name(art),
        "alter": alter,
        "lebensdauer": lebensdauer,
        "frisch": gealtert.frisch() as f64,
        "treffende_frisch": treffende(&kf),
        "treffende_alt": treffende(&ka),
        "gewicht_frisch": gewicht(&kf),
        "gewicht_alt": gewicht(&ka),
        "verschwunden": verschwunden,
        "stempel": hex16(stempel(&[
            art_code(art) as f64,
            alter as f64,
            lebensdauer as f64,
            gealtert.frisch() as f64,
            treffende(&ka) as f64,
        ])),
    }))
}

/// `belag.heilen` — Reparatur über dem Neuner-Ring.
fn heilen_werk(args: &Value) -> Result<Value, String> {
    let x = ganzzahl(args, "x", 24.0, 0.0, 47.0)?;
    let y = ganzzahl(args, "y", 16.0, 0.0, 31.0)?;
    let radius = ganzzahl(args, "radius", 9.0, 0.0, 32.0)?;
    let art = art_aus(args, "blut")?;
    let w = kanonwand();
    let grund = Abdruck {
        art,
        ..Abdruck::kanon(art)
    };
    let ring = neunerring(&grund);
    let (rest, entfernte) = heilen(&ring, x, y, radius);
    let vor = liste_gewicht(&w, &ring, 1)?;
    let nach = liste_gewicht(&w, &rest, 1)?;
    Ok(json!({
        "art": art_name(art),
        "x": x,
        "y": y,
        "radius": radius,
        "ueberlebende": rest.len(),
        "entfernte": entfernte,
        "gewicht_vor": vor,
        "gewicht_nach": nach,
        "stempel": hex16(stempel(&[
            art_code(art) as f64,
            x as f64,
            y as f64,
            radius as f64,
            rest.len() as f64,
            nach,
        ])),
    }))
}

fn art_name(a: Art) -> &'static str {
    match a {
        Art::Blut => "blut",
        Art::Russ => "russ",
        Art::Spray => "spray",
    }
}

fn art_code(a: Art) -> u32 {
    match a {
        Art::Blut => 0,
        Art::Russ => 1,
        Art::Spray => 2,
    }
}

// ── Türen an die Naht ─────────────────────────────────────────────────

/// Hängt das Belag-Kästchen an die Naht — sechs Türen unter `belag.`,
/// alle zustandslos, alle Zwillinge bitgleich.
pub fn register_belag_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "belag.stufe",
            "Die Treppe des Belag-Kaestchens (M18 Kiste 7): 'browser' (0 desktoplich texelfeine Muster und 64 Wuerfe je Wand, 1 Browser mit halbzolligen Mustern und 16 Wuerfen; Vorgabe 0) — meldet 'muster_teilung', 'max_pro_wand', die Kappen-Zahlen 'gekappte_desktop' (36) und 'gekappte_browser' (84) einer Hunderter-Liste durch denselben Kernel sowie 'geteilt' (beide Baustufen fahren dieselbe Rechnung, nur Teilung und Kappe unterscheiden) und 'stempel'; zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": { "browser": { "typ": "number" } } }),
        ),
        |args| stufe_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "belag.kanne",
            "Der Projektor auf der kanonischen Ziegelwand (M18 Kiste 7): 'art' ('blut'/'russ'/'spray', Vorgabe blut), 'rand' (1..=32 Halbkante, Vorgabe 10), 'saat' (0..=1000000, Vorgabe 7), 'tiefe' (0..=1 Box-Mitte, Vorgabe 0.5) und 'teilung' (1..=4 Muster-Teilung, Vorgabe 1) — meldet 'treffende', 'gewicht' (Summe der Deckung), 'hoechste' Deckung und 'sickert' (deckte Texel ausserhalb der Wurf-Box — muss null sein) samt 'stempel'; Kantenblende, Muster und Frische sind Zug fuer Zug die Rechnung von `cs_deckung`, die Fugen der Wand nehmen wegen ihrer Tiefe spuerbar weniger ab, zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "art": { "typ": "text" },
                "rand": { "typ": "number" },
                "saat": { "typ": "number" },
                "tiefe": { "typ": "number" },
                "teilung": { "typ": "number" }
            } }),
        ),
        |args| kanne_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "belag.abdruck",
            "Ein Wurf auf der Albedo (M18 Kiste 7): 'art' (wie oben), 'rand' (1..=32, Vorgabe 10), 'staeke' (0..=1, Vorgabe 1) und 'teilung' (1..=4, Vorgabe 1) — meldet 'energie_vor' und 'energie_nach' (Summen-Luma der Wand), 'verdunkelt' und 'heller' (Texel je Richtung), 'heilig' (bitgleich gebliebene Texel — ausserhalb der Box alle) samt 'stempel'; die Mischung albedo*(1-w)+farbe*w ist Zug fuer Zug die Rechnung von `cs_abzug`, bei Staerke 0 rubert kein Wort, zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "art": { "typ": "text" },
                "rand": { "typ": "number" },
                "staeke": { "typ": "number" },
                "teilung": { "typ": "number" }
            } }),
        ),
        |args| abdruck_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "belag.muster",
            "Der Drei-Arten-Beweis der Wurf-Muster (M18 Kiste 7): 'art' (Vorgabe blut) und 'saat' (0..=1000000, Vorgabe 7) — meldet 'treffende' und 'gewicht' der eigenen Art, 'dichte' (Gewicht je Texel, in 0..=1), 'abstand_zu_den_anderen' (kleinste Treffer-Differenz gegen die zwei anderen Wuerfe — Blut, Russ und Spray muessen verschieden viel treffen) und die Trefferzahlen aller drei Arten samt 'stempel'; das Muster ist ein Ganzzahl-Hash, auf der GPU wortgetreu, zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "art": { "typ": "text" },
                "saat": { "typ": "number" }
            } }),
        ),
        |args| muster_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "belag.alter",
            "Die Zeit an der Kanne (M18 Kiste 7): 'alter' (0..=1000 Sekunden, Vorgabe 30), 'lebensdauer' (0.01..=1000, Vorgabe 60) und 'art' (Vorgabe russ) — meldet 'frisch' (1-alter/lebensdauer, geklemmt, auf exakter Wortmathematik), 'treffende_frisch' und 'treffende_alt', 'gewicht_frisch' und 'gewicht_alt' (der Verfall ist proportional) sowie 'verschwunden' (wahr, wenn das Alter die Lebensdauer erreicht — weg ist weg, ohne jedes Raten) samt 'stempel'; zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "alter": { "typ": "number" },
                "lebensdauer": { "typ": "number" },
                "art": { "typ": "text" }
            } }),
        ),
        |args| alter_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "belag.heilen",
            "Die Reparatur (M18 Kiste 7): ueber dem kanonischen Neuner-Ring (neun Wuerfe im 8er-Takt um die Mauermitte) — 'x' (0..=47, Vorgabe 24), 'y' (0..=31, Vorgabe 16), 'radius' (0..=32, Vorgabe 9) und 'art' (Vorgabe blut); meldet 'entfernte' und 'ueberlebende' Wuerfe (Ganzzahl-Kreis: Radius 9 nimmt die Mitte und die vier Kanten-Nachbarn, laesst die vier Ecken heilig), 'gewicht_vor' und 'gewicht_nach' samt 'stempel'; zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "x": { "typ": "number" },
                "y": { "typ": "number" },
                "radius": { "typ": "number" },
                "art": { "typ": "text" }
            } }),
        ),
        |args| heilen_werk(&args),
    );
}

/// Der Deskriptor der Belag-Stufe: alle Türen unter `belag.`.
pub fn belag_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-belag".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "belag.".into(),
        summary: "Türen des Belag-Kästchens auf der Deferred-Bahn: \
                  die Treppe (texelfeine gegen halbzollige Muster, \
                  eine geteilte Rechnung mit offener Kappe), die \
                  Kanne mit Tiefenblende an den Ziegelfugen, der \
                  Abdruck auf der Albedo, der Drei-Arten-Beweis aus \
                  Blut, Ruß und Spray, die alternde Frische und die \
                  Reparatur des Neuner-Rings — zustandslos, \
                  bitstabil, Zug für Zug gespiegelt"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `belag.*`-Türen. Reine
/// Rechnungen ohne eigenen Zustand — der Wurf lebt in der Anfrage.
pub struct BelagPlugin {
    desc: PluginDescriptor,
}

impl BelagPlugin {
    pub fn new() -> Self {
        Self {
            desc: belag_descriptor(),
        }
    }
}

impl Default for BelagPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for BelagPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_belag_tools(&mut seam);
        Ok(())
    }
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hueter_wehren_unfug() {
        assert!(stufe_werk(&json!({ "browser": 2 })).is_err());
        assert!(kanne_werk(&json!({ "rand": 0 })).is_err());
        assert!(kanne_werk(&json!({ "rand": 33 })).is_err());
        assert!(kanne_werk(&json!({ "teilung": 5 })).is_err());
        assert!(kanne_werk(&json!({ "art": "tinte" })).is_err());
        assert!(abdruck_werk(&json!({ "staeke": 2.0 })).is_err());
        assert!(alter_werk(&json!({ "lebensdauer": 0.0 })).is_err());
        assert!(heilen_werk(&json!({ "x": 48 })).is_err());
        assert!(heilen_werk(&json!({ "radius": 33 })).is_err());
    }

    #[test]
    fn zwillinge_bitgleich() {
        type Ruft = (fn(&Value) -> Result<Value, String>, Value);
        let ruft: [Ruft; 6] = [
            (stufe_werk, json!({ "browser": 1 })),
            (kanne_werk, json!({ "art": "spray", "rand": 6 })),
            (abdruck_werk, json!({ "art": "russ", "staeke": 0.5 })),
            (muster_werk, json!({ "saat": 11 })),
            (alter_werk, json!({ "alter": 15.0 })),
            (heilen_werk, json!({ "radius": 7 })),
        ];
        for (tuer, args) in ruft {
            let a = tuer(&args).unwrap();
            let b = tuer(&args).unwrap();
            assert_eq!(a.to_string(), b.to_string(), "Zwillinge divergieren: {a}");
        }
    }

    #[test]
    fn kannen_heiligt_die_mauer_ausserhalb() {
        let v = kanne_werk(&json!({})).unwrap();
        assert_eq!(
            v["sickert"].as_u64().unwrap(),
            0,
            "die Kanne sickert aus der Box"
        );
        assert!(v["treffende"].as_u64().unwrap() > 50);
        assert!(v["gewicht"].as_f64().unwrap() > 1.0);
        assert!(v["hoechste"].as_f64().unwrap() <= 1.0 + 1e-9);
        // Tiefenblende: mittig 0.5 liegt flach auf den Steinen, tiefer
        // gehalten verdurstet die Farbe — das Gewicht muss fallen.
        let flach = kanne_werk(&json!({ "tiefe": 0.5 })).unwrap();
        let fern = kanne_werk(&json!({ "tiefe": 0.85 })).unwrap();
        assert!(flach["gewicht"].as_f64().unwrap() > fern["gewicht"].as_f64().unwrap());
    }

    #[test]
    fn abdruck_und_arten_sitzen() {
        let blut = abdruck_werk(&json!({ "art": "blut" })).unwrap();
        assert!(
            blut["energie_nach"].as_f64().unwrap() < blut["energie_vor"].as_f64().unwrap(),
            "Blut hellt auf"
        );
        assert!(blut["heilig"].as_u64().unwrap() > 1000);
        let sprayer = abdruck_werk(&json!({ "art": "spray" })).unwrap();
        assert!(
            sprayer["energie_nach"].as_f64().unwrap() > sprayer["energie_vor"].as_f64().unwrap(),
            "Spray dunkelt ab"
        );
        // Staerke 0: nirgends ein geriebenes Wort.
        let keine = abdruck_werk(&json!({ "staeke": 0.0 })).unwrap();
        assert_eq!(
            keine["energie_nach"].as_f64().unwrap(),
            keine["energie_vor"].as_f64().unwrap()
        );
        // Drei Arten, drei Trefferzahlen.
        let v = muster_werk(&json!({})).unwrap();
        assert_ne!(v["blut_treffende"], v["russ_treffende"]);
        assert_ne!(v["russ_treffende"], v["spray_treffende"]);
        assert!(v["abstand_zu_den_anderen"].as_u64().unwrap() > 0);
        assert!((0.0..=1.0).contains(&v["dichte"].as_f64().unwrap()));
    }

    #[test]
    fn zeit_und_reparatur_zahlen() {
        // Halbe Zeit, halbes Gewicht — die Frische rechnet exakt.
        let f = alter_werk(&json!({ "alter": 0.0 })).unwrap();
        let h = alter_werk(&json!({ "alter": 30.0 })).unwrap();
        assert_eq!(h["frisch"].as_f64().unwrap(), 0.5);
        assert!(
            (f["gewicht_frisch"].as_f64().unwrap() * 0.5 - h["gewicht_alt"].as_f64().unwrap())
                .abs()
                < 1e-9
        );
        let weg = alter_werk(&json!({ "alter": 60.0 })).unwrap();
        assert_eq!(weg["verschwunden"], true);
        assert_eq!(weg["treffende_alt"].as_u64().unwrap(), 0);
        // Heilkreis 9 über dem Neuner-Ring: Mitte + vier Kanten fort,
        // vier Ecken heilig.
        let v = heilen_werk(&json!({})).unwrap();
        assert_eq!(v["entfernte"].as_u64().unwrap(), 5);
        assert_eq!(v["ueberlebende"].as_u64().unwrap(), 4);
        assert!(v["gewicht_nach"].as_f64().unwrap() < v["gewicht_vor"].as_f64().unwrap());
        // Stufe: Kappe meldet offen.
        let s = stufe_werk(&json!({})).unwrap();
        assert_eq!(s["gekappte_desktop"].as_u64().unwrap(), 36);
        assert_eq!(s["gekappte_browser"].as_u64().unwrap(), 84);
        assert_eq!(s["geteilt"], true);
    }

    #[test]
    fn goldstempel_sitzen() {
        // Die genagelten Stempel der sechs Beweis-Rufe (2026-12-18,
        // x86_64): aendert sich ein Wort, meldet das Tor Alarm.
        assert_eq!(
            stufe_werk(&json!({})).unwrap()["stempel"],
            "9276a9775a4880b7"
        );
        assert_eq!(
            kanne_werk(&json!({})).unwrap()["stempel"],
            "fd03c87ee2193794"
        );
        assert_eq!(
            abdruck_werk(&json!({})).unwrap()["stempel"],
            "67d806b9c9642f89"
        );
        assert_eq!(
            muster_werk(&json!({})).unwrap()["stempel"],
            "223a96e2ca786984"
        );
        assert_eq!(
            alter_werk(&json!({})).unwrap()["stempel"],
            "a36f2be5a9925090"
        );
        assert_eq!(
            heilen_werk(&json!({})).unwrap()["stempel"],
            "ef48f5b7aef50734"
        );
    }
}
