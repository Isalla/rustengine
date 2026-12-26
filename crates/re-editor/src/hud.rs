//! HUD-Layout-Türen (M21-7, re-hud): die Anker-Mathematik der Spielenden-Oberfläche.
//!
//! `re-hud` ist der Widget-Kasten für Spiele — aber fast alles daran ist
//! Zeichnen (`bar`, `list`, `frame`): es braucht Schrift-Atlas, Theme und ein
//! Farbziel und ist damit keine Lese-Oberfläche. Ein einziges Stück ist rein,
//! zustandslos und ohne Fenster zu haben: die Bildschirm-Anker [`anchor_rect`].
//! Sie legt ein Rechteck gegebener Größe auflösungsunabhängig an neun Ankern
//! fest — die Mathematik, nach der ein HUD sich verankert, nicht pixelnd.
//!
//! Dieses Modul spiegelt genau diese Lese-Mathematik als zwei zustandslose
//! Türen unter dem Präfix `hud.` (ADR-0007, Muster wie `feld`/`packdb`):
//! `hud.anker` berechnet aus Anker, Größe, Bildschirm und Rand das Ziel-Rechteck;
//! `hud.anker_liste` nennt die neun Anker-Namen, die die erste Tür versteht.
//! Beide sind reine Zahlenlektüre ohne Nebenwirkung — gezeichnet, gelegt oder
//! gemessen wird nichts. Die übrige `re-hud`-Fläche (Balken, Listen, Frames)
//! bleibt bewusst außen vor: sie zu erreichen wäre kein Lesen, sondern Malen.

use re_agent::capability::ToolSpec;
use re_hud::{anchor_rect, Anchor};
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

/// Alle neun Anker, wie `Anchor` sie kennt — Reihenfolge = Tabellierung.
const ANKER: [(&str, Anchor); 9] = [
    ("topleft", Anchor::TopLeft),
    ("top", Anchor::Top),
    ("topright", Anchor::TopRight),
    ("left", Anchor::Left),
    ("center", Anchor::Center),
    ("right", Anchor::Right),
    ("bottomleft", Anchor::BottomLeft),
    ("bottom", Anchor::Bottom),
    ("bottomright", Anchor::BottomRight),
];

/// Anker-Name nachschlagen: Groß-/Kleinschreibung gleichgültig, Unter- und
/// Bindestriche werden ignoriert (`Bottom_Right` und `bottomright` gelten).
fn anker_aus_name(roh: &str) -> Option<Anchor> {
    let norm: String = roh
        .chars()
        .filter(|c| *c != '_' && *c != '-')
        .flat_map(char::to_lowercase)
        .collect();
    ANKER
        .iter()
        .find(|(name, _)| *name == norm)
        .map(|(_, a)| *a)
}

/// Eine Zweierliste `[w, h]` lesen.
fn paar(args: &Value, name: &str) -> Result<[f32; 2], String> {
    let arr = args
        .get(name)
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 2)
        .ok_or_else(|| format!("Parameter '{name}' (Liste [wert, wert]) fehlt"))?;
    let w = arr[0]
        .as_f64()
        .ok_or_else(|| format!("'{name}'[0] ist keine Zahl"))? as f32;
    let h = arr[1]
        .as_f64()
        .ok_or_else(|| format!("'{name}'[1] ist keine Zahl"))? as f32;
    Ok([w, h])
}

/// Eine einzelne Zahl mit Vorgabe lesen (Nicht-Zahl fällt auf die Vorgabe).
fn zahl(args: &Value, name: &str, vorgabe: f64) -> f64 {
    args.get(name).and_then(|v| v.as_f64()).unwrap_or(vorgabe)
}

