//! Layout-Manifest und Presets (ADR-0001, M4 P1/P2).
//!
//! Ein Preset ist genau drei Schichten: **Manifest** (welche Panels wo
//! docken, welche Controls welche Capability binden), **Theme** (Farben,
//! Metriken, Labels) und das geteilte Widget-Set in `re-render`. Dieses
//! Modul definiert die Datenformate und lädt die eingebauten Presets —
//! das `default` der Engine und das optionale `ue5` (P2); Rust-Quellcode
//! enthält weder Labels noch Layout.

use anyhow::{bail, Context, Result};
use re_render::ui::{DockNode, Theme};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Ein Control-Eintrag (Menüpunkt, Toolbar-Knopf, Shortcut-Ziel):
/// bindet einen Capability-Namen plus Argumente — das Widget ruft
/// niemals Engine-Interna direkt, sondern `EditorContext::call`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Command {
    /// Label-Schlüssel im Theme (Fehlstand zeigt den rohen Namen).
    #[serde(default)]
    pub id: String,
    /// Capability-Name; leer bei Separatoren.
    #[serde(default)]
    pub capability: String,
    /// Argumente für den Call (JSON, Standard `{}`).
    #[serde(default)]
    pub args: Value,
    /// Reiner Trenner im Menü.
    #[serde(default)]
    pub separator: bool,
    /// Unterknöpfe (UE5-Vorbild: „Neu", „Exportieren" als Flyout). Ein
    /// Eintrag mit Unterknöpfen hat selbst keine Capability — der Klick
    /// öffnet das Flyout statt aufzurufen.
    #[serde(default)]
    pub submenu: Vec<Command>,
    /// Status-Bindung (Kiste UE6): das Menü erfragt den Zustand durch
    /// eine Tür und malt Häkchen oder Funk — dieselbe Tür, die auch
    /// die Agentin läse.
    #[serde(default)]
    pub check: Option<CommandCheck>,
}

/// Status-Bindung eines Menüeintrags (Kiste UE6, nach dem UE-Vorbild
/// der Häkchen- und Radio-Spalte). Der Rahmen ruft `capability` mit
/// `{}` auf, folgt `field` als Punkt-Pfad in der Antwort und markiert
/// den Eintrag: bei `equals` bei Gleichstand, bei `enthalten` wenn die
/// Liste genau diesen Namen trägt, sonst bei Wahrheit des Felds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommandCheck {
    /// Die Tür, die den Zustand meldet (read-only; kein Seiteneffekt).
    pub capability: String,
    /// Punkt-Pfad in der Antwort (leer: die Antwort selbst).
    #[serde(default)]
    pub field: String,
    /// Marke bei exaktem Gleichstand mit diesem Wert.
    #[serde(default)]
    pub equals: Option<Value>,
    /// Marke, wenn das Feld (eine Liste) genau diesen Namen enthält.
    #[serde(default)]
    pub enthalten: Option<String>,
    /// Radiomarke (Funk) statt Häkchen — für Gruppen mit genau einem
    /// aktiven Eintrag (rastern, Modi).
    #[serde(default)]
    pub funk: bool,
}

impl Command {
    /// Sammelt die Capability-Namen dieses Eintrags und aller
    /// Unterknöpfe (Tiefensuche, Trenner und leere Kapseln auslassend).
    fn collect_bound<'a>(&'a self, out: &mut Vec<&'a str>) {
        if !self.capability.is_empty() {
            out.push(self.capability.as_str());
        }
        if let Some(c) = &self.check {
            out.push(c.capability.as_str());
        }
        for c in &self.submenu {
            c.collect_bound(out);
        }
    }

    /// Label-Schlüssel dieses Eintrags (für Theme-Deckungsprüfung).
    fn label_keys<'a>(&'a self, out: &mut Vec<&'a str>) {
        if !self.separator && !self.id.is_empty() {
            out.push(self.id.as_str());
        }
        for c in &self.submenu {
            c.label_keys(out);
        }
    }
}

/// Aufklapp-Menü der Menüleiste.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Menu {
    pub id: String,
    #[serde(default)]
    pub items: Vec<Command>,
}

