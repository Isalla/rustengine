//! M16 Box 1 — Vorlagen-Ziele: welche Türfamilie ein Ziel trägt.
//!
//! Ein Projekt erklärt beim Anlegen sein Ziel (`re_core::project::Ziel`) und
//! seine Füllung (`Welt`). Diese Tafel ordnet jedem Ziel die Türen zu, die es
//! **nicht** trägt — als Versprechen, das der Registry-Audit sichtbar macht.
//! Die Tafel ist Daten, kein Schrank: Türen verschwinden nie (Paritäts-
//! Doktrin), sie antworten nach Schritt 1b ablehnend mit Grund und Ziel.
//!
//! Grundlagen der Zuordnung, nicht erfunden:
//! * `docs/web.md` — der Browser-Bau kennt keinen Loader (libloading), kein
//!   cpal-Gerät, kein Mikro; `re-editor` selbst fehlt dort noch ganz.
//! * `docs/console-porting.md` — Konsolen fahren die statische Stufe:
//!   „the product contains no loader".
//! * Steam Deck ist x86_64-Linux mit Vulkan: volle Auslage wie Desktop;
//!   sein Budget gilt der Qualität, nicht den Türen (M13 bleibt verworfen).

use re_agent::capability::CapabilityRegistry;
use re_core::project::{Project, Ziel};
use serde_json::{json, Value};

/// Türfamilien, die das Ziel **nicht** trägt. Eintrag ohne Punkt = exakter
/// Türname, mit Punkt = Präfix (ganze Familie). Leere Liste = volle Auslage.
pub fn nicht_tragbar(z: Ziel) -> &'static [&'static str] {
    match z {
        Ziel::Desktop | Ziel::Steamdeck => &[],
        Ziel::Web => &[
            "plugin.load",
            "plugin.list",
            "plugin.wasm.",
            "audio.geraet.",
            "mikro.",
        ],
        Ziel::Switch1
        | Ziel::Switch2
        | Ziel::Ps4
        | Ziel::Ps5
        | Ziel::XboxOne
        | Ziel::XboxSeries => &["plugin.load", "plugin.list", "plugin.wasm."],
    }
}

/// Fällt ein Türname unter die Sperrtafel des Ziels?
pub fn tuer_gesperrt(z: Ziel, name: &str) -> bool {
    nicht_tragbar(z)
        .iter()
        .any(|p| name == *p || (p.ends_with('.') && name.starts_with(p)))
}

/// Ein Profil-Eintrag: Ziel, Versprechen, offene und gesperrte Türen.
fn ziel_bericht(caps: &CapabilityRegistry, z: Ziel) -> Value {
    let namen: Vec<String> = caps.specs().into_iter().map(|s| s.name).collect();
    let gesperrt: Vec<&String> = namen.iter().filter(|n| tuer_gesperrt(z, n)).collect();
    json!({
        "ziel": z.schluessel(),
        "label": z.label(),
        "status": z.status(),
        "werkzeuge": namen.len(),
        "offen": namen.len() - gesperrt.len(),
        "gesperrt": gesperrt,
    })
}

/// Der Profil-Teil für `editor.registry.audit`: die Ziel-Tafel immer, das
/// aktuelle Projektblatt zusätzlich, sobald eines geladen ist.
pub fn profil_bericht(caps: &CapabilityRegistry, projekt: Option<&Project>) -> Value {
    json!({
        "ziele": Ziel::ALLE.iter().map(|z| ziel_bericht(caps, *z)).collect::<Vec<Value>>(),
        "aktuell": projekt.map(|p| {
            json!({
                "name": p.name,
                "ziel": p.ziel.schluessel(),
                "ziel_status": p.ziel.status(),
                "welt": p.welt.schluessel(),
            })
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tafel_gemaess_den_quelldokumenten() {
        // Desktop und Steam Deck tragen die volle Auslage.
        assert!(nicht_tragbar(Ziel::Desktop).is_empty());
        assert!(nicht_tragbar(Ziel::Steamdeck).is_empty());
        // Web: kein Loader, kein cpal-Gerät, kein Mikro — gemischter Kern und
        // die übrigen Türen bleiben.
        assert!(tuer_gesperrt(Ziel::Web, "plugin.load"));
        assert!(tuer_gesperrt(Ziel::Web, "plugin.wasm.call"));
        assert!(tuer_gesperrt(Ziel::Web, "audio.geraet.an"));
        assert!(tuer_gesperrt(Ziel::Web, "mikro.start"));
        assert!(!tuer_gesperrt(Ziel::Web, "audio.play"));
        assert!(!tuer_gesperrt(Ziel::Web, "terrain.new"));
        // Konsolen: nur die Lader fehlen (statische Stufe), Ton-Gerät bleibt.
        for z in [Ziel::Switch1, Ziel::Ps5, Ziel::XboxSeries] {
            assert!(tuer_gesperrt(z, "plugin.load"), "{z:?}");
            assert!(tuer_gesperrt(z, "plugin.wasm.load"), "{z:?}");
            assert!(tuer_gesperrt(z, "plugin.wasm.status"), "{z:?}");
            assert!(!tuer_gesperrt(z, "audio.geraet.an"), "{z:?}");
        }
        // Exakt-vs.-Präfix: "plugin.list" sperrt nicht "plugin.liste".
        assert!(!tuer_gesperrt(Ziel::Web, "plugin.liste"));
    }

    #[test]
    fn audit_meldet_die_ziel_tafel_und_das_blatt() {
        use crate::context::EditorContext;
        use serde_json::json;
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let v = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(v["ok"], json!(true), "{}", v);
        let ziele = v["profile"]["ziele"].as_array().unwrap();
        assert_eq!(ziele.len(), Ziel::ALLE.len());
        assert_eq!(ziele[0]["ziel"], json!("desktop"));
        assert!(ziele[0]["gesperrt"].as_array().unwrap().is_empty());
        assert!(v["profile"]["aktuell"].is_null());
        // Projekt auf web → das Blatt erscheint im Audit, offen < gesamt.
        ctx.call("project.new", json!({ "name": "Browser", "ziel": "web" }))
            .unwrap();
        let v = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(v["profile"]["aktuell"]["ziel"], json!("web"));
        let web = ziele.iter().find(|z| z["ziel"] == json!("web")).unwrap();
        let total = web["werkzeuge"].as_u64().unwrap();
        let offen = web["offen"].as_u64().unwrap();
        assert!(offen < total, "web muss Türen sperren: {offen}/{total}");
        assert!(v["profile"]["aktuell"]["welt"] == json!("leer"));
    }
}