/// Kaufmännisch auf vier Nachkommastellen runden (kein Gleitkomma-Rauschen).
fn rund(v: f32) -> f64 {
    let r = (v as f64 * 1e4).round() / 1e4;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

// ── Werke ─────────────────────────────────────────────────────────────

/// `hud.anker` — das Ziel-Rechteck eines HUD-Stücks berechnen.
fn anker_werk(args: &Value) -> Result<Value, String> {
    let roh = args
        .get("anker")
        .and_then(|v| v.as_str())
        .ok_or("Parameter 'anker' (Anker-Name) fehlt")?;
    let anker = anker_aus_name(roh)
        .ok_or_else(|| format!("unbekannter Anker {roh:?} (siehe 'hud.anker_liste')"))?;
    let groesse = paar(args, "groesse")?;
    let bildschirm = paar(args, "bildschirm")?;
    let rand = zahl(args, "rand", 0.0) as f32;
    let r = anchor_rect(anker, groesse, bildschirm, rand);
    Ok(json!({
        "anker": roh,
        "groesse": [groesse[0], groesse[1]],
        "bildschirm": [bildschirm[0], bildschirm[1]],
        "rand": rand,
        "x": rund(r.x),
        "y": rund(r.y),
        "breite": rund(r.w),
        "hoehe": rund(r.h),
    }))
}

/// `hud.anker_liste` — die Anker-Namen, die `hud.anker` versteht.
fn anker_liste_werk(_args: &Value) -> Result<Value, String> {
    let namen: Vec<&str> = ANKER.iter().map(|(n, _)| *n).collect();
    Ok(json!({
        "anzahl": namen.len(),
        "anker": namen,
    }))
}

// ── Registry ──────────────────────────────────────────────────────────

/// Die hud-Türen an den Seam hängen (zwei Türen, Präfix `hud.`).
pub fn register_hud_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "hud.anker",
            "Der Bildschirm-Anker des HUD (M21-7, re-hud): legt ein Rechteck der 'groesse' [breite, hoehe] auf einem 'bildschirm' [breite, hoehe] am 'anker' fest, mit 'rand' Abstand vom Rand (Vorgabe 0); Anker: topleft/top/topright/left/center/right/bottomleft/bottom/bottomright (Gross-/Kleinschreibung wie Unterstriche gleichgueltig); meldet 'x', 'y', 'breite', 'hoehe' des Rechtecks; reine Layout-Mathematik, es wird nichts gezeichnet -- auflaesungsunabhaengig, dasselbe Rechnen wie im Spiel",
            json!({ "typ": "object", "felder": {
                "anker": { "typ": "string" },
                "groesse": { "typ": "array" },
                "bildschirm": { "typ": "array" },
                "rand": { "typ": "number" }
            } }),
        ),
        |args| anker_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "hud.anker_liste",
            "Die Anker-Namen des HUD (M21-7, re-hud): nennt die neun Anker, die 'hud.anker' versteht (topleft bis bottomright), als 'anker'-Liste mit 'anzahl'; reine Auskunft, kein Wert noetig",
            json!({ "typ": "object", "felder": {} }),
        ),
        |args| anker_liste_werk(&args),
    );
}

/// Der Deskriptor der HUD-Stufe: alle Türen unter `hud.`.
pub fn hud_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-hud".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "hud.".into(),
        summary: "Türen der HUD-Layout-Mathematik (M21-7, re-hud): Bildschirm-Anker \
                  berechnen, mit denen ein Spiel sein HUD auflösungsunabhängig \
                  verankert — dieselbe reine Funktion, die der Kasten beim Zeichnen \
                  benutzt, jetzt ohne Fenster lesbar; nur die Anker-Rechnung ist eine \
                  Lese-Oberfläche, das Malen (Balken, Listen, Frames) bleibt draußen"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `hud.*`-Türen. Reine Lesezugriffe
/// ohne eigenen Zustand — die Maße leben in der Anfrage.
pub struct HudPlugin {
    desc: PluginDescriptor,
}

impl HudPlugin {
    pub fn new() -> Self {
        Self {
            desc: hud_descriptor(),
        }
    }
}

