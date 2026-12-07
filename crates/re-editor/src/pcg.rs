//! M12-1: Beschreibung zuerst — das Dokument ist der Gesetzgeber,
//! der Keim wird abgeleitet, nie umgekehrt (Regel des Product Owners:
//! keine Seed-Lotterie).
//!
//! Die Grundbausteine, auf denen die ganze prozedurale Kette steht:
//!
//! * **Welten-ID** — ein Inhaltsadresse: FNV-1a über den kanonischen
//!   Text des Parameters-Dokuments (Schlüssel rekursiv sortiert,
//!   Einfügereihenfolge ist Rauschen).
//! * **Schicht-Namespaces** — jeder Schichtstrom wird aus dem Text
//!   *ihrer eigenen* Schicht gewürfelt. Wer eine Sektion editiert,
//!   würfelt nur diesen Strom neu; die übrigen Schichten bleiben
//!   zeichengleich.
//! * **Variationen** — „noch zehn davon“: ein Zähler hängt als
//!   Endung an den Dokument- bzw. Schichttext. Zähler 0 ist die
//!   Grundwelt.
//! * **Strom** — SplitMix64 auf dem abgeleiteten Keim; identisch auf
//!   jeder Plattform (derselbe geordnete Geist wie der
//!   Terrain-Rauschkern, hier ohne Gitter).
//!
//! Alles ist rein — ein Dokument hinein, Bytes heraus. Die Türen
//! `pcg.describe`, `pcg.strom` und `pcg.variation` reichen den
//! Kernel eins zu eins durch (Paritäts-Doktrin: Maus und Agentin
//! klicken dieselbe Tür).

use serde_json::{json, Value};

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};

/// Der Deskriptor der PCG-Stufe: alle Türen unter `pcg.`.
pub fn pcg_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-pcg".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "pcg.".into(),
        summary: "Prozedurale Welten: Parameters-Dokument, abgeleitete \
                  Welten-ID, Schicht-Namespaces, Variationen"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `pcg.*`-Werkzeuge ueber die
/// Naht. Der Kernel ist rein — eine Zelle braucht es dafuer nicht.
pub struct PcgPlugin {
    desc: PluginDescriptor,
}

impl PcgPlugin {
    pub fn new() -> Self {
        Self {
            desc: pcg_descriptor(),
        }
    }
}

impl Default for PcgPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for PcgPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_pcg_tools(&mut seam);
        Ok(())
    }
}

/// Größenkappe des Dokument-Textes (64 KB) — schützt Hash und Report.
const MAX_DOK: usize = 64 * 1024;
/// Kappe der Stromlänge je Abhebung.
const MAX_ABHEB: usize = 1024;

/// FNV-1a (64 Bit) — plattformneutral, keine Fremdkiste.
fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn hex16(wert: u64) -> String {
    format!("{wert:016x}")
}

/// Kanonischer Text: Schlüssel rekursiv sortiert, kompakt. Gleiche
/// Bedeutung, gleiche Bytes — egal, in welcher Reihenfolge jemand
/// das Dokument tippte.
pub fn kanonisch(wert: &Value) -> String {
    fn sortiert(wert: &Value) -> Value {
        match wert {
            Value::Object(karten) => {
                let mut auf = serde_json::Map::new();
                for (schluessel, kind) in karten {
                    auf.insert(schluessel.clone(), sortiert(kind));
                }
                Value::Object(auf)
            }
            Value::Array(liste) => Value::Array(liste.iter().map(sortiert).collect()),
            other => other.clone(),
        }
    }
    sortiert(wert).to_string()
}

/// Prüft die Form und nennt die Schichten (die Schlüssel des
/// Wurzelobjekts). Kappe vor dem ersten Hash.
pub fn schichten(dok: &Value) -> Result<Vec<String>, String> {
    let karten = dok
        .as_object()
        .ok_or("Parameter-Dokument muss ein Objekt sein — Schichten sind seine Schluessel")?;
    if karten.is_empty() {
        return Err("Das Dokument traegt keine Schicht".to_string());
    }
    let text = dok.to_string();
    if text.len() > MAX_DOK {
        return Err(format!(
            "Dokument {} Byte uebersteigen die Kappe von {} KB",
            text.len(),
            MAX_DOK / 1024
        ));
    }
    Ok(karten.keys().cloned().collect())
}

/// Die Welten-ID: Inhaltsadresse des ganzen Dokuments. Der
/// Variationszähler hängt als Endung an (0 = Grundwelt).
pub fn welt_id(dok: &Value, zaehler: u64) -> Result<String, String> {
    schichten(dok)?;
    let basis = kanonisch(dok);
    Ok(if zaehler == 0 {
        hex16(fnv1a(&basis))
    } else {
        hex16(fnv1a(&format!("{basis}#{zaehler}")))
    })
}

