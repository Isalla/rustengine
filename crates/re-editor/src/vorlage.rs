//! M16 Box 1 — Vorlagen-Ziele: welche Türfamilie ein Ziel trägt.
//!
//! Ein Projekt erklärt beim Anlegen sein Ziel (`re_core::project::Ziel`) und
//! seine Füllung (`Welt`). Diese Tafel ordnet jedem Ziel die Türen zu, die es
//! **nicht** trägt — als Versprechen, das der Registry-Audit sichtbar macht
//! und das `EditorContext::call` ehrlich einlöst (Absage mit Grund, bevor
//! die Tür läuft). Die Tafel ist Daten, kein Schrank: Türen verschwinden
//! nie (Paritäts-Doktrin), sie antworten ablehnend statt unsichtbar.
//!
//! Sperren heißt: **der Bau oder das Gerät kennt diesen Weg nicht** — nicht
//! „die Hardware wäre schwach". Zubehör-Geräte (Headset-Klinke am
//! Controller) bleiben offen und zählen ehrlich auf, was angeschlossen ist;
//! Qualität ist Laufzeit-Tier-Land, nicht Profil (M13 bleibt verworfen).
//!
//! Grundlagen der Zuordnung, nicht erfunden:
//! * `docs/web.md` — der Browser-Bau kennt keinen Loader (libloading), kein
//!   cpal-Gerät, kein Mikro; `re-editor` selbst fehlt dort noch ganz.
//! * `docs/console-porting.md` — Konsolen fahren die statische Stufe:
//!   „the product contains no loader".
//! * Steam Deck ist x86_64-Linux mit Vulkan: volle Auslage wie Desktop.
//! * Mikrofone: Xbox/PlayStation-Controller und Switch tragen die
//!   3,5-mm-Klinke (gängiger Headset-Weg, je nach Spiel) — nirgends
//!   ziel-gesperrt; nur der Browser-Bau sperrt die Gerätekette.

use re_agent::capability::CapabilityRegistry;
use re_core::project::{Project, Ziel};
use serde_json::{json, Value};

/// Türfamilien, die das Ziel **nicht** trägt, mit Grund. Eintrag ohne Punkt
/// = exakter Türname, mit Punkt = Präfix (ganze Familie). Leere Liste =
/// volle Auslage.
pub fn nicht_tragbar(z: Ziel) -> &'static [(&'static str, &'static str)] {
    match z {
        Ziel::Desktop | Ziel::Steamdeck => &[],
        Ziel::Web => &[
            (
                "plugin.load",
                "der Browser-Bau hat keinen nativen Lader (libloading gibt es nicht)",
            ),
            (
                "plugin.list",
                "ohne nativen Lader gibt es keine Stufe-2-Auslage",
            ),
            ("plugin.wasm.", "kein verschachtelter wasm-Gast im Browser"),
            (
                "audio.geraet.",
                "die Gerätekette (cpal) ist im Browser-Bau nicht enthalten",
            ),
            (
                "mikro.",
                "Mikrofon braucht die Gerätekette — im Browser-Bau nicht enthalten",
            ),
        ],
        Ziel::Switch1
        | Ziel::Switch2
        | Ziel::Ps4
        | Ziel::Ps5
        | Ziel::XboxOne
        | Ziel::XboxSeries => &[
            (
                "plugin.load",
                "Konsolen fahren die statische Stufe — das Produkt enthält keinen Lader",
            ),
            (
                "plugin.list",
                "ohne Lader ist die Stufe-2-Auslage immer leer",
            ),
            (
                "plugin.wasm.",
                "der wasm-Gastläder gehört nicht zum Konsolen-Produkt",
            ),
        ],
    }
}

/// Fällt ein Türname unter die Sperrtafel des Ziels?
pub fn tuer_gesperrt(z: Ziel, name: &str) -> bool {
    gesperrt_grund(z, name).is_some()
}

/// Der Grund der Sperrtafel, wenn das Ziel diese Tür nicht trägt.
pub fn gesperrt_grund(z: Ziel, name: &str) -> Option<&'static str> {
    nicht_tragbar(z)
        .iter()
        .find(|(p, _)| name == *p || (p.ends_with('.') && name.starts_with(p)))
        .map(|(_, grund)| *grund)
}