/// Tastatur-Kürzel → Capability. `key` ist der Name von
/// `re_platform::Key` (z. B. `"S"`, `"Escape"`), plus Modifikatoren.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shortcut {
    pub key: String,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
    pub capability: String,
    #[serde(default)]
    pub args: Value,
}

/// Das Layout-Manifest: Dock-Baum + Chrome (Menüleiste, Toolbar,
/// Shortcuts). Reine Daten — `dock_layout()` rechnet den Baum in
/// Panel-Platzierungen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutManifest {
    pub name: String,
    pub dock: DockNode,
    #[serde(default)]
    pub menu_bar: Vec<Menu>,
    #[serde(default)]
    pub toolbar: Vec<Command>,
    #[serde(default)]
    pub shortcuts: Vec<Shortcut>,
}

/// Preset = Manifest + Theme (ADR-0001).
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub manifest: LayoutManifest,
    pub theme: Theme,
}

impl LayoutManifest {
    pub fn from_json(text: &str) -> Result<Self> {
        serde_json::from_str(text).context("layout manifest")
    }

    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self> {
        let path = path.as_ref();
        let text =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        Self::from_json(&text).with_context(|| format!("parse {}", path.display()))
    }

    /// Das eingebaute `default`-Manifest der Engine (M4 P1). Ein
    /// Parse-Fehler hier ist ein Build-Fehler, kein Nutzereingang.
    pub fn embedded() -> Self {
        Self::from_json(include_str!("../presets/default/layout.json"))
            .expect("eingebautes layout-Manifest")
    }

    /// Eingebautes Manifest nach Name (`default`, `ue5`, `vfx`,
    /// `anim`). Unbekannte Namen sind ein Aufrufer-Fehler — kein
    /// Schweigen, kein Panic.
    pub fn embedded_named(name: &str) -> Result<Self> {
        match name {
            "default" => Ok(Self::embedded()),
            "ue5" => Self::from_json(include_str!("../presets/ue5/layout.json"))
                .context("eingebautes ue5-layout-Manifest"),
            "vfx" => Self::from_json(include_str!("../presets/vfx/layout.json"))
                .context("eingebautes vfx-layout-Manifest"),
            "anim" => Self::from_json(include_str!("../presets/anim/layout.json"))
                .context("eingebautes anim-layout-Manifest"),
            other => bail!("kein eingebautes Preset '{other}' (bekannt: default, ue5, vfx, anim)"),
        }
    }