/// Der Keim einer Schicht: nur ihr eigener Text (plus
/// Variationsendung) würfelt ihren Strom. Andere Schichten bleiben
/// unangetastet, wenn sich diese hier ändert.
pub fn schicht_keim(dok: &Value, schicht: &str, zaehler: u64) -> Result<u64, String> {
    let wert = dok
        .as_object()
        .and_then(|karten| karten.get(schicht))
        .ok_or_else(|| format!("Schicht '{schicht}' fehlt im Dokument"))?;
    schichten(dok)?;
    let text = format!("{schicht}:{}", kanonisch(wert));
    Ok(if zaehler == 0 {
        fnv1a(&text)
    } else {
        fnv1a(&format!("{text}#{zaehler}"))
    })
}

/// SplitMix64 — der abgeleitete Strom. Gleicher Keim, gleiche Folge,
/// auf jeder Plattform.
pub fn strom(keim: u64, anzahl: usize) -> Vec<u64> {
    let mut x = keim;
    let mut zahlen = Vec::with_capacity(anzahl);
    for _ in 0..anzahl {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        zahlen.push(z ^ (z >> 31));
    }
    zahlen
}

/// Hängt die PCG-Werkzeuge an die Naht — reine Adressaten des
/// Dokuments, keine eigene Zelle nötig.
pub fn register_pcg_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "pcg.describe",
            "Das Parameters-Dokument melden: Welten-ID (Inhaltsadresse), Schichten und je ihr Schicht-Keim — Formprüfung inklusive",
            json!({ "typ": "object", "felder": { "dokument": {} } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let liste = schichten(dok)?;
            let grund = welt_id(dok, 0)?;
            let keime: serde_json::Map<String, Value> = liste
                .iter()
                .map(|s| {
                    (
                        s.clone(),
                        json!(hex16(schicht_keim(dok, s, 0).unwrap_or_default())),
                    )
                })
                .collect();
            Ok(json!({ "welt_id": grund, "schichten": liste, "schicht_keime": keime }))
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.strom",
            "Den abgeleiteten Zufallsstrom einer Schicht abheben: 'dokument', 'schicht', optional 'zaehler' (Variation, 0 = Grundwelt) und 'anzahl' (bis 1024) — gleicher Keim, gleiche Folge, auf jeder Maschine",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "schicht": { "typ": "string" },
                "zaehler": { "typ": "number" },
                "anzahl": { "typ": "number" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let schicht = args
                .get("schicht")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'schicht' fehlt")?;
            let zaehler = args
                .get("zaehler")
                .map(|v| {
                    v.as_f64()
                        .filter(|z| z.is_finite() && *z >= 0.0)
                        .map(|z| z as u64)
                        .ok_or("'zaehler' muss eine Zahl >= 0 sein")
                })
                .transpose()?
                .unwrap_or(0);
            let anzahl = args
                .get("anzahl")
                .map(|v| {
                    v.as_f64()
                        .filter(|z| z.is_finite() && *z >= 1.0 && *z <= MAX_ABHEB as f64)
                        .map(|z| z as usize)
                        .ok_or(format!("'anzahl' muss eine Zahl von 1 bis {MAX_ABHEB} sein"))
                })
                .transpose()?
                .unwrap_or(8);
            let keim = schicht_keim(dok, schicht, zaehler)?;
            Ok(json!({
                "schicht": schicht,
                "zaehler": zaehler,
                "keim": hex16(keim),
                "zahlen": strom(keim, anzahl).iter().map(|z| json!(hex16(*z))).collect::<Vec<_>>(),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.variation",
            "„Noch zehn davon“: die Welten-IDs der Variationen eines Dokuments — Zaehler 0 ist die Grundwelt, jede Endung wuerfelt alle Stroeme neu",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "anzahl": { "typ": "number" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let anzahl = args
                .get("anzahl")
                .map(|v| {
                    v.as_f64()
                        .filter(|z| z.is_finite() && *z >= 1.0 && *z <= 20.0)
                        .map(|z| z as u64)
                        .ok_or("'anzahl' muss eine Zahl von 1 bis 20 sein")
                })
                .transpose()?
                .unwrap_or(10);
            let grund = welt_id(dok, 0)?;
            let variationen: Vec<Value> = (0..anzahl)
                .map(|z| json!({ "zaehler": z, "welt_id": welt_id(dok, z).unwrap_or_default() }))
                .collect();
            Ok(json!({ "grund_id": grund, "variationen": variationen }))
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;
    use std::sync::Arc;

    fn dokument(boden: &str) -> Value {
        json!({
            "gelaende": { "okaven": 4, "hoehe": 12.0 },
            "streusaat": { "dichte": 0.3, "art": boden },
        })
    }

    fn welt(name: &str) -> EditorContext {
        let ordner = std::env::temp_dir().join(format!("re-pcg-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }

    #[test]
    fn kanonischer_text_traegt_keine_einfuere_reihenfolge() {
        let a = json!({ "b": { "y": 2, "x": 1 }, "a": [3, { "k": 1, "j": 2 }] });
        let b = json!({ "a": [3, { "j": 2, "k": 1 }], "b": { "x": 1, "y": 2 } });
        assert_eq!(kanonisch(&a), kanonisch(&b));
        assert_eq!(
            welt_id(&a, 0).unwrap(),
            welt_id(&b, 0).unwrap(),
            "Inhaltsadresse: gleicher Inhalt, gleiche ID"
        );
    }

    #[test]
    fn schicht_aendert_nur_ihren_eigenen_strom() {
        let grund = dokument("eiche");
        let editiert = dokument("buche");
        // Die editierte Schicht würfelt sich neu …
        assert_ne!(
            schicht_keim(&grund, "streusaat", 0).unwrap(),
            schicht_keim(&editiert, "streusaat", 0).unwrap()
        );
        // … die unberührte Schicht bleibt zeichengleich — Namespace-Trick.
        assert_eq!(
            schicht_keim(&grund, "gelaende", 0).unwrap(),
            schicht_keim(&editiert, "gelaende", 0).unwrap()
        );
        assert_eq!(
            strom(schicht_keim(&grund, "gelaende", 0).unwrap(), 16),
            strom(schicht_keim(&editiert, "gelaende", 0).unwrap(), 16)
        );
        // Und die Inhaltsadresse des Ganzen folgt jeder Änderung.
        assert_ne!(welt_id(&grund, 0).unwrap(), welt_id(&editiert, 0).unwrap());
    }

    #[test]
    fn variation_sind_gezaehlte_welten_und_frische_stroeme() {
        let dok = dokument("eiche");
        let grund = welt_id(&dok, 0).unwrap();
        let erste = welt_id(&dok, 1).unwrap();
        assert_ne!(grund, erste);
        assert_eq!(grund, welt_id(&dok, 0).unwrap(), "Zähler 0 ist stabil");
        assert_ne!(
            schicht_keim(&dok, "gelaende", 0).unwrap(),
            schicht_keim(&dok, "gelaende", 1).unwrap(),
            "Variation wuerfelt jeden Schichtstrom neu"
        );
    }

    #[test]
    fn formpruefung_wehrt_unfug_ab() {
        assert!(schichten(&json!([1, 2])).is_err());
        assert!(schichten(&json!({})).is_err());
        assert!(welt_id(&json!("text"), 0).is_err());
        // Über die Kappe: 100 KB Ballast in einer Schicht.
        let dick = json!({ "schwer": { "daten": "x".repeat(100 * 1024) } });
        let fehler = schichten(&dick).unwrap_err();
        assert!(fehler.contains("Kappe"), "{fehler}");
    }

    #[test]
    fn tueren_reichen_den_kernel_durch() {
        let ctx = welt("tueren");
        let dok = dokument("eiche");
        let bericht = ctx
            .call("pcg.describe", json!({ "dokument": dok }))
            .unwrap();
        assert_eq!(bericht["welt_id"], json!(welt_id(&dok, 0).unwrap()));
        assert_eq!(bericht["schichten"], json!(["gelaende", "streusaat"]));
        assert_eq!(
            bericht["schicht_keime"]["gelaende"],
            json!(hex16(schicht_keim(&dok, "gelaende", 0).unwrap()))
        );
        let abflug = ctx
            .call(
                "pcg.strom",
                json!({ "dokument": dok, "schicht": "gelaende", "anzahl": 4 }),
            )
            .unwrap();
        assert_eq!(
            abflug["zahlen"],
            json!(strom(schicht_keim(&dok, "gelaende", 0).unwrap(), 4)
                .iter()
                .map(|z| hex16(*z))
                .collect::<Vec<_>>())
        );
        let var = ctx
            .call("pcg.variation", json!({ "dokument": dok, "anzahl": 3 }))
            .unwrap();
        assert_eq!(var["grund_id"], json!(welt_id(&dok, 0).unwrap()));
        assert_eq!(var["variationen"].as_array().unwrap().len(), 3);
        // Unbekannte Schicht: ehrliche Absage.
        assert!(ctx
            .call("pcg.strom", json!({ "dokument": dok, "schicht": "nix" }))
            .is_err());
        // Ohne Dokument: Absage, bevor irgendein Hashing beginnt.
        assert!(ctx.call("pcg.describe", json!({})).is_err());
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }
}