/// Die Vorlagen-Absage (M16 1b): ehrliche Ablehnung, bevor die Tür läuft,
/// wenn das **offene Projekt** auf ein Ziel zielt, das diese Tür nicht
/// trägt. Sie hängt als Gastgeber-Filter an der
/// [`CapabilityRegistry`](re_agent::capability::CapabilityRegistry)
/// (`set_veto` im Aufbau von `EditorContext`) und gilt dort für jeden
/// Weg — Fenster, Agentin, wasm-Gast. Ohne geladenes Projekt gilt die
/// volle Auslage des Wirts — der Editor läuft, wo er läuft; die Vorlage
/// regelt das Spiel, nicht den Host.
pub fn absage(projekt: Option<&Project>, name: &str) -> Option<String> {
    let p = projekt?;
    gesperrt_grund(p.ziel, name).map(|grund| {
        format!(
            "Ziel '{}' trägt '{name}' nicht: {grund} — Vorlage umstellen: project.vorlage.set",
            p.ziel.schluessel()
        )
    })
}

/// Ein Profil-Eintrag: Ziel, Versprechen, Hinweise, offene und gesperrte
/// Türen (jede mit Grund).
fn ziel_bericht(caps: &CapabilityRegistry, z: Ziel) -> Value {
    let namen: Vec<String> = caps.specs().into_iter().map(|s| s.name).collect();
    let gesperrt: Vec<Value> = namen
        .iter()
        .filter(|n| tuer_gesperrt(z, n))
        .map(|n| json!({ "tuer": n, "grund": gesperrt_grund(z, n) }))
        .collect();
    json!({
        "ziel": z.schluessel(),
        "label": z.label(),
        "status": z.status(),
        "hinweise": z.hinweise(),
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
        // Web: kein Loader, kein cpal-Gerät, kein Mikro — gemischter Kern
        // und die übrigen Türen bleiben.
        assert!(tuer_gesperrt(Ziel::Web, "plugin.load"));
        assert!(tuer_gesperrt(Ziel::Web, "plugin.wasm.call"));
        assert!(tuer_gesperrt(Ziel::Web, "audio.geraet.an"));
        assert!(tuer_gesperrt(Ziel::Web, "mikro.start"));
        assert!(!tuer_gesperrt(Ziel::Web, "audio.play"));
        assert!(!tuer_gesperrt(Ziel::Web, "terrain.new"));
        // Konsolen: nur die Lader fehlen (statische Stufe). Mikrofone sind
        // NIE ziel-gesperrt — Controller-Klinke ist der gängige Zubehörweg.
        for z in [
            Ziel::Switch1,
            Ziel::Switch2,
            Ziel::Ps4,
            Ziel::Ps5,
            Ziel::XboxOne,
            Ziel::XboxSeries,
        ] {
            assert!(tuer_gesperrt(z, "plugin.load"), "{z:?}");
            assert!(tuer_gesperrt(z, "plugin.wasm.status"), "{z:?}");
            assert!(!tuer_gesperrt(z, "audio.geraet.an"), "{z:?}");
            assert!(!tuer_gesperrt(z, "mikro.start"), "{z:?}");
        }
        // Exakt-vs.-Präfix: "plugin.list" sperrt nicht "plugin.liste".
        assert!(!tuer_gesperrt(Ziel::Web, "plugin.liste"));
        // Jeder Sperr-Eintrag trägt seinen Grund.
        assert!(gesperrt_grund(Ziel::Ps4, "plugin.load")
            .unwrap()
            .contains("Lader"));
        assert!(gesperrt_grund(Ziel::Web, "mikro.start")
            .unwrap()
            .contains("Gerätekette"));
        assert!(gesperrt_grund(Ziel::Desktop, "plugin.load").is_none());
        // Hinweise: Zubehoer-Wahrheit, kein Sperren.
        assert!(Ziel::XboxSeries
            .hinweise()
            .iter()
            .any(|h| h.contains("Klinke")));
        assert!(Ziel::Ps5.hinweise().iter().any(|h| h.contains("DualSense")));
        assert!(Ziel::Web.hinweise().iter().any(|h| h.contains("256 MB")));
        assert!(Ziel::Desktop.hinweise().is_empty());
    }

    #[test]
    fn absage_gilt_erst_mit_projekt_und_fuer_fremde_tueren() {
        use crate::context::EditorContext;
        use serde_json::json;
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        // Ohne Projekt: keine Vorlagen-Absage — die Tür antwortet wie bisher.
        // Der Filter haelt hinter der Existenz: erst prueft die Tafel, ob es
        // die Tür gibt, dann, ob das Ziel sie traegt.
        assert!(
            ctx.call("plugin.wasm.status", json!({})).is_ok(),
            "ohne Projekt gilt die volle Auslage des Baus"
        );
        // Ziel ps4 → Ziel-Absage mit Grund und Zielname (die
        // wasm-Sandkisten-Türen stehen in jedem Bau, auch ohne `dynamic`).
        ctx.call("project.new", json!({ "name": "Konsole", "ziel": "ps4" }))
            .unwrap();
        let e = ctx.call("plugin.wasm.status", json!({})).unwrap_err();
        assert!(e.contains("ps4") && e.contains("Konsolen"), "{e}");
        // Eine Tür, die der aktuelle Bau gar nicht kennt, bleibt
        // unbekannt; im dynamic-Bau existiert sie und wird ziel-abgelehnt.
        // Beides ist ehrlich — laufen tut sie in keinem Bau.
        let e = ctx
            .call("plugin.load", json!({ "pfad": "x.so" }))
            .unwrap_err();
        assert!(
            e.contains("unbekanntes Werkzeug") || (e.contains("ps4") && e.contains("Lader")),
            "{e}"
        );
        // Mikro bleibt offen — Zubehoer-Weg, Tür meldet was da ist.
        let mit_ps4 = ctx.call("mikro.status", json!({}));
        ctx.call("project.vorlage.set", json!({ "ziel": "desktop" }))
            .unwrap();
        let ohne_ziel = ctx.call("mikro.status", json!({}));
        assert_eq!(mit_ps4.is_ok(), ohne_ziel.is_ok());
        // project.vorlage.set sperrt sich nie selbst: auf web umstellen geht
        // auch, während ein web-Projekt offen ist.
        ctx.call("project.vorlage.set", json!({ "ziel": "web" }))
            .unwrap();
        assert!(ctx
            .call("audio.geraet.an", json!({}))
            .unwrap_err()
            .contains("Browser"));
        ctx.call("project.vorlage.set", json!({ "ziel": "steamdeck" }))
            .unwrap();
        assert!(
            !ctx.call("audio.geraet.an", json!({}))
                .unwrap_err()
                .contains("Ziel '"),
            "steamdeck trägt die Gerätekette wie desktop"
        );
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
        // Projekt auf web → das Blatt erscheint im Audit, offen < gesamt,
        // jede Sperre nennt Tür und Grund.
        ctx.call("project.new", json!({ "name": "Browser", "ziel": "web" }))
            .unwrap();
        let v = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(v["profile"]["aktuell"]["ziel"], json!("web"));
        assert!(v["profile"]["aktuell"]["welt"] == json!("leer"));
        let web = ziele.iter().find(|z| z["ziel"] == json!("web")).unwrap();
        let total = web["werkzeuge"].as_u64().unwrap();
        let offen = web["offen"].as_u64().unwrap();
        assert!(offen < total, "web muss Türen sperren: {offen}/{total}");
        let erste = &web["gesperrt"][0];
        assert!(erste["tuer"].as_str().unwrap().contains('.'));
        assert!(erste["grund"].as_str().unwrap().len() > 10);
        assert!(web["hinweise"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h.as_str().unwrap().contains("Bind-Gruppen")));
        let xbox = ziele
            .iter()
            .find(|z| z["ziel"] == json!("xbox-series"))
            .unwrap();
        assert!(xbox["gesperrt"]
            .as_array()
            .unwrap()
            .iter()
            .all(|g| g["tuer"].as_str().unwrap().starts_with("plugin.")));
    }
}