    /// Alle Capability-Namen, die das Manifest bindet (Validierung,
    /// Tests, später: Kommando-Palette) — einschließlich Unterknöpfen.
    pub fn bound_capabilities(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for m in &self.menu_bar {
            for it in &m.items {
                it.collect_bound(&mut out);
            }
        }
        for c in &self.toolbar {
            c.collect_bound(&mut out);
        }
        out.extend(self.shortcuts.iter().map(|s| s.capability.as_str()));
        out.retain(|c| !c.is_empty());
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Alle Label-Schlüssel, die das Chrome braucht: Menütitel und
    /// Einträge bis in die Unterknöpfe (Theme-Deckungsprüfung).
    pub fn chrome_label_keys(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for m in &self.menu_bar {
            out.push(m.id.as_str());
            for it in &m.items {
                it.label_keys(&mut out);
            }
        }
        out
    }

    /// Alle Panel-Ids, die der Dock-Baum referenziert (sortiert,
    /// entdupliziert) — das Audit prüft damit: jedes gelebte Panel hat
    /// eine registrierte Tür (ADR-0007, Entscheidung 4).
    pub fn panel_ids(&self) -> Vec<String> {
        fn walk(node: &re_render::ui::DockNode, out: &mut Vec<String>) {
            use re_render::ui::DockNode;
            match node {
                DockNode::Leaf { panel } => out.push(panel.clone()),
                DockNode::Tabs { panels, .. } => out.extend(panels.iter().cloned()),
                DockNode::Split { first, second, .. } => {
                    walk(first, out);
                    walk(second, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.dock, &mut out);
        out.sort();
        out.dedup();
        out
    }

    /// Prüft, dass jede gebundene Capability in der Registry existiert
    /// (`has` kommt vom `EditorContext`). Ein Preset, das ins Leere
    /// bindet, ist ein Datenfehler — er soll früh sichtbar werden.
    pub fn validate_against(&self, has: impl Fn(&str) -> bool) -> Result<()> {
        for cap in self.bound_capabilities() {
            if !has(cap) {
                bail!("manifest binds unknown capability '{cap}'");
            }
        }
        Ok(())
    }
}

impl Preset {
    /// Das eingebaute `default`-Preset: warmes Dunkelgrau, Rust-Orange,
    /// Inter — die eigene Identität der Engine (ADR-0001 P1).
    pub fn embedded_default() -> Self {
        let theme: Theme = serde_json::from_str(include_str!("../presets/default/theme.json"))
            .expect("eingebautes default-Theme");
        Self {
            manifest: LayoutManifest::embedded(),
            theme,
        }
    }

    /// Eingebautes Preset nach Name (`default`, `ue5`, `vfx`, `anim`).
    /// Das `ue5`-Preset ist der optionale Look für Umsteiger (ADR-0001
    /// P2): klassische Menüleiste mit deutschen Labels, kühle Nahe-
    /// schwarz-Grays und Slate-Blau — gemessen an der Referenz, geteilt
    /// wird nur das Widget-Set. Das `vfx`-Preset (M8 Box C) dockt das
    /// VFX-Graph-Panel als aktive Unterflur-Gruppe — dieselben Widgets,
    /// andere Daten. Das `anim`-Preset (M8 Animation Box C) dockt
    /// stattdessen das Timeline- & Kurven-Panel.
    pub fn embedded(name: &str) -> Result<Self> {
        match name {
            "default" => Ok(Self::embedded_default()),
            "ue5" => {
                let theme: Theme = serde_json::from_str(include_str!("../presets/ue5/theme.json"))
                    .context("eingebautes ue5-Theme")?;
                Ok(Self {
                    manifest: LayoutManifest::embedded_named(name)?,
                    theme,
                })
            }
            "vfx" | "anim" => {
                let json = match name {
                    "vfx" => include_str!("../presets/vfx/theme.json"),
                    _ => include_str!("../presets/anim/theme.json"),
                };
                let theme: Theme =
                    serde_json::from_str(json).context("eingebautes {name}-Theme")?;
                Ok(Self {
                    manifest: LayoutManifest::embedded_named(name)?,
                    theme,
                })
            }
            other => bail!("kein eingebautes Preset '{other}' (bekannt: default, ue5, vfx, anim)"),
        }
    }

    /// Preset aus einem Ordner laden (`layout.json` + `theme.json`).
    pub fn load(dir: impl AsRef<std::path::Path>) -> Result<Self> {
        let dir = dir.as_ref();
        let manifest = LayoutManifest::load(dir.join("layout.json"))?;
        let theme_path = dir.join("theme.json");
        let theme = if theme_path.exists() {
            let text = std::fs::read_to_string(&theme_path)
                .with_context(|| format!("read {}", theme_path.display()))?;
            serde_json::from_str(&text)
                .with_context(|| format!("parse {}", theme_path.display()))?
        } else {
            Theme::default()
        };
        Ok(Self { manifest, theme })
    }
}

/// Setzt `Tabs.active` im Dock-Baum auf das Panel `id`; gibt zurück,
/// ob der Baum das Panel enthält (Tab-Klick-Auswertung).
pub fn activate_tab(node: &mut DockNode, id: &str) -> bool {
    match node {
        DockNode::Leaf { .. } => false,
        DockNode::Tabs { active, panels } => match panels.iter().position(|p| p == id) {
            Some(i) => {
                *active = i;
                true
            }
            None => false,
        },
        DockNode::Split { first, second, .. } => {
            activate_tab(first, id) || activate_tab(second, id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embeddedes_manifest_und_theme_passen_zusammen() {
        let p = Preset::embedded_default();
        assert_eq!(p.manifest.name, "default");
        assert_eq!(p.theme.name, "default");
        // Dock-Baum referenziert genau die Panels des Widget-Sets.
        let mut panels = Vec::new();
        collect_panels(&p.manifest.dock, &mut panels);
        for want in ["outliner", "inspector", "viewport", "console", "assistant"] {
            assert!(
                panels.contains(&want.to_string()),
                "Panel {want} fehlt im Dock-Baum"
            );
        }
        // Theme-Labels decken alle Chrome-IDs ein (Menüs, Einträge bis
        // in die Unterknöpfe).
        for key in p.manifest.chrome_label_keys() {
            assert!(p.theme.labels.contains_key(key), "Label {key} fehlt");
        }
    }

    #[test]
    fn eingebautes_ue5_preset_bindet_und_erklaert_sich_selbst() {
        let p = Preset::embedded("ue5").expect("ue5-Preset eingebaut");
        assert_eq!(p.manifest.name, "ue5");
        assert_eq!(p.theme.name, "ue5");
        // Dasselbe geteilte Widget-Set — ein Preset rearrangiert nur.
        let mut panels = Vec::new();
        collect_panels(&p.manifest.dock, &mut panels);
        for want in ["outliner", "inspector", "viewport", "console", "assistant"] {
            assert!(panels.contains(&want.to_string()), "Panel {want} fehlt");
        }
        // Klassische Menüleiste: zehn Titel (UE5-Vorbild, deutsche Labels).
        assert_eq!(p.manifest.menu_bar.len(), 10);
        for m in &p.manifest.menu_bar {
            let l = &p.theme.labels[&m.id];
            // Ein Label, das mit der rohen ID gleichsteht, wäre ein
            // Fehlstand (das Theme zeigt dann den Schlüssel sichtbar).
            assert_ne!(l, &m.id, "Menülabel zeigt die rohe ID {}", m.id);
        }
        for key in p.manifest.chrome_label_keys() {
            assert!(p.theme.labels.contains_key(key), "Label {key} fehlt");
        }
        // Jedes Shortcut-Ziel existiert (Bound-Names laufen über alle
        // drei Schichten; validate_against prüft Menü + Toolbar + Keys).
        let ctx = crate::context::EditorContext::new(glam::Vec3::ZERO);
        p.manifest
            .validate_against(|c| ctx.has(c))
            .expect("ue5-Manifest gegen Registry");
        // Der Kern-Beweis: unbekannter Name lehnt ab, statt zu schweigen.
        assert!(Preset::embedded("win95").is_err());
    }

    fn collect_panels(node: &DockNode, out: &mut Vec<String>) {
        match node {
            DockNode::Leaf { panel } => out.push(panel.clone()),
            DockNode::Tabs { panels, .. } => out.extend(panels.iter().cloned()),
            DockNode::Split { first, second, .. } => {
                collect_panels(first, out);
                collect_panels(second, out);
            }
        }
    }

    #[test]
    fn activate_tab_findet_tab_gruppen() {
        let mut m = LayoutManifest::embedded();
        assert!(activate_tab(&mut m.dock, "assistant"));
        let mut panels = Vec::new();
        collect_panels(&m.dock, &mut panels);
        // Nach Aktivierung muss das Assistant-Panel den Inhalt bekommen.
        let pl = re_render::ui::dock_layout(
            &m.dock,
            re_render::ui::Rect::new(0.0, 0.0, 1280.0, 720.0),
            26.0,
            4.0,
        );
        assert!(
            pl.iter().any(|p| p.panel == "assistant"),
            "assistant nicht aktiv"
        );
        assert!(!activate_tab(&mut m.dock, "unbekannt"));
    }

    #[test]
    fn manifest_bindet_nur_existierende_capabilities() {
        use crate::context::EditorContext;
        use glam::Vec3;
        let ctx = EditorContext::new(Vec3::ZERO);
        let m = LayoutManifest::embedded();
        m.validate_against(|c| ctx.has(c))
            .expect("default-Manifest muss sich gegen die Registry binden");
        // Ein erdachter Name muss ablehnen.
        let bad = LayoutManifest {
            name: "bad".into(),
            dock: m.dock,
            menu_bar: vec![Menu {
                id: "menu.x".into(),
                items: vec![Command {
                    id: "x".into(),
                    capability: "gibt.es.nicht".into(),
                    args: Value::Null,
                    separator: false,
                    submenu: Vec::new(),
                    check: None,
                }],
            }],
            toolbar: Vec::new(),
            shortcuts: Vec::new(),
        };
        assert!(bad.validate_against(|c| ctx.has(c)).is_err());
    }
}