impl Default for HudPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for HudPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_hud_tools(&mut seam);
        Ok(())
    }
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anker_setzen_die_ecken() {
        // Die drei probten Anker aus re-huds eigener Test-Tabelle:
        let ecke = anker_werk(&json!({
            "anker": "topleft", "groesse": [50.0, 20.0], "bildschirm": [800.0, 600.0], "rand": 8.0
        }))
        .unwrap();
        assert_eq!(ecke["x"], json!(8.0));
        assert_eq!(ecke["y"], json!(8.0));
        assert_eq!(ecke["breite"], json!(50.0));
        assert_eq!(ecke["hoehe"], json!(20.0));

        let mittig = anker_werk(&json!({
            "anker": "center", "groesse": [50.0, 20.0], "bildschirm": [800.0, 600.0], "rand": 8.0
        }))
        .unwrap();
        assert_eq!(mittig["x"], json!(375.0));
        assert_eq!(mittig["y"], json!(290.0));

        // Gegenuecke: unten rechts klebt am Rand minus Groesse und Rand.
        let unten = anker_werk(&json!({
            "anker": "bottomright", "groesse": [50.0, 20.0], "bildschirm": [800.0, 600.0], "rand": 8.0
        }))
        .unwrap();
        assert_eq!(unten["x"], json!(742.0));
        assert_eq!(unten["y"], json!(572.0));
    }

    #[test]
    fn anker_name_sind_nachgiebig() {
        // Unterstriche, Bindestriche und Großbuchstaben führen zum selben Anker.
        let gross = anker_werk(&json!({
            "anker": "Bottom_Right", "groesse": [10.0, 10.0], "bildschirm": [100.0, 100.0], "rand": 0.0
        }))
        .unwrap();
        let klein = anker_werk(&json!({
            "anker": "bottomright", "groesse": [10.0, 10.0], "bildschirm": [100.0, 100.0], "rand": 0.0
        }))
        .unwrap();
        assert_eq!(gross["x"], klein["x"]);
        assert_eq!(gross["y"], klein["y"]);
    }

    #[test]
    fn rand_hat_vorgabe_und_klemmt_nicht() {
        // Ohne 'rand' gilt 0; das mittige Maß bleibt exakt in der Mitte.
        let ohne = anker_werk(&json!({
            "anker": "top", "groesse": [50.0, 20.0], "bildschirm": [800.0, 600.0]
        }))
        .unwrap();
        assert_eq!(ohne["rand"], json!(0.0));
        assert_eq!(ohne["x"], json!(375.0));
        assert_eq!(ohne["y"], json!(0.0));
    }

    #[test]
    fn liste_nennt_neun_anker() {
        let got = anker_liste_werk(&json!({})).unwrap();
        assert_eq!(got["anzahl"], json!(9));
        let namen = got["anker"].as_array().unwrap();
        assert_eq!(namen.len(), 9);
        assert_eq!(namen[0], json!("topleft"));
        assert_eq!(namen[8], json!("bottomright"));
        // Jeder gelistete Name ist eine gueltige Eingabe fuer 'hud.anker'.
        for n in namen {
            let name = n.as_str().unwrap();
            let ok = anker_werk(&json!({
                "anker": name, "groesse": [10.0, 10.0], "bildschirm": [100.0, 100.0]
            }));
            assert!(ok.is_ok(), "Anker {name} muss durchgehen");
        }
    }

    #[test]
    fn boese_argumente_paniken_nicht() {
        // Fehlender/boeser Anker, fehlende Maße, Nicht-Zahl, falsche Laenge —
        // ueberall saubere Absage, nie eine Panik (die Fuzz-Tuer prueft das).
        assert!(anker_werk(&json!({})).is_err()); // 'anker' fehlt
        assert!(anker_werk(&json!({ "anker": "nirgends" })).is_err()); // unbekannt
        assert!(anker_werk(&json!({ "anker": "center" })).is_err()); // 'groesse' fehlt
        assert!(anker_werk(&json!({
            "anker": "center", "groesse": [1.0], "bildschirm": [1.0, 1.0]
        }))
        .is_err()); // groesse falsche Laenge
        assert!(anker_werk(&json!({
            "anker": "center", "groesse": ["a", "b"], "bildschirm": [1.0, 1.0]
        }))
        .is_err()); // keine Zahlen
                    // Unendliche Maße: re-hud heilt sie zu 0 — kein Fehler, keine Panik.
        let gift = anker_werk(&json!({
            "anker": "top", "groesse": [1e9, 1e9], "bildschirm": [0.0, 0.0]
        }))
        .unwrap();
        assert!(gift["breite"].as_f64().unwrap().is_finite());
    }
}
