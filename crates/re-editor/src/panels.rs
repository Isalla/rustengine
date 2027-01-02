//! Panel-Inhalte des Widget-Sets (ADR-0001: Widgets sind Code, Layout
//! und Look sind Daten).
//!
//! Jede Funktion malt genau ein Panel in sein Platzierungs-Rechteck.
//! Alle Aktionen laufen über `EditorContext::call` mit Capability-Namen
//! aus dem Manifest — kein Panel greift direkt auf Engine-Interna zu,
//! keine Labels stehen im Code (sie kommen aus `Theme::label`).

use serde_json::{json, Value};

use re_render::ui::widgets::{Ui, UiInput};
use re_render::ui::{DockEdge, FontAtlas, PanelPlacement, Rect, Rgba, Theme};

use crate::context::EditorContext;
use std::collections::HashMap;

use crate::layout::{Command, CommandCheck, Menu, Shortcut};

/// Obergrenze des Konsolen-Puffers.
const LOG_CAP: usize = 200;

/// Editier-Puffer eines Einstell-Fensters (Box AH).
#[derive(Clone, Debug, Default)]
pub struct SettingsPuffer {
    pub schluessel: String,
    pub wert: String,
    pub meldung: String,
    /// Nur im Engine-Fenster: die vier Felder der einen
    /// Provider-Einstellung (der Schluessel ist ein Variablenname).
    pub provider_kind: String,
    pub provider_basis: String,
    pub provider_modell: String,
    pub provider_schluessel: String,
    /// Box 3: Pfadfeld der Import-Zeile im Projekt-Fenster
    /// (Modell laden / Material rein) und Material-Nummer für den Export.
    pub import_pfad: String,
    pub material_nr: String,
}

/// Panel-übergreifender UI-Zustand über Frames.
#[derive(Default)]
pub struct PanelState {
    /// Ausgewählte Entity (Index); die Selektion im EditorState wird
    /// über die Capability `editor.selection.set` nachgezogen.
    pub selected: Option<u32>,
    /// Konsolen-Puffer (älteste Zeile zuerst).
    pub log: Vec<String>,
    /// Kommandozeile der Konsole.
    pub cmdline: String,
    /// Code-Feld des Skript-Panels (ADR-0008 — Lua für Makros).
    pub skript_feld: String,
    /// Bericht des letzten Skript-Laufs: Protokollzeilen, letzte
    /// Zeile Rückgabe und Schritt-Zahl (erste Zeile `FEHLER:` bei Abbruch).
    pub skript_bericht: Vec<String>,
    /// Eingabefeld des Assistant-Docks.
    pub assistant_line: String,
    /// Gezogene Taste im Timeline-Panel: (Kanal-Index, aktuelle Zeit).
    /// Solange sie lebt, folgt `anim.key.move` dem Zeiger Zug um Zug.
    pub tl_zug: Option<(usize, f32)>,
    /// API-Browser: Felder für Dump-Pfad und Filter; die Auswahl ist
    /// (Kiste, id) — der Katalog selbst lebt hinter den `api.*`-Türen.
    pub api_pfad: String,
    pub api_filt: String,
    pub api_gewaehlt: Option<(String, String)>,
    /// Suchtext im Outliner (Kiste UE2) — live-Filter auf die Namen.
    pub out_suche: String,
    /// Suchtext im Place-Actors-Panel (Kiste UE4) — Filter auf die Klassen.
    pub pla_suche: String,
    /// Suchtext im Content-Browser (Kiste UE4) — Filter auf Pfad und Namen.
    pub con_suche: String,
    /// Geöffnetes Aufklapp-Menü (Menü-id) oder None.
    pub open_menu: Option<String>,
    /// Von einem Tab-Knopf angeforderte Aktivierung — die App setzt sie
    /// im Dock-Baum um (`activate_tab`) und leert das Feld.
    pub tab_pick: Option<String>,
    /// Editier-Puffer des Inspektors: "entity/komponente/pfad" → Text.
    pub edits: std::collections::HashMap<String, String>,
    /// Läuft gerade ein Wert-Scrubbing: live-Wert + Anker des
    /// Wert-Kästchens unter der Zeile.
    pub scrub: Option<(String, [f32; 2])>,
    /// Popup-Rechtecke des offenen Menüs (Hauptliste + Flyout) — für
    /// den Klick-außerhalb-Test.
    pub popup: Vec<Rect>,
    /// Zeiger über einem Unterknopf-Eintrag (Index in `menu.items`):
    /// dieses Menü zeigt gerade sein Flyout.
    pub flyout: Option<usize>,
    /// Läuft ein Tab-Umlager-Drag (Panel-id)?
    pub drag_panel: Option<String>,
    /// Der Umlager-Drag ist im aktuellen Frame losgelassen worden.
    pub drag_ended: bool,
    /// Aktive Drop-Zone während des Umlager-Drag (Ziel-Panel + Kante).
    pub drop: Option<(String, DockEdge)>,
    /// Puffer der beiden zentralen Einstell-Fenster (Box AH).
    pub settings_engine: SettingsPuffer,
    pub settings_projekt: SettingsPuffer,
    /// Box AI: Prompt-Feld der KI-Zeile im Audio-Panel.
    pub ki_prompt: String,
    /// Box 3: Pfad-Feld der Rohe-Zeile im Terrain-Panel.
    pub terrain_roh_pfad: String,
    /// Box 3: Pfad-Feld der Sample-Zeile im Audio-Panel.
    pub audio_sample_pfad: String,
    /// Ton-Kit Kiste 4 (zweiter Schlag): Namensfeld der Werkbank-Zeile.
    pub audio_werk_name: String,
    /// Kiste UE13: Namensfeld der Bus-Zeile im Audio-Panel.
    pub audio_bus_name: String,
    /// Kiste UE13: Pfad-Feld der Datei-Zeile (laden, speichern, WAV).
    pub audio_datei_pfad: String,
    /// M15-1: Namensfeld der Bibliotheks-Zeile im Sequenzer.
    pub seq_lib_name: String,
    /// M15-6: Satz-Feld der Regie-Zeile im Sequenzer.
    pub seq_regie: String,
    /// Kiste UE8: die sechs Zahlenfelder der Weltuhr, in der Reihenfolge
    /// `tag_s, jahres_tage, breite, neigung, start_s, faktor`. Leere
    /// Felder füllt das Panel beim Malen aus dem Projekt-Blatt (oder der
    /// Vorgabe) auf — ein echter Nutzeredit bleibt danach stehen.
    pub weltuhr_felder: [String; 6],
    /// Kiste UE9: Terrain-Werkzeuge. Pinsel-Modus (0 anheben, 1 absenken,
    /// 2 gleichen) und die Zahlenfelder x, z, radius, staerke.
    pub terrain_pinzel_modus: usize,
    pub terrain_pinzel: [String; 4],
    /// Terrain-Malen: Ziel-Layer, x, z, radius, staerke.
    pub terrain_malen: [String; 5],
    /// Bereichs-Maske: Modus (0 aus, 1 Rechteck, 2 Polygon), die vier
    /// Eckzahlen x0, z0, x1, z1 und die Polygonpunkte aus Karten-Klicks.
    pub terrain_maske_modus: usize,
    pub terrain_rechteck: [String; 4],
    pub terrain_polygon: Vec<[u32; 2]>,
    /// Zählt die Rechteck-Klicks auf der Karte: 0 keins, 1 erste Ecke,
    /// 2 beide Ecken — ein dritter Klick beginnt von vorn.
    pub terrain_rechteck_klick: usize,
    /// Kiste UE10: das offene Rechtsklick-Kontextmenü (None = keins).
    pub kontext: Option<KontextMenue>,
    /// Kiste UE11: Zahlenfelder des Meer-Panels, nach Feldnamen der
    /// Tuer-Schemata. Leere Felder sendet das Panel nicht mit — die Tuer
    /// bleibt dann Quelle ihrer eigenen Vorgaben.
    pub meer_felder: std::collections::HashMap<String, String>,
    /// Kiste UE11: letzte Meldung des Meer-Panels (Ergebnis oder Fehler).
    pub meer_ber: String,
    /// Kiste UE11: Werkbank-Filter ("kanten laenge") — dasselbe Raster
    /// wie die Wellen-Grundlagen (Walze, Anschlag, Sediment).
    pub meer_werk: String,
    /// Kiste UE11: Klick-Wunsch (Tuername); der nächste Durchgang fuellt
    /// die Argumente aus den Feldern und fuehrt aus.
    pub meer_klick: Option<String>,
    /// Kiste UE12: das Parameters-Dokument der PCG-Werkbank als
    /// JSON-Einzeile — gemeinsamer Eingang aller `pcg.`-Tueren.
    pub pcg_dok: String,
    /// Kiste UE12: Zahlen- und Textfelder der PCG-Werkbank. Leere
    /// Felder sendet das Panel nicht — die Tuer meint dann ihre Vorgabe.
    pub pcg_felder: std::collections::HashMap<String, String>,
    /// Kiste UE12: letzte Meldung der PCG-Werkbank (Ergebnis oder Fehler).
    pub pcg_ber: String,
    /// Kiste UE12: Klick-Wunsch (Tuername oder „uebernehmen"); der
    /// nächste Durchgang fuellt die Argumente aus dem Dokument und den
    /// Feldern und fuehrt aus.
    pub pcg_klick: Option<String>,
    /// Kiste UE12: das zuletzt von einer Tuer zurueckgemeldete
    /// „dokument_neu" (JSON-Einzeile) — bereit zum Uebernehmen.
    pub pcg_dok_neu: Option<String>,
    /// Kiste UE14: Felder des Klang-Pults, nach Feldnamen der
    /// Mikrofon- und Schall-Schemata. Leere Felder sendet das Panel
    /// nicht — die Tuer meint dann ihre Vorgabe.
    pub klang_felder: std::collections::HashMap<String, String>,
    /// Kiste UE14: letzte Meldung des Klang-Pults (Ergebnis oder Fehler).
    pub klang_ber: String,
    /// Kiste UE14: Klick-Wunsch (Tuername); der nächste Durchgang fuellt
    /// die Argumente aus den Feldern und fuehrt aus.
    pub klang_klick: Option<String>,
    /// Kiste UE15: Pfad-Feld der Datei-Zeile im Terrain-Panel
    /// (`terrain.save`, `terrain.load`).
    pub terrain_dok_pfad: String,
    /// Kiste UE15: Neubau-Felder des Terrain-Decks: Seiten, Masche,
    /// Seed, Okaven, Höhe.
    pub terrain_dok_neu: [String; 5],
    /// Kiste UE15: Lese-Felder des Terrain-Decks: Punkt x und z.
    pub terrain_dok_punkt: [String; 2],
    /// Kiste UE15: Stützpunkt-Index der Misch-Zeile (`terrain.blend`).
    pub terrain_dok_blend: String,
    /// Kiste UE15: Namensfeld der Streu-Zeile (`terrain.scatter.remove`).
    pub terrain_dok_regel: String,
    /// Kiste UE16: Felder des Verhalten-Decks nach Feldnamen der
    /// Tuer-Schemata (Start, Blackboard, Ziel, Variable). Leere Felder
    /// sendet das Panel nicht — die Tuer meint dann ihre eigene Vorgabe.
    pub behavior_felder: std::collections::HashMap<String, String>,
    /// Kiste UE16: Namensfeld der Zustand-Zeile des Decks
    /// (`behavior.state.add`, `behavior.state.remove`).
    pub behavior_dok_name: String,
    /// Kiste UE16: Uebergangs-Zeile des Decks: von, nach, Variable,
    /// Op (lt|le|gt|ge|eq), Wert (`behavior.transition.add`,
    /// `behavior.transition.remove`).
    pub behavior_uebergang: [String; 5],
    /// Kiste UE16: Wirkungs-Zeile des Decks: Zielzustand, Aktion
    /// (set|add|emit), Variable bzw. Token, Wert bzw. Delta
    /// (`behavior.action.add`).
    pub behavior_wirkung: [String; 4],
    /// Kiste UE17: Kamerazeile des System-Decks: x, y, z, yaw, pitch —
    /// leere Felder sendet das Panel nicht, die Tür läßt dann unverlangtes
    /// unverändert (`editor.camera.set`).
    pub sys_camera: [String; 5],
    /// Kiste UE17: Felder des System-Decks nach Gabennamen (panel,
    /// plugin_pfad, wasm_pfad, wasm_modul, wasm_funktion, wasm_argument).
    pub sys_felder: std::collections::HashMap<String, String>,
    /// Kiste UE18: Felder des Material-Decks nach Gabennamen (pfad,
    /// knoten, wert, eingang, quelle, out_kanal, out_knoten).
    pub mat_felder: std::collections::HashMap<String, String>,
    /// Kiste UE19: Felder des Nav-Decks nach Gabennamen (spalten, reihen,
    /// masche, min_x, min_y, max_x, max_y, name, von_x, von_z, nach_x,
    /// nach_z, pfad).
    pub nav_felder: std::collections::HashMap<String, String>,
    /// Kiste UE20: Felder des Seq-Decks nach Gabennamen (spur, art,
    /// entity, t, wert, rezept, aus, fps).
    pub seq_felder: std::collections::HashMap<String, String>,
    /// Kiste UE21: Felder des Rts-Decks nach Gabenamen (einheiten,
    /// punkt, radius, rechteck, gruppe, ziel, folge, formation, takt,
    /// einheit).
    pub rts_felder: std::collections::HashMap<String, String>,
    /// Kiste UE22: Felder des Stimmen-Decks nach Gabenamen (basis,
    /// modell, stimme, text, spielen, tempo, lautstaerke, pan, kurve,
    /// datei, pfad, clip, gelenk, winkel, anweisung, max_zeichen).
    pub voice_felder: std::collections::HashMap<String, String>,
    /// Kiste UE23: Felder des Gischt-Decks nach Gabenamen (kanten,
    /// masche, tiefe_see, anlauf, masse, radius, hoehe, quell_x,
    /// quell_z, schritte, spreizung, takte, dt, laenge, wind_x, wind_z,
    /// staerke, samen, schub, zeit, x, z, y, tragmass, schwelle,
    /// korne).
    pub gischt_felder: std::collections::HashMap<String, String>,
    /// Kiste UE24: Felder des Partitur-Decks nach Gabenamen (schichten
    /// als Paarliste `name=…,ereignis=…,gewinn=…,signal=…,blende=…`
    /// durch `;` getrennt, anfang, schicht, sanft, signal).
    pub partitur_felder: std::collections::HashMap<String, String>,
    /// Kiste UE25: Felder des Welt-Strom-Decks (x, z, dt, ebene, zx, zz,
    /// sichtbar, id — gemeinsame Welt-Koordinaten für Höhe, Zelle,
    /// Kamera-Anker und Instanzen).
    pub welt_felder: std::collections::HashMap<String, String>,
    /// Kiste UE25: Klick-Wunsch des Welt-Decks; der nächste Durchgang
    /// fuellt die Argumente aus den Feldern und fuehrt durch die Tür.
    pub welt_klick: Option<String>,
    /// Kiste UE26: Felder des Draht-Decks nach Gabenamen (bytes als
    /// gemeinsames Hex-Feld; je Tür ihr op-, einheiten-, eingaben-,
    /// befehle-, stimme-, koerper-, pos-Feld samt Zahlen wie takt,
    /// wert, art, weite, team, schichten, takte, spiel, rate).
    pub draht_felder: std::collections::HashMap<String, String>,
    /// Kiste UE27: Felder des Belag-Decks nach Gabenamen (art, browser,
    /// saat, rand, tiefe, teilung, staeke, zeit, lebensdauer, x, y,
    /// radius; stempel nimmt die Meldung der letzten Tür auf).
    pub belag_felder: std::collections::HashMap<String, String>,
    /// Kiste UE28: Felder des Film-Decks nach Gabenamen (browser,
    /// schwelle, rand, staeke, fokus, skala, max, schritte, staerke,
    /// stoerung, koernung, saat, aberration; stempel nimmt die Meldung
    /// der letzten Tür auf).
    pub film_felder: std::collections::HashMap<String, String>,
    /// Kiste UE29: Felder des Cluster-Decks nach Gabenamen (browser,
    /// breit, hoch, nah, fern, anzahl, x, y, scheibe; stempel nimmt die
    /// Meldung der letzten Tür auf).
    pub cluster_felder: std::collections::HashMap<String, String>,
    /// Kiste UE30: Felder des Feld-Decks nach Gabenamen (ebenen, kante,
    /// zellenweite, taktdauer, wind, turbulenz, wirbelkraft, laeufe,
    /// samen, schritte, wirbel_liste, schuebe, punkte, kamera,
    /// hindernisse; stempel nimmt die Meldung der letzten Tür auf).
    pub feld_felder: std::collections::HashMap<String, String>,
    /// Kiste UE31: Felder des Gewaesser-Decks nach Gabenamen (name,
    /// schritt, punkte, breite, tiefe, fliessen, spannung, richtung,
    /// position, kante, mit_punkte, mit_scheitel, entfernen; stempel
    /// nimmt die Meldung der letzten Tür auf).
    pub wasser_felder: std::collections::HashMap<String, String>,
}

/// Ein Eintrag des Rechtsklick-Menüs (Kiste UE10). Die Tat liegt als
/// JSON bei: `{"tuer": "...", "args": {...}}` ruft eine vorhandene
/// Capability, `{"panel": "..."}` wirkt nur im Panel-Zustand.
#[derive(Clone, Debug)]
pub struct KontextEintrag {
    pub text: String,
    /// Grau und undankbar, wenn false.
    pub erlaubt: bool,
    /// Häkchen-Marke links (wie im Menübaum der Menüleiste).
    pub hacking: bool,
    /// Trennlinie statt Zeile.
    pub trennung: bool,
    pub tat: serde_json::Value,
}

impl KontextEintrag {
    fn tat(text: impl Into<String>, tat: serde_json::Value) -> Self {
        Self {
            text: text.into(),
            erlaubt: true,
            hacking: false,
            trennung: false,
            tat,
        }
    }
    fn marke(text: impl Into<String>, an: bool, tat: serde_json::Value) -> Self {
        Self {
            hacking: an,
            ..Self::tat(text, tat)
        }
    }
    fn trennung() -> Self {
        Self {
            text: String::new(),
            erlaubt: false,
            hacking: false,
            trennung: true,
            tat: serde_json::Value::Null,
        }
    }
}

/// Das offene Kontextmenü: Ort, Herkunftsfläche (für Test und Log)
/// und die Einträge, die die Fläche beim Rechtsklick gebaut hat.
#[derive(Clone, Debug, Default)]
pub struct KontextMenue {
    pub x: f32,
    pub y: f32,
    /// Flächen-Kennung, z. B. `outliner/7` oder `terrain.map`.
    pub flaeche: String,
    pub eintraege: Vec<KontextEintrag>,
    /// Zeiger lag im letzten Druck-Frame auf diesem Eintrag (Index);
    /// das Lösen innerhalb desselben Eintrags führt die Tat aus.
    pub druck: Option<usize>,
    /// Im Öffnungs-Frame darf der außen-Druck das Menü noch nicht
    /// schließen — der Rechtsklick, der es erzeugte, wäre sonst
    /// zugleich sein Ende.
    pub neu: bool,
}

impl PanelState {
    /// Eine Zeile in die Konsole.
    pub fn log(&mut self, line: impl Into<String>) {
        self.log.push(line.into());
        if self.log.len() > LOG_CAP {
            self.log.remove(0);
        }
    }
}

/// Ein Manifest-Command ausführen und das Ergebnis in die Konsole
/// schreiben — der einzige Weg, wie Chrome-Controls die Engine treffen.
pub fn run_command(ctx: &EditorContext, st: &mut PanelState, cmd: &Command) {
    if cmd.capability.is_empty() {
        return;
    }
    let args = if cmd.args.is_null() {
        json!({})
    } else {
        cmd.args.clone()
    };
    match ctx.call(&cmd.capability, args.clone()) {
        Ok(v) => st.log(format!("{} → {}", cmd.capability, summarize(&v))),
        Err(e) => st.log(format!("{} FEHLER: {e}", cmd.capability)),
    }
}

/// Ergebnis-JSON kurz anfassbar machen (eine Zeile, gekürzt).
fn summarize(v: &Value) -> String {
    let s = match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if s.chars().count() > 120 {
        let cut: String = s.chars().take(117).collect();
        format!("{cut}…")
    } else {
        s
    }
}

// ── Chrome (Menüleiste, Toolbar, Statusleiste) ───────────────────────

/// Breite eines Menütitels: gemessener Text + Innenabstand.
fn menu_width(atlas: &FontAtlas, text: &str, pad: f32) -> f32 {
    atlas.measure(0, text, 0.0)[0].ceil() + pad * 2.0
}

/// Positionen der Menütitel in der Leiste (reiner Layout-Rechner —
/// Popup-Zeichnung und Klickbehandlung nutzen dieselben Rechtecke).
/// Bemessen wird das Theme-Label, nicht die rohe ID — fremdsprachige
/// Presets (ue5: deutsche Titel) brauchen ihre echte Textbreite.
pub fn menu_bar_layout(
    menus: &[Menu],
    atlas: &FontAtlas,
    area: Rect,
    pad: f32,
    theme: &Theme,
) -> Vec<(String, Rect)> {
    let mut x = area.x + pad;
    menus
        .iter()
        .map(|m| {
            let w = menu_width(atlas, theme.label(&m.id), pad);
            let r = Rect::new(x, area.y, w, area.h);
            x += w + pad;
            (m.id.clone(), r)
        })
        .collect()
}

/// Menüleiste: Titel-Zeile; Klick öffnet/schließt das Menü. Das Popup
/// selbst malt [`draw_menu_popup`] ERST nach den Panels (Overlay).
pub fn draw_menu_bar(
    ui: &mut Ui,
    area: Rect,
    menus: &[Menu],
    theme: &Theme,
    atlas: &FontAtlas,
    st: &mut PanelState,
) {
    ui.draw.rect(area, theme.colors.header);
    let slots = menu_bar_layout(menus, atlas, area, theme.metrics.pad, theme);
    for (id, r) in slots {
        let open = st.open_menu.as_deref() == Some(id.as_str());
        let label = theme.label(&id).to_string();
        if ui.button(&format!("menubar/{id}"), r, &label) {
            st.open_menu = if open { None } else { Some(id.clone()) };
            st.flyout = None;
        }
    }
}

/// Kürzel-Text eines Shortcuts für die Menü-Spalte rechts („Strg+S").
fn kurzzel_text(s: &Shortcut) -> String {
    let mut t = String::new();
    if s.ctrl {
        t.push_str("Strg+");
    }
    if s.alt {
        t.push_str("Alt+");
    }
    if s.shift {
        t.push_str("Umschalt+");
    }
    t.push_str(&s.key);
    t
}

/// Prüft eine Status-Bindung (Kiste UE6): ruft die gemeldete Tür und
/// vergleicht das Feld am Punkt-Pfad der Antwort. `equals` markiert bei
/// Gleichstand, `enthalten` bei Liste-Treffer, sonst gilt die Wahrheit
/// des Felds. Eine fehlende oder fehlerhafte Antwort markiert nicht —
/// Stillstand schlägt Fehlmarkierung.
pub fn check_aktiv(check: &CommandCheck, ctx: &EditorContext) -> bool {
    let Ok(antwort) = ctx.call(&check.capability, json!({})) else {
        return false;
    };
    let mut feld = &antwort;
    for teil in check.field.split('.').filter(|t| !t.is_empty()) {
        match feld {
            Value::Object(o) => match o.get(teil) {
                Some(v) => feld = v,
                None => return false,
            },
            _ => return false,
        }
    }
    if let Some(e) = &check.equals {
        return feld == e;
    }
    if let Some(name) = &check.enthalten {
        return feld
            .as_array()
            .map(|a| a.iter().any(|v| v.as_str() == Some(name.as_str())))
            .unwrap_or(false);
    }
    match feld {
        Value::Bool(b) => *b,
        Value::Null => false,
        _ => true,
    }
}

/// Häkchen- oder Funk-Marke in der Statusspalte einer Menüzeile
/// (Kiste UE6). Als Form gemalt, damit kein Schriftglyph fehlen kann:
/// das Häkchen aus zwei Linienzügen, der Funk als kleiner Punkt.
fn draw_marke(ui: &mut Ui, funk: bool, x: f32, zeilen_y: f32, farbe: Rgba) {
    if funk {
        ui.draw
            .rect(Rect::new(x + 3.0, zeilen_y + 8.0, 5.0, 5.0), farbe);
    } else {
        ui.draw.line(
            x + 2.0,
            zeilen_y + 10.0,
            x + 5.0,
            zeilen_y + 13.0,
            1.5,
            farbe,
        );
        ui.draw.line(
            x + 5.0,
            zeilen_y + 13.0,
            x + 10.5,
            zeilen_y + 6.0,
            1.5,
            farbe,
        );
    }
}

/// Popup des offenen Menüs — als Overlay nach allen Panels gemalt,
/// damit es über dem Inhalt liegt. Klick auf einen Punkt: Command
/// ausführen, Menü schließen. Einträge mit Unterknöpfen öffnen beim
/// Überfahren ein Flyout rechts (UE5-Vorbild); die Kürzel der
/// Manifest-Shortcuts stehen als Spalte am rechten Rand.
#[allow(clippy::too_many_arguments)]
pub fn draw_menu_popup(
    ui: &mut Ui,
    menus: &[Menu],
    shortcuts: &[Shortcut],
    theme: &Theme,
    atlas: &FontAtlas,
    bar: Rect,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    st.popup = Vec::new();
    let Some(open_id) = st.open_menu.clone() else {
        st.flyout = None;
        return;
    };
    let Some(menu) = menus.iter().find(|m| m.id == open_id) else {
        st.flyout = None;
        return;
    };
    let slots = menu_bar_layout(menus, atlas, bar, theme.metrics.pad, theme);
    let Some(a) = slots.iter().find(|(id, _)| *id == open_id).map(|(_, r)| *r) else {
        st.flyout = None;
        return;
    };

    // Kürzel-Spalte: Capability → Text (erster Treffer gewinnt).
    let kurz: HashMap<&str, String> = shortcuts
        .iter()
        .filter(|s| !s.capability.is_empty())
        .map(|s| (s.capability.as_str(), kurzzel_text(s)))
        .collect();

    let row = theme.metrics.row_h;
    let pad = theme.metrics.pad;
    // Statusspalte (Kiste UE6): hat dieser Menübaum Status-Bindungen,
    // rückt eine Marke-Gasse nach links — Häkchen und Funk malt der
    // Rahmen als Formen, damit kein Schriftglyph fehlen kann.
    let spalte = menu
        .items
        .iter()
        .any(|i| i.check.is_some() || i.submenu.iter().any(|s| s.check.is_some()));
    let marke_breite = if spalte {
        atlas.measure(0, "  ", 0.0)[0]
    } else {
        0.0
    };
    // Breite: weitester Eintrag + weiteste Kürzel-Spalte + Pfeil-Zugabe.
    let kurz_breite = |c: &str| -> f32 {
        kurz.get(c)
            .map(|k| atlas.measure(0, k, 0.0)[0])
            .unwrap_or(0.0)
    };
    let (w, h) = {
        let mut breit = 0.0f32;
        let mut kurzel = 0.0f32;
        for i in &menu.items {
            if i.separator {
                continue;
            }
            breit = breit.max(atlas.measure(0, theme.label(&i.id), 0.0)[0]);
            kurzel = kurzel.max(kurz_breite(&i.capability));
        }
        let pfeil = if menu.items.iter().any(|i| !i.submenu.is_empty()) {
            atlas.measure(0, " »", 0.0)[0]
        } else {
            0.0
        };
        let w = (breit.ceil() + kurzel.ceil() + pfeil + marke_breite + pad * 6.0).max(180.0);
        (w, menu.items.len() as f32 * row + 2.0)
    };
    let pop = Rect::new(a.x, bar.bottom(), w, h);
    st.popup.push(pop);

    ui.draw.rect(pop, theme.colors.panel);
    ui.draw.stroke(pop, 1.0, theme.colors.border);
    let zeiger = ui.pointer();
    let mut y = pop.y + 1.0;
    let mut fired: Option<Command> = None;
    // Zeiger ueber einer Zeile: Some(Some(i)) = Unterknopf-Zeile (Flyout
    // oeffnen), Some(None) = gewoehnliche Zeile (Flyout schliessen),
    // None = Zeiger ausserhalb (Flyout bleibt, wie in UE5).
    let hover = zeiger.and_then(|p| {
        menu.items.iter().enumerate().find_map(|(i, it)| {
            let r = Rect::new(pop.x + 1.0, pop.y + 1.0 + i as f32 * row, pop.w - 2.0, row);
            (!it.separator && r.contains(p[0], p[1])).then_some(if it.submenu.is_empty() {
                None
            } else {
                Some(i)
            })
        })
    });
    for (i, item) in menu.items.iter().enumerate() {
        let r = Rect::new(pop.x + 1.0, y, pop.w - 2.0, row);
        if item.separator {
            ui.separator(r);
        } else {
            let roh = theme.label(&item.id);
            let label = if spalte {
                format!("  {roh}")
            } else {
                roh.to_string()
            };
            if ui.selectable(&format!("menu/{open_id}/{i}"), r, &label, false)
                && item.submenu.is_empty()
            {
                fired = Some(item.clone());
            }
            if let Some(c) = &item.check {
                if check_aktiv(c, ctx) {
                    draw_marke(ui, c.funk, r.x + pad * 0.5, r.y, theme.colors.accent);
                }
            }
            if let Some(k) = kurz.get(item.capability.as_str()) {
                let kw = atlas.measure(0, k, 0.0)[0];
                ui.draw.text(
                    atlas,
                    0,
                    k,
                    r.x + r.w - kw - pad,
                    r.y,
                    0.0,
                    theme.colors.text_dim,
                );
            }
            if !item.submenu.is_empty() {
                ui.draw.text(
                    atlas,
                    0,
                    "»",
                    r.x + r.w - pad - 8.0,
                    r.y,
                    0.0,
                    theme.colors.text_dim,
                );
            }
        }
        y += row;
    }
    if fired.is_none() {
        if let Some(h) = hover {
            st.flyout = h;
        }
    }

    // Flyout des aktiven Unterknopf-Eintrags.
    if let Some(fi) = st.flyout {
        if let Some(item) = menu.items.get(fi).filter(|it| !it.submenu.is_empty()) {
            let fy = pop.y + 1.0 + fi as f32 * row;
            let spalte_f = item.submenu.iter().any(|s| s.check.is_some());
            let marke_f = if spalte_f {
                atlas.measure(0, "  ", 0.0)[0]
            } else {
                0.0
            };
            let fw = {
                let mut breit = 0.0f32;
                let mut kurzel = 0.0f32;
                for s in item.submenu.iter().filter(|s| !s.separator) {
                    breit = breit.max(atlas.measure(0, theme.label(&s.id), 0.0)[0]);
                    kurzel = kurzel.max(kurz_breite(&s.capability));
                }
                (breit.ceil() + kurzel.ceil() + marke_f + pad * 6.0).max(160.0)
            };
            let fh = item.submenu.len() as f32 * row + 2.0;
            let f = Rect::new(pop.right(), fy, fw, fh);
            st.popup.push(f);
            ui.draw.rect(f, theme.colors.panel);
            ui.draw.stroke(f, 1.0, theme.colors.border);
            let mut sy = f.y + 1.0;
            for (j, sub) in item.submenu.iter().enumerate() {
                let sr = Rect::new(f.x + 1.0, sy, f.w - 2.0, row);
                if sub.separator {
                    ui.separator(sr);
                } else {
                    let roh = theme.label(&sub.id);
                    let label = if spalte_f {
                        format!("  {roh}")
                    } else {
                        roh.to_string()
                    };
                    if ui.selectable(&format!("menu/{open_id}/{fi}/{j}"), sr, &label, false) {
                        fired = Some(sub.clone());
                    }
                    if let Some(c) = &sub.check {
                        if check_aktiv(c, ctx) {
                            draw_marke(ui, c.funk, sr.x + pad * 0.5, sr.y, theme.colors.accent);
                        }
                    }
                    if let Some(k) = kurz.get(sub.capability.as_str()) {
                        let kw = atlas.measure(0, k, 0.0)[0];
                        ui.draw.text(
                            atlas,
                            0,
                            k,
                            sr.x + sr.w - kw - pad,
                            sr.y,
                            0.0,
                            theme.colors.text_dim,
                        );
                    }
                }
                sy += row;
            }
        } else {
            st.flyout = None;
        }
    }
    if let Some(cmd) = fired {
        run_command(ctx, st, &cmd);
        st.open_menu = None;
        st.flyout = None;
    }
}

/// Das offene Rechtsklick-Menü oberst über allem (Kiste UE10). Der
/// Klick läuft hier von Hand: ein Druck im Menü beansprucht den
/// Eintrag unter sich, Lösen innerhalb desselben Eintrags führt die Tat
/// aus; ein Druck außerhalb oder eine weitere Rechteck-Press schließt.
/// Der Rahmen dämpft die linke Taste für die Panels, solange das Menü
/// offen ist — darum kann kein Widget im Hintergrund mitfeuern.
pub fn draw_kontext_menue(
    ui: &mut Ui,
    screen: Rect,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
    input: &UiInput,
) {
    let Some(mut menue) = st.kontext.clone() else {
        return;
    };
    let row = theme.metrics.row_h;
    let pad = theme.metrics.pad;
    let marke_breite = atlas.measure(0, "  ", 0.0)[0];
    let linie = atlas.measure(0, "Ag", 0.0)[1];
    // Breite: weitester Eintrag + Häkchen-Gasse + Padding.
    let breite = {
        let mut breit = 0.0f32;
        for e in menue.eintraege.iter().filter(|e| !e.trennung) {
            breit = breit.max(atlas.measure(0, &e.text, 0.0)[0]);
        }
        (breit.ceil() + marke_breite + pad * 5.0).max(160.0)
    };
    let hoehe = menue.eintraege.len() as f32 * row + 2.0;
    let x = menue
        .x
        .clamp(screen.x, (screen.right() - breite).max(screen.x));
    let y = menue
        .y
        .clamp(screen.y, (screen.bottom() - hoehe).max(screen.y));
    let pop = Rect::new(x, y, breite, hoehe);
    // Schließen: jeder Druck (links wie rechts) außerhalb — nur nicht
    // im Öffnungs-Frame selbst (`neu`).
    let neu = std::mem::take(&mut menue.neu);
    if !neu
        && (input.pressed || input.right)
        && !input.pointer.is_some_and(|p| pop.contains(p[0], p[1]))
    {
        st.kontext = None;
        return;
    }
    // Zeile unter dem Zeiger (nur erlaubte Einträge sind trafbar).
    let hover = input.pointer.and_then(|p| {
        menue.eintraege.iter().enumerate().find_map(|(i, e)| {
            let r = Rect::new(pop.x + 1.0, pop.y + 1.0 + i as f32 * row, pop.w - 2.0, row);
            (!e.trennung && e.erlaubt && r.contains(p[0], p[1])).then_some(i)
        })
    });
    if input.pressed {
        menue.druck = hover;
    }
    let mut tat: Option<Value> = None;
    if input.released && menue.druck.is_some() && hover == menue.druck {
        tat = menue
            .druck
            .and_then(|i| menue.eintraege.get(i))
            .map(|e| e.tat.clone());
    }
    ui.draw.rect(pop, theme.colors.panel);
    ui.draw.stroke(pop, 1.0, theme.colors.border);
    let mut zy = pop.y + 1.0;
    for (i, e) in menue.eintraege.iter().enumerate() {
        let r = Rect::new(pop.x + 1.0, zy, pop.w - 2.0, row);
        ui.sem_region(&format!("kontext/{i}"), r, &e.text);
        if e.trennung {
            ui.draw.line(
                r.x + pad,
                zy + row * 0.5,
                r.right() - pad,
                zy + row * 0.5,
                1.0,
                theme.colors.border,
            );
        } else {
            if menue.druck == Some(i) || hover == Some(i) {
                ui.draw.rect(r, theme.colors.hover);
            }
            if e.hacking {
                draw_marke(ui, false, r.x + pad * 0.5, zy, theme.colors.accent);
            }
            let farbe = if e.erlaubt {
                theme.colors.text
            } else {
                theme.colors.text_dim
            };
            ui.draw.text(
                atlas,
                0,
                &e.text,
                r.x + pad + marke_breite,
                zy + ((row - linie) * 0.5).max(0.0),
                linie,
                farbe,
            );
        }
        zy += row;
    }
    st.kontext = Some(menue);
    if let Some(tat) = tat {
        st.kontext = None;
        wende_kontext_aktion(st, ctx, &tat);
    }
}

/// Eine Tat des Kontext-Menüs ausführen: Tür-Rufe gehen durch die
/// vorhandene Capability und melden sich in der Konsole; `panel`-Codes
/// wirken nur auf den Panel-Zustand (Mal-Ziel, Karten-Punkt, Auswahl).
fn wende_kontext_aktion(st: &mut PanelState, ctx: &EditorContext, tat: &Value) {
    if let Some(tuer) = tat.get("tuer").and_then(|v| v.as_str()) {
        let argen = tat.get("args").cloned().unwrap_or(json!({}));
        match ctx.call(tuer, argen) {
            Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        }
        return;
    }
    match tat.get("panel").and_then(|v| v.as_str()).unwrap_or("") {
        "outliner.waehle" => {
            if let Some(e) = tat.get("entity").and_then(|v| v.as_u64()) {
                st.selected = Some(e as u32);
                st.edits.clear();
                let _ = ctx.call("editor.selection.set", json!({ "ids": [e] }));
            }
        }
        "outliner.insp" => {
            if let Some(e) = tat.get("entity").and_then(|v| v.as_u64()) {
                st.selected = Some(e as u32);
                st.edits.clear();
                let _ = ctx.call("editor.tab.aktivieren", json!({ "panel": "inspector" }));
            }
        }
        "outliner.sicht" => {
            if let (Some(e), Some(neu)) = (
                tat.get("entity").and_then(|v| v.as_u64()),
                tat.get("sichtbar").and_then(|v| v.as_bool()),
            ) {
                entity_sicht_setzen(ctx, st, e as u32, neu);
            }
        }
        "terrain.ziel" => {
            if let Some(name) = tat.get("name").and_then(|v| v.as_str()) {
                st.terrain_malen[0] = name.to_string();
            }
        }
        "terrain.rechteck" => {
            st.terrain_maske_modus = 1;
            if let Some([gx, gz]) = stuetzpunkt_aus(tat) {
                karten_rechteck_ecke(st, gx, gz);
            }
        }
        "terrain.polygon" => {
            st.terrain_maske_modus = 2;
            if let Some(p) = stuetzpunkt_aus(tat) {
                st.terrain_polygon.push(p);
            }
        }
        "terrain.maske_aus" => {
            st.terrain_maske_modus = 0;
            st.terrain_rechteck_klick = 0;
        }
        _ => {}
    }
}

/// Stützpunkt `[gx, gz]` aus einer Menü-Tat.
fn stuetzpunkt_aus(tat: &Value) -> Option<[u32; 2]> {
    Some([
        tat.get("gx")?.as_u64()? as u32,
        tat.get("gz")?.as_u64()? as u32,
    ])
}

/// Eine Rechteck-Ecke auf der Karte setzen: erste und dritte klicken
/// x0/z0, die zweite x1/z1 — derselbe Zähler wie beim Karten-Klick,
/// damit Maus und Menü dieselbe Sprache reden (Kiste UE10).
fn karten_rechteck_ecke(st: &mut PanelState, gx: u32, gz: u32) {
    if st.terrain_rechteck_klick == 1 {
        st.terrain_rechteck[2] = gx.to_string();
        st.terrain_rechteck[3] = gz.to_string();
        st.terrain_rechteck_klick = 2;
    } else {
        st.terrain_rechteck[0] = gx.to_string();
        st.terrain_rechteck[1] = gz.to_string();
        st.terrain_rechteck_klick = 1;
    }
}

/// Die `Visible`-Component schreiben (Tür `ecs.entity.set`; fehlt sie,
/// legt sie `ecs.component.add` vor) — Auge und Kontext-Menü teilen
/// sich denselben Weg (Kiste UE10).
fn entity_sicht_setzen(ctx: &EditorContext, st: &mut PanelState, e: u32, neu: bool) {
    let setzung = json!({ "entity": e, "component": "Visible", "wert": { "value": neu } });
    if ctx.call("ecs.entity.set", setzung.clone()).is_ok() {
        return;
    }
    if ctx
        .call(
            "ecs.component.add",
            json!({ "entity": e, "component": "Visible" }),
        )
        .is_ok()
        && ctx.call("ecs.entity.set", setzung).is_err()
    {
        st.log(format!("Auge: Visible bei Entity #{e} nicht setzbar"));
    }
}

/// Knopfrechte der Toolbar, indexgleich zu den Manifest-Einträgen —
/// Separatoren bekommen `None`. Zeichnen und Testen teilen sich so
/// dieselbe Lage-Formel (Kiste UE5).
pub fn leiste_slots(
    toolbar: &[Command],
    theme: &Theme,
    atlas: &FontAtlas,
    area: Rect,
) -> Vec<Option<Rect>> {
    let pad = theme.metrics.pad;
    let mut x = area.x + pad;
    toolbar
        .iter()
        .map(|cmd| {
            if cmd.separator {
                x += pad;
                return None;
            }
            let label = theme.label(&cmd.id);
            let w = atlas.measure(0, label, 0.0)[0].ceil() + pad * 2.0;
            let r = Rect::new(x, area.y + 2.0, w, (area.h - 4.0).max(1.0));
            x += w + pad * 0.5;
            Some(r)
        })
        .collect()
}

/// Toolbar: Manifest-Commands als Knopfleiste unter der Menüleiste.
/// Separatoren zeichnet der Rahmen als Senkrechte; Einträge mit der
/// id `transport.*` (UE-Vorbild: Play/Stop/Skip) holen ihren Zustand
/// über `cutscene.status` — der laufende Spieler färbt die Play-Taste,
/// dahinter steht Uhr und Folgenname. Aufgerufen wird nur durch die
/// gebundene Tür.
pub fn draw_toolbar(
    ui: &mut Ui,
    area: Rect,
    toolbar: &[Command],
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    ui.draw.rect(area, theme.colors.panel);
    let pad = theme.metrics.pad;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    // Transport-Lage nur erfragen, wenn die Leiste sie auch zeigt.
    let status = if toolbar.iter().any(|c| c.id.starts_with("transport.")) {
        ctx.call("cutscene.status", json!({})).ok()
    } else {
        None
    };
    let laeuft = status
        .as_ref()
        .and_then(|s| s["laeuft"].as_bool())
        .unwrap_or(false);
    let slots = leiste_slots(toolbar, theme, atlas, area);
    let mut x = area.x + pad;
    for (i, cmd) in toolbar.iter().enumerate() {
        let Some(r) = slots[i] else {
            // Separator: ein Senkrechterstrich, danach weitergeht's.
            let zy = area.y + 3.0;
            ui.draw.line(
                x,
                zy,
                x,
                (area.bottom() - 3.0).max(zy),
                1.0,
                theme.colors.border,
            );
            x += pad;
            continue;
        };
        let label = theme.label(&cmd.id).to_string();
        let w = r.w;
        let traf = ui.button(&format!("toolbar/{i}/{}", cmd.capability), r, &label);
        if cmd.id == "transport.play" && laeuft {
            // Läuft die Folge, liegt der Akzent auf der Play-Taste.
            let a = theme.colors.accent;
            ui.draw.rect(r, [a[0], a[1], a[2], 0.28]);
            ui.draw.stroke(r, 1.0, theme.colors.accent);
        }
        if traf {
            run_command(ctx, st, cmd);
        }
        x += w + pad * 0.5;
        if cmd.id == "transport.skip" {
            // Ablesung hinter der Gruppe: Folge, Uhr, Dauer.
            if let Some(s) = &status {
                if let Some(seq) = s["sequenz"].as_str().filter(|t| !t.is_empty()) {
                    let t = s["zeit"].as_f64().unwrap_or(0.0);
                    let d = s["dauer"].as_f64().unwrap_or(0.0);
                    let text = format!("{seq}  {t:.1}/{d:.1}s");
                    ui.draw.text(
                        atlas,
                        0,
                        &text,
                        x + 2.0,
                        area.y + ((area.h - line_h) * 0.5).max(0.0),
                        line_h,
                        theme.colors.text_dim,
                    );
                    x += atlas.measure(0, &text, 0.0)[0] + pad;
                }
            }
        }
    }
}

/// Statusleiste: Bedienhinweis (Theme-Label) + Projekt-/Selektionsstand.
pub fn draw_status_bar(
    ui: &mut Ui,
    area: Rect,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &PanelState,
) {
    ui.draw.rect(area, theme.colors.header);
    let p = theme.metrics.pad;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let ty = area.y + ((area.h - line_h) * 0.5).max(0.0);
    ui.draw.text(
        atlas,
        0,
        theme.label("status.hint"),
        area.x + p,
        ty,
        line_h,
        theme.colors.text_dim,
    );
    // Rechte Seite: Kamera-Stand (über `editor.stats` erfragt, wie es
    // die Agentin täte), Projekt-Info + Selektion.
    let stats = ctx.call("editor.stats", json!({})).unwrap_or(Value::Null);
    let mut right = String::new();
    if let Some(k) = stats.get("kamera") {
        let f = |a: &str| k[a].as_f64().unwrap_or(0.0);
        right.push_str(&format!("Cam {:.1} {:.1} {:.1}  ", f("x"), f("y"), f("z")));
    }
    let info = ctx.call("project.info", json!({})).unwrap_or(Value::Null);
    if let Some(name) = info.get("name").and_then(|v| v.as_str()) {
        if !name.is_empty() {
            right.push_str(name);
            if info.get("dirty").and_then(|v| v.as_bool()).unwrap_or(false) {
                right.push_str(" •");
            }
        }
    }
    if let Some(sel) = st.selected {
        right.push_str(&format!("  sel:#{sel}"));
    }
    if !right.is_empty() {
        let w = atlas.measure(0, &right, 0.0)[0];
        ui.draw.text(
            atlas,
            0,
            &right,
            (area.right() - w - p).max(area.x),
            ty,
            line_h,
            theme.colors.text,
        );
    }
}

// ── Panels ───────────────────────────────────────────────────────────

/// Panel-Rahmen: Fläche, Rand, Titelstreifen, Tab-Streifen; gibt das
/// Inhalts-Rechteck unter dem Titel zurück.
fn panel_frame(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    st: &mut PanelState,
) -> Rect {
    let r = pl.rect;
    ui.draw.rect(r, theme.colors.panel);
    ui.draw.stroke(r, 1.0, theme.colors.border);
    let title = theme.label(&format!("panel.{}", pl.panel)).to_string();
    let th = theme.metrics.row_h;
    let head = Rect::new(r.x, r.y, r.w, th);
    ui.draw.rect(head, theme.colors.header);
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    ui.draw.text(
        atlas,
        1,
        &title,
        r.x + theme.metrics.pad,
        head.y + ((head.h - line_h) * 0.5).max(0.0),
        line_h,
        theme.colors.text,
    );
    // Tabs der Gruppe (falls dieses Panel in einer Tab-Gruppe aktiv ist).
    // Klick aktiviert; Weg ab 6 px startet den Umlager-Drag (die App
    // wertet `st.drag_panel`/`st.drag_ended` nach dem Panels-Durchgang aus).
    for (id, tr) in &pl.tabs {
        let label = theme.label(&format!("panel.{id}")).to_string();
        let active = id == &pl.panel;
        let (clicked, d) = ui.tab_drag(&format!("tab/{id}"), *tr, &label, active, 6.0);
        if clicked {
            st.tab_pick = Some(id.clone());
        }
        if d.claimed && d.moved && st.drag_panel.is_none() {
            st.drag_panel = Some(id.clone());
        }
        if st.drag_panel.as_deref() == Some(id.as_str()) {
            st.drag_ended = d.ended;
        }
    }
    Rect::new(r.x, r.y + th, r.w, (r.h - th).max(0.0))
}

// ── Umlager-Drag (Drop-Zonen + Geist) ────────────────────────────────

/// Drop-Zonen über den übrigen Panels: erst die vier Randstreifen
/// (dorthin splitten), dann die ganze Fläche (Center = als Tab andocken).
/// Die Suchreihenfolge ist die Priorität — Kante schlägt Mitte.
pub fn drop_zones(placements: &[PanelPlacement], dragging: &str) -> Vec<(Rect, String, DockEdge)> {
    let mut out = Vec::new();
    for pl in placements {
        if pl.panel == dragging {
            continue;
        }
        let r = pl.rect;
        let d = (r.w.min(r.h) * 0.28).clamp(24.0, 140.0);
        let bands = [
            (Rect::new(r.x, r.y, d, r.h), DockEdge::Left),
            (Rect::new(r.right() - d, r.y, d, r.h), DockEdge::Right),
            (Rect::new(r.x, r.y, r.w, d), DockEdge::Top),
            (Rect::new(r.x, r.bottom() - d, r.w, d), DockEdge::Bottom),
        ];
        for (z, e) in bands {
            out.push((z, pl.panel.clone(), e));
        }
        out.push((r, pl.panel.clone(), DockEdge::Center));
    }
    out
}

/// Zone unter dem Zeiger (Kanten zuerst — Center wird zuletzt gesucht).
pub fn drop_target_at(
    zones: &[(Rect, String, DockEdge)],
    p: [f32; 2],
) -> Option<(Rect, String, DockEdge)> {
    zones
        .iter()
        .find(|(r, _, _)| r.contains(p[0], p[1]))
        .cloned()
}

/// Rückmeldung während des Drags: feine Akzentkonturen über den
/// Kantenstreifen, Leuchtfüllung fürs aktive Ziel — dieselbe Sprache
/// wie UE5s Kompass, im eigenen Theme.
pub fn draw_drop_zones(
    ui: &mut Ui,
    zones: &[(Rect, String, DockEdge)],
    active: Option<Rect>,
    theme: &Theme,
) {
    let mut faint = theme.colors.accent;
    faint[3] = 0.45;
    let mut glow = theme.colors.accent;
    glow[3] = 0.28;
    for (r, _, e) in zones {
        if *e != DockEdge::Center {
            ui.draw.stroke(*r, 1.0, faint);
        }
    }
    if let Some(a) = active {
        ui.draw.rect(a, glow);
        ui.draw.stroke(a, 2.0, theme.colors.accent);
    }
}

/// Der Geister-Anhänger, der dem Zeiger folgt.
pub fn draw_drag_ghost(ui: &mut Ui, theme: &Theme, atlas: &FontAtlas, label: &str, p: [f32; 2]) {
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let w = atlas.measure(0, label, 0.0)[0].ceil() + theme.metrics.pad * 2.0;
    let r = Rect::new(p[0] + 10.0, p[1] + 6.0, w, line_h + theme.metrics.pad);
    ui.draw.rect(r, theme.colors.panel);
    ui.draw.stroke(r, 1.0, theme.colors.accent);
    ui.draw.text(
        atlas,
        0,
        label,
        r.x + theme.metrics.pad,
        r.y + theme.metrics.pad * 0.5,
        line_h,
        theme.colors.text,
    );
}

/// Farbe mit eigenem Alpha-Wert (0.0..1.0) — für Icon- und Blend-Töne.
fn dim_alpha(c: Rgba, a: f32) -> Rgba {
    [c[0], c[1], c[2], a]
}

/// Anzeigename einer Entity: Name-Component, sonst rohe Index-Form.
fn entity_name(ctx: &EditorContext, e: u32) -> String {
    ctx.call(
        "ecs.entity.get",
        json!({ "entity": e, "component": "Name" }),
    )
    .ok()
    .and_then(|v| v.get("wert")?.get("value")?.as_str().map(str::to_string))
    .unwrap_or_else(|| format!("Entity #{e}"))
}

/// Ist die Entity im Outliner sichtbar (Component `Visible`)? Fehlt
/// die Component, gilt die Welt-Wahrheit: unsichtbar nur, wenn sie
/// explizit gesetzt wurde.
fn out_sichtbar(ctx: &EditorContext, e: u32) -> bool {
    ctx.call(
        "ecs.entity.get",
        json!({ "entity": e, "component": "Visible" }),
    )
    .ok()
    .and_then(|v| v.get("wert")?.get("value")?.as_bool())
    .unwrap_or(true)
}

/// Das Auge in der Outliner-Zeile (Kiste UE2): Klick schaltet die
/// `Visible`-Component über die ecs-Türen — dieselben wie für die
/// Agentin (ADR-0007). Blendet die Welt die Entity aus, entfaellt sie
/// auch als Pick-Ziel (`level.pick`) — unsichtbar gilt auch fuer die
/// Maus.
fn out_auge(ui: &mut Ui, r: Rect, ctx: &EditorContext, st: &mut PanelState, e: u32) {
    let (hovered, clicked) = ui.clickable(&format!("outliner/auge/{e}"), r);
    let sichtbar = out_sichtbar(ctx, e);
    let farbe = if !sichtbar {
        ui.theme.colors.text_dim
    } else if hovered {
        ui.theme.colors.text
    } else {
        dim_alpha(ui.theme.colors.text, 0.66)
    };
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
    let (hw, hb) = (r.w * 0.34, r.h * 0.21);
    let (links, rechts) = (cx - hw * 1.7, cx + hw * 1.7);
    for ky in [cy - hb, cy + hb] {
        ui.draw.line(links, ky, cx, cy - hb, 1.0, farbe);
        ui.draw.line(cx, cy + hb, rechts, ky, 1.0, farbe);
    }
    ui.draw.stroke(
        Rect::new(cx - hw, cy - hb * 1.25, hw * 2.0, hb * 2.5),
        1.0,
        farbe,
    );
    if !sichtbar {
        ui.draw.line(links, cy + hb, rechts, cy - hb, 1.2, farbe);
    }
    if clicked {
        entity_sicht_setzen(ctx, st, e, !sichtbar);
    }
}

/// Filtert Entities gegen den Suchtext: Name oder rohe Index-Form,
/// case-insensitiv (Kiste UE2 — UE-Parallele zum Suchfeld oben).
fn filter_sichtbar(ctx: &EditorContext, ids: &[u32], suche: &str) -> Vec<u32> {
    if suche.trim().is_empty() {
        return ids.to_vec();
    }
    let filt = suche.trim().to_lowercase();
    ids.iter()
        .copied()
        .filter(|e| entity_name(ctx, *e).to_lowercase().contains(&filt))
        .collect()
}

/// Outliner: Entity-Liste über `ecs.entities`, Klick selektiert über
/// `editor.selection.set`. Kiste UE2 nach dem Vorbild von UE: Suchfeld
/// oben (filtert live am Namen) und ein Auge pro Zeile (blendet über
/// die `Visible`-Component aus — inklusive Pick-Pass).
pub fn draw_outliner(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    // Suchfeld (UE: oben im Outliner, live ueber dem Namen filternd).
    let mut y = body.y + pad * 0.5;
    let suche_feld = Rect::new(body.x + pad, y, (body.w - pad * 2.0).max(40.0), row * 0.9);
    ui.text_field("outliner/suche", suche_feld, &mut st.out_suche);
    let trenn = body.x + pad;
    ui.draw.line(
        trenn,
        y + row * 0.9 + 2.0,
        body.right() - pad,
        y + row * 0.9 + 2.0,
        1.0,
        theme.colors.border,
    );
    y += row * 0.9 + 5.0;

    let liste = Rect::new(body.x, y, body.w, (body.bottom() - y).max(0.0));
    let entities: Vec<u32> = ctx
        .call("ecs.entities", json!({}))
        .ok()
        .and_then(|v| v.get("entities")?.as_array().cloned())
        .map(|a| {
            a.iter()
                .filter_map(|e| e.as_u64().map(|x| x as u32))
                .collect()
        })
        .unwrap_or_default();
    let sichtbar = filter_sichtbar(ctx, &entities, &st.out_suche);
    if sichtbar.is_empty() {
        let line_h = atlas.measure(0, "Ag", 0.0)[1];
        let hinweis = if entities.is_empty() {
            "—"
        } else {
            "kein Treffer"
        };
        ui.draw.text(
            atlas,
            0,
            hinweis,
            body.x + pad,
            liste.y + pad,
            line_h,
            theme.colors.text_dim,
        );
        return;
    }
    let content_h = sichtbar.len() as f32 * row;
    let off = ui.scroll("outliner/scroll", liste, content_h);
    ui.draw.push_clip(liste);
    for (i, e) in sichtbar.iter().enumerate() {
        let name = entity_name(ctx, *e);
        let r = Rect::new(
            body.x,
            liste.y + i as f32 * row - off,
            (body.w - 5.0).max(0.0),
            row,
        );
        // Auge links (UE: erst Icon, dann Name); ausgeblendete Namen
        // sind zusätzlich getönt.
        let auge = Rect::new(
            r.x + pad * 0.5,
            r.y + (row * 0.2).max(0.0),
            row * 0.6,
            row * 0.6,
        );
        let text = Rect::new(
            auge.right() + pad * 0.5,
            r.y,
            r.right() - auge.right() - pad,
            r.h,
        );
        if ui.selectable(
            &format!("outliner/{e}"),
            text,
            &name,
            st.selected == Some(*e),
        ) {
            st.selected = Some(*e);
            st.edits.clear();
            let _ = ctx.call("editor.selection.set", json!({ "ids": [e] }));
        }
        if !out_sichtbar(ctx, *e) {
            // Getönte Wiederholung über der Auswahl: das Auge sagt,
            // was mit der Entity los ist, auch bei Auswahl.
            ui.draw.rect(r, dim_alpha(theme.colors.panel, 0.55));
            let line_h = atlas.measure(0, "Ag", 0.0)[1];
            ui.draw.text(
                atlas,
                0,
                &name,
                text.x,
                text.y + ((text.h - line_h) * 0.5).max(0.0),
                line_h,
                theme.colors.text_dim,
            );
        }
        out_auge(ui, auge, ctx, st, *e);
        // Rechtsklick (Kiste UE10): das Menü kennt die Fläche — es
        // bietet Auswahl, Auge und Inspector zu, jede Tat durch eine
        // vorhandene Tür.
        if ui.rechts_klick(r) {
            let sichtbar = out_sichtbar(ctx, *e);
            let gewaehlt = st.selected == Some(*e);
            let mut entfallen = KontextEintrag::tat(
                theme.label("kontext.auswahl_aufheben").to_string(),
                json!({ "tuer": "editor.selection.clear", "args": {} }),
            );
            entfallen.erlaubt = gewaehlt;
            st.kontext = Some(KontextMenue {
                x: r.x + 4.0,
                y: r.bottom(),
                neu: true,
                flaeche: format!("outliner/{e}"),
                eintraege: vec![
                    KontextEintrag::marke(
                        theme.label("kontext.auswaehlen").to_string(),
                        gewaehlt,
                        json!({ "panel": "outliner.waehle", "entity": e }),
                    ),
                    entfallen,
                    KontextEintrag::trennung(),
                    KontextEintrag::tat(
                        theme
                            .label(if sichtbar {
                                "kontext.ausblenden"
                            } else {
                                "kontext.einblenden"
                            })
                            .to_string(),
                        json!({ "panel": "outliner.sicht", "entity": e, "sichtbar": !sichtbar }),
                    ),
                    KontextEintrag::tat(
                        theme.label("kontext.inspizieren").to_string(),
                        json!({ "panel": "outliner.insp", "entity": e }),
                    ),
                ],
                ..Default::default()
            });
        }
    }
    ui.draw.pop_clip();
}

/// Inspector: Komponenten der selektierten Entity aus
/// `ecs.entity.components` + `ecs.entity.get`; das Name-Feld ist über
/// `ecs.entity.set` editierbar.
pub fn draw_inspector(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let Some(e) = st.selected else {
        let line_h = atlas.measure(0, "Ag", 0.0)[1];
        ui.draw.text(
            atlas,
            0,
            "—",
            body.x + theme.metrics.pad,
            body.y + theme.metrics.pad,
            line_h,
            theme.colors.text_dim,
        );
        return;
    };
    let comps: Vec<String> = ctx
        .call("ecs.entity.components", json!({ "entity": e }))
        .ok()
        .and_then(|v| v.get("components")?.as_array().cloned())
        .map(|a| {
            a.iter()
                .filter_map(|c| c.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let mut y = body.y + pad * 0.5;
    ui.draw.push_clip(body);
    // Kopfzeile (Kiste UE3): Entity-Name fett, dahinter die Zahl der
    // Komponenten — wie die Klassenzeile über den UE-Details.
    {
        let titel = entity_name(ctx, e);
        let ty = y;
        ui.draw.text(
            atlas,
            1,
            &titel,
            body.x + pad,
            ty,
            line_h,
            theme.colors.text,
        );
        let nam_w = atlas.measure(1, &titel, 0.0)[0];
        let hinweis = format!("{} Komponenten", comps.len());
        ui.draw.text(
            atlas,
            0,
            &hinweis,
            body.x + pad + nam_w + 8.0,
            ty,
            line_h,
            theme.colors.text_dim,
        );
        y += line_h + pad * 0.5;
    }
    for comp in &comps {
        if y > body.bottom() {
            break;
        }
        let hr = Rect::new(body.x + 1.0, y, (body.w - 2.0).max(0.0), row);
        let open = ui.header(&format!("insp/{e}/{comp}"), hr, comp);
        y += row;
        if !open {
            continue;
        }
        let wert = ctx
            .call("ecs.entity.get", json!({ "entity": e, "component": comp }))
            .ok()
            .and_then(|v| v.get("wert").cloned());
        let Some(wert) = wert else { continue };
        // Die Vorgabe des Typs (Kiste UE3): Ziel der Reset-Pfeile —
        // geholt durch dieselbe Tür, die auch die Agentin sähe.
        let def: Option<Value> = ctx
            .call("ecs.component.default", json!({ "component": comp }))
            .ok()
            .and_then(|v| v.get("wert").cloned());
        if comp == "Name" {
            // Editierbares Namensfeld — Commit pro Änderung über die
            // Capability (kein direkter Welt-Zugriff).
            let key = format!("{e}/{comp}/value");
            let cur = wert
                .get("value")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let buf = st.edits.entry(key).or_insert(cur);
            let fr = Rect::new(body.x + pad * 2.0, y, (body.w - pad * 4.0).max(40.0), row);
            if ui.text_field(&format!("insp/{e}/name/value"), fr, buf) {
                let _ = ctx.call(
                    "ecs.entity.set",
                    json!({ "entity": e, "component": "Name", "wert": { "value": buf } }),
                );
            }
            y += row + pad * 0.5;
        } else {
            // Zahlenblätter sind direkt editierbar: Klick ins Feld
            // schreibt Text, Ziehen am Namen scrubbt den Wert horizontal
            // (Shift = ×10 schnell, Strg = ×10 fein — wie im UE5-
            // Referenz-Editor). Alles andere erscheint als JSON-Zeile.
            // Geschrieben wird ausschließlich über `ecs.entity.set`.
            match &wert {
                Value::Object(map) => {
                    let label_w = (body.w * 0.45).max(70.0);
                    for (k, v) in map {
                        if y > body.bottom() {
                            break;
                        }
                        match v {
                            Value::Number(n) => {
                                y = number_row(
                                    ui,
                                    atlas,
                                    body,
                                    y,
                                    label_w,
                                    row,
                                    pad,
                                    e,
                                    comp,
                                    k,
                                    k,
                                    None,
                                    &Value::Number(n.clone()),
                                    &wert,
                                    def.as_ref(),
                                    ctx,
                                    st,
                                );
                            }
                            Value::Array(a) if !a.is_empty() && a.iter().all(Value::is_number) => {
                                // Drei Zahlen = ein Vektor: UE-Zeilen mit
                                // gefärbtem Achsenbuchstaben X/Y/Z.
                                let achsen: [Option<char>; 3] = [Some('X'), Some('Y'), Some('Z')];
                                for (i, n) in a.iter().enumerate() {
                                    let path = format!("{k}[{i}]");
                                    let achse = if a.len() == 3 {
                                        achsen.get(i).copied().flatten()
                                    } else {
                                        None
                                    };
                                    y = number_row(
                                        ui,
                                        atlas,
                                        body,
                                        y,
                                        label_w,
                                        row,
                                        pad,
                                        e,
                                        comp,
                                        &path,
                                        k,
                                        achse,
                                        n,
                                        &wert,
                                        def.as_ref(),
                                        ctx,
                                        st,
                                    );
                                }
                            }
                            other => {
                                let line = format!("{k}: {}", summarize(other));
                                ui.draw.text(
                                    atlas,
                                    0,
                                    &line,
                                    body.x + pad * 2.0,
                                    y,
                                    line_h,
                                    theme.colors.text_dim,
                                );
                                y += line_h + 2.0;
                            }
                        }
                    }
                    y += pad * 0.5;
                }
                Value::Number(n) => {
                    let label_w = (body.w * 0.45).max(70.0);
                    y = number_row(
                        ui,
                        atlas,
                        body,
                        y,
                        label_w,
                        row,
                        pad,
                        e,
                        comp,
                        "value",
                        comp,
                        None,
                        &Value::Number(n.clone()),
                        &wert,
                        def.as_ref(),
                        ctx,
                        st,
                    );
                    y += pad * 0.5;
                }
                other => {
                    let line = summarize(other);
                    ui.draw.text(
                        atlas,
                        0,
                        &line,
                        body.x + pad * 2.0,
                        y,
                        line_h,
                        theme.colors.text_dim,
                    );
                    y += line_h + 2.0;
                    y += pad * 0.5;
                }
            }
        }
    }
    ui.draw.pop_clip();
}

/// Place Actors (Kiste UE4, nach dem UE-Vorbild): eine suchbare Liste
/// der Grundform-Klassen. Ein Klick stellt die Form über
/// `scene.grundform` ins Blatt — genau die Tür, die auch die Agentin
/// nähme; das Ergebnis wandert in die Konsole.
pub fn draw_place_actors(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let mut y = body.y + pad * 0.5;
    ui.text_field(
        "place/suche",
        Rect::new(body.x + pad, y, (body.w - pad * 2.0).max(40.0), row * 0.9),
        &mut st.pla_suche,
    );
    y += row * 0.9 + 5.0;
    ui.draw.push_clip(body);
    let suche = st.pla_suche.trim().to_lowercase();
    const KLASSEN: [(&str, &str); 9] = [
        ("Box", "box"),
        ("Kugel", "sphere"),
        ("Zylinder", "cylinder"),
        ("Kegel", "cone"),
        ("Kapsel", "capsule"),
        ("Ring", "torus"),
        ("Ebene", "plane"),
        ("Rechteck", "rect"),
        ("Kreis", "circle"),
    ];
    for (label, art) in KLASSEN {
        if y > body.bottom() {
            break;
        }
        if !suche.is_empty()
            && !label.to_lowercase().contains(&suche)
            && !art.contains(suche.as_str())
        {
            continue;
        }
        let r = Rect::new(body.x + pad, y, (body.w - pad * 2.0).max(40.0), row);
        if ui.button(&format!("place/{art}"), r, label) {
            match ctx.call("scene.grundform", json!({ "art": art })) {
                Ok(v) => st.log(format!("place {art} → {}", summarize(&v))),
                Err(e) => st.log(format!("place {art} FEHLER: {e}")),
            }
        }
        y += row + 2.0;
    }
    ui.draw.pop_clip();
}

/// Content Browser (Kiste UE4, nach dem UE-Vorbild): die Bibliothek
/// des offenen Blatts aus `asset.liste` — Modelle mit Dreieck-Zahl und
/// die Dateien, die sie beigesteuert haben. Ein Klick auf ein Modell
/// stellt es über `scene.spawn` ins Blatt; ohne Projekt meldet das
/// Panel ehrlich Leere.
pub fn draw_content_browser(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let mut y = body.y + pad * 0.5;
    ui.text_field(
        "content/suche",
        Rect::new(body.x + pad, y, (body.w - pad * 2.0).max(40.0), row * 0.9),
        &mut st.con_suche,
    );
    y += row * 0.9 + 5.0;
    ui.draw.push_clip(body);
    let Ok(daten) = ctx.call("asset.liste", json!({})) else {
        ui.draw.text(
            atlas,
            0,
            "kein Projekt — Bibliothek leer",
            body.x + pad,
            y,
            line_h,
            theme.colors.text_dim,
        );
        ui.draw.pop_clip();
        return;
    };
    let suche = st.con_suche.trim().to_lowercase();
    let treffer = |t: &str| suche.is_empty() || t.to_lowercase().contains(&suche);
    ui.draw.text(
        atlas,
        1,
        "Modelle",
        body.x + pad,
        y,
        line_h,
        theme.colors.text,
    );
    y += line_h + 2.0;
    if let Some(liste) = daten["netze"].as_array() {
        for m in liste {
            let nummer = m["id"].as_u64().unwrap_or(0);
            let name = m["name"].as_str().unwrap_or("").to_string();
            let text = if name.is_empty() {
                format!("#{nummer}")
            } else {
                name
            };
            if !treffer(&text) && !treffer(&format!("#{nummer}")) {
                continue;
            }
            if y > body.bottom() {
                break;
            }
            let r = Rect::new(body.x + 2.0, y, (body.w - 4.0).max(0.0), row);
            let (hover, geklickt) = ui.clickable(&format!("content/spawn/{nummer}"), r);
            if hover {
                ui.draw.rect(r, theme.colors.hover);
            }
            let ty = y + (row - line_h) * 0.5;
            ui.draw
                .text(atlas, 0, &text, body.x + pad, ty, line_h, theme.colors.text);
            let hinweis = format!("{} Dreiecke", m["dreiecke"].as_u64().unwrap_or(0));
            let hw = atlas.measure(0, &hinweis, 0.0)[0];
            ui.draw.text(
                atlas,
                0,
                &hinweis,
                body.right() - pad - hw,
                ty,
                line_h,
                theme.colors.text_dim,
            );
            if geklickt {
                match ctx.call("scene.spawn", json!({ "netz": nummer })) {
                    Ok(v) => st.log(format!("spawn #{nummer} → {}", summarize(&v))),
                    Err(e) => st.log(format!("spawn #{nummer} FEHLER: {e}")),
                }
            }
            // Rechtsklick (Kiste UE10): Asset-Fläche — einsetzen über
            // dieselbe Tür wie der Zeilen-Klick.
            if ui.rechts_klick(r) {
                st.kontext = Some(KontextMenue {
                    x: r.x + 4.0,
                    y: r.bottom(),
                    neu: true,
                    flaeche: format!("content/spawn/{nummer}"),
                    eintraege: vec![KontextEintrag::tat(
                        theme.label("kontext.spawn").to_string(),
                        json!({ "tuer": "scene.spawn", "args": { "netz": nummer } }),
                    )],
                    ..Default::default()
                });
            }
            y += row;
        }
    }
    y += pad * 0.5;
    ui.draw.text(
        atlas,
        1,
        "Quellen",
        body.x + pad,
        y,
        line_h,
        theme.colors.text,
    );
    y += line_h + 2.0;
    if let Some(liste) = daten["quellen"].as_array() {
        for q in liste {
            let pfad = q["pfad"].as_str().unwrap_or("").to_string();
            if !treffer(&pfad) {
                continue;
            }
            if y > body.bottom() {
                break;
            }
            let qr = Rect::new(body.x + 2.0, y, (body.w - 4.0).max(0.0), line_h + 2.0);
            ui.draw.text(
                atlas,
                0,
                &pfad,
                body.x + pad,
                y,
                line_h,
                theme.colors.text_dim,
            );
            // Rechtsklick (Kiste UE10): Quellen-Fläche — laden durch
            // die Tür `asset.lade`, dieselbe wie die Import-Zeile.
            if ui.rechts_klick(qr) {
                st.kontext = Some(KontextMenue {
                    x: qr.x + 4.0,
                    y: qr.bottom(),
                    neu: true,
                    flaeche: "content/quelle".to_string(),
                    eintraege: vec![KontextEintrag::tat(
                        theme.label("kontext.laden").to_string(),
                        json!({ "tuer": "asset.lade", "args": { "pfad": pfad.clone() } }),
                    )],
                    ..Default::default()
                });
            }
            y += line_h + 2.0;
        }
    }
    ui.draw.pop_clip();
}

/// Eine direkt editierbare Zahlenzeile (Kiste UE3, nach dem Vorbild der
/// UE-Details): sichtbares Label links (Vektoren mit gefärbtem
/// Achsenbuchstabe X/Y/Z), ein Reset-Pfeil zwischen Label und Feld,
/// sobald der Wert von der Vorgabe des Typs abweicht, rechts das
/// Eingabefeld. Ziehen am Label scrubbt horizontal (Shift = ×10 schnell,
/// Strg = ×10 fein). Geschrieben wird ausschließlich über
/// `ecs.entity.set`.
#[allow(clippy::too_many_arguments)]
fn number_row(
    ui: &mut Ui,
    atlas: &FontAtlas,
    body: Rect,
    y: f32,
    label_w: f32,
    row: f32,
    pad: f32,
    e: u32,
    comp: &str,
    path: &str,
    k_anz: &str,
    achse: Option<char>,
    leaf: &Value,
    wert: &Value,
    def: Option<&Value>,
    ctx: &EditorContext,
    st: &mut PanelState,
) -> f32 {
    let theme = ui.theme;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let is_int = leaf.is_i64() || leaf.is_u64();
    let step = if is_int { 0.05 } else { scrub_step(comp, path) };
    // Vorgabe-Blatt für diesen Pfad: Abweichung zeigt den Reset-Pfeil.
    let soll = def
        .and_then(|d| default_leaf(d, path))
        .filter(|d| number_abweichung(leaf, d));
    let reset_breite = if soll.is_some() { 20.0 } else { 0.0 };
    let lr = Rect::new(
        body.x + 4.0,
        y,
        (label_w - 6.0 - reset_breite).max(30.0),
        row,
    );
    let s = ui.scrub(&format!("scrub/{e}/{comp}/{path}"), lr, step);
    // Label: Achsenbuchstabe in Achsenfarbe, dann der Eigenschaftsname
    // gedimmt (UE: Location-Zeilen mit X/Y/Z).
    let ty = y + ((row - line_h) * 0.5).max(0.0);
    let mut tx = lr.x + pad * 0.5;
    if let Some(a) = achse {
        let buchstabe = a.to_string();
        ui.draw
            .text(atlas, 0, &buchstabe, tx, ty, line_h, achsen_farbe(a));
        tx += atlas.measure(0, &buchstabe, 0.0)[0] + 5.0;
    }
    ui.draw
        .text(atlas, 0, k_anz, tx, ty, line_h, theme.colors.text_dim);
    // Reset-Pfeil: Klick schreibt das Vorgabe-Blatt durch dieselbe Tür.
    if let Some(soll) = &soll {
        let side = (row * 0.72).min(14.0);
        let ar = Rect::new(lr.right() + 3.0, y + (row - side) * 0.5, side, side);
        let (hovered, geklickt) = ui.clickable(&format!("insp/reset/{e}/{comp}/{path}"), ar);
        let farbe = if hovered {
            theme.colors.text
        } else {
            theme.colors.text_dim
        };
        reset_pfeil(ui, ar, farbe);
        if geklickt {
            let int_ziel = soll.is_i64() || soll.is_u64();
            let text = leaf_text(soll);
            let _ = ctx.call(
                "ecs.entity.set",
                json!({ "entity": e, "component": comp,
                    "wert": patched_value(wert, path, &text, int_ziel) }),
            );
            // Puffer verwerfen: nächste Zeile liest den neuen Blattwert.
            st.edits.remove(&format!("{e}/{comp}/{path}"));
        }
    }
    let key = format!("{e}/{comp}/{path}");
    if !st.edits.contains_key(&key) {
        st.edits.insert(key.clone(), leaf_text(leaf));
    }
    let mut buf = st.edits.get(&key).cloned().unwrap_or_default();
    let vorher = buf.clone();
    let mut touched = false;
    if s.dragging || s.ended {
        let base = buf
            .trim()
            .parse::<f64>()
            .unwrap_or_else(|_| leaf.as_f64().unwrap_or(0.0));
        buf = fmt_leaf(is_int, base + f64::from(s.delta));
        touched = true;
    }
    // Wie im UE5-Referenz-Editor: während des Zerrns behält die Zelle
    // ihren alten Text, der live-Wert steht in einem Kästchen unter
    // der Zeile; fest geschrieben wird erst mit dem Loslassen.
    if s.dragging {
        st.scrub = Some((buf.clone(), [lr.right() + 2.0, y + row + 3.0]));
    } else if s.ended {
        st.scrub = None;
    }
    let fx = lr.right() + reset_breite + 4.0;
    let fr = Rect::new(fx, y, (body.right() - pad - fx).max(40.0), row);
    let mut shown = if s.dragging { vorher } else { buf.clone() };
    if ui.text_field(&format!("insp/{e}/{comp}/{path}"), fr, &mut shown) {
        touched = true;
        buf = shown;
    }
    if touched && buf.trim().parse::<f64>().is_ok() {
        let _ = ctx.call(
            "ecs.entity.set",
            json!({ "entity": e, "component": comp, "wert": patched_value(wert, path, &buf, is_int) }),
        );
    }
    st.edits.insert(key, buf);
    y + row + 2.0
}

/// Farbcodierung der Achsen wie in UE: X rot, Y grün, Z blau.
fn achsen_farbe(a: char) -> Rgba {
    match a {
        'X' => [0.86, 0.35, 0.35, 1.0],
        'Y' => [0.45, 0.78, 0.42, 1.0],
        _ => [0.42, 0.56, 0.92, 1.0],
    }
}

/// Vorgabe-Blatt für einen Zeilenpfad — dieselbe Zerlegung wie
/// `patched_value`, nur lesend auf der Vorgabe.
fn default_leaf(def: &Value, path: &str) -> Option<Value> {
    let (k, idx) = split_leaf(path);
    match (def, idx) {
        (Value::Object(o), None) => o.get(k).cloned(),
        (Value::Object(o), Some(i)) => o.get(k)?.as_array()?.get(i).cloned(),
        (Value::Number(_), _) => Some(def.clone()),
        _ => None,
    }
}

/// Weicht ein Zahlenblatt von der Vorgabe ab (kleine Toleranz)?
fn number_abweichung(ist: &Value, soll: &Value) -> bool {
    match (ist.as_f64(), soll.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() > 1e-6,
        _ => false,
    }
}

/// Der kleine Kreis-pfeil hinter dem Label (UE: „Wert zurücksetzen") —
/// als Linienzug: offener Kreis mit Kopf.
fn reset_pfeil(ui: &mut Ui, r: Rect, farbe: Rgba) {
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
    let rad = (r.w.min(r.h) * 0.36).max(3.0);
    // Kreis in acht Achteln, das obere rechte bleibt offen (Pfeil-Ende).
    let pkt = |a: f32| [cx + rad * a.cos(), cy + rad * a.sin()];
    let mut vorher = pkt(std::f32::consts::PI * 0.25);
    for i in 1..8 {
        let p = pkt(std::f32::consts::PI * 0.25 + i as f32 * std::f32::consts::FRAC_PI_4);
        ui.draw.line(vorher[0], vorher[1], p[0], p[1], 1.0, farbe);
        vorher = p;
    }
    // Pfeilkopf am offenen Ende: zwei kurze Schenkel nach innen.
    let spitz = pkt(std::f32::consts::PI * 0.25);
    ui.draw.line(
        spitz[0],
        spitz[1],
        spitz[0] - 3.5,
        spitz[1] - 2.0,
        1.0,
        farbe,
    );
    ui.draw.line(
        spitz[0],
        spitz[1],
        spitz[0] + 1.5,
        spitz[1] - 3.5,
        1.0,
        farbe,
    );
}

/// Scrub-Tempo je Eigenschaftsfamilie (Welt-Einheiten pro Pixel).
fn scrub_step(comp: &str, path: &str) -> f32 {
    if comp == "Transform" {
        if path.starts_with("rotation") {
            0.25
        } else {
            0.01
        }
    } else {
        0.01
    }
}

/// Anzeigetext eines Zahlenblatts („9" statt „9.0").
fn leaf_text(v: &Value) -> String {
    if v.is_i64() || v.is_u64() {
        v.as_i64().map(|i| i.to_string()).unwrap_or_default()
    } else {
        fmt_num(v.as_f64().unwrap_or(0.0))
    }
}

/// Kürzeste lesbare Darstellung: ganze Zahlen ohne Nachkomma-Null,
/// auf f32 gerundet (die Welt speichert float32 — kein „1.2000000476").
fn fmt_num(v: f64) -> String {
    let f = v as f32;
    if f.abs() < 1e15 && (f as f64 - f.round() as f64).abs() < 1e-9 {
        (f.round() as i64).to_string()
    } else {
        f.to_string()
    }
}

fn fmt_leaf(is_int: bool, v: f64) -> String {
    if is_int {
        (v.round() as i64).to_string()
    } else {
        fmt_num(v)
    }
}

/// Zerlegt „translation[1]" in („translation", Some(1)) bzw. „k" in („k", None).
fn split_leaf(path: &str) -> (&str, Option<usize>) {
    if let Some(rest) = path.strip_suffix(']') {
        if let Some(b) = rest.rfind('[') {
            if let Ok(i) = rest[b + 1..].parse() {
                return (&rest[..b], Some(i));
            }
        }
    }
    (path, None)
}

/// Setzt ein gescrubbeltes oder getipptes Zahlenblatt in eine Kopie des
/// Component-JSON — so bleibt `ecs.entity.set` der einzige Schreibweg.
fn patched_value(wert: &Value, path: &str, text: &str, is_int: bool) -> Value {
    let n: f64 = text.trim().parse().unwrap_or(0.0);
    let leaf = if is_int {
        json!(n.round() as i64)
    } else {
        json!(n)
    };
    let (k, idx) = split_leaf(path);
    let mut out = wert.clone();
    match (&mut out, idx) {
        (Value::Object(o), None) => {
            o.insert(k.to_string(), leaf);
        }
        (Value::Object(o), Some(i)) => {
            if let Some(a) = o.get_mut(k).and_then(Value::as_array_mut) {
                if i < a.len() {
                    a[i] = leaf;
                }
            }
        }
        (Value::Number(_), _) => out = leaf,
        _ => {}
    }
    out
}

/// Konsole: Log-Puffer + Kommandozeile. Enter (über `input.enter`)
/// führt die Zeile als `capability {json}` aus.
pub fn draw_console(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    input: &UiInput,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    // Kommandozeile unten, Log darüber.
    let cmd_r = Rect::new(
        body.x + pad,
        body.bottom() - row - pad,
        (body.w - pad * 2.0).max(10.0),
        row,
    );
    let log_r = Rect::new(
        body.x,
        body.y,
        body.w,
        (cmd_r.y - body.y - pad * 0.5).max(0.0),
    );

    let content_h = st.log.len() as f32 * (line_h + 2.0);
    let off = ui.scroll("console/scroll", log_r, content_h);
    ui.draw.push_clip(log_r);
    for (i, line) in st.log.iter().rev().enumerate() {
        // Neueste oben — Rollende-Ansicht ohne Auto-Scroll-Zustand.
        let y = log_r.y + i as f32 * (line_h + 2.0) - off;
        if y > log_r.bottom() {
            continue;
        }
        ui.draw.text(
            atlas,
            0,
            line,
            log_r.x + pad,
            y,
            line_h,
            theme.colors.text_dim,
        );
    }
    ui.draw.pop_clip();

    let mut buf = st.cmdline.clone();
    ui.text_field("console/cmd", cmd_r, &mut buf);
    if input.enter && !buf.is_empty() {
        exec_line(ctx, st, &buf);
        buf.clear();
    }
    st.cmdline = buf;
}

/// Eine Kommandozeile ausführen: `capability [json]`.
fn exec_line(ctx: &EditorContext, st: &mut PanelState, line: &str) {
    let (name, rest) = match line.find(char::is_whitespace) {
        Some(i) => (&line[..i], line[i..].trim()),
        None => (line, ""),
    };
    let args: Value = if rest.is_empty() {
        json!({})
    } else {
        match serde_json::from_str(rest) {
            Ok(v) => v,
            Err(e) => {
                st.log(format!("argumente: {e}"));
                return;
            }
        }
    };
    run_command(
        ctx,
        st,
        &Command {
            id: name.to_string(),
            capability: name.to_string(),
            args,
            separator: false,
            submenu: Vec::new(),
            check: None,
        },
    );
}

/// Assistant-Dock: Einstieg für den KI-Assistenten (M4 P2). In P1 ein
/// ehrlicher Platzhalter mit Eingabefeld — die Anfrage landet in der
/// Konsole, ein Provider ist noch nicht verbunden.
pub fn draw_assistant(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    input: &UiInput,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    ui.draw.text(
        atlas,
        0,
        "KI-Assistent: noch kein Provider verbunden (M4 P2).",
        body.x + pad,
        body.y + pad,
        line_h,
        theme.colors.text_dim,
    );
    let mut buf = st.assistant_line.clone();
    let fr = Rect::new(
        body.x + pad,
        body.bottom() - row - pad,
        (body.w - pad * 2.0).max(10.0),
        row,
    );
    ui.text_field("assistant/input", fr, &mut buf);
    if input.enter && !buf.is_empty() {
        st.log(format!("assistant → {buf}"));
        buf.clear();
    }
    st.assistant_line = buf;
}

/// Level-Panel (Box M): Raster-Knöpfe und Szenen-Aktionen — jede Tat
/// geht durch eine `level.*`-Capability, dieselbe Tür wie für die
/// Agentin (ADR-0001, ADR-0007).
fn trim_real(v: f64) -> String {
    if v == v.trunc() {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

pub fn draw_level(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let data = ctx.call("level.get", json!({})).unwrap_or(Value::Null);

    let acts: [(&str, &str, Value); 8] = [
        ("level.snap.off", "level.snap.set", json!({ "pos": 0.0 })),
        ("level.snap.half", "level.snap.set", json!({ "pos": 0.5 })),
        ("level.snap.one", "level.snap.set", json!({ "pos": 1.0 })),
        ("level.action.dup", "level.duplicate", json!({})),
        (
            "level.action.array",
            "level.array",
            json!({ "anzahl": 5, "delta": [1.0, 0.0, 0.0] }),
        ),
        ("level.action.delete", "level.delete", json!({})),
        ("level.action.pick", "level.pick", json!({})),
        ("level.action.pickrect", "level.pick.rect", json!({})),
    ];
    let mut ax = body.x + pad;
    let ay = body.y + pad;
    for (key, cap, args) in &acts {
        let label = theme.label(key);
        let w = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        if ax + w > body.right() - pad {
            break;
        }
        if ui.button(key, Rect::new(ax, ay, w, row), label) {
            match ctx.call(cap, args.clone()) {
                Ok(v) => st.log(format!("{cap} → {}", summarize(&v))),
                Err(e) => st.log(format!("{cap} FEHLER: {e}")),
            }
        }
        ax += w + pad * 0.5;
    }

    // Statuszeile: Raster, Auswahl, Entities — Zahlen aus der Registry.
    let grid = data.get("snap_pos").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let rot = data.get("snap_rot").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let auswahl = data
        .get("ausgewählt")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let ents = data.get("entitäten").and_then(|v| v.as_u64()).unwrap_or(0);
    let stats = format!(
        "Raster {} × {}° · Auswahl {auswahl} · Entitäten {ents}",
        trim_real(grid),
        trim_real(rot)
    );
    ui.draw.text(
        atlas,
        0,
        &stats,
        body.x + pad,
        ay + row + pad * 0.5,
        line_h,
        theme.colors.text_dim,
    );

    // Kiste UE29: Lichterschein — darunter die fünf `cluster.*`-Türen
    // des Beleuchtungs-Kästchens: das Panel zählt Szenenobjekte, das
    // Kästchen zählt, welche von hunderten Lichtern den Schirm treffen.
    // Jeder Knopf treibt seine Tür durch die Registry; der gemeldete
    // Stempel wandert ins gemeinsame Feld — zweimal gleiche Parameter,
    // derselbe Stempel.
    {
        #[allow(clippy::too_many_arguments)]
        fn clusterknopf(
            ui: &mut Ui,
            atlas: &FontAtlas,
            theme: &Theme,
            tuer: &str,
            rand: f32,
            y: f32,
            row: f32,
            pad: f32,
            ctx: &EditorContext,
            st: &mut PanelState,
        ) -> f32 {
            let k = theme.label(tuer);
            let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(rand - w, y, w, row), k) {
                cluster_dok_ausfuehren(ctx, st, tuer);
            }
            w
        }
        let mut y = ay + row + pad * 0.5 + line_h + pad;
        let fx = body.x + pad;
        let f = (body.w - pad * 2.0 - 130.0) / 3.0;
        let bx = body.right() - pad;
        ui.draw.text(
            atlas,
            0,
            "Dokument-Deck — Cluster",
            fx,
            y,
            line_h * 0.8,
            theme.colors.text_dim,
        );
        y += line_h + 1.0;
        // Zeile 1: Baustufe und Schirm — Treppe und Schwarm.
        if y + row <= body.bottom() - pad {
            cluster_feld(
                ui,
                atlas,
                fx,
                y,
                "browser",
                "Browser",
                &mut st.cluster_felder,
            );
            cluster_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "breit",
                "Breite",
                &mut st.cluster_felder,
            );
            cluster_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "hoch",
                "Höhe",
                &mut st.cluster_felder,
            );
            let w_s = clusterknopf(
                ui,
                atlas,
                theme,
                "cluster.schwarm",
                bx,
                y,
                row,
                pad,
                ctx,
                st,
            );
            clusterknopf(
                ui,
                atlas,
                theme,
                "cluster.stufe",
                bx - w_s - pad * 0.5,
                y,
                row,
                pad,
                ctx,
                st,
            );
            y += row + pad * 0.5;
        }
        // Zeile 2: Tiefenanker und Lichterzahl — die Aufnahme misst die
        // Belegungsdichte des Culls.
        if y + row <= body.bottom() - pad {
            cluster_feld(ui, atlas, fx, y, "nah", "Nah", &mut st.cluster_felder);
            cluster_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "fern",
                "Fern",
                &mut st.cluster_felder,
            );
            cluster_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "anzahl",
                "Anzahl",
                &mut st.cluster_felder,
            );
            clusterknopf(
                ui,
                atlas,
                theme,
                "cluster.aufnahme",
                bx,
                y,
                row,
                pad,
                ctx,
                st,
            );
            y += row + pad * 0.5;
        }
        // Zeile 3: das einzelne Pixel — Koordinaten und Scheibe.
        if y + row <= body.bottom() - pad {
            cluster_feld(ui, atlas, fx, y, "x", "X", &mut st.cluster_felder);
            cluster_feld(ui, atlas, fx + f + pad, y, "y", "Y", &mut st.cluster_felder);
            cluster_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "scheibe",
                "Scheibe",
                &mut st.cluster_felder,
            );
            clusterknopf(ui, atlas, theme, "cluster.pixel", bx, y, row, pad, ctx, st);
            y += row + pad * 0.5;
        }
        // Zeile 4: die Meldung und der Überlauf — was die Kappe kostet,
        // offen gelegt statt verschluckt.
        if y + row <= body.bottom() - pad {
            cluster_feld(
                ui,
                atlas,
                fx,
                y,
                "stempel",
                "Stempel — Meldung",
                &mut st.cluster_felder,
            );
            clusterknopf(
                ui,
                atlas,
                theme,
                "cluster.ueberlauf",
                bx,
                y,
                row,
                pad,
                ctx,
                st,
            );
        }
    }
}

/// Kiste UE20: die sieben Dokument-Türen der Sequenz, die das Deck des
/// Seq-Panels bedient — Spur anlegen und tilgen, Key setzen und
/// entfernen, Wert messen, Rezeptur übernehmen und Bild für Bild
/// backen. Die Türen, die das Panel schon lange treibt (`get`, `demo`,
/// `apply`, die Bibliotheks-Türen und `ai.direct`), stehen nicht darin.
pub const SEQ_DOK_TUEREN: &[&str] = &[
    "seq.track.add",
    "seq.track.remove",
    "seq.key.set",
    "seq.key.remove",
    "seq.sample",
    "seq.from_text",
    "seq.bake",
];

/// Kiste UE20: ein gerahmtes Feld des Decks aus der Gaben-Sammlung.
fn seq_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) -> f32 {
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    let benutzt = terrain_feld(ui, atlas, x, y, &format!("seq.{gabe}"), bes, &mut puffer);
    felder.insert(gabe.into(), puffer);
    benutzt
}

/// Kiste UE20: ein Zeitfeld als gleitende Zahl; leere oder krumme
/// Gaben scheitern offen im Protokoll.
fn seq_zeit(st: &PanelState, gabe: &str) -> Result<f64, String> {
    let text = st
        .seq_felder
        .get(gabe)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or(format!("Feld '{gabe}' fehlt"))?;
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .ok_or(format!("Feld '{gabe}' ist keine Zeit >= 0: {text}"))
}

/// Kiste UE20: das Deck baut für jede Seq-Tür die Gabe aus seinen
/// Feldern; fehlende Pflichtgaben scheitern offen, statt eine Tür durch
/// hohle Rede zu schleifen. Der Key-Wert ist freies JSON — was keine
/// gültige Gestalt hat, geht als Text in die Tür; die Rezeptur-Zeile
/// schreibt Zeilensprünge literal als `\n`.
pub fn seq_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let text = |k: &str| {
        st.seq_felder
            .get(k)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let spur = || text("spur").ok_or("Spurname (Feld 'spur') fehlt".to_string());
    match tuer {
        "seq.track.add" => {
            let art = text("art").ok_or("Spur-Art (Feld 'art') fehlt")?;
            let mut arg = json!({ "spur": spur()?, "art": art });
            if let Some(entity) = text("entity") {
                arg["entity"] = json!(entity
                    .parse::<u64>()
                    .map_err(|_| format!("Feld 'entity' ist keine Zahl: {entity}"))?);
            }
            Ok(arg)
        }
        "seq.track.remove" => Ok(json!({ "spur": spur()? })),
        "seq.key.set" => {
            let wert = text("wert").ok_or("Key-Wert (Feld 'wert') fehlt")?;
            let wert = serde_json::from_str(&wert).unwrap_or(Value::String(wert));
            Ok(json!({
                "spur": spur()?,
                "t": seq_zeit(st, "t")?,
                "wert": wert,
            }))
        }
        "seq.key.remove" | "seq.sample" => Ok(json!({
            "spur": spur()?,
            "t": seq_zeit(st, "t")?,
        })),
        "seq.from_text" => {
            let rezept = text("rezept").ok_or("Rezeptur (Feld 'rezept') fehlt")?;
            Ok(json!({ "text": rezept.replace(r"\n", "\n") }))
        }
        "seq.bake" => {
            let aus = text("aus").ok_or("Zielordner (Feld 'aus') fehlt")?;
            let mut arg = json!({ "aus": aus });
            if let Some(fps) = text("fps") {
                arg["fps"] = json!(fps
                    .parse::<f64>()
                    .ok()
                    .filter(|v| *v >= 1.0)
                    .ok_or(format!("Feld 'fps' ist keine Zahl >= 1: {fps}"))?);
            }
            Ok(arg)
        }
        other => Err(format!("unbekannte Deck-Tür: {other}")),
    }
}

/// Kiste UE16/UE17/UE18/UE19/UE20: derselbe Ausführ-Weg für Klick und
/// Test — die Tat geht durch die Tür und meldet in die Konsole.
fn seq_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match seq_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// Sequenzer-Panel (Box N): Demo-Rezeptur und Wiedergabe-Anker — jede
/// Tat geht durch eine `seq.*`-Capability, dieselbe Tür wie für die
/// Agentin (ADR-0001, ADR-0007).
pub fn draw_seq(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let data = ctx.call("seq.get", json!({})).unwrap_or(Value::Null);
    let dauer = data["dauer"].as_f64().unwrap_or(0.0);

    let acts: [(&str, &str, Value); 4] = [
        ("seq.action.demo", "seq.demo", json!({})),
        ("seq.action.start", "seq.apply", json!({ "t": 0.0 })),
        ("seq.action.mid", "seq.apply", json!({ "t": dauer / 2.0 })),
        ("seq.action.end", "seq.apply", json!({ "t": dauer })),
    ];
    let mut ax = body.x + pad;
    let ay = body.y + pad;
    for (key, cap, args) in &acts {
        let label = theme.label(key);
        let w = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        if ax + w > body.right() - pad {
            break;
        }
        if ui.button(key, Rect::new(ax, ay, w, row), label) {
            match ctx.call(cap, args.clone()) {
                Ok(v) => st.log(format!("{cap} → {}", summarize(&v))),
                Err(e) => st.log(format!("{cap} FEHLER: {e}")),
            }
        }
        ax += w + pad * 0.5;
    }

    // M15-1: die Bibliotheks-Zeile — aktive Sequenz, Namensfeld und
    // vier Knöpfe durch die seq.lib.*-Türen (Parität mit der Agentin).
    let bib_y = ay + row + pad * 0.5;
    let aktiver = ctx.call("seq.lib.list", json!({})).unwrap_or(Value::Null);
    let aktiv_name: Option<String> = aktiver["aktiv"].as_str().map(str::to_string);
    let aktiv = aktiv_name.as_deref().unwrap_or("(unbenannt)").to_string();
    let hinweis = format!("aktiv: {aktiv}");
    ui.draw.text(
        atlas,
        0,
        &hinweis,
        body.x + pad,
        bib_y + ((row - line_h) * 0.5).max(0.0),
        line_h,
        theme.colors.text_dim,
    );
    let lib_labels = [
        "seq.lib.neu",
        "seq.lib.oeffnen",
        "seq.lib.sichern",
        "seq.lib.loeschen",
    ];
    let lib_tueren = [
        "seq.lib.new",
        "seq.lib.open",
        "seq.lib.save",
        "seq.lib.delete",
    ];
    let lib_breiten: Vec<f32> = lib_labels
        .iter()
        .map(|k| atlas.measure(0, theme.label(k), 0.0)[0] + pad * 2.0)
        .collect();
    let anzeige_w = atlas.measure(0, &hinweis, 0.0)[0] + pad;
    let feld_w = (body.w - anzeige_w - lib_breiten.iter().sum::<f32>() - pad * 6.0).max(50.0);
    let fx = body.x + pad + anzeige_w + pad;
    {
        let mut puffer = st.seq_lib_name.clone();
        ui.text_field(
            "seq.lib.name",
            Rect::new(fx, bib_y, feld_w, row),
            &mut puffer,
        );
        st.seq_lib_name = puffer;
    }
    let mut bx = fx + feld_w + pad;
    for ((k, tuer), bw) in lib_labels.iter().zip(lib_tueren).zip(&lib_breiten) {
        let label = theme.label(k);
        if ui.button(k, Rect::new(bx, bib_y, *bw, row), label) {
            let name = st.seq_lib_name.trim().to_string();
            let args = if name.is_empty() {
                json!({})
            } else {
                json!({ "name": name })
            };
            match ctx.call(tuer, args) {
                Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
                Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
            }
        }
        bx += bw + pad * 0.5;
    }

    // M15-2: Verwaltungszeile — jeder Bibliothekseintrag ein Klickpunkt
    // (öffnet durch seq.lib.open, die aktive Folge ist unterstrichen),
    // rechts Umbenennen und Duplizieren der aktiven Sequenz; der
    // Zielname steht im Namensfeld oben. Keine neue Tür, keine zweite
    // Wahrheit — das Panel geht durch genau die seq.lib.*-Türen.
    let bib2_y = bib_y + row + pad * 0.5;
    let eintrag_liste = aktiver["sequenzen"].as_array().cloned().unwrap_or_default();
    let dup_beschriftung = theme.label("seq.lib.duplizieren").to_string();
    let um_beschriftung = theme.label("seq.lib.umbenennen").to_string();
    let dup_w = atlas.measure(0, &dup_beschriftung, 0.0)[0] + pad * 2.0;
    let um_w = atlas.measure(0, &um_beschriftung, 0.0)[0] + pad * 2.0;
    let dup_x = body.right() - pad - dup_w;
    let um_x = dup_x - pad * 0.5 - um_w;
    if ui.button(
        "seq.lib.umbenennen",
        Rect::new(um_x, bib2_y, um_w, row),
        &um_beschriftung,
    ) {
        let ziel = st.seq_lib_name.trim().to_string();
        match &aktiv_name {
            Some(alt) => {
                let args = json!({ "name": alt.clone(), "neu": ziel });
                match ctx.call("seq.lib.rename", args) {
                    Ok(v) => st.log(format!("seq.lib.rename → {}", summarize(&v))),
                    Err(e) => st.log(format!("seq.lib.rename FEHLER: {e}")),
                }
            }
            None => st.log("seq.lib.rename FEHLER: keine aktive Sequenz".to_string()),
        }
    }
    if ui.button(
        "seq.lib.duplizieren",
        Rect::new(dup_x, bib2_y, dup_w, row),
        &dup_beschriftung,
    ) {
        let ziel = st.seq_lib_name.trim().to_string();
        match &aktiv_name {
            Some(quell) => {
                let args = json!({ "name": quell.clone(), "neu": ziel });
                match ctx.call("seq.lib.duplicate", args) {
                    Ok(v) => st.log(format!("seq.lib.duplicate → {}", summarize(&v))),
                    Err(e) => st.log(format!("seq.lib.duplicate FEHLER: {e}")),
                }
            }
            None => st.log("seq.lib.duplicate FEHLER: keine aktive Sequenz".to_string()),
        }
    }
    if eintrag_liste.is_empty() {
        ui.draw.text(
            atlas,
            0,
            theme.label("seq.lib.leer"),
            body.x + pad,
            bib2_y + ((row - line_h) * 0.5).max(0.0),
            line_h,
            theme.colors.text_dim,
        );
    }
    let gesamt = eintrag_liste.len();
    let mut gemalt = 0usize;
    let grenze = um_x - pad;
    let mut ex = body.x + pad;
    for e in &eintrag_liste {
        let name = e["name"].as_str().unwrap_or("?").to_string();
        let ist_aktiv = aktiv_name.as_deref() == Some(name.as_str());
        let w = atlas.measure(0, &name, 0.0)[0] + pad * 2.0;
        if ex + w > grenze {
            break;
        }
        gemalt += 1;
        let id = format!("seq.lib.eintrag/{name}");
        if ui.button(&id, Rect::new(ex, bib2_y, w, row), &name) {
            match ctx.call("seq.lib.open", json!({ "name": name.clone() })) {
                Ok(v) => st.log(format!("seq.lib.open → {}", summarize(&v))),
                Err(e) => st.log(format!("seq.lib.open FEHLER: {e}")),
            }
        }
        if ist_aktiv {
            ui.draw.rect(
                Rect::new(ex + pad, bib2_y + row - 2.0, (w - pad * 2.0).max(1.0), 2.0),
                theme.colors.accent,
            );
        }
        ex += w + pad * 0.5;
    }
    if gesamt > gemalt {
        let rest = format!("+{}", gesamt - gemalt);
        ui.draw.text(
            atlas,
            0,
            &rest,
            ex + pad * 0.5,
            bib2_y + ((row - line_h) * 0.5).max(0.0),
            line_h,
            theme.colors.text_dim,
        );
    }

    // Statuszeile: Spuren, Keys, Dauer — Zahlen aus der Registry.
    let spuren = data["spuren"].as_array().map(|a| a.len()).unwrap_or(0);
    let keys: usize = data["spuren"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s["keys"].as_u64())
                .map(|k| k as usize)
                .sum()
        })
        .unwrap_or(0);
    let stats = format!("Spuren {spuren} · Keys {keys} · Dauer {}", trim_real(dauer));
    let stats_y = bib2_y + row + pad * 0.5;
    ui.draw.text(
        atlas,
        0,
        &stats,
        body.x + pad,
        stats_y,
        line_h,
        theme.colors.text_dim,
    );

    // Kiste UE20: Dokument-Deck — die sieben türlosen seq.*-Türen des
    // Plans liegen als vier Zeilen über der Regie-Zeile. Jede Zeile:
    // Felder für die Gaben, Knöpfe rechts, die die Tür durch die
    // Registry treiben; leere Pflichtgaben und krumme Zahlen melden
    // offen in die Konsole. Der Back-Knopf braucht einen Workspace
    // (Schreibrecht); ohne bleibt er ein blinder Befehl wie im Wald.
    let regie_y = body.bottom() - pad - row;
    let deck_grenze = regie_y - pad - (row + pad * 0.5) * 4.0;
    {
        let fx = body.x + pad;
        let d = line_h * 0.8;
        ui.draw.text(
            atlas,
            0,
            "Dokument-Deck",
            fx,
            deck_grenze,
            d,
            theme.colors.text_dim,
        );
        let f = (body.w - pad * 2.0 - 208.0) / 3.0;
        let bx = body.right() - pad;
        // Zeile 1: Spuren anlegen und tilgen (spur, art, [entity]).
        let y = deck_grenze + line_h;
        seq_feld(ui, atlas, fx, y, "spur", "Spur", &mut st.seq_felder);
        seq_feld(ui, atlas, fx + f + pad, y, "art", "Art", &mut st.seq_felder);
        seq_feld(
            ui,
            atlas,
            fx + (f + pad) * 2.0,
            y,
            "entity",
            "ent",
            &mut st.seq_felder,
        );
        let w1 = atlas.measure(0, theme.label("seq.track.add"), 0.0)[0] + pad * 2.0;
        if ui.button(
            "seq.track.add",
            Rect::new(bx - w1, y, w1, row),
            theme.label("seq.track.add"),
        ) {
            seq_dok_ausfuehren(ctx, st, "seq.track.add");
        }
        let w2 = atlas.measure(0, theme.label("seq.track.remove"), 0.0)[0] + pad * 2.0;
        if ui.button(
            "seq.track.remove",
            Rect::new(bx - w1 - pad - w2, y, w2, row),
            theme.label("seq.track.remove"),
        ) {
            seq_dok_ausfuehren(ctx, st, "seq.track.remove");
        }
        // Zeile 2: Key setzen, tilgen, Wert messen (spur, t, [wert]).
        let y = deck_grenze + line_h + (row + pad * 0.5);
        seq_feld(ui, atlas, fx, y, "t", "t", &mut st.seq_felder);
        seq_feld(
            ui,
            atlas,
            fx + f + pad,
            y,
            "wert",
            "Wert (JSON oder Text)",
            &mut st.seq_felder,
        );
        for (i, tuer) in ["seq.key.set", "seq.key.remove", "seq.sample"]
            .iter()
            .rev()
            .enumerate()
        {
            let k = theme.label(tuer);
            let w = (atlas.measure(0, k, 0.0)[0] + pad * 2.0).max(76.0);
            let x = bx - (i as f32) * (w + pad) - w;
            if ui.button(tuer, Rect::new(x, y, w, row), k) {
                seq_dok_ausfuehren(ctx, st, tuer);
            }
        }
        // Zeile 3: die ganze Rezeptur durch seq.from_text — Zeilen
        // schreibt man literal als \n, das Deck setzt die Sprünge.
        let y = deck_grenze + line_h + (row + pad * 0.5) * 2.0;
        seq_feld(
            ui,
            atlas,
            fx,
            y,
            "rezept",
            "Rezeptur (Zeilen als \\n)",
            &mut st.seq_felder,
        );
        let k = theme.label("seq.from_text");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button("seq.from_text", Rect::new(bx - w, y, w, row), k) {
            seq_dok_ausfuehren(ctx, st, "seq.from_text");
        }
        // Zeile 4: Bild für Bild backen in einen Ordner (aus, [fps]).
        // Der Workspace ist immer da; ein unpassender Zielpfad meldet
        // die Tür selbst in die Konsole.
        let y = deck_grenze + line_h + (row + pad * 0.5) * 3.0;
        seq_feld(ui, atlas, fx, y, "aus", "Ordner", &mut st.seq_felder);
        seq_feld(
            ui,
            atlas,
            fx + f + pad,
            y,
            "fps",
            "Bilder/Sek.",
            &mut st.seq_felder,
        );
        let k = theme.label("seq.bake");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button("seq.bake", Rect::new(bx - w, y, w, row), k) {
            seq_dok_ausfuehren(ctx, st, "seq.bake");
        }
    }

    // M15-6: Regie-Zeile ganz unten — ein Satz ins Feld, ein Knopf
    // durch dieselbe Tür wie für die Agentin (seq.ai.direct). Was sie
    // zurückliefert, liegt als Dokument auf den Spuren: übersehbar,
    // nachbearbeitbar, über Sichern speicherbar.
    let regie_k = "seq.regie.knopf";
    let regie_l = theme.label(regie_k);
    let regie_w = atlas.measure(0, regie_l, 0.0)[0] + pad * 2.0;
    {
        let mut puffer = st.seq_regie.clone();
        ui.text_field(
            "seq.regie.text",
            Rect::new(
                body.x + pad,
                regie_y,
                (body.w - pad * 3.0 - regie_w).max(50.0),
                row,
            ),
            &mut puffer,
        );
        st.seq_regie = puffer;
    }
    if ui.button(
        regie_k,
        Rect::new(body.right() - pad - regie_w, regie_y, regie_w, row),
        regie_l,
    ) {
        let satz = st.seq_regie.trim().to_string();
        if satz.is_empty() {
            st.log("seq.ai.direct FEHLER: Satz fehlt".to_string());
        } else {
            match ctx.call("seq.ai.direct", json!({ "text": satz })) {
                Ok(v) => st.log(format!("seq.ai.direct → {}", summarize(&v))),
                Err(e) => st.log(format!("seq.ai.direct FEHLER: {e}")),
            }
        }
    }

    // Keys-Streifen: bis zu vier Spur-Reihen, jeder Key ein Klickpunkt
    // — ein Klick wirkt die Folge zu dieser Zeit (wieder seq.apply,
    // dieselbe Tür). Ohne Spuren steht der Weg in die Rezeptur.
    let streifen_y = stats_y + line_h + pad * 0.5;
    if spuren == 0 {
        ui.draw.text(
            atlas,
            0,
            theme.label("seq.strip.empty"),
            body.x + pad,
            streifen_y,
            line_h,
            theme.colors.text_dim,
        );
        return;
    }
    let dauer = if dauer > 0.0 { dauer } else { 1.0 };
    let name_w = 78.0f32;
    let lane_x = body.x + pad + name_w;
    let lane_w = (body.right() - pad - lane_x).max(1.0);
    let h = row * 0.75;
    let tracks = data["spuren"].as_array().cloned().unwrap_or_default();
    for (ti, tr) in tracks.iter().take(4).enumerate() {
        let y = streifen_y + ti as f32 * (h + 2.0);
        if y + h > deck_grenze + line_h {
            break;
        }
        let name = tr["name"].as_str().unwrap_or("?");
        ui.draw.text(
            atlas,
            0,
            name,
            body.x + pad,
            y + (h - line_h) * 0.5,
            line_h,
            theme.colors.text_dim,
        );
        ui.draw.rect(
            Rect::new(lane_x, y + h * 0.5 - 1.0, lane_w, 2.0),
            theme.colors.border,
        );
        let zeiten = tr["zeiten"].as_array().cloned().unwrap_or_default();
        for (ki, zt) in zeiten.iter().take(24).enumerate() {
            let t = zt.as_f64().unwrap_or(0.0);
            let qx = lane_x + (t / dauer).clamp(0.0, 1.0) as f32 * (lane_w - 8.0);
            let id = format!("seq.streifen/{name}/{ki}");
            if ui.button(&id, Rect::new(qx, y + h * 0.5 - 4.0, 8.0, 8.0), "") {
                match ctx.call("seq.apply", json!({ "t": t })) {
                    Ok(v) => st.log(format!("seq.apply → {}", summarize(&v))),
                    Err(e) => st.log(format!("seq.apply FEHLER: {e}")),
                }
            }
        }
    }
}

/// Verhalten-Panel (Box R): Demo/Prüfen/Reset/Schritt plus Zustands-
/// zeilen — jede Tat geht durch eine `behavior.*`-Capability, dieselbe
/// Tür wie für die Agentin (ADR-0001, ADR-0007). Ein Klick auf einen
/// Zustand wirft einen Simulations-Schritt an.
pub fn draw_behavior(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let data = ctx.call("behavior.get", json!({})).unwrap_or(Value::Null);

    // Der „Los"-Knopf fragt die Diagonale des Navigations-Rasters als
    // Ziel ab (dieselbe Tür wie im Nav-Panel) — ohne Raster scheitert
    // das Werkzeug ehrlich im Protokoll.
    let nav_daten = ctx.call("nav.get", json!({})).unwrap_or(Value::Null);
    let los_ziel = {
        let spalten = nav_daten["columns"].as_u64().unwrap_or(0);
        let reihen = nav_daten["rows"].as_u64().unwrap_or(0);
        let masche = nav_daten["cell"].as_f64().unwrap_or(0.0);
        let ursprung: [f64; 2] = nav_daten["origin"]
            .as_array()
            .and_then(|a| Some([a[0].as_f64()?, a[1].as_f64()?]))
            .unwrap_or([0.0, 0.0]);
        if spalten > 1 && reihen > 1 && masche > 0.0 {
            json!({ "ziel": [
                ursprung[0] + (spalten as f64 - 0.5) * masche,
                ursprung[1] + (reihen as f64 - 0.5) * masche,
            ] })
        } else {
            json!({})
        }
    };
    let acts: Vec<(&str, &str, Value)> = vec![
        ("behavior.action.demo", "behavior.demo", json!({})),
        ("behavior.action.validate", "behavior.validate", json!({})),
        ("behavior.action.reset", "behavior.reset", json!({})),
        ("behavior.action.step", "behavior.step", json!({})),
        ("behavior.action.bind", "behavior.bind", json!({})),
        ("behavior.action.go", "behavior.go", los_ziel),
        (
            "behavior.action.tick",
            "behavior.tick",
            json!({ "dt": 0.2 }),
        ),
    ];
    let mut ax = body.x + pad;
    let ay = body.y + pad;
    for (key, cap, args) in &acts {
        let label = theme.label(key);
        let w = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        if ax + w > body.right() - pad {
            break;
        }
        if ui.button(key, Rect::new(ax, ay, w, row), label) {
            match ctx.call(cap, args.clone()) {
                Ok(v) => st.log(format!("{cap} → {}", summarize(&v))),
                Err(e) => st.log(format!("{cap} FEHLER: {e}")),
            }
        }
        ax += w + pad * 0.5;
    }

    // Statuszeile: Position, Takt, Zahl der Zustände, Leib und Pfad.
    let zustaende = data["zustaende"].as_array().map(|a| a.len()).unwrap_or(0);
    let aktuell = data["aktuell"].as_str().unwrap_or("—");
    let takt = data["takt"].as_u64().unwrap_or(0);
    let leib = data["gebunden"]
        .as_u64()
        .map_or_else(|| "—".to_string(), |id| format!("#{id}"));
    let pfad = data["pfad_punkte"].as_u64().unwrap_or(0);
    let stats = format!(
        "Zustände {zustaende} · Position {aktuell} · Takt {takt} · Leib {leib} · Pfad {pfad}"
    );
    let stats_y = ay + row + pad * 0.5;
    ui.draw.text(
        atlas,
        0,
        &stats,
        body.x + pad,
        stats_y,
        line_h,
        theme.colors.text_dim,
    );

    // Zustands-Zeilen: ein Klick schreitet die Simulation einen Takt.
    let liste_y = stats_y + line_h + pad * 0.5;
    if zustaende == 0 {
        ui.draw.text(
            atlas,
            0,
            theme.label("behavior.empty"),
            body.x + pad,
            liste_y,
            line_h,
            theme.colors.text_dim,
        );
    } else {
        for (i, z) in data["zustaende"]
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or_default()
            .iter()
            .take(8)
            .enumerate()
        {
            let y = liste_y + i as f32 * (row + 2.0);
            if y + row > body.bottom() - pad {
                break;
            }
            let name = z["name"].as_str().unwrap_or("?");
            let ue = z["uebergaenge"].as_array().map(|a| a.len()).unwrap_or(0);
            let text = format!("{name} · {ue} Übergang");
            let id = format!("behavior.zeile/{name}");
            let aktiv = data["aktuell"].as_str() == Some(name);
            if ui.selectable(
                &id,
                Rect::new(body.x + pad, y, body.w - pad * 2.0, row),
                &text,
                aktiv,
            ) {
                match ctx.call("behavior.step", json!({})) {
                    Ok(v) => st.log(format!("behavior.step → {}", summarize(&v))),
                    Err(e) => st.log(format!("behavior.step FEHLER: {e}")),
                }
            }
        }
    }

    // ── Kiste UE16: Dokument-Deck ───────────────────────────────────────────
    // Die Dokument-Türen der Verhaltens-Familie (Zustand anlegen und
    // tilgen, Uebergang setzen und entfernen, Eintrittswirkung,
    // Blackboard, Taktlauf, Sicher-n-Laden, Demo). Wie im Terrain-Deck
    // sind die rohen Tuer-IDs die Knopfbeschriftungen, wo sie passen;
    // jede Tat geht durch dieselbe Tuer wie für die Agentin
    // (ADR-0001, ADR-0007).
    let mut y = (liste_y + (zustaende.min(8) as f32) * (row + 2.0) + pad * 0.5).max(ay + row + pad);
    if st.behavior_uebergang[3].is_empty() {
        st.behavior_uebergang[3] = "gt".into();
    }
    if st.behavior_wirkung[1].is_empty() {
        st.behavior_wirkung[1] = "emit".into();
    }
    // Datei-Zeile: Pfadfeld links, Sicher-n/Laden/Demo rechts.
    if y + row <= body.bottom() - pad {
        let knopfe = ["behavior.save", "behavior.load", "behavior.demo"];
        let breiten: Vec<f32> = knopfe
            .iter()
            .map(|k| atlas.measure(0, k, 0.0)[0] + pad * 2.0)
            .collect();
        let feld_w = (body.w - pad * 2.0 - breiten.iter().sum::<f32>() - pad * 2.0)
            .max(80.0)
            .min(body.w - pad * 2.0);
        let feld = Rect::new(body.x + pad, y, feld_w, row);
        let mut puffer = st.behavior_felder.get("pfad").cloned().unwrap_or_default();
        ui.text_field("behavior.dok.pfad", feld, &mut puffer);
        st.behavior_felder.insert("pfad".into(), puffer);
        let mut bx = body.x + pad + feld_w + pad * 0.5;
        for (k, bw) in knopfe.iter().zip(&breiten) {
            if ui.button(k, Rect::new(bx, y, *bw, row), theme.label(k)) {
                behavior_dok_ausfuehren(ctx, st, k);
            }
            bx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Zustand-Zeile: ein Name, anlegen und entfernen.
    if y + row <= body.bottom() - pad {
        let knopfe = ["behavior.state.add", "behavior.state.remove"];
        let breiten: Vec<f32> = knopfe
            .iter()
            .map(|k| atlas.measure(0, k, 0.0)[0] + pad * 2.0)
            .collect();
        let feld_w = (body.w - pad * 2.0 - breiten.iter().sum::<f32>() - pad * 2.0)
            .max(80.0)
            .min(body.w - pad * 2.0);
        let feld = Rect::new(body.x + pad, y, feld_w, row);
        let mut puffer = st.behavior_dok_name.clone();
        ui.text_field("behavior.dok.name", feld, &mut puffer);
        st.behavior_dok_name = puffer;
        let mut bx = body.x + pad + feld_w + pad * 0.5;
        for (k, bw) in knopfe.iter().zip(&breiten) {
            if ui.button(k, Rect::new(bx, y, *bw, row), theme.label(k)) {
                behavior_dok_ausfuehren(ctx, st, k);
            }
            bx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Uebergang-Zeile: die fünf Gaben von `behavior.transition.add`;
    // „Kante-" tilgt denselben Uebergang (erster Treffer).
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        for (i, label) in ["von", "nach", "waecht", "op", "wert"].iter().enumerate() {
            let id = format!("behavior.dok.ue/{i}");
            let used = terrain_feld(ui, atlas, fx, y, &id, label, &mut st.behavior_uebergang[i]);
            fx += used + pad * 0.5;
        }
        let bes = "Kante+";
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        if ui.button("behavior.transition.add", Rect::new(fx, y, bw, row), bes) {
            behavior_dok_ausfuehren(ctx, st, "behavior.transition.add");
        }
        fx += bw + pad * 0.5;
        let bes = "Kante-";
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        if ui.button("behavior.transition.remove", Rect::new(fx, y, bw, row), bes) {
            behavior_dok_ausfuehren(ctx, st, "behavior.transition.remove");
        }
        y += row + pad * 0.5;
    }
    // Wirkung-Zeile: Eintrittswirkung an einem Zustand — Aktion bestimmt,
    // was Feld 3/4 bedeuten (Variable + Wert/Delta oder Token).
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        for (i, label) in ["zustand", "aktion", "variable", "wert"].iter().enumerate() {
            let id = format!("behavior.dok.wk/{i}");
            let used = terrain_feld(ui, atlas, fx, y, &id, label, &mut st.behavior_wirkung[i]);
            fx += used + pad * 0.5;
        }
        let bes = "Wirkung+";
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        if ui.button("behavior.action.add", Rect::new(fx, y, bw, row), bes) {
            behavior_dok_ausfuehren(ctx, st, "behavior.action.add");
        }
        y += row + pad * 0.5;
    }
    // Blackboard-Zeile: Variable deklarieren; daneben Takte laufen lassen.
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        for (key, label) in [("bb_name", "bb"), ("bb_wert", "wert")] {
            let bes = label;
            let b_breite = atlas.measure(0, bes, 0.0)[0];
            ui.draw.text(
                atlas,
                0,
                bes,
                fx,
                y + ((row - line_h) * 0.5).max(0.0),
                line_h,
                theme.colors.text_dim,
            );
            let feld = Rect::new(fx + b_breite + pad * 0.5, y, 46.0, row);
            let mut puffer = st.behavior_felder.get(key).cloned().unwrap_or_default();
            ui.text_field(&format!("behavior.dok.{key}"), feld, &mut puffer);
            st.behavior_felder.insert(key.into(), puffer);
            fx = feld.right() + pad * 0.5;
        }
        let bes = "Deklarieren";
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        if ui.button("behavior.var.set", Rect::new(fx, y, bw, row), bes) {
            behavior_dok_ausfuehren(ctx, st, "behavior.var.set");
        }
        fx += bw + pad;
        let bes = "Takte";
        let b_breite = atlas.measure(0, bes, 0.0)[0];
        ui.draw.text(
            atlas,
            0,
            bes,
            fx,
            y + ((row - line_h) * 0.5).max(0.0),
            line_h,
            theme.colors.text_dim,
        );
        let feld = Rect::new(fx + b_breite + pad * 0.5, y, 40.0, row);
        let mut puffer = st.behavior_felder.get("ticks").cloned().unwrap_or_default();
        ui.text_field("behavior.dok.ticks", feld, &mut puffer);
        st.behavior_felder.insert("ticks".into(), puffer);
        fx = feld.right() + pad * 0.5;
        let bes = "Laufen";
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        if ui.button("behavior.run", Rect::new(fx, y, bw, row), bes) {
            behavior_dok_ausfuehren(ctx, st, "behavior.run");
        }
    }
}

/// Kiste UE18: die acht Dokument-Türen des Material-Graphen, die das
/// Deck des Material-Panels bedient — Graph anlegen und kompilieren,
/// Knoten entfernen und umschreiben, Eingang verketten, Kanal-Ausgang
/// setzen und lösen, Datei sichern und laden. Die fünf Türen, die das
/// Panel schon seit seiner ersten Kiste treibt (`get`, `demo`,
/// `validate`, `eval`, `node.add`), stehen nicht darin.
pub const MAT_DOK_TUEREN: &[&str] = &[
    "material.new",
    "material.compile",
    "material.node.remove",
    "material.node.set",
    "material.link",
    "material.out",
    "material.save",
    "material.load",
];

/// Kiste UE18: ein gerahmtes Feld des Decks aus der Gaben-Sammlung —
/// leer herein, leer hinaus, nur der benutzte Platz wandert zurück.
fn mat_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    art: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) -> f32 {
    let mut puffer = felder.get(art).cloned().unwrap_or_default();
    let benutzt = terrain_feld(ui, atlas, x, y, &format!("mat.{art}"), bes, &mut puffer);
    felder.insert(art.into(), puffer);
    benutzt
}

/// Kiste UE18: die Knoten-ID aus dem gemeinsamen Knoten-Feld; fehlt
/// sie oder ist sie keine Zahl, scheitert das Deck offen.
fn mat_knoten(st: &PanelState) -> Result<u64, String> {
    let text = st
        .mat_felder
        .get("knoten")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or("Knoten (Feld 'knoten') fehlt")?;
    text.parse::<u64>()
        .map_err(|_| format!("Feld 'knoten' ist keine Zahl: {text}"))
}

/// Kiste UE18: das Deck baut für jede Material-Tür die Gabe aus seinen
/// Feldern. Ein leerer Quellen-Knoten bei `material.out` ist kein
/// Vergessen, sondern der ausdrückliche Wunsch zu lösen — die Tür erhält
/// dann `null`. Bei `material.link` bleibt eine leere Quelle unverlangt;
/// die Tür setzt den Eingangs-Default.
pub fn mat_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let feld = |k: &str| {
        st.mat_felder
            .get(k)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    match tuer {
        "material.new" | "material.compile" => Ok(json!({})),
        "material.node.remove" => Ok(json!({ "knoten": mat_knoten(st)? })),
        "material.node.set" => {
            let text = feld("wert").ok_or("Wert (Feld 'wert') fehlt")?;
            let wert: f64 = text
                .parse()
                .map_err(|_| format!("Feld 'wert' ist keine Zahl: {text}"))?;
            Ok(json!({ "knoten": mat_knoten(st)?, "wert": wert }))
        }
        "material.link" => {
            let eingang = feld("eingang").ok_or("Eingang (Feld 'eingang') fehlt")?;
            let mut arg = json!({ "knoten": mat_knoten(st)?, "eingang": eingang });
            if let Some(q) = feld("quelle") {
                let quelle: u64 = q
                    .parse()
                    .map_err(|_| format!("Feld 'quelle' ist keine Zahl: {q}"))?;
                arg["quelle"] = json!(quelle);
            }
            Ok(arg)
        }
        "material.out" => {
            let kanal = feld("out_kanal").ok_or("Kanal (Feld 'out_kanal') fehlt")?;
            let knoten = match feld("out_knoten") {
                Some(t) => json!(t
                    .parse::<u64>()
                    .map_err(|_| format!("Feld 'out_knoten' ist keine Zahl: {t}"))?),
                None => Value::Null,
            };
            Ok(json!({ "kanal": kanal, "knoten": knoten }))
        }
        "material.save" | "material.load" => {
            let pfad = feld("pfad").ok_or("Pfad (Feld 'pfad') fehlt")?;
            Ok(json!({ "path": pfad }))
        }
        other => Err(format!("unbekannte Deck-Tür: {other}")),
    }
}

/// Kiste UE16/UE17/UE18: derselbe Ausführ-Weg für Klick und Test — die
/// Tat geht durch die Tür und meldet in die Konsole.
fn mat_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match mat_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// Kiste UE18: Loesen-Klick — dieselbe `material.out`-Tür, nur mit
/// ausdrücklichem `null` statt Knoten-ID; fehlt der Kanal, scheitert offen.
fn mat_out_loesen(ctx: &EditorContext, st: &mut PanelState) {
    let kanal = match st
        .mat_felder
        .get("out_kanal")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(k) => k,
        None => {
            st.log("material.out loesen FEHLER: Kanal (Feld 'out_kanal') fehlt".to_string());
            return;
        }
    };
    match ctx.call("material.out", json!({ "kanal": kanal, "knoten": null })) {
        Ok(v) => st.log(format!("material.out loesen → {}", summarize(&v))),
        Err(e) => st.log(format!("material.out loesen FEHLER: {e}")),
    }
}

/// Material-Panel (Box W): Demo/Prüfen/Knoten-Knöpfe, Farbflecken der
/// Kanäle und Knotenliste — jede Tat geht durch eine
/// `material.*`-Capability, dieselbe Tür wie für die Agentin
/// (ADR-0001, ADR-0007). Flecken und Zahlen kommen nur aus
/// `material.eval` — reine Anzeige.
pub fn draw_material(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let daten = ctx.call("material.get", json!({})).unwrap_or(Value::Null);
    let pruefung = ctx
        .call("material.validate", json!({}))
        .unwrap_or(Value::Null);
    let werte = ctx.call("material.eval", json!({})).unwrap_or(Value::Null);

    let acts: [(&str, &str, Value); 5] = [
        ("material.action.demo", "material.demo", json!({})),
        ("material.action.validate", "material.validate", json!({})),
        (
            "material.action.add_farbe",
            "material.node.add",
            json!({ "art": "farbe" }),
        ),
        (
            "material.action.add_zahl",
            "material.node.add",
            json!({ "art": "zahl" }),
        ),
        (
            "material.action.add_mischung",
            "material.node.add",
            json!({ "art": "mischung" }),
        ),
    ];
    let mut ax = body.x + pad;
    let ay = body.y + pad;
    for (key, cap, args) in &acts {
        let label = theme.label(key);
        let w = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        if ax + w > body.right() - pad {
            break;
        }
        if ui.button(key, Rect::new(ax, ay, w, row), label) {
            match ctx.call(cap, args.clone()) {
                Ok(v) => st.log(format!("{cap} → {}", summarize(&v))),
                Err(e) => st.log(format!("{cap} FEHLER: {e}")),
            }
        }
        ax += w + pad * 0.5;
    }

    // Statuszeile: Knotenzahl, Prüfurteil, Metall- und Rauhwert.
    let knoten = daten["knoten"].as_array().map(|a| a.len()).unwrap_or(0);
    let gueltig = if pruefung["ok"].as_bool().unwrap_or(false) {
        "gültig"
    } else {
        "fehlerhaft"
    };
    let metallisch = werte["metallisch"].as_f64().unwrap_or(0.0);
    let rauh = werte["rauh"].as_f64().unwrap_or(0.0);
    let stats = format!("Knoten {knoten} · {gueltig} · Metall {metallisch:.2} · Rau {rauh:.2}");
    let stats_y = ay + row + pad * 0.5;
    ui.draw.text(
        atlas,
        0,
        &stats,
        body.x + pad,
        stats_y,
        line_h,
        theme.colors.text_dim,
    );

    // Farbflecken: Basis und Emission nebeneinander, je mit Titel.
    // Ein fehlender Wert (eval-Fehler) zeigt graue Ablehnung.
    let fleck_y = stats_y + line_h + pad * 0.5;
    let fleck_h = (line_h * 1.6).max(14.0);
    let fleck_b = (body.w - pad * 4.0) / 3.0;
    for (i, (kanal, titel)) in [("basis", "Basis"), ("emissiv", "Emission")]
        .iter()
        .enumerate()
    {
        let x = body.x + pad + i as f32 * (fleck_b + pad);
        let farbe = werte[*kanal].as_array().map(|a| {
            [
                a[0].as_f64().unwrap_or(0.0) as f32,
                a[1].as_f64().unwrap_or(0.0) as f32,
                a[2].as_f64().unwrap_or(0.0) as f32,
                1.0,
            ]
        });
        let rgba = farbe.unwrap_or([0.30, 0.30, 0.30, 1.0]);
        ui.draw.rect(Rect::new(x, fleck_y, fleck_b, fleck_h), rgba);
        ui.draw.stroke(
            Rect::new(x, fleck_y, fleck_b, fleck_h),
            1.0,
            theme.colors.border,
        );
        ui.draw.text(
            atlas,
            0,
            titel,
            x,
            fleck_y + fleck_h + 2.0,
            line_h * 0.8,
            theme.colors.text_dim,
        );
    }

    // Kiste UE18: das Dokument-Deck unter den Flecken — fünf Reihen für
    // die acht Türen, die dem Panel noch fehlten. Wie im Relief-Deck sind
    // die rohen Tür-IDs die Knopfschlüssel, damit das Audit genau sieht,
    // was die Maus drückt; Pflichtgaben, die leer stehen, scheitern
    // offen im Protokoll statt eine Tür durch hohle Rede zu schleifen.
    let mut y = fleck_y + fleck_h + line_h + pad;
    // Datei-Zeile: Pfad im Workspace, Sichern, Laden, Graph von vorn.
    if y + row <= body.bottom() - pad {
        let pfad_w = mat_feld(
            ui,
            atlas,
            body.x + pad,
            y,
            "pfad",
            "pfad",
            &mut st.mat_felder,
        );
        let mut fx = body.x + pad + pfad_w + pad * 0.5;
        for (tuer, bes) in [
            ("material.save", "Sichern"),
            ("material.load", "Laden"),
            ("material.new", "Neu"),
        ] {
            let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(fx, y, bw, row), bes) {
                mat_dok_ausfuehren(ctx, st, tuer);
            }
            fx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Knoten-Zeile: eine ID, entfernen oder den WGSL-Variant holen.
    if y + row <= body.bottom() - pad {
        let kw = mat_feld(
            ui,
            atlas,
            body.x + pad,
            y,
            "knoten",
            "#",
            &mut st.mat_felder,
        );
        let mut fx = body.x + pad + kw + pad * 0.5;
        for (tuer, bes) in [
            ("material.node.remove", "Entfernen"),
            ("material.compile", "Kompilieren"),
        ] {
            let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(fx, y, bw, row), bes) {
                mat_dok_ausfuehren(ctx, st, tuer);
            }
            fx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Setz-Zeile: Zahl in den konstanten Knoten derselben ID.
    if y + row <= body.bottom() - pad {
        let ww = mat_feld(
            ui,
            atlas,
            body.x + pad,
            y,
            "wert",
            "wert",
            &mut st.mat_felder,
        );
        let fx = body.x + pad + ww + pad * 0.5;
        let bes = "Setzen";
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        if ui.button("material.node.set", Rect::new(fx, y, bw, row), bes) {
            mat_dok_ausfuehren(ctx, st, "material.node.set");
        }
        y += row + pad * 0.5;
    }
    // Verkett-Zeile: Eingang des Knoten auf eine Quellen-ID (leer =
    // Default des Eingangs).
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        let ew = mat_feld(ui, atlas, fx, y, "eingang", "eingang", &mut st.mat_felder);
        fx += ew + pad * 0.5;
        let qw = mat_feld(ui, atlas, fx, y, "quelle", "quelle", &mut st.mat_felder);
        fx += qw + pad * 0.5;
        let bes = "Verketten";
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        if ui.button("material.link", Rect::new(fx, y, bw, row), bes) {
            mat_dok_ausfuehren(ctx, st, "material.link");
        }
        y += row + pad * 0.5;
    }
    // Ausgang-Zeile: Kanal auf eine Knoten-ID, daneben das Loesen.
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        let kw = mat_feld(ui, atlas, fx, y, "out_kanal", "kanal", &mut st.mat_felder);
        fx += kw + pad * 0.5;
        let ow = mat_feld(ui, atlas, fx, y, "out_knoten", "#", &mut st.mat_felder);
        fx += ow + pad * 0.5;
        for (key, bes, loesen) in [
            ("material.out", "Ausgang", false),
            ("mat.out.loesen", "Loesen", true),
        ] {
            let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
            if ui.button(key, Rect::new(fx, y, bw, row), bes) {
                if loesen {
                    mat_out_loesen(ctx, st);
                } else {
                    mat_dok_ausfuehren(ctx, st, "material.out");
                }
            }
            fx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }

    // Kiste UE27: Belagsschein — darunter die sechs `belag.*`-Türen des
    // Decal-Kästchens: Wurf auf die kanonische Ziegelwand, also auf
    // denselben Boden, den das Panel editiert. Jeder Knopf treibt seine
    // Tür durch die Registry; der gemeldete Stempel wandert ins
    // gemeinsame Feld — zweimal gleiche Parameter, derselbe Stempel.
    {
        #[allow(clippy::too_many_arguments)]
        fn belagsknopf(
            ui: &mut Ui,
            atlas: &FontAtlas,
            theme: &Theme,
            tuer: &str,
            rand: f32,
            y: f32,
            row: f32,
            pad: f32,
            ctx: &EditorContext,
            st: &mut PanelState,
        ) -> f32 {
            let k = theme.label(tuer);
            let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(rand - w, y, w, row), k) {
                belag_dok_ausfuehren(ctx, st, tuer);
            }
            w
        }
        ui.draw.text(
            atlas,
            0,
            "Dokument-Deck — Belag",
            body.x + pad,
            y,
            line_h * 0.8,
            theme.colors.text_dim,
        );
        y += line_h + 1.0;
        let fx = body.x + pad;
        let f = (body.w - pad * 2.0 - 130.0) / 3.0;
        let bx = body.right() - pad;
        // Zeile 1: Treppe und Musternachweis — Baustufe und Wurfart.
        if y + row <= body.bottom() - pad {
            belag_feld(ui, atlas, fx, y, "art", "Art", &mut st.belag_felder);
            belag_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "browser",
                "Browser",
                &mut st.belag_felder,
            );
            belag_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "saat",
                "Saat",
                &mut st.belag_felder,
            );
            let w_s = belagsknopf(ui, atlas, theme, "belag.stufe", bx, y, row, pad, ctx, st);
            belagsknopf(
                ui,
                atlas,
                theme,
                "belag.muster",
                bx - w_s - pad * 0.5,
                y,
                row,
                pad,
                ctx,
                st,
            );
            y += row + pad * 0.5;
        }
        // Zeile 2: die Kanne — Wurf auf die Wand mit Blende und Tiefe.
        if y + row <= body.bottom() - pad {
            belag_feld(ui, atlas, fx, y, "rand", "Rand", &mut st.belag_felder);
            belag_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "tiefe",
                "Tiefe",
                &mut st.belag_felder,
            );
            belag_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "teilung",
                "Teilung",
                &mut st.belag_felder,
            );
            belagsknopf(ui, atlas, theme, "belag.kanne", bx, y, row, pad, ctx, st);
            y += row + pad * 0.5;
        }
        // Zeile 3: Abdruck und Alter — Stärke hier, Zeit dort.
        if y + row <= body.bottom() - pad {
            belag_feld(ui, atlas, fx, y, "staeke", "Stärke", &mut st.belag_felder);
            belag_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "zeit",
                "Alter",
                &mut st.belag_felder,
            );
            belag_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "lebensdauer",
                "Leben",
                &mut st.belag_felder,
            );
            let w_a = belagsknopf(ui, atlas, theme, "belag.alter", bx, y, row, pad, ctx, st);
            belagsknopf(
                ui,
                atlas,
                theme,
                "belag.abdruck",
                bx - w_a - pad * 0.5,
                y,
                row,
                pad,
                ctx,
                st,
            );
            y += row + pad * 0.5;
        }
        // Zeile 4: die Heilung — Kreis über dem Neuner-Ring.
        if y + row <= body.bottom() - pad {
            belag_feld(ui, atlas, fx, y, "x", "X", &mut st.belag_felder);
            belag_feld(ui, atlas, fx + f + pad, y, "y", "Y", &mut st.belag_felder);
            belag_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "radius",
                "Radius",
                &mut st.belag_felder,
            );
            belagsknopf(ui, atlas, theme, "belag.heilen", bx, y, row, pad, ctx, st);
            y += row + pad * 0.5;
        }
        // Zeile 5: die Meldung — letzter Stempel; derselbe Knopf, noch
        // einmal gedrückt, muss ihn wortgleich zurückgeben.
        if y + row <= body.bottom() - pad {
            belag_feld(
                ui,
                atlas,
                fx,
                y,
                "stempel",
                "Stempel — Meldung",
                &mut st.belag_felder,
            );
            y += row + pad * 0.5;
        }
        y += pad * 0.5;
    }

    // Knotenliste: die neuesten zuerst, eine Zeile je Knoten.
    let listen_y = y + pad;
    let mut y = body.bottom() - pad;
    for e in daten["knoten"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .rev()
        .take(8)
    {
        y -= line_h;
        if y < listen_y {
            break;
        }
        let id = e["knoten"].as_u64().unwrap_or(0);
        let art = e["art"].as_str().unwrap_or("?");
        let info = e["info"].as_str().unwrap_or("");
        let zeile = format!("#{id} {art} · {info}");
        ui.draw
            .text(atlas, 0, &zeile, body.x + pad, y, line_h, theme.colors.text);
    }
}

// ── Kiste UE27: das Belag-Deck ─────────────────────────────────────────────
//
// Die sechs `belag.*`-Türen des Decal-Kästchens (M18, Kiste 7) sind
// zustandslose Rechentüren — Treppe, Projektor, Abdruck, Muster, Zeit,
// Heilung —, und keine hatte je ein Gesicht. Sie hängen unter dem
// Material-Panel, denn jeder Wurf rubert an der Albedo der Wand, genau
// dem Boden, den das Panel editiert. Hinter jedem Feld steht die Vorgabe
// seiner Tür: was leer bleibt, ist der Tür eigene Wahl; nicht-numerischer
// Text scheitert im Deck, bevor eine Tür etwas hört. Was jede Tür an
// Stempel meldet, legt das Deck ins gemeinsame `stempel`-Feld — zweimal
// gleiche Parameter müssen denselben Stempel zeigen, die Maus kann es
// nachprüfen: zustandslos heißt bitgleich.

/// Kiste UE27: die sechs Dokument-Türen des Belags.
pub const BELAG_DOK_TUEREN: &[&str] = &[
    "belag.stufe",
    "belag.kanne",
    "belag.abdruck",
    "belag.muster",
    "belag.alter",
    "belag.heilen",
];

/// Kiste UE27: ein gerahmtes Feld des Belag-Decks aus der Gaben-Sammlung.
fn belag_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) {
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    terrain_feld(ui, atlas, x, y, &format!("belag.{gabe}"), bes, &mut puffer);
    felder.insert(gabe.into(), puffer);
}

/// Kiste UE26/27-Zwilling: Zahl aus dem Feld (endliche Kommazahl);
/// Ganzzahligkeit und Hüterbereiche melden die Belag-Türen selbst
/// offen — anders als beim Leitungsvertrag verwechseln sie Krummes
/// nie mit Fehlendem.
fn belag_zahl(feld: &str, text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or(format!("Feld '{feld}' ist keine Zahl: {text}"))
}

/// Kiste UE27: das Deck sammelt für jede Belag-Tür, was ihre Felder
/// wirklich geben; ungegebene Gaben bleiben bei der Tür-Vorgabe. Das
/// Zeitfeld heißt im Deck `zeit`, damit sein Rahmen-Key die Tür
/// `belag.alter` nicht verkörpert.
pub fn belag_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let gabe = |name: &str| {
        st.belag_felder
            .get(name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let zahl = |name: &str| {
        gabe(name)
            .map(|t| belag_zahl(name, &t).map(|v| json!(v)))
            .transpose()
    };
    let mut arg = serde_json::Map::new();
    let schiebe = |key: &str, feld: &str, arg: &mut serde_json::Map<String, Value>| {
        if let Some(v) = gabe(feld) {
            arg.insert(key.into(), json!(v));
        }
    };
    match tuer {
        "belag.stufe" => {
            if let Some(v) = zahl("browser")? {
                arg.insert("browser".into(), v);
            }
        }
        "belag.kanne" => {
            schiebe("art", "art", &mut arg);
            for (key, feld) in [
                ("rand", "rand"),
                ("saat", "saat"),
                ("tiefe", "tiefe"),
                ("teilung", "teilung"),
            ] {
                if let Some(v) = zahl(feld)? {
                    arg.insert(key.into(), v);
                }
            }
        }
        "belag.abdruck" => {
            schiebe("art", "art", &mut arg);
            for (key, feld) in [
                ("rand", "rand"),
                ("staeke", "staeke"),
                ("teilung", "teilung"),
            ] {
                if let Some(v) = zahl(feld)? {
                    arg.insert(key.into(), v);
                }
            }
        }
        "belag.muster" => {
            schiebe("art", "art", &mut arg);
            if let Some(v) = zahl("saat")? {
                arg.insert("saat".into(), v);
            }
        }
        "belag.alter" => {
            if let Some(v) = zahl("zeit")? {
                arg.insert("alter".into(), v);
            }
            if let Some(v) = zahl("lebensdauer")? {
                arg.insert("lebensdauer".into(), v);
            }
            schiebe("art", "art", &mut arg);
        }
        "belag.heilen" => {
            for (key, feld) in [("x", "x"), ("y", "y"), ("radius", "radius")] {
                if let Some(v) = zahl(feld)? {
                    arg.insert(key.into(), v);
                }
            }
            schiebe("art", "art", &mut arg);
        }
        other => return Err(format!("unbekannte Deck-Tür: {other}")),
    }
    Ok(Value::Object(arg))
}

/// Kiste UE27: derselbe Ausführ-Weg für Klick und Test — die Tat geht
/// durch die Tür und meldet in die Konsole; was die Tür an Stempel
/// meldet, wird zur Meldung des gemeinsamen Felds.
fn belag_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match belag_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => {
                st.log(format!("{tuer} → {}", summarize(&v)));
                if let Some(s) = v.get("stempel").and_then(|h| h.as_str()) {
                    st.belag_felder.insert("stempel".into(), s.to_string());
                }
            }
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

// ── Kiste UE28: das Film-Deck ─────────────────────────────────────────────
//
// Die sechs `film.*`-Türen des Nach-Kästchens (M18, Kiste 6) sind
// zustandslose Rechentüren — Treppe, Blüte, Schärfe, Zug, Korn, Boden —,
// und keine hatte je ein Gesicht. Sie hängen unter die Weltuhr, denn
// jede Tür rubert über dem Nachtgrund, denselben Nachthimmel, dessen
// Farbe die Uhr zeigt. Hinter jedem Feld steht die Vorgabe seiner Tür:
// was leer bleibt, ist der Tür eigene Wahl; nicht-numerischer Text
// scheitert im Deck, bevor eine Tür etwas hört. Was jede Tür an Stempel
// meldet, legt das Deck ins gemeinsame `stempel`-Feld — zweimal gleiche
// Parameter müssen denselben Stempel zeigen, die Maus kann es
// nachprüfen: zustandslos heißt bitgleich.

/// Kiste UE28: die sechs Dokument-Türen des Films.
pub const FILM_DOK_TUEREN: &[&str] = &[
    "film.stufe",
    "film.bloom",
    "film.schaerfe",
    "film.zug",
    "film.korn",
    "film.fxaa",
];

/// Kiste UE28: ein gerahmtes Feld des Film-Decks aus der Gaben-Sammlung.
fn film_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) {
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    terrain_feld(ui, atlas, x, y, &format!("film.{gabe}"), bes, &mut puffer);
    felder.insert(gabe.into(), puffer);
}

/// Kiste UE28: Zahl aus dem Feld (endliche Kommazahl); Ganzzahligkeit
/// und Hüterbereiche melden die Film-Türen selbst offen — wie beim
/// Belag verwechseln sie Krummes nie mit Fehlendem.
fn film_zahl(feld: &str, text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or(format!("Feld '{feld}' ist keine Zahl: {text}"))
}

/// Kiste UE28: das Deck sammelt für jede Film-Tür, was ihre Felder
/// wirklich geben; ungegebene Gaben bleiben bei der Tür-Vorgabe. Das
/// Körnungsfeld heißt im Deck `koernung`, damit sein Rahmen-Key die Tür
/// `film.korn` nicht verkörpert; der Boden (`film.fxaa`) hat keine Gabe.
pub fn film_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let gabe = |name: &str| {
        st.film_felder
            .get(name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let zahl = |name: &str| {
        gabe(name)
            .map(|t| film_zahl(name, &t).map(|v| json!(v)))
            .transpose()
    };
    let mut arg = serde_json::Map::new();
    match tuer {
        "film.stufe" => {
            if let Some(v) = zahl("browser")? {
                arg.insert("browser".into(), v);
            }
        }
        "film.bloom" => {
            for (key, feld) in [
                ("schwelle", "schwelle"),
                ("rand", "rand"),
                ("staeke", "staeke"),
            ] {
                if let Some(v) = zahl(feld)? {
                    arg.insert(key.into(), v);
                }
            }
        }
        "film.schaerfe" => {
            for (key, feld) in [("fokus", "fokus"), ("skala", "skala"), ("max", "max")] {
                if let Some(v) = zahl(feld)? {
                    arg.insert(key.into(), v);
                }
            }
        }
        "film.zug" => {
            for (key, feld) in [("schritte", "schritte"), ("staerke", "staerke")] {
                if let Some(v) = zahl(feld)? {
                    arg.insert(key.into(), v);
                }
            }
        }
        "film.korn" => {
            if let Some(v) = zahl("stoerung")? {
                arg.insert("stoerung".into(), v);
            }
            if let Some(v) = zahl("koernung")? {
                arg.insert("korn".into(), v);
            }
            if let Some(v) = zahl("saat")? {
                arg.insert("saat".into(), v);
            }
            if let Some(v) = zahl("aberration")? {
                arg.insert("aberration".into(), v);
            }
        }
        "film.fxaa" => {}
        other => return Err(format!("unbekannte Deck-Tür: {other}")),
    }
    Ok(Value::Object(arg))
}

/// Kiste UE28: derselbe Ausführ-Weg für Klick und Test — die Tat geht
/// durch die Tür und meldet in die Konsole; was die Tür an Stempel
/// meldet, wird zur Meldung des gemeinsamen Felds.
fn film_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match film_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => {
                st.log(format!("{tuer} → {}", summarize(&v)));
                if let Some(s) = v.get("stempel").and_then(|h| h.as_str()) {
                    st.film_felder.insert("stempel".into(), s.to_string());
                }
            }
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

// ── Kiste UE29: das Cluster-Deck ─────────────────────────────────────────────
//
// Die fünf `cluster.*`-Türen des Beleuchtungs-Kästchens (M18, Kiste 4)
// sind zustandslose Rechentüren — Treppe, Schwarm, Aufnahme, Überlauf,
// Pixel —, und keine hatte je ein Gesicht. Sie hängen unter das
// Level-Panel, denn das zählt Szenenobjekte und stellt das Raster, und
// das Cluster-Kästchen zählt, welche von hunderten Lichtern den Schirm
// wirklich treffen. Hinter jedem Feld steht die Vorgabe seiner Tür: was
// leer bleibt, ist der Tür eigene Wahl; nicht-numerischer Text und
// Nicht-Ja/Nein scheitern im Deck, bevor eine Tür etwas hört —
// Ganzzahligkeit und Hüterbereiche melden die Türen selbst offen. Was
// jede Tür an Stempel meldet, legt das Deck ins gemeinsame
// `stempel`-Feld — zweimal gleiche Parameter müssen denselben Stempel
// zeigen, die Maus kann es nachprüfen: zustandslos heißt bitgleich.

/// Kiste UE29: die fünf Dokument-Türen des Clusters.
pub const CLUSTER_DOK_TUEREN: &[&str] = &[
    "cluster.stufe",
    "cluster.schwarm",
    "cluster.aufnahme",
    "cluster.ueberlauf",
    "cluster.pixel",
];

/// Kiste UE29: ein gerahmtes Feld des Cluster-Decks aus der Gaben-Sammlung.
fn cluster_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) {
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    terrain_feld(
        ui,
        atlas,
        x,
        y,
        &format!("cluster.{gabe}"),
        bes,
        &mut puffer,
    );
    felder.insert(gabe.into(), puffer);
}

/// Kiste UE29: Zahl aus dem Feld (endliche Kommazahl); Ganzzahligkeit
/// und Hüterbereiche melden die Cluster-Türen selbst offen.
fn cluster_zahl(feld: &str, text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or(format!("Feld '{feld}' ist keine Zahl: {text}"))
}

/// Kiste UE29: das Deck sammelt für jede Cluster-Tür die Kammer-Gaben
/// (browser, breit, hoch, nah, fern, anzahl) und bei `cluster.pixel`
/// zusätzlich x, y, scheibe; ungegebene Gaben bleiben bei der
/// Tür-Vorgabe.
pub fn cluster_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    if !CLUSTER_DOK_TUEREN.contains(&tuer) {
        return Err(format!("unbekannte Deck-Tür: {tuer}"));
    }
    let gabe = |name: &str| {
        st.cluster_felder
            .get(name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let zahl = |name: &str| {
        gabe(name)
            .map(|t| cluster_zahl(name, &t).map(|v| json!(v)))
            .transpose()
    };
    let mut arg = serde_json::Map::new();
    if let Some(s) = gabe("browser") {
        arg.insert("browser".into(), json!(voice_janein("browser", &s)?));
    }
    for key in ["breit", "hoch", "nah", "fern", "anzahl"] {
        if let Some(v) = zahl(key)? {
            arg.insert(key.into(), v);
        }
    }
    if tuer == "cluster.pixel" {
        for key in ["x", "y", "scheibe"] {
            if let Some(v) = zahl(key)? {
                arg.insert(key.into(), v);
            }
        }
    }
    Ok(Value::Object(arg))
}

/// Kiste UE29: derselbe Ausführ-Weg für Klick und Test — die Tat geht
/// durch die Tür und meldet in die Konsole; was die Tür an Stempel
/// meldet, wird zur Meldung des gemeinsamen Felds.
fn cluster_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match cluster_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => {
                st.log(format!("{tuer} → {}", summarize(&v)));
                if let Some(s) = v.get("stempel").and_then(|h| h.as_str()) {
                    st.cluster_felder.insert("stempel".into(), s.to_string());
                }
            }
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

// ── Kiste UE30: das Feld-Deck ─────────────────────────────────────────────
//
// Die fünf `feld.*`-Türen des Strömungsfeld-Kerns (M17, Kiste A) — Stapel,
// Wirbel, Schub, Abfrage, Parität — sind zustandslose Rechentüren, und
// keine hatte je ein Gesicht. Sie hängen unter die Meer-Werkbank, weil
// Meer, Wasser und Schwimmen dasselbe Windfeld anzapfen, dessen Seele
// diese Türen rechnen. Hinter jedem Feld steht die Vorgabe seiner Tür:
// was leer bleibt, ist der Tür eigene Wahl; nicht-numerischer Text und
// krumme Listen scheitern im Deck, bevor eine Tür etwas hört —
// Ganzzahligkeit und Hüterbereiche melden die Türen selbst offen. Ein
// Name ist ehrlich umbenannt: das Wirbelfeld heißt `wirbel_liste`, damit
// sein Rahmen-Key nie die Tür `feld.wirbel` verkörpert. Was jede Tür an
// Stempel meldet, legt das Deck ins gemeinsame `stempel`-Feld — zweimal
// gleiche Parameter, derselbe Stempel.

/// Kiste UE30: die fünf Dokument-Türen des Strömungsfelds.
pub const FELD_DOK_TUEREN: &[&str] = &[
    "feld.stapel",
    "feld.wirbel",
    "feld.schub",
    "feld.abfrage",
    "feld.paritaet",
];

/// Kiste UE30: ein gerahmtes Feld des Feld-Decks aus der Gaben-Sammlung.
fn feld_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) {
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    terrain_feld(ui, atlas, x, y, &format!("feld.{gabe}"), bes, &mut puffer);
    felder.insert(gabe.into(), puffer);
}

/// Kiste UE30: ein breites Feld für die Listen-Gaben (Tupel durch `;`,
/// Zahlen durch `,`) — vierzig Pixel reichen für `0,0,2;4,4,1` nicht.
#[allow(clippy::too_many_arguments)]
fn feld_listenfeld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    breite: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) {
    let theme = ui.theme;
    let row = theme.metrics.row_h;
    let pad = theme.metrics.pad;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let bes_breite = atlas.measure(0, bes, 0.0)[0];
    ui.draw.text(
        atlas,
        0,
        bes,
        x,
        y + ((row - line_h) * 0.5).max(0.0),
        line_h,
        theme.colors.text_dim,
    );
    let fx = x + bes_breite + pad * 0.5;
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    ui.text_field(
        &format!("feld.{gabe}"),
        Rect::new(fx, y, (breite - bes_breite - pad * 0.5).max(40.0), row),
        &mut puffer,
    );
    felder.insert(gabe.into(), puffer);
}

/// Kiste UE30: Zahl aus dem Feld (endliche Kommazahl); Ganzzahligkeit
/// und Hüterbereiche melden die Feld-Türen selbst offen.
fn feld_zahl(feld: &str, text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or(format!("Feld '{feld}' ist keine Zahl: {text}"))
}

/// Kiste UE30: ein Zahlenpaar „x,z" — so erwarten die Türen Wind und
/// Kamera.
fn feld_paar(feld: &str, text: &str) -> Result<Value, String> {
    let teile: Vec<&str> = text.split(',').map(str::trim).collect();
    if teile.len() != 2 {
        return Err(format!("Feld '{feld}' ist kein Zahlenpaar x,z: {text}"));
    }
    let a = feld_zahl(feld, teile[0])?;
    let b = feld_zahl(feld, teile[1])?;
    Ok(json!([a, b]))
}

/// Kiste UE30: eine Tupelliste „a,b,c;a,b,c" — Wirbel (x,z,gamma),
/// Schübe (x,z,sx,sz), Punkte (x,z) oder Hindernisse (x0,z0,x1,z1);
/// eine Zeile mit zu vielen oder zu wenigen Zahlen scheitert offen.
fn feld_tupel(feld: &str, text: &str, kante: usize) -> Result<Value, String> {
    let mut liste = Vec::new();
    for zeile in text.split(';') {
        let zeile = zeile.trim();
        if zeile.is_empty() {
            continue;
        }
        let teile: Vec<&str> = zeile.split(',').map(str::trim).collect();
        if teile.len() != kante {
            return Err(format!(
                "Feld '{feld}': '{zeile}' hat {} Zahlen statt {kante}",
                teile.len()
            ));
        }
        let mut zahlen = Vec::with_capacity(kante);
        for t in teile {
            zahlen.push(feld_zahl(feld, t)?);
        }
        liste.push(json!(zahlen));
    }
    if liste.is_empty() {
        return Err(format!("Feld '{feld}' ist leer"));
    }
    Ok(Value::Array(liste))
}

/// Kiste UE30: das Deck sammelt für jede Feld-Tür die Bau-Gaben und die
/// tür-eigenen Gaben; ungegebene bleiben bei der Tür-Vorgabe. Listen
/// zerlegt das Deck aus dem Feldtext, Ganzzahligkeit und Hüterbereiche
/// prüft die Tür.
pub fn feld_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    if !FELD_DOK_TUEREN.contains(&tuer) {
        return Err(format!("unbekannte Deck-Tür: {tuer}"));
    }
    let gabe = |name: &str| {
        st.feld_felder
            .get(name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let mut arg = serde_json::Map::new();
    // Gemeinsame Bau-Parameter aller Feld-Türen.
    for key in [
        "ebenen",
        "kante",
        "zellenweite",
        "taktdauer",
        "turbulenz",
        "wirbelkraft",
        "laeufe",
        "samen",
        "schritte",
    ] {
        if let Some(text) = gabe(key) {
            arg.insert(key.into(), json!(feld_zahl(key, &text)?));
        }
    }
    if let Some(text) = gabe("wind") {
        arg.insert("wind".into(), feld_paar("wind", &text)?);
    }
    if let Some(text) = gabe("kamera") {
        arg.insert("kamera".into(), feld_paar("kamera", &text)?);
    }
    if let Some(text) = gabe("hindernisse") {
        arg.insert("hindernisse".into(), feld_tupel("hindernisse", &text, 4)?);
    }
    // Tür-eigene Gaben: der Stapel und die Parität nehmen Wirbel wie
    // Schub, der Wirbel braucht seinen Wirbel, der Schub seinen Schub,
    // die Abfrage ihre Punkte.
    match tuer {
        "feld.stapel" | "feld.paritaet" => {
            if let Some(text) = gabe("wirbel_liste") {
                arg.insert("wirbel".into(), feld_tupel("wirbel_liste", &text, 3)?);
            }
            if let Some(text) = gabe("schuebe") {
                arg.insert("schuebe".into(), feld_tupel("schuebe", &text, 4)?);
            }
        }
        "feld.wirbel" => {
            if let Some(text) = gabe("wirbel_liste") {
                arg.insert("wirbel".into(), feld_tupel("wirbel_liste", &text, 3)?);
            }
        }
        "feld.schub" => {
            if let Some(text) = gabe("schuebe") {
                arg.insert("schuebe".into(), feld_tupel("schuebe", &text, 4)?);
            }
        }
        "feld.abfrage" => {
            if let Some(text) = gabe("punkte") {
                arg.insert("punkte".into(), feld_tupel("punkte", &text, 2)?);
            }
        }
        _ => unreachable!(),
    }
    Ok(Value::Object(arg))
}

/// Kiste UE30: derselbe Ausführ-Weg für Klick und Test — die Tat geht
/// durch die Tür und meldet in die Konsole; was die Tür an Stempel
/// meldet, wird zur Meldung des gemeinsamen Felds.
fn feld_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match feld_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => {
                st.log(format!("{tuer} → {}", summarize(&v)));
                if let Some(s) = v.get("stempel").and_then(|h| h.as_str()) {
                    st.feld_felder.insert("stempel".into(), s.to_string());
                }
            }
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// Profiler-Panel (Box V): Demo/Vergessen-Knöpfe, Kennzahlenzeile,
/// Frame-Sparkline und Abschnittstabelle — jede Tat geht durch eine
/// `prof.*`-Capability, dieselbe Tür wie für die Agentin (ADR-0001,
/// ADR-0007). Der Profiler ist Laufzeit-Telemetrie, kein Dokument.
pub fn draw_prof(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let data = ctx.call("prof.get", json!({})).unwrap_or(Value::Null);

    let acts: [(&str, &str, Value); 2] = [
        ("prof.action.demo", "prof.demo", json!({})),
        ("prof.action.reset", "prof.reset", json!({})),
    ];
    let mut ax = body.x + pad;
    let ay = body.y + pad;
    for (key, cap, args) in &acts {
        let label = theme.label(key);
        let w = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        if ax + w > body.right() - pad {
            break;
        }
        if ui.button(key, Rect::new(ax, ay, w, row), label) {
            match ctx.call(cap, args.clone()) {
                Ok(v) => st.log(format!("{cap} → {}", summarize(&v))),
                Err(e) => st.log(format!("{cap} FEHLER: {e}")),
            }
        }
        ax += w + pad * 0.5;
    }

    // Kennzahlenzeile: Frames, fps, Mittel mit Rand.
    let frames = data["frames"].as_u64().unwrap_or(0);
    let fps = data["fps"].as_f64().unwrap_or(0.0);
    let mittel = data["mittel_ms"].as_f64().unwrap_or(0.0);
    let min = data["min_ms"].as_f64().unwrap_or(0.0);
    let max = data["max_ms"].as_f64().unwrap_or(0.0);
    let stats =
        format!("Frames {frames} · {fps:.0} fps · Mittel {mittel:.1} ms ({min:.1} … {max:.1})");
    let stats_y = ay + row + pad * 0.5;
    ui.draw.text(
        atlas,
        0,
        &stats,
        body.x + pad,
        stats_y,
        line_h,
        theme.colors.text_dim,
    );

    // Sparkline: der Verlauf als schmale Balken, Accent über dem
    // Eingabefeld-Grund. Reine Anzeige — Daten nur aus prof.get.
    let kurve_y = stats_y + line_h + pad * 0.5;
    let verlauf = data["verlauf"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default();
    let abs_y = body.bottom() - pad - line_h;
    let kurve_h = (abs_y - kurve_y).max(0.0);
    if !verlauf.is_empty() && kurve_h > 4.0 {
        let hoechst = verlauf
            .iter()
            .filter_map(|v| v.as_f64())
            .fold(1e-6f64, f64::max);
        let breite = ((body.w - pad * 2.0) / verlauf.len() as f32).max(1.0);
        for (i, wert) in verlauf.iter().enumerate() {
            let ms = wert.as_f64().unwrap_or(0.0);
            let h = (ms / hoechst * kurve_h as f64) as f32;
            ui.draw.rect(
                Rect::new(
                    body.x + pad + i as f32 * breite,
                    kurve_y + (kurve_h - h),
                    breite.max(1.0),
                    h,
                ),
                theme.colors.accent,
            );
        }
    }

    // Abschnittstabelle: eine Zeile pro Abschnitt (Name, Mittel, Max).
    let mut y = abs_y;
    for a in data["abschnitte"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .rev()
        .take(6)
    {
        y -= line_h;
        if y < kurve_y {
            break;
        }
        let name = a["name"].as_str().unwrap_or("?");
        let m = a["mittel_ms"].as_f64().unwrap_or(0.0);
        let x = a["max_ms"].as_f64().unwrap_or(0.0);
        let n = a["anzahl"].as_u64().unwrap_or(0);
        let zeile = format!("{name} · Ø {m:.1} · max {x:.1} · {n}×");
        ui.draw
            .text(atlas, 0, &zeile, body.x + pad, y, line_h, theme.colors.text);
    }
}

/// Terrain-Panel (Box T): Demo/Neuen Seed/Einebnen-Knöpfe, Statuszeile
/// und Miniaturprofil der Höhentabelle — jede Tat geht durch eine
/// `terrain.*`-Capability, dieselbe Tür wie für die Agentin
/// (ADR-0001, ADR-0007).
/// Ein beschriftetes Zahlenfeld der Terrain-Werkzeuge (Kiste UE9):
/// Beschriftung links, Textfeld rechts; gibt die verbrauchte Breite
/// zurück. `id` hält die Felder als eigene Focus-Targets getrennt.
fn terrain_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    id: &str,
    bes: &str,
    wert: &mut String,
) -> f32 {
    let theme = ui.theme;
    let row = theme.metrics.row_h;
    let pad = theme.metrics.pad;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let bes_breite = atlas.measure(0, bes, 0.0)[0];
    ui.draw.text(
        atlas,
        0,
        bes,
        x,
        y + ((row - line_h) * 0.5).max(0.0),
        line_h,
        theme.colors.text_dim,
    );
    let feld_w = 46.0f32;
    let fx = x + bes_breite + pad * 0.5;
    let mut puffer = wert.clone();
    ui.text_field(id, Rect::new(fx, y, feld_w, row), &mut puffer);
    *wert = puffer;
    fx + feld_w - x
}

/// Baut aus dem Panelzustand den optionalen `bereich`-Wert für Pinsel und
/// Farb-Pinsel: `None` = offenes Raster, sonst Rechteck oder Polygon
/// (erst ab drei Punkten gültig). Genau die Form, die `terrain.brush`
/// und `terrain.paint` als Maske verstehen.
fn terrain_bereich(st: &PanelState) -> Option<Value> {
    match st.terrain_maske_modus {
        1 => {
            let v: Vec<Option<f64>> = st
                .terrain_rechteck
                .iter()
                .map(|s| s.trim().parse::<f64>().ok())
                .collect();
            if v.iter().all(Option::is_some) {
                Some(json!({
                    "typ": "rechteck",
                    "von": [v[0].unwrap(), v[1].unwrap()],
                    "bis": [v[2].unwrap(), v[3].unwrap()],
                }))
            } else {
                None
            }
        }
        2 => {
            if st.terrain_polygon.len() >= 3 {
                Some(json!({
                    "typ": "polygon",
                    "punkte": st
                        .terrain_polygon
                        .iter()
                        .map(|[x, z]| json!([*x, *z]))
                        .collect::<Vec<Value>>(),
                }))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Punktliste aus Text: je Token `x,z`, getrennt durch Leerraum oder
/// Semikolon. Negative oder unvollständige Angaben fallen weg.
fn polygon_aus_text(t: &str) -> Vec<[u32; 2]> {
    t.split([' ', ';'])
        .filter(|s| !s.trim().is_empty())
        .filter_map(|token| {
            let mut it = token.split(',');
            let x = it.next()?.trim().parse::<f64>().ok()?;
            let z = it.next()?.trim().parse::<f64>().ok()?;
            if x.is_finite() && z.is_finite() && x >= 0.0 && z >= 0.0 {
                Some([x as u32, z as u32])
            } else {
                None
            }
        })
        .collect()
}

/// Die Punktliste als editierbaren Text (`x,z x,z …`).
fn polygon_text(p: &[[u32; 2]]) -> String {
    p.iter()
        .map(|[x, z]| format!("{x},{z}"))
        .collect::<Vec<_>>()
        .join(" ")
}

// ── Kiste UE11: Meer-Werkbank ────────────────────────────────────────
//
// Das Meer-Panel ist keine neue Macht, nur ein Schaufenster: jede Tat
// geht durch eine vorhandene `meer.*`-Tuer, dieselben, die auch die
// Agentin ruft. Die Zeilentabelle unten ist die einzige Wahrheit,
// welche Tuer in welchem Abschnitt wohnt; die Felder holt sich der
// Plan aus den Tuer-Schemata selbst, damit keine zweite Liste veralten
// kann. Paritaet prueft der Test.

/// Eine Zeile der Meer-Werkbank: Tuername + Abschnittsueberschrift.
pub struct MeerZeile {
    pub tuer: &'static str,
    pub abschnitt: &'static str,
}

/// Die 29 Meertueren der Werkbank, in Anzeigereihenfolge. Ein
/// Paritaetstest vergleicht diese Liste gegen die Registry.
pub const MEER_ZEILEN: &[MeerZeile] = &[
    MeerZeile {
        tuer: "meer.kachel",
        abschnitt: "Blatt",
    },
    MeerZeile {
        tuer: "meer.flaeche",
        abschnitt: "Blatt",
    },
    MeerZeile {
        tuer: "meer.brecher",
        abschnitt: "Blatt",
    },
    MeerZeile {
        tuer: "meer.schaum",
        abschnitt: "Blatt",
    },
    MeerZeile {
        tuer: "meer.schaumnetz",
        abschnitt: "Blatt",
    },
    MeerZeile {
        tuer: "meer.strom",
        abschnitt: "Blatt",
    },
    MeerZeile {
        tuer: "meer.kaustik",
        abschnitt: "Blatt",
    },
    MeerZeile {
        tuer: "meer.sturm",
        abschnitt: "Blatt",
    },
    MeerZeile {
        tuer: "meer.normalen",
        abschnitt: "Blatt",
    },
    MeerZeile {
        tuer: "meer.hs",
        abschnitt: "Blatt",
    },
    MeerZeile {
        tuer: "meer.walze",
        abschnitt: "Werkbank",
    },
    MeerZeile {
        tuer: "meer.anschlag",
        abschnitt: "Werkbank",
    },
    MeerZeile {
        tuer: "meer.sediment",
        abschnitt: "Werkbank",
    },
    MeerZeile {
        tuer: "meer.stroemung",
        abschnitt: "Werkbank",
    },
    MeerZeile {
        tuer: "meer.treiber",
        abschnitt: "Werkbank",
    },
    MeerZeile {
        tuer: "meer.brechung",
        abschnitt: "Optik",
    },
    MeerZeile {
        tuer: "meer.tiefenlicht",
        abschnitt: "Optik",
    },
    MeerZeile {
        tuer: "meer.truebung",
        abschnitt: "Optik",
    },
    MeerZeile {
        tuer: "meer.befeuchtung",
        abschnitt: "Optik",
    },
    MeerZeile {
        tuer: "meer.wetterkarte",
        abschnitt: "Wetter",
    },
    MeerZeile {
        tuer: "meer.wetter_koppel",
        abschnitt: "Wetter",
    },
    MeerZeile {
        tuer: "meer.wetter_sturm",
        abschnitt: "Wetter",
    },
    MeerZeile {
        tuer: "meer.wetter_drift",
        abschnitt: "Wetter",
    },
    MeerZeile {
        tuer: "meer.wetter_wind",
        abschnitt: "Wetter",
    },
    MeerZeile {
        tuer: "meer.wetter_wolken",
        abschnitt: "Wetter",
    },
    MeerZeile {
        tuer: "meer.flachwasser",
        abschnitt: "Flachwasser",
    },
    MeerZeile {
        tuer: "meer.kueste",
        abschnitt: "Flachwasser",
    },
    MeerZeile {
        tuer: "meer.brandung",
        abschnitt: "Flachwasser",
    },
];

/// Feld-Blöcke, die das Panel nie fuellt: verschachtelte Strukturen
/// (Segel-, Steuer-, Windwechsel- und Welt-Block) bleiben Agenten-Sache —
/// die Tueren akzeptieren sie weglassbar, die UI sendet nie einen Block.
pub const MEER_BLOCKE: &[&str] = &["welt", "segl", "autosteur", "wind_wechsel"];

/// Felder, die Zahlenlisten sind (Vektoren, Hoehenblatt): im Feld
/// leerzeichen- oder kommagetrennt, als JSON-Array in die Tuer.
pub const MEER_LISTEN: &[&str] = &[
    "hoehen",
    "normale",
    "wellenrichtung",
    "wandnormal",
    "blick",
    "wind",
    "seewaerts",
];

/// Felder, die Boolesche sind: der Umschalter-Knopf setzt sie auf
/// "wahr" oder leer; leer sendet das Feld gar nicht (Vorgabe der Tuer).
pub const MEER_BOOLS: &[&str] = &["mit_hohen", "mit_netz", "mit_normalen"];

/// Ein Punkt des Layout-Plans (aus den Schemata gebaut, nicht erfunden).
pub enum WerkbankPunkt {
    Titel(&'static str),
    Feld(String),
    Schalter(String),
    Knopf(&'static str),
}

/// Der Layout-Plan: je Abschnitt die Felder seiner Tueren (jedes Feld
/// einmal, bei der ersten Tuer, die es braucht), dann je Tuer ihr
/// Umschalter und ihr Knopf. Oeffentlich, damit der Test die Knopfe
/// gegen die Registry zaehlen kann.
pub fn meer_plan(ctx: &EditorContext) -> Vec<WerkbankPunkt> {
    let specs = ctx.capabilities.specs();
    let schema = |tuer: &str| -> Vec<String> {
        specs
            .iter()
            .find(|s| s.name == tuer)
            .and_then(|s| s.params.get("felder"))
            .and_then(|f| f.as_object())
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    };
    let mut plan = Vec::new();
    let mut gemalt: Vec<String> = Vec::new();
    let mut letzter = "";
    for z in MEER_ZEILEN {
        if z.abschnitt != letzter {
            plan.push(WerkbankPunkt::Titel(z.abschnitt));
            letzter = z.abschnitt;
        }
        for f in schema(z.tuer) {
            if MEER_BLOCKE.contains(&f.as_str()) || gemalt.contains(&f) {
                continue;
            }
            gemalt.push(f.clone());
            if MEER_BOOLS.contains(&f.as_str()) {
                plan.push(WerkbankPunkt::Schalter(f));
            } else {
                plan.push(WerkbankPunkt::Feld(f));
            }
        }
        plan.push(WerkbankPunkt::Knopf(z.tuer));
    }
    plan
}

/// Zahlenliste aus Feldtext ("0.2 0.5" oder "0,2/0.5") — None, wenn
/// irgendein Stueck keine Zahl ist.
fn meer_liste(text: &str) -> Option<Vec<f64>> {
    let teile: Vec<&str> = text
        .split([',', ' '])
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    if teile.is_empty() {
        return None;
    }
    teile.iter().map(|t| t.parse::<f64>().ok()).collect()
}

/// Argument aus den Panel-Feldern nach dem Tuer-Schema: leere Felder
/// fehlen (die Tuer meint dann ihre Vorgabe), Zahlen werden Zahlen,
/// Listen werden Arrays, der Same bleibt Zahl oder Wort. Err meldet den
/// ersten unauloesbaren Feldtext, damit die Meldung ehrlich bleibt.
fn meer_argumente(ctx: &EditorContext, st: &PanelState, tuer: &str) -> Result<Value, String> {
    let specs = ctx.capabilities.specs();
    let Some(felder) = specs
        .iter()
        .find(|s| s.name == tuer)
        .and_then(|s| s.params.get("felder"))
        .and_then(|f| f.as_object())
    else {
        return Ok(json!({}));
    };
    let mut arg = serde_json::Map::new();
    for key in felder.keys() {
        if MEER_BLOCKE.contains(&key.as_str()) {
            continue;
        }
        let text = st
            .meer_felder
            .get(key.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if text.is_empty() {
            continue;
        }
        let wert = if MEER_LISTEN.contains(&key.as_str()) {
            meer_liste(&text)
                .map(|liste| json!(liste))
                .ok_or(format!("Feld {key}: keine Zahlenliste ({text})"))?
        } else if MEER_BOOLS.contains(&key.as_str()) {
            json!(true)
        } else if key == "samen" {
            match text.parse::<f64>() {
                Ok(z) => json!(z),
                Err(_) => json!(text),
            }
        } else {
            match text.parse::<f64>() {
                Ok(z) => json!(z),
                Err(_) => return Err(format!("Feld {key}: keine Zahl ({text})")),
            }
        };
        arg.insert(key.clone(), wert);
    }
    Ok(Value::Object(arg))
}

/// Fuehrt eine Tuer mit den Feldargumenten aus und meldet das Ergebnis
/// (oder den Fehler) ins Berichtfeld des Panels.
fn meer_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match meer_argumente(ctx, st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(ant) => st.meer_ber = format!("{tuer} → {}", summarize(&ant)),
            Err(e) => st.meer_ber = format!("{tuer} FEHLER: {e}"),
        },
        Err(e) => st.meer_ber = format!("{tuer} VERSAGT: {e}"),
    }
}

/// Werkbank-Filter aus den Blattfeldern kanten/laenge — dasselbe
/// Raster, das die Wellen-Grundlagen (Walze, Anschlag) meinen.
fn meer_werkbank(st: &PanelState) -> String {
    let hole = |k: &str, vorgabe: &str| -> String {
        let text = st
            .meer_felder
            .get(k)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if text.is_empty() {
            vorgabe.to_string()
        } else {
            text
        }
    };
    format!("{} {}", hole("kanten", "24"), hole("laenge", "128"))
}

// ── Kiste UE23: das Gischt-Deck ──────────────────────────────────────────
//
// Die fünf türlosen `gischt.*`-Türen der Nässe-Speisung (stoss, rollt,
// stand, wirkung, schaum) liegen als vier Zeilen am Fuß der Meer-
// Werkbank. Alle Türen sind zustandslos und voll vorgabefertig: das
// Deck reicht nur durch, was ein Feld wirklich gibt — leere Felder
// heißen „Tür, nimm deine Vorgabe", krumme Zahlen scheitern offen.

/// Kiste UE23: die fünf Dokument-Türen der Gischt-Speisung.
pub const GISCHT_DOK_TUEREN: &[&str] = &[
    "gischt.stoss",
    "gischt.rollt",
    "gischt.stand",
    "gischt.wirkung",
    "gischt.schaum",
];

/// Kiste UE23: die Gaben, die das Deck je Tür durchreicht; alles andere
/// (basis-Dreier, Material-Gaben) bleibt Gabe der Agentin.
const GISCHT_STOSS_GABEN: &[&str] = &[
    "kanten",
    "masche",
    "tiefe_see",
    "anlauf",
    "masse",
    "radius",
    "hoehe",
    "quell_x",
    "quell_z",
    "schritte",
    "spreizung",
    "takte",
    "dt",
];
const GISCHT_NAESSE_GABEN: &[&str] = &[
    "kanten",
    "laenge",
    "wind_x",
    "wind_z",
    "staerke",
    "samen",
    "schub",
    "zeit",
    "x",
    "z",
    "y",
    "tragmass",
    "schwelle",
    "saugkraft",
    "beimischung",
    "film_glanz",
];
const GISCHT_SCHAUM_GABEN: &[&str] = &[
    "korne",
    "spreizung",
    "takte",
    "dt",
    "kanten",
    "laenge",
    "wind_x",
    "wind_z",
    "staerke",
    "samen",
    "schub",
    "zeit",
    "x",
    "z",
    "y",
    "tragmass",
    "schwelle",
];
const GISCHT_TAKT_GABEN: &[&str] = &["takte", "dt"];

/// Kiste UE23: ein gerahmtes Feld des Gischt-Decks aus der Gaben-Sammlung.
fn gischt_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) {
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    terrain_feld(ui, atlas, x, y, &format!("gischt.{gabe}"), bes, &mut puffer);
    felder.insert(gabe.into(), puffer);
}

/// Kiste UE23: Zahl aus dem Feld (endliche Kommazahl); die Türen holen
/// sich ganze Gaben selbst aus dem Wert, Vorgabe bleibt Vorgabe.
fn gischt_zahl(feld: &str, text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or(format!("Feld '{feld}' ist keine Zahl: {text}"))
}

/// Kiste UE23: das Deck sammelt für jede Gischt-Tür die gegebenen Gaben
/// aus seinen Feldern; ungegebene bleiben bei der Tür-Vorgabe.
pub fn gischt_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let gaben: &[&str] = match tuer {
        "gischt.stoss" => GISCHT_STOSS_GABEN,
        "gischt.rollt" => GISCHT_TAKT_GABEN,
        "gischt.stand" => &[],
        "gischt.wirkung" => GISCHT_NAESSE_GABEN,
        "gischt.schaum" => GISCHT_SCHAUM_GABEN,
        other => return Err(format!("unbekannte Deck-Tür: {other}")),
    };
    let mut arg = serde_json::Map::new();
    for gabe in gaben {
        if let Some(text) = st.gischt_felder.get(*gabe).map(|s| s.trim().to_string()) {
            if text.is_empty() {
                continue;
            }
            arg.insert((*gabe).into(), json!(gischt_zahl(gabe, &text)?));
        }
    }
    Ok(Value::Object(arg))
}

/// Kiste UE16/…/UE22/UE23: derselbe Ausführ-Weg für Klick
/// und Test — die Tat geht durch die Tür und meldet in die Konsole.
fn gischt_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match gischt_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// Die Meer-Werkbank (Kiste UE11): alle See-Tueren als Felder und
/// Knopfe, scrollend, Meldungen im Berichtfeld. Nichts hier erfindet
/// Wirkungen — jede Zeile ruft eine Tuer, die es schon gab.
/// Kiste UE23 hängt am Fuß das Gischt-Deck an.
pub fn draw_meer(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];

    // Klick aus dem Vor-Durchgang zuerst abarbeiten — die Meldung steht
    // dann schon im selben Bild, in dem der Knopf loslaesst.
    if let Some(tuer) = st.meer_klick.take() {
        meer_ausfuehren(ctx, st, &tuer);
    }

    let plan = meer_plan(ctx);
    let bericht_zeilen = if st.meer_ber.is_empty() {
        0.0
    } else {
        let text = summarize(&Value::String(st.meer_ber.clone()));
        (text.lines().count().max(1)) as f32 * line_h
    };
    let werk_hoehe = line_h + pad * 0.5;
    // Kiste UE23: das Gischt-Deck am Fuß — Titel plus vier Zeilen;
    // Kiste UE30: darunter das Feld-Deck — Zwischenraum, Titel und acht
    // Zeilen, damit der Rollbalken beide Decks fasst.
    let deck_hoehe = line_h
        + pad * 0.5
        + 4.0 * (row + pad * 0.5)
        + pad * 0.5
        + line_h
        + pad * 0.5
        + 8.0 * (row + pad * 0.5);
    let mut hoehe = bericht_zeilen + werk_hoehe + pad + deck_hoehe;
    for p in &plan {
        hoehe += match p {
            WerkbankPunkt::Titel(_) => row + pad * 0.5,
            WerkbankPunkt::Feld(_) | WerkbankPunkt::Schalter(_) | WerkbankPunkt::Knopf(_) => row,
        };
    }
    let off = ui.scroll("meer/scroll", body, hoehe);
    ui.draw.push_clip(body);
    let mut y = body.y + pad - off;
    let x = body.x + pad;
    let breite = (body.w - pad * 2.0).max(10.0);

    // Berichtfeld: die letzte Meldung, whatever sie sagt.
    if !st.meer_ber.is_empty() {
        let text = summarize(&Value::String(st.meer_ber.clone()));
        for zeile in text.lines() {
            ui.draw
                .text(atlas, 0, zeile, x, y, line_h, theme.colors.text_dim);
            y += line_h;
        }
        y += pad * 0.5;
    }
    // Werkbank-Zeile: Filter-Knopf + Anzeige des Rasters.
    let werkl = theme.label("meer.action.werkbank");
    let ww = atlas.measure(0, werkl, 0.0)[0] + pad * 2.0;
    if ui.button("meer/werkbank", Rect::new(x, y, ww, row), werkl) {
        st.meer_werk = meer_werkbank(st);
    }
    ui.draw.text(
        atlas,
        0,
        &format!("Raster {}", st.meer_werk),
        x + ww + pad,
        y + ((row - line_h) * 0.5).max(0.0),
        line_h,
        theme.colors.text_dim,
    );
    y += werk_hoehe + pad * 0.5;

    let bes_w = (breite * 0.42).max(70.0);
    for p in &plan {
        match p {
            WerkbankPunkt::Titel(text) => {
                y += pad * 0.5;
                ui.draw
                    .text(atlas, 1, text, x, y, line_h, theme.colors.text);
                y += row;
            }
            WerkbankPunkt::Feld(schluessel) => {
                ui.draw.text(
                    atlas,
                    0,
                    schluessel,
                    x,
                    y + ((row - line_h) * 0.5).max(0.0),
                    line_h,
                    theme.colors.text_dim,
                );
                let fv = x + bes_w;
                let mut puffer = st
                    .meer_felder
                    .get(schluessel.as_str())
                    .cloned()
                    .unwrap_or_default();
                ui.text_field(
                    &format!("meer.feld/{schluessel}"),
                    Rect::new(fv, y, (breite - bes_w).max(40.0), row),
                    &mut puffer,
                );
                st.meer_felder.insert(schluessel.clone(), puffer);
                y += row;
            }
            WerkbankPunkt::Schalter(schluessel) => {
                let an = st
                    .meer_felder
                    .get(schluessel.as_str())
                    .map(|s| !s.is_empty())
                    .unwrap_or(false);
                let knopf = format!(
                    "{}: {}",
                    theme.label(schluessel),
                    if an { "an" } else { "aus" }
                );
                let kw = atlas.measure(0, &knopf, 0.0)[0] + pad * 2.0;
                if ui.button(
                    &format!("meer.schalter/{schluessel}"),
                    Rect::new(x, y, kw, row),
                    &knopf,
                ) {
                    st.meer_felder.insert(
                        schluessel.clone(),
                        if an { String::new() } else { "wahr".into() },
                    );
                }
                y += row;
            }
            WerkbankPunkt::Knopf(tuer) => {
                let bes = theme.label(tuer);
                let kw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
                if ui.button(&format!("meer.tuer/{tuer}"), Rect::new(x, y, kw, row), bes) {
                    st.meer_klick = Some((*tuer).to_string());
                }
                y += row;
            }
        }
    }

    // ── Kiste UE23: das Gischt-Deck ───────────────────────────────────────
    // Die fünf türlosen gischt.*-Türen der Nässe-Speisung unter dem
    // Werkbank-Plan: Spritzer abgeben, altern lassen, das Buch lesen,
    // Nässe zum Material und Schaum zu Körnern machen. Alle Gaben sind
    // Zahlfelder — leer lässt der Tür ihre Vorgabe, krumm meldet offen.
    y += pad * 0.5;
    ui.draw
        .text(atlas, 1, "Dokument-Deck", x, y, line_h, theme.colors.text);
    y += line_h + pad * 0.5;
    let df = (breite - 208.0) / 3.0;
    let bx = body.right() - pad;
    // Zeile 1: der Aufschlag — der Falter gibt sein Spritzwasser ab.
    {
        gischt_feld(ui, atlas, x, y, "masche", "Masche m", &mut st.gischt_felder);
        gischt_feld(
            ui,
            atlas,
            x + df + pad,
            y,
            "anlauf",
            "Anlauf E",
            &mut st.gischt_felder,
        );
        gischt_feld(
            ui,
            atlas,
            x + (df + pad) * 2.0,
            y,
            "masse",
            "Masse kg",
            &mut st.gischt_felder,
        );
        let k = theme.label("gischt.stoss");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button("gischt.stoss", Rect::new(bx - w, y, w, row), k) {
            gischt_dok_ausfuehren(ctx, st, "gischt.stoss");
        }
        y += row + pad * 0.5;
    }
    // Zeile 2: die Nässe legt sich als Materialwirkung aufs Kleid.
    {
        gischt_feld(ui, atlas, x, y, "staerke", "Staerke", &mut st.gischt_felder);
        gischt_feld(
            ui,
            atlas,
            x + df + pad,
            y,
            "laenge",
            "Laenge m",
            &mut st.gischt_felder,
        );
        gischt_feld(
            ui,
            atlas,
            x + (df + pad) * 2.0,
            y,
            "schub",
            "Schub",
            &mut st.gischt_felder,
        );
        let k = theme.label("gischt.wirkung");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button("gischt.wirkung", Rect::new(bx - w, y, w, row), k) {
            gischt_dok_ausfuehren(ctx, st, "gischt.wirkung");
        }
        y += row + pad * 0.5;
    }
    // Zeile 3: Schaum wird gestreut — so viele Koerner, wie der Wert
    // an 'korne' hergibt.
    {
        gischt_feld(ui, atlas, x, y, "x", "Ort x", &mut st.gischt_felder);
        gischt_feld(
            ui,
            atlas,
            x + df + pad,
            y,
            "z",
            "Ort z",
            &mut st.gischt_felder,
        );
        gischt_feld(
            ui,
            atlas,
            x + (df + pad) * 2.0,
            y,
            "korne",
            "Koerner",
            &mut st.gischt_felder,
        );
        let k = theme.label("gischt.schaum");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button("gischt.schaum", Rect::new(bx - w, y, w, row), k) {
            gischt_dok_ausfuehren(ctx, st, "gischt.schaum");
        }
        y += row + pad * 0.5;
    }
    // Zeile 4: Takt und Buch — dieselbe Zeit, zwei Türen.
    {
        gischt_feld(ui, atlas, x, y, "takte", "Takte", &mut st.gischt_felder);
        gischt_feld(
            ui,
            atlas,
            x + df + pad,
            y,
            "dt",
            "dt s",
            &mut st.gischt_felder,
        );
        let w_stand = atlas.measure(0, theme.label("gischt.stand"), 0.0)[0] + pad * 2.0;
        if ui.button(
            "gischt.stand",
            Rect::new(bx - w_stand, y, w_stand, row),
            theme.label("gischt.stand"),
        ) {
            gischt_dok_ausfuehren(ctx, st, "gischt.stand");
        }
        let k = theme.label("gischt.rollt");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button(
            "gischt.rollt",
            Rect::new(bx - w_stand - pad - w, y, w, row),
            k,
        ) {
            gischt_dok_ausfuehren(ctx, st, "gischt.rollt");
        }
    }
    // ── Kiste UE30: das Feld-Deck ─────────────────────────────────────────
    // Die fünf `feld.*`-Türen des Strömungsfeld-Kerns unter dem Gischt-
    // Deck: Meer, Wasser und Schwimmen zapfen dasselbe Windfeld an, dessen
    // Seele diese Türen rechnen. Zahlfelder, Paare (x,z) und Tupellisten
    // (a,b,c;…) gehen durch die Tür wie geschrieben; leer heißt Vorgabe.
    y += pad * 0.5;
    ui.draw.text(
        atlas,
        1,
        "Dokument-Deck — Feld",
        x,
        y,
        line_h,
        theme.colors.text,
    );
    y += line_h + pad * 0.5;
    #[allow(clippy::too_many_arguments)]
    fn feldsknopf(
        ui: &mut Ui,
        atlas: &FontAtlas,
        theme: &Theme,
        tuer: &str,
        rand: f32,
        y: f32,
        row: f32,
        pad: f32,
        ctx: &EditorContext,
        st: &mut PanelState,
    ) -> f32 {
        let k = theme.label(tuer);
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button(tuer, Rect::new(rand - w, y, w, row), k) {
            feld_dok_ausfuehren(ctx, st, tuer);
        }
        w
    }
    let ff = (breite - 130.0) / 3.0;
    // Zeile 1: das Bauwerk — Ebenen, Kante, Zellenweite; der Stapel tritt an.
    {
        feld_feld(ui, atlas, x, y, "ebenen", "Ebenen", &mut st.feld_felder);
        feld_feld(
            ui,
            atlas,
            x + ff + pad,
            y,
            "kante",
            "Kante",
            &mut st.feld_felder,
        );
        feld_feld(
            ui,
            atlas,
            x + (ff + pad) * 2.0,
            y,
            "zellenweite",
            "Zelle m",
            &mut st.feld_felder,
        );
        feldsknopf(ui, atlas, theme, "feld.stapel", bx, y, row, pad, ctx, st);
        y += row + pad * 0.5;
    }
    // Zeile 2: Wind und Zähigkeit — die Parität misst denselben Stapel
    // seriell und über den Aufgaben-Pool.
    {
        feld_feld(ui, atlas, x, y, "wind", "Wind x,z", &mut st.feld_felder);
        feld_feld(
            ui,
            atlas,
            x + ff + pad,
            y,
            "turbulenz",
            "Turbulenz",
            &mut st.feld_felder,
        );
        feld_feld(
            ui,
            atlas,
            x + (ff + pad) * 2.0,
            y,
            "wirbelkraft",
            "Wirbelkraft",
            &mut st.feld_felder,
        );
        feldsknopf(ui, atlas, theme, "feld.paritaet", bx, y, row, pad, ctx, st);
        y += row + pad * 0.5;
    }
    // Zeile 3: Takt, Läufe, Same und Schritte — vier Felder ohne Knopf.
    {
        let f4 = (breite - 3.0 * pad) / 4.0;
        feld_feld(ui, atlas, x, y, "taktdauer", "Takt s", &mut st.feld_felder);
        feld_feld(
            ui,
            atlas,
            x + f4 + pad,
            y,
            "laeufe",
            "Läufe",
            &mut st.feld_felder,
        );
        feld_feld(
            ui,
            atlas,
            x + (f4 + pad) * 2.0,
            y,
            "samen",
            "Same",
            &mut st.feld_felder,
        );
        feld_feld(
            ui,
            atlas,
            x + (f4 + pad) * 3.0,
            y,
            "schritte",
            "Schritte",
            &mut st.feld_felder,
        );
        y += row + pad * 0.5;
    }
    // Zeile 4: der Wirbel — Liste [x,z,gamma]; ein Wirbel dreht, er bläst
    // nicht auf.
    {
        let bw = atlas.measure(0, theme.label("feld.wirbel"), 0.0)[0] + pad * 2.0;
        feld_listenfeld(
            ui,
            atlas,
            x,
            y,
            breite - bw - pad,
            "wirbel_liste",
            "Wirbel x,z,gamma",
            &mut st.feld_felder,
        );
        feldsknopf(ui, atlas, theme, "feld.wirbel", bx, y, row, pad, ctx, st);
        y += row + pad * 0.5;
    }
    // Zeile 5: der Schub — Liste [x,z,sx,sz]; ein Schub bläst auf.
    {
        let bw = atlas.measure(0, theme.label("feld.schub"), 0.0)[0] + pad * 2.0;
        feld_listenfeld(
            ui,
            atlas,
            x,
            y,
            breite - bw - pad,
            "schuebe",
            "Schub x,z,sx,sz",
            &mut st.feld_felder,
        );
        feldsknopf(ui, atlas, theme, "feld.schub", bx, y, row, pad, ctx, st);
        y += row + pad * 0.5;
    }
    // Zeile 6: die Abfrage — Punkte [x,z] und die Kamera [x,z].
    {
        let bw = atlas.measure(0, theme.label("feld.abfrage"), 0.0)[0] + pad * 2.0;
        let kw = (breite - bw - pad) * 0.4;
        feld_feld(ui, atlas, x, y, "kamera", "Kamera x,z", &mut st.feld_felder);
        feld_listenfeld(
            ui,
            atlas,
            x + kw + pad,
            y,
            breite - bw - pad - kw - pad,
            "punkte",
            "Punkte x,z;x,z",
            &mut st.feld_felder,
        );
        feldsknopf(ui, atlas, theme, "feld.abfrage", bx, y, row, pad, ctx, st);
        y += row + pad * 0.5;
    }
    // Zeile 7: Hindernisse — Rechtecke [x0,z0,x1,z1]; sie machen die
    // Abfrage fest und stehen jedem Stapel im Weg.
    {
        feld_listenfeld(
            ui,
            atlas,
            x,
            y,
            breite,
            "hindernisse",
            "Hindernisse x0,z0,x1,z1;…",
            &mut st.feld_felder,
        );
        y += row + pad * 0.5;
    }
    // Zeile 8: der Stempel — die Meldung der letzten Tür, fürs Nachprüfen:
    // zustandslos heißt zweimal gleiche Parameter, derselbe Stempel.
    {
        feld_listenfeld(
            ui,
            atlas,
            x,
            y,
            breite,
            "stempel",
            "Stempel — Meldung",
            &mut st.feld_felder,
        );
    }

    ui.draw.pop_clip();
}

// ── Kiste UE12: PCG-Werkbank ──────────────────────────────────────────────

/// Eine Zeile des PCG-Werkbank-Plans: Tuer und ihr Abschnitt.
pub struct PcgZeile {
    pub tuer: &'static str,
    pub abschnitt: &'static str,
}

/// Die 14 prozeduralen Tueren der Werkbank, in Anzeigereihenfolge.
/// Ein Paritaetstest vergleicht diese Liste gegen die Registry.
pub const PCG_ZEILEN: &[PcgZeile] = &[
    PcgZeile {
        tuer: "pcg.describe",
        abschnitt: "Dokument",
    },
    PcgZeile {
        tuer: "pcg.variation",
        abschnitt: "Dokument",
    },
    PcgZeile {
        tuer: "pcg.strom",
        abschnitt: "Stroeme",
    },
    PcgZeile {
        tuer: "pcg.feld",
        abschnitt: "Stroeme",
    },
    PcgZeile {
        tuer: "pcg.chip",
        abschnitt: "Kapitel",
    },
    PcgZeile {
        tuer: "pcg.zelle",
        abschnitt: "Kapitel",
    },
    PcgZeile {
        tuer: "pcg.stream",
        abschnitt: "Streamer",
    },
    PcgZeile {
        tuer: "pcg.karte",
        abschnitt: "Karten",
    },
    PcgZeile {
        tuer: "pcg.wert",
        abschnitt: "Karten",
    },
    PcgZeile {
        tuer: "pcg.inpaint",
        abschnitt: "Edits",
    },
    PcgZeile {
        tuer: "pcg.ueber",
        abschnitt: "Edits",
    },
    PcgZeile {
        tuer: "pcg.backe",
        abschnitt: "Edits",
    },
    PcgZeile {
        tuer: "pcg.graph",
        abschnitt: "Graphen",
    },
    PcgZeile {
        tuer: "pcg.erzeuge",
        abschnitt: "Graphen",
    },
];

/// Felder, die das Panel nie aus dem Schema malt: `dokument` wohnt im
/// eigenen Textfeld ueber dem Plan — es ist JSON, kein Formularwert.
pub const PCG_BLOCKE: &[&str] = &["dokument"];

/// Boolesche Felder der Werkbank: der Umschalter setzt sie auf „wahr"
/// oder leer; leer sendet das Feld gar nicht (Vorgabe der Tuer).
pub const PCG_BOOLS: &[&str] = &["punkte"];

/// Schema-Felder mit zusammengesetzter oder freier Gestalt: sie bekommen
/// diese Panel-Schluessel — ein Zahlenpaar zwei Felder, ein freies
/// JSON-Stueck eines, das vor dem Senden gelesen wird.
pub const PCG_GEBAUDE: &[(&str, &[&str])] = &[
    ("von", &["von_a", "von_b"]),
    ("bis", &["bis_a", "bis_b"]),
    ("zelle", &["zelle_a", "zelle_b"]),
    ("position", &["pos_a", "pos_b"]),
    ("anker", &["anker_a", "anker_b"]),
    ("knoten", &["knoten_json"]),
    ("edite", &["edite_json"]),
];

/// Die Panel-Schluessel, hinter denen ein Schema-Feld editierbar wird.
fn pcg_schluessel(feld: &str) -> Vec<String> {
    match PCG_GEBAUDE.iter().find(|(f, _)| *f == feld) {
        Some((_, schl)) => schl.iter().map(|s| s.to_string()).collect(),
        None => vec![feld.to_string()],
    }
}

/// Der Layout-Plan der Werkbank: je Abschnitt die Felder ihrer Tueren
/// (jedes Feld einmal, bei der ersten Tuer, die es braucht), dann je
/// Tuer ihr Umschalter und ihr Knopf. Oeffentlich, damit der Test die
/// Knopfe gegen die Registry zaehlen kann.
pub fn pcg_plan(ctx: &EditorContext) -> Vec<WerkbankPunkt> {
    let specs = ctx.capabilities.specs();
    let schema = |tuer: &str| -> Vec<String> {
        specs
            .iter()
            .find(|s| s.name == tuer)
            .and_then(|s| s.params.get("felder"))
            .and_then(|f| f.as_object())
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    };
    let mut plan = Vec::new();
    let mut gemalt: Vec<String> = Vec::new();
    let mut letzter = "";
    for z in PCG_ZEILEN {
        if z.abschnitt != letzter {
            plan.push(WerkbankPunkt::Titel(z.abschnitt));
            letzter = z.abschnitt;
        }
        for f in schema(z.tuer) {
            if PCG_BLOCKE.contains(&f.as_str()) {
                continue;
            }
            for s in pcg_schluessel(&f) {
                if gemalt.contains(&s) {
                    continue;
                }
                gemalt.push(s.clone());
                if PCG_BOOLS.contains(&s.as_str()) {
                    plan.push(WerkbankPunkt::Schalter(s));
                } else {
                    plan.push(WerkbankPunkt::Feld(s));
                }
            }
        }
        plan.push(WerkbankPunkt::Knopf(z.tuer));
    }
    plan
}

/// Einstiegsvorlage der Werkbank: ein Dokument mit zwei Schichten, in
/// der Form, die der Kernel abnickt — `pcg.describe` meldet es gluettig.
/// Die Saat ist duenn (0.02/m²), damit auch eine Clipmap-Zelle mit
/// mehreren Stufen unter der Punkte-Kappe bleibt.
pub const PCG_VORLAGE: &str = concat!(
    r#"{"gelaende":{"okaven":4,"hoehe":12.0},"#,
    r#""streusaat":{"dichte":0.02,"art":"wiese"}}"#,
);

/// Text eines Feldes, trimmt; leer ist kein Feld.
fn pcg_text(st: &PanelState, schluessel: &str) -> Option<String> {
    st.pcg_felder
        .get(schluessel)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Zahlenfeld-Gabe: ganze Zahlen gehen als Ganzzahlen hinaus — mehrere
/// Tueren verlangen welche (`as_i64` versagt bei Fliesskommata).
fn pcg_zahl(st: &PanelState, schluessel: &str) -> Result<Option<Value>, String> {
    match pcg_text(st, schluessel) {
        None => Ok(None),
        Some(text) => match text.parse::<f64>().ok().filter(|v| v.is_finite()) {
            Some(v) if v.fract() == 0.0 && v.abs() < 1e15 => Ok(Some(json!(v as i64))),
            Some(v) => Ok(Some(json!(v))),
            None => Err(format!("Feld {schluessel}: keine Zahl ({text})")),
        },
    }
}

/// Ein Zahlenpaar als Zweierfeld: beide Haelften oder keine — eine
/// halbe Koordinate waere eine Luege, also meldet sie das Panel selbst.
fn pcg_paar(st: &PanelState, name: &str, a: &str, b: &str) -> Result<Option<Value>, String> {
    match (pcg_zahl(st, a)?, pcg_zahl(st, b)?) {
        (Some(x), Some(y)) => Ok(Some(json!([x, y]))),
        (None, None) => Ok(None),
        _ => Err(format!("Feld {name}: beide Zahlen noetig ({a}, {b})")),
    }
}

/// Ein Feld mit freiem JSON-Text (Knoten-Kette, Edit-Liste).
fn pcg_json(st: &PanelState, schluessel: &str) -> Result<Option<Value>, String> {
    match pcg_text(st, schluessel) {
        None => Ok(None),
        Some(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| format!("Feld {schluessel}: kein JSON ({e})")),
    }
}

/// Die Tuer-Gaben: das Dokument aus seinem Textfeld, den Rest aus dem
/// Feldplan — leere Felder fehlen (die Tuer meint dann ihre Vorgabe),
/// ganze Zahlen bleiben welche, Paare und JSON werden zusammengefuegt.
/// Err meldet den ersten unauloesbaren Feldtext, damit die Meldung
/// ehrlich bleibt.
fn pcg_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    if st.pcg_dok.trim().is_empty() {
        return Err("Dokument ist leer".into());
    }
    let dok: Value =
        serde_json::from_str(&st.pcg_dok).map_err(|e| format!("Dokument ist kein JSON ({e})"))?;
    let mut arg = serde_json::Map::new();
    arg.insert("dokument".into(), dok);
    for schluessel in ["schicht", "graph", "karte", "wirkung", "art"] {
        if let Some(text) = pcg_text(st, schluessel) {
            arg.insert(schluessel.to_string(), json!(text));
        }
    }
    for schluessel in [
        "zaehler",
        "anzahl",
        "okaven",
        "x",
        "z",
        "y",
        "cx",
        "cz",
        "kante",
        "stufe",
        "basis",
        "frames",
        "radius",
        "stufen",
        "inflight",
        "budget_bytes",
        "skala",
        "index",
        "neuer_wert",
    ] {
        if let Some(wert) = pcg_zahl(st, schluessel)? {
            arg.insert(schluessel.to_string(), wert);
        }
    }
    if pcg_text(st, "punkte").is_some() {
        arg.insert("punkte".into(), json!(true));
    }
    for (name, a, b) in [
        ("von", "von_a", "von_b"),
        ("bis", "bis_a", "bis_b"),
        ("zelle", "zelle_a", "zelle_b"),
        ("position", "pos_a", "pos_b"),
    ] {
        if let Some(wert) = pcg_paar(st, name, a, b)? {
            arg.insert(name.to_string(), wert);
        }
    }
    // Die freien Stuecke gehoeren je einer Tuer: Anker Listen dem
    // Streamer, Knoten dem Graphen, Edite der Uebermalung.
    if tuer == "pcg.stream" {
        if let Some(wert) = pcg_paar(st, "anker", "anker_a", "anker_b")? {
            arg.insert("anker".into(), json!([wert]));
        }
    } else if tuer == "pcg.graph" {
        if let Some(wert) = pcg_json(st, "knoten_json")? {
            arg.insert("knoten".into(), wert);
        }
    } else if tuer == "pcg.ueber" {
        if let Some(wert) = pcg_json(st, "edite_json")? {
            arg.insert("edite".into(), wert);
        }
    }
    Ok(Value::Object(arg))
}

/// Fuehrt eine Tuer mit Dokument und Feldgaben aus und meldet das
/// Ergebnis (oder den Fehler) ins Berichtfeld; ein zurueckgemeldetes
/// „dokument_neu" haelt sie zum Uebernehmen bereit.
fn pcg_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match pcg_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(ant) => {
                st.pcg_ber = format!("{tuer} → {}", summarize(&ant));
                st.pcg_dok_neu = ant
                    .get("dokument_neu")
                    .filter(|v| !v.is_null())
                    .and_then(|v| serde_json::to_string(v).ok());
            }
            Err(e) => st.pcg_ber = format!("{tuer} FEHLER: {e}"),
        },
        Err(e) => st.pcg_ber = format!("{tuer} VERSAGT: {e}"),
    }
}

/// Uebernimmt das zurueckgemeldete Dokument als neuen Werkbank-Text.
fn pcg_uebernehmen(st: &mut PanelState) {
    if let Some(neu) = st.pcg_dok_neu.take() {
        st.pcg_dok = neu;
        st.pcg_ber = "Dokument ersetzt (dokument_neu)".into();
    }
}

// ── Kiste UE25: das Welt-Strom-Deck ────────────────────────────────────────
//
// Die zwölf `world.*`-Türen der Agent-Streaming-Welt (M3) stehen seit diesem
// Kasten im Register des Editors (`crate::welt_strom` meldet sie an) — hier
// bekommen sie ihr Gesicht: unter der PCG-Werkbank, deren Marsch das Zellwerk
// schon zeigte. Leere Gaben lassen der Tür ihre Pflicht — fehlt sie, sagt die
// Tür offen `Parameter '…' fehlt`; krumme Gaben scheitern im Deck, bevor sie
// eine Tür sehen.

/// Kiste UE25: die zwölf Dokument-Türen der Streaming-Welt.
pub const WELT_DOK_TUEREN: &[&str] = &[
    "world.camera.set",
    "world.tick",
    "world.stats",
    "world.height",
    "world.cell.at",
    "world.cell.state",
    "world.cells.resident",
    "world.hlod.list",
    "world.instance.spawn",
    "world.instance.move",
    "world.instance.remove",
    "world.instances.list",
];

/// Kiste UE25: ein gerahmtes Feld des Welt-Decks aus der Gaben-Sammlung.
fn welt_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) {
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    terrain_feld(ui, atlas, x, y, &format!("welt.{gabe}"), bes, &mut puffer);
    felder.insert(gabe.into(), puffer);
}

/// Kiste UE25: ganze Zahl aus dem Feld — Zell-Adressen, Ebenen und
/// Instanz-Nummern sind Ganzzahlen; Krummes meldet offen.
fn welt_ganze(feld: &str, text: &str) -> Result<i64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && v.fract() == 0.0 && v.abs() < (i64::MAX as f64))
        .map(|v| v as i64)
        .ok_or(format!("Feld '{feld}' ist keine ganze Zahl: {text}"))
}

/// Kiste UE25: das Deck sammelt für jede Welt-Tür, was seine Felder wirklich
/// geben; ungegebene Gaben bleiben bei der Tür-Pflicht.
pub fn welt_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let gabe = |name: &str| {
        st.welt_felder
            .get(name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let zahl = |name: &str| gabe(name).map(|t| voice_zahl(name, &t)).transpose();
    let ganze = |name: &str| gabe(name).map(|t| welt_ganze(name, &t)).transpose();
    let mut arg = serde_json::Map::new();
    match tuer {
        "world.stats" | "world.instances.list" => {}
        "world.tick" => {
            if let Some(v) = zahl("dt")? {
                arg.insert("dt".into(), json!(v));
            }
        }
        "world.height" | "world.cell.at" | "world.camera.set" | "world.instance.spawn" => {
            if let Some(v) = zahl("x")? {
                arg.insert("x".into(), json!(v));
            }
            if let Some(v) = zahl("z")? {
                arg.insert("z".into(), json!(v));
            }
        }
        "world.cell.state" => {
            if let Some(v) = ganze("ebene")? {
                arg.insert("ebene".into(), json!(v));
            }
            if let Some(v) = ganze("zx")? {
                arg.insert("x".into(), json!(v));
            }
            if let Some(v) = ganze("zz")? {
                arg.insert("z".into(), json!(v));
            }
        }
        "world.cells.resident" => {
            if let Some(v) = ganze("ebene")? {
                arg.insert("ebene".into(), json!(v));
            }
        }
        "world.hlod.list" => {
            if let Some(s) = gabe("sichtbar") {
                arg.insert("nur_sichtbare".into(), json!(voice_janein("sichtbar", &s)?));
            }
        }
        "world.instance.move" => {
            if let Some(v) = ganze("id")? {
                arg.insert("id".into(), json!(v));
            }
            if let Some(v) = zahl("x")? {
                arg.insert("x".into(), json!(v));
            }
            if let Some(v) = zahl("z")? {
                arg.insert("z".into(), json!(v));
            }
        }
        "world.instance.remove" => {
            if let Some(v) = ganze("id")? {
                arg.insert("id".into(), json!(v));
            }
        }
        other => return Err(format!("unbekannte Deck-Tür: {other}")),
    }
    Ok(Value::Object(arg))
}

/// Kiste UE16/…/UE24/UE25: derselbe Ausführ-Weg für Klick
/// und Test — die Tat geht durch die Tür und meldet in die Konsole.
fn welt_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match welt_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// Die PCG-Werkbank (Kiste UE12): alle prozeduralen Tueren ueber ein
/// Dokument, scrollend, Meldungen im Berichtfeld. Nichts hier erfindet
/// Wirkungen — jede Zeile ruft eine Tuer, die es schon gab.
/// Kiste UE25 hängt am Fuß das Welt-Strom-Deck an.
pub fn draw_pcg(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];

    // Klick aus dem Vor-Durchgang zuerst abarbeiten — die Meldung steht
    // dann schon im selben Bild, in dem der Knopf loslaesst.
    if let Some(tuer) = st.pcg_klick.take() {
        if tuer == "uebernehmen" {
            pcg_uebernehmen(st);
        } else {
            pcg_ausfuehren(ctx, st, &tuer);
        }
    }
    // Kiste UE25: auch das Welt-Deck arbeitet seinen Klick vor.
    if let Some(tuer) = st.welt_klick.take() {
        welt_dok_ausfuehren(ctx, st, &tuer);
    }

    let plan = pcg_plan(ctx);
    let bericht_zeilen = if st.pcg_ber.is_empty() {
        0.0
    } else {
        let text = summarize(&Value::String(st.pcg_ber.clone()));
        (text.lines().count().max(1)) as f32 * line_h
    };
    let aktion_h = row * 2.0 + pad * 0.5;
    let mut hoehe = bericht_zeilen + aktion_h + pad;
    // Kiste UE25: das Welt-Strom-Deck am Fuß — Titel plus vier Zeilen.
    hoehe += line_h + pad * 0.5 + 4.0 * (row + pad * 0.5);
    for p in &plan {
        hoehe += match p {
            WerkbankPunkt::Titel(_) => row + pad * 0.5,
            WerkbankPunkt::Feld(_) | WerkbankPunkt::Schalter(_) | WerkbankPunkt::Knopf(_) => row,
        };
    }
    let off = ui.scroll("pcg/scroll", body, hoehe);
    ui.draw.push_clip(body);
    let mut y = body.y + pad - off;
    let x = body.x + pad;
    let breite = (body.w - pad * 2.0).max(10.0);

    // Berichtfeld: die letzte Meldung, whatever sie sagt.
    if !st.pcg_ber.is_empty() {
        let text = summarize(&Value::String(st.pcg_ber.clone()));
        for zeile in text.lines() {
            ui.draw
                .text(atlas, 0, zeile, x, y, line_h, theme.colors.text_dim);
            y += line_h;
        }
        y += pad * 0.5;
    }

    let bes_w = (breite * 0.42).max(70.0);
    // Dokumentenzeile: die JSON-Welt als Textfeld (Einzeile).
    ui.draw.text(
        atlas,
        1,
        theme.label("pcg.feld.dokument"),
        x,
        y + ((row - line_h) * 0.5).max(0.0),
        line_h,
        theme.colors.text_dim,
    );
    ui.text_field(
        "pcg/dok",
        Rect::new(x + bes_w, y, (breite - bes_w).max(40.0), row),
        &mut st.pcg_dok,
    );
    y += row + pad * 0.5;
    // Aktionzeile: Vorlage und Uebernehmen (letzteres nur mit Vorrat).
    let vorl = theme.label("pcg.action.vorlage");
    let vw = atlas.measure(0, vorl, 0.0)[0] + pad * 2.0;
    if ui.button("pcg/vorlage", Rect::new(x, y, vw, row), vorl) {
        st.pcg_dok = PCG_VORLAGE.to_string();
        st.pcg_felder.insert("schicht".into(), "streusaat".into());
    }
    let ueb = theme.label("pcg.action.uebernehmen");
    let uw = atlas.measure(0, ueb, 0.0)[0] + pad * 2.0;
    if st.pcg_dok_neu.is_some()
        && ui.button("pcg/uebernehmen", Rect::new(x + vw + pad, y, uw, row), ueb)
    {
        st.pcg_klick = Some("uebernehmen".into());
    }
    y += row + pad;

    for p in &plan {
        match p {
            WerkbankPunkt::Titel(text) => {
                y += pad * 0.5;
                ui.draw
                    .text(atlas, 1, text, x, y, line_h, theme.colors.text);
                y += row;
            }
            WerkbankPunkt::Feld(schluessel) => {
                ui.draw.text(
                    atlas,
                    0,
                    schluessel,
                    x,
                    y + ((row - line_h) * 0.5).max(0.0),
                    line_h,
                    theme.colors.text_dim,
                );
                let fv = x + bes_w;
                let mut puffer = st
                    .pcg_felder
                    .get(schluessel.as_str())
                    .cloned()
                    .unwrap_or_default();
                ui.text_field(
                    &format!("pcg.feld/{schluessel}"),
                    Rect::new(fv, y, (breite - bes_w).max(40.0), row),
                    &mut puffer,
                );
                st.pcg_felder.insert(schluessel.clone(), puffer);
                y += row;
            }
            WerkbankPunkt::Schalter(schluessel) => {
                let an = st
                    .pcg_felder
                    .get(schluessel.as_str())
                    .map(|s| !s.is_empty())
                    .unwrap_or(false);
                let knopf = format!(
                    "{}: {}",
                    theme.label(schluessel),
                    if an { "an" } else { "aus" }
                );
                let kw = atlas.measure(0, &knopf, 0.0)[0] + pad * 2.0;
                if ui.button(
                    &format!("pcg.schalter/{schluessel}"),
                    Rect::new(x, y, kw, row),
                    &knopf,
                ) {
                    st.pcg_felder.insert(
                        schluessel.clone(),
                        if an { String::new() } else { "wahr".into() },
                    );
                }
                y += row;
            }
            WerkbankPunkt::Knopf(tuer) => {
                let bes = theme.label(tuer);
                let kw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
                if ui.button(&format!("pcg.tuer/{tuer}"), Rect::new(x, y, kw, row), bes) {
                    st.pcg_klick = Some((*tuer).to_string());
                }
                y += row;
            }
        }
    }

    // ── Kiste UE25: das Welt-Strom-Deck ───────────────────────────────────
    // Die zwölf world.*-Türen der Agent-Streaming-Welt (M3) unter dem
    // Werkbank-Plan: Kamera setzen, Ticks treiben, Höhe und Zelle lesen,
    // HLOD und Residentes auflisten, Instanzen gebären, wandern, sterben.
    // Leere Gaben lassen der Tür ihre Pflicht, krumme scheitern offen,
    // bevor eine Gabe die Tür erreicht.
    y += pad * 0.5;
    ui.draw
        .text(atlas, 1, "Dokument-Deck", x, y, line_h, theme.colors.text);
    y += line_h + pad * 0.5;
    let df = (breite - 208.0) / 3.0;
    let bx = body.right() - pad;
    // Zeile 1: die Kamera führen und die Welt antreiben (x, z).
    {
        welt_feld(ui, atlas, x, y, "x", "X (m)", &mut st.welt_felder);
        welt_feld(
            ui,
            atlas,
            x + df + pad,
            y,
            "z",
            "Z (m)",
            &mut st.welt_felder,
        );
        let w_tick = atlas.measure(0, theme.label("world.tick"), 0.0)[0] + pad * 2.0;
        if ui.button(
            "world.tick",
            Rect::new(bx - w_tick, y, w_tick, row),
            theme.label("world.tick"),
        ) {
            st.welt_klick = Some("world.tick".into());
        }
        let k = theme.label("world.camera.set");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button(
            "world.camera.set",
            Rect::new(bx - w_tick - pad - w, y, w, row),
            k,
        ) {
            st.welt_klick = Some("world.camera.set".into());
        }
        y += row + pad * 0.5;
    }
    // Zeile 2: den Takt setzen und Boden wie Zelle am Punkt lesen (dt).
    {
        welt_feld(ui, atlas, x, y, "dt", "dt (s)", &mut st.welt_felder);
        let w_h = atlas.measure(0, theme.label("world.height"), 0.0)[0] + pad * 2.0;
        if ui.button(
            "world.height",
            Rect::new(bx - w_h, y, w_h, row),
            theme.label("world.height"),
        ) {
            st.welt_klick = Some("world.height".into());
        }
        let k = theme.label("world.cell.at");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button("world.cell.at", Rect::new(bx - w_h - pad - w, y, w, row), k) {
            st.welt_klick = Some("world.cell.at".into());
        }
        y += row + pad * 0.5;
    }
    // Zeile 3: Zell-Adressen und Ebenen lesen (ebene, zx, zz).
    {
        welt_feld(ui, atlas, x, y, "ebene", "Ebene", &mut st.welt_felder);
        welt_feld(
            ui,
            atlas,
            x + df + pad,
            y,
            "zx",
            "Zell-X",
            &mut st.welt_felder,
        );
        welt_feld(
            ui,
            atlas,
            x + 2.0 * (df + pad),
            y,
            "zz",
            "Zell-Z",
            &mut st.welt_felder,
        );
        let w_r = atlas.measure(0, theme.label("world.cells.resident"), 0.0)[0] + pad * 2.0;
        if ui.button(
            "world.cells.resident",
            Rect::new(bx - w_r, y, w_r, row),
            theme.label("world.cells.resident"),
        ) {
            st.welt_klick = Some("world.cells.resident".into());
        }
        let k = theme.label("world.cell.state");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button(
            "world.cell.state",
            Rect::new(bx - w_r - pad - w, y, w, row),
            k,
        ) {
            st.welt_klick = Some("world.cell.state".into());
        }
        y += row + pad * 0.5;
    }
    // Zeile 4: Instanzen treiben und die Ferne auflisten (id, sichtbar).
    {
        welt_feld(ui, atlas, x, y, "id", "Instanz", &mut st.welt_felder);
        welt_feld(
            ui,
            atlas,
            x + df + pad,
            y,
            "sichtbar",
            "HLOD nur sichtbar",
            &mut st.welt_felder,
        );
        let mut kante = bx;
        for tuer in [
            "world.stats",
            "world.hlod.list",
            "world.instance.spawn",
            "world.instance.move",
            "world.instances.list",
            "world.instance.remove",
        ] {
            let k = theme.label(tuer);
            let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
            kante -= w;
            if ui.button(tuer, Rect::new(kante, y, w, row), k) {
                st.welt_klick = Some(tuer.into());
            }
            kante -= pad;
        }
    }
    ui.draw.pop_clip();
}

// ── Kiste UE14: Klang-Pult (Mikrofon + Raum-Akustik) ─────────────────────

/// Eine Zeile des Klang-Pults: Tuer und ihr Abschnitt.
pub struct KlangZeile {
    pub tuer: &'static str,
    pub abschnitt: &'static str,
}

/// Die zehn Aufnahme- und Akustik-Türen des Pults, in Anzeigereihenfolge.
/// Ein Paritaetstest vergleicht diese Liste gegen die Registry.
pub const KLANG_ZEILEN: &[KlangZeile] = &[
    KlangZeile {
        tuer: "mikro.geraete",
        abschnitt: "Aufnahme",
    },
    KlangZeile {
        tuer: "mikro.start",
        abschnitt: "Aufnahme",
    },
    KlangZeile {
        tuer: "mikro.status",
        abschnitt: "Aufnahme",
    },
    KlangZeile {
        tuer: "mikro.stop",
        abschnitt: "Aufnahme",
    },
    KlangZeile {
        tuer: "mikro.hear",
        abschnitt: "Verstehen",
    },
    KlangZeile {
        tuer: "schall.ort",
        abschnitt: "Ort & Lage",
    },
    KlangZeile {
        tuer: "schall.lage",
        abschnitt: "Ort & Lage",
    },
    KlangZeile {
        tuer: "schall.betten",
        abschnitt: "Betten & Hall",
    },
    KlangZeile {
        tuer: "schall.bett",
        abschnitt: "Betten & Hall",
    },
    KlangZeile {
        tuer: "schall.hall",
        abschnitt: "Betten & Hall",
    },
];

/// Schema-Felder mit zusammengesetzter Gestalt: ein Koordinatenpaar
/// bekommt zwei Zahlenfelder, eine Objekt-Liste ein freies JSON-Feld.
pub const KLANG_GEBAUDE: &[(&str, &[&str])] = &[
    ("quelle", &["quelle_a", "quelle_b"]),
    ("hoerer", &["hoerer_a", "hoerer_b"]),
    ("blick", &["blick_a", "blick_b"]),
    ("rechts", &["rechts_a", "rechts_b"]),
    ("zonen", &["zonen_json"]),
    ("waende", &["waende_json"]),
];

/// Boolesche Felder des Pults: der Umschalter setzt sie auf „wahr" oder
/// leer; leer sendet das Feld gar nicht (Vorgabe der Tuer).
pub const KLANG_BOOLS: &[&str] = &["eax"];

/// Textfelder, die Zahlen bleiben muessen (Freitext-Felder fehlen hier).
pub const KLANG_TEXTE: &[&str] = &["ziel", "datei", "modell", "bett", "preset"];

/// Die Panel-Schluessel, hinter denen ein Schema-Feld editierbar wird.
fn klang_schluessel(feld: &str) -> Vec<String> {
    match KLANG_GEBAUDE.iter().find(|(f, _)| *f == feld) {
        Some((_, schl)) => schl.iter().map(|s| s.to_string()).collect(),
        None => vec![feld.to_string()],
    }
}

/// Der Layout-Plan des Pults: je Abschnitt die Felder seiner Tueren
/// (jedes Feld einmal, bei der ersten Tuer, die es braucht), dann je
/// Tuer ihr Umschalter und ihr Knopf. Oeffentlich, damit der Test die
/// Knopfe gegen die Registry zaehlen kann.
pub fn klang_plan(ctx: &EditorContext) -> Vec<WerkbankPunkt> {
    let specs = ctx.capabilities.specs();
    let schema = |tuer: &str| -> Vec<String> {
        specs
            .iter()
            .find(|s| s.name == tuer)
            .and_then(|s| s.params.get("felder"))
            .and_then(|f| f.as_object())
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    };
    let mut plan = Vec::new();
    let mut gemalt: Vec<String> = Vec::new();
    let mut letzter = "";
    for z in KLANG_ZEILEN {
        if z.abschnitt != letzter {
            plan.push(WerkbankPunkt::Titel(z.abschnitt));
            letzter = z.abschnitt;
        }
        for f in schema(z.tuer) {
            for s in klang_schluessel(&f) {
                if gemalt.contains(&s) {
                    continue;
                }
                gemalt.push(s.clone());
                if KLANG_BOOLS.contains(&s.as_str()) {
                    plan.push(WerkbankPunkt::Schalter(s));
                } else {
                    plan.push(WerkbankPunkt::Feld(s));
                }
            }
        }
        plan.push(WerkbankPunkt::Knopf(z.tuer));
    }
    plan
}

/// Text eines Feldes, trimmt; leer ist kein Feld.
fn klang_text(st: &PanelState, schluessel: &str) -> Option<String> {
    st.klang_felder
        .get(schluessel)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Zahlenfeld-Gabe: ganze Zahlen gehen als Ganzzahlen hinaus —
/// `mikro.start` verlangt eine (`as_u64` versagt bei Fliesskommata).
fn klang_zahl(st: &PanelState, schluessel: &str) -> Result<Option<Value>, String> {
    match klang_text(st, schluessel) {
        None => Ok(None),
        Some(text) => match text.parse::<f64>().ok().filter(|v| v.is_finite()) {
            Some(v) if v.fract() == 0.0 && v.abs() < 1e15 => Ok(Some(json!(v as i64))),
            Some(v) => Ok(Some(json!(v))),
            None => Err(format!("Feld {schluessel}: keine Zahl ({text})")),
        },
    }
}

/// Ein Koordinatenpaar als Zweierfeld: beide Haelften oder keine.
fn klang_paar(st: &PanelState, name: &str, a: &str, b: &str) -> Result<Option<Value>, String> {
    match (klang_zahl(st, a)?, klang_zahl(st, b)?) {
        (Some(x), Some(y)) => Ok(Some(json!([x, y]))),
        (None, None) => Ok(None),
        _ => Err(format!("Feld {name}: beide Zahlen noetig ({a}, {b})")),
    }
}

/// Die Tuer-Gaben aus dem Feldplan: leere Felder fehlen (die Tuer meint
/// dann ihre Vorgabe), ganze Zahlen bleiben welche, Paare und JSON werden
/// zusammengefuegt. Err meldet den ersten unauloesbaren Feldtext.
fn klang_argumente(ctx: &EditorContext, st: &PanelState, tuer: &str) -> Result<Value, String> {
    let specs = ctx.capabilities.specs();
    let Some(felder) = specs
        .iter()
        .find(|s| s.name == tuer)
        .and_then(|s| s.params.get("felder"))
        .and_then(|f| f.as_object())
    else {
        return Ok(json!({}));
    };
    let mut arg = serde_json::Map::new();
    for key in felder.keys() {
        if KLANG_BOOLS.contains(&key.as_str()) {
            if klang_text(st, key).is_some() {
                arg.insert(key.clone(), json!(true));
            }
            continue;
        }
        if let Some((_, schl)) = KLANG_GEBAUDE.iter().find(|(f, _)| *f == key) {
            if schl.len() == 2 {
                if let Some(wert) = klang_paar(st, key, schl[0], schl[1])? {
                    arg.insert(key.clone(), wert);
                }
            } else if let Some(text) = klang_text(st, schl[0]) {
                let wert: Value = serde_json::from_str(&text)
                    .map_err(|e| format!("Feld {}: kein JSON ({e})", schl[0]))?;
                arg.insert(key.clone(), wert);
            }
            continue;
        }
        if KLANG_TEXTE.contains(&key.as_str()) {
            if let Some(text) = klang_text(st, key) {
                arg.insert(key.clone(), json!(text));
            }
            continue;
        }
        if let Some(wert) = klang_zahl(st, key)? {
            arg.insert(key.clone(), wert);
        }
    }
    Ok(Value::Object(arg))
}

/// Fuehrt eine Tuer mit den Feldgaben aus und meldet das Ergebnis
/// (oder den Fehler) ins Berichtfeld des Pults.
fn klang_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match klang_argumente(ctx, st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(ant) => st.klang_ber = format!("{tuer} → {}", summarize(&ant)),
            Err(e) => st.klang_ber = format!("{tuer} FEHLER: {e}"),
        },
        Err(e) => st.klang_ber = format!("{tuer} VERSAGT: {e}"),
    }
}

// ── Kiste UE24: das Partitur-Deck ──────────────────────────────────────────
//
// Die fünf türlosen `partitur.*`-Türen der M28-Partitur (setze, start,
// signal, stand, blatt) liegen als vier Zeilen am Fuß der Klang-
// Werkbank. Das Schichten-Feld ist eine Paarliste — je Schicht
// `name=…,ereignis=…,gewinn=…,signal=…,blende=…`, Schichten durch `;`
// getrennt; Ungefähres meldet offen, bevor eine Gabe die Tür sieht.

/// Kiste UE24: die fünf Dokument-Türen der Partitur-Schiene.
pub const PARTITUR_DOK_TUEREN: &[&str] = &[
    "partitur.setze",
    "partitur.start",
    "partitur.signal",
    "partitur.stand",
    "partitur.blatt",
];

/// Kiste UE24: ein gerahmtes Feld des Partitur-Decks aus der Gaben-Sammlung.
fn partitur_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) {
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    terrain_feld(
        ui,
        atlas,
        x,
        y,
        &format!("partitur.{gabe}"),
        bes,
        &mut puffer,
    );
    felder.insert(gabe.into(), puffer);
}

/// Kiste UE24: die Schichtliste aus dem Feld — je Segment `k=v,k=v`,
/// Segmente durch `;`. Namen und Signale bleiben Text, Gewinn und
/// Blende müssen Zahlen sein; fehlt beides ganz, ist die Partitur
/// Stille und das Deck sagt offen ab.
fn partitur_schichten(text: &str) -> Result<Value, String> {
    let mut liste = Vec::new();
    for schicht in text.split(';') {
        let schicht = schicht.trim();
        if schicht.is_empty() {
            continue;
        }
        let mut v = serde_json::Map::new();
        for gabe in schicht.split(',') {
            let (k, w) = gabe
                .split_once('=')
                .ok_or_else(|| format!("Schicht-Gabe '{gabe}' erwartet name=wert"))?;
            let (k, w) = (k.trim(), w.trim());
            match k {
                "name" | "ereignis" | "signal" => {
                    v.insert(k.into(), json!(w));
                }
                "gewinn" | "blende" => {
                    let z = w
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .ok_or(format!("Feld '{k}' ist keine Zahl: {w}"))?;
                    v.insert(k.into(), json!(z));
                }
                other => return Err(format!("Schicht-Gabe '{other}' ist unbekannt")),
            }
        }
        liste.push(Value::Object(v));
    }
    if liste.is_empty() {
        return Err("Feld 'schichten' ist leer".to_string());
    }
    Ok(Value::Array(liste))
}

/// Kiste UE24: das Deck sammelt für jede Partitur-Tür, was seine Felder
/// wirklich geben; ungegebene Gaben bleiben bei der Tür-Vorgabe.
pub fn partitur_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let gabe = |name: &str| {
        st.partitur_felder
            .get(name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let mut arg = serde_json::Map::new();
    match tuer {
        "partitur.setze" => {
            if let Some(text) = gabe("schichten") {
                arg.insert("schichten".into(), partitur_schichten(&text)?);
            }
            if let Some(a) = gabe("anfang") {
                arg.insert("anfang".into(), json!(a));
            }
        }
        "partitur.start" => {
            if let Some(s) = gabe("schicht") {
                arg.insert("schicht".into(), json!(s));
            }
            if let Some(s) = gabe("sanft") {
                arg.insert("sanft".into(), json!(voice_janein("sanft", &s)?));
            }
        }
        "partitur.signal" => {
            if let Some(s) = gabe("signal") {
                arg.insert("signal".into(), json!(s));
            }
        }
        "partitur.stand" | "partitur.blatt" => {}
        other => return Err(format!("unbekannte Deck-Tür: {other}")),
    }
    Ok(Value::Object(arg))
}

/// Kiste UE16/…/UE23/UE24: derselbe Ausführ-Weg für Klick
/// und Test — die Tat geht durch die Tür und meldet in die Konsole.
fn partitur_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match partitur_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// Das Klang-Pult (Kiste UE14): alle zehn Aufnahme- und Akustik-Tueren
/// als Felder und Knopfe, scrollend, Meldungen im Berichtfeld. Nichts
/// hier erfindet Wirkungen — jede Zeile ruft eine Tuer, die es schon gab.
/// Kiste UE24 hängt am Fuß das Partitur-Deck an.
pub fn draw_klang(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];

    // Klick aus dem Vor-Durchgang zuerst abarbeiten — die Meldung steht
    // dann schon im selben Bild, in dem der Knopf loslaesst.
    if let Some(tuer) = st.klang_klick.take() {
        klang_ausfuehren(ctx, st, &tuer);
    }

    let plan = klang_plan(ctx);
    let bericht_zeilen = if st.klang_ber.is_empty() {
        0.0
    } else {
        let text = summarize(&Value::String(st.klang_ber.clone()));
        (text.lines().count().max(1)) as f32 * line_h
    };
    let mut hoehe = bericht_zeilen + pad;
    // Kiste UE24: das Partitur-Deck am Fuß — Titel plus vier Zeilen.
    let deck_hoehe = line_h + pad * 0.5 + 4.0 * (row + pad * 0.5);
    hoehe += deck_hoehe;
    for p in &plan {
        hoehe += match p {
            WerkbankPunkt::Titel(_) => row + pad * 0.5,
            WerkbankPunkt::Feld(_) | WerkbankPunkt::Schalter(_) | WerkbankPunkt::Knopf(_) => row,
        };
    }
    let off = ui.scroll("klang/scroll", body, hoehe);
    ui.draw.push_clip(body);
    let mut y = body.y + pad - off;
    let x = body.x + pad;
    let breite = (body.w - pad * 2.0).max(10.0);

    // Berichtfeld: die letzte Meldung, whatever sie sagt.
    if !st.klang_ber.is_empty() {
        let text = summarize(&Value::String(st.klang_ber.clone()));
        for zeile in text.lines() {
            ui.draw
                .text(atlas, 0, zeile, x, y, line_h, theme.colors.text_dim);
            y += line_h;
        }
        y += pad * 0.5;
    }

    let bes_w = (breite * 0.42).max(70.0);
    for p in &plan {
        match p {
            WerkbankPunkt::Titel(text) => {
                y += pad * 0.5;
                ui.draw
                    .text(atlas, 1, text, x, y, line_h, theme.colors.text);
                y += row;
            }
            WerkbankPunkt::Feld(schluessel) => {
                ui.draw.text(
                    atlas,
                    0,
                    schluessel,
                    x,
                    y + ((row - line_h) * 0.5).max(0.0),
                    line_h,
                    theme.colors.text_dim,
                );
                let fv = x + bes_w;
                let mut puffer = st
                    .klang_felder
                    .get(schluessel.as_str())
                    .cloned()
                    .unwrap_or_default();
                ui.text_field(
                    &format!("klang.feld/{schluessel}"),
                    Rect::new(fv, y, (breite - bes_w).max(40.0), row),
                    &mut puffer,
                );
                st.klang_felder.insert(schluessel.clone(), puffer);
                y += row;
            }
            WerkbankPunkt::Schalter(schluessel) => {
                let an = st
                    .klang_felder
                    .get(schluessel.as_str())
                    .map(|s| !s.is_empty())
                    .unwrap_or(false);
                let knopf = format!(
                    "{}: {}",
                    theme.label(schluessel),
                    if an { "an" } else { "aus" }
                );
                let kw = atlas.measure(0, &knopf, 0.0)[0] + pad * 2.0;
                if ui.button(
                    &format!("klang.schalter/{schluessel}"),
                    Rect::new(x, y, kw, row),
                    &knopf,
                ) {
                    st.klang_felder.insert(
                        schluessel.clone(),
                        if an { String::new() } else { "wahr".into() },
                    );
                }
                y += row;
            }
            WerkbankPunkt::Knopf(tuer) => {
                let bes = theme.label(tuer);
                let kw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
                if ui.button(&format!("klang.tuer/{tuer}"), Rect::new(x, y, kw, row), bes) {
                    st.klang_klick = Some((*tuer).to_string());
                }
                y += row;
            }
        }
    }

    // ── Kiste UE24: das Partitur-Deck ─────────────────────────────────────
    // Die fünf türlosen partitur.*-Türen der M28-Partitur unter dem
    // Werkbank-Plan: Schichten aufstellen, eine Stimme anwerfen, die
    // Stimmung umschlagen, den Stand lesen, das Blatt ins Projekt
    // schreiben. Leere Gaben lassen der Tür ihre Vorgabe, krumme
    // Meldungen scheitern offen, bevor eine Gabe die Tür erreicht.
    y += pad * 0.5;
    ui.draw
        .text(atlas, 1, "Dokument-Deck", x, y, line_h, theme.colors.text);
    y += line_h + pad * 0.5;
    let df = (breite - 208.0) / 3.0;
    let bx = body.right() - pad;
    // Zeile 1: die Partitur aufstellen (schichten, anfang).
    {
        partitur_feld(
            ui,
            atlas,
            x,
            y,
            "schichten",
            "Schichten name=…,ereignis=…;…",
            &mut st.partitur_felder,
        );
        partitur_feld(
            ui,
            atlas,
            x + df + pad,
            y,
            "anfang",
            "Anfang",
            &mut st.partitur_felder,
        );
        let k = theme.label("partitur.setze");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button("partitur.setze", Rect::new(bx - w, y, w, row), k) {
            partitur_dok_ausfuehren(ctx, st, "partitur.setze");
        }
        y += row + pad * 0.5;
    }
    // Zeile 2: eine Schicht anwerfen (schicht, sanft).
    {
        partitur_feld(
            ui,
            atlas,
            x,
            y,
            "schicht",
            "Schicht",
            &mut st.partitur_felder,
        );
        partitur_feld(
            ui,
            atlas,
            x + df + pad,
            y,
            "sanft",
            "Sanft ja/nein",
            &mut st.partitur_felder,
        );
        let k = theme.label("partitur.start");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button("partitur.start", Rect::new(bx - w, y, w, row), k) {
            partitur_dok_ausfuehren(ctx, st, "partitur.start");
        }
        y += row + pad * 0.5;
    }
    // Zeile 3: Stimmung umschlagen und den Stand lesen (signal).
    {
        partitur_feld(ui, atlas, x, y, "signal", "Signal", &mut st.partitur_felder);
        let w_stand = atlas.measure(0, theme.label("partitur.stand"), 0.0)[0] + pad * 2.0;
        if ui.button(
            "partitur.stand",
            Rect::new(bx - w_stand, y, w_stand, row),
            theme.label("partitur.stand"),
        ) {
            partitur_dok_ausfuehren(ctx, st, "partitur.stand");
        }
        let k = theme.label("partitur.signal");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button(
            "partitur.signal",
            Rect::new(bx - w_stand - pad - w, y, w, row),
            k,
        ) {
            partitur_dok_ausfuehren(ctx, st, "partitur.signal");
        }
        y += row + pad * 0.5;
    }
    // Zeile 4: das Blatt ins Projekt schreiben — ohne geladenes Projekt
    // sagt die Tür offen ab.
    {
        ui.draw.text(
            atlas,
            0,
            "Blatt ins Projekt",
            x,
            y + ((row - line_h) * 0.5).max(0.0),
            line_h,
            theme.colors.text_dim,
        );
        let k = theme.label("partitur.blatt");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button("partitur.blatt", Rect::new(bx - w, y, w, row), k) {
            partitur_dok_ausfuehren(ctx, st, "partitur.blatt");
        }
    }
    ui.draw.pop_clip();
}

/// Kiste UE15: die Dokument-Türen der Relief-Familie, die das
/// Terrain-Panel jetzt mit der Maus bedient — anlegen, sichern, laden,
/// Höhe und Mischfarbe ablesen, prüfen, Meshing-Beweis, Streu-Pflege.
/// Genau diese Türen kannte das Panel vorher nicht; die übrigen
/// `terrain.*-Türen bedient der Rest des Panels (Werkzeuge, Layer, Karte).
pub const TERRAIN_DOK_TUEREN: &[&str] = &[
    "terrain.new",
    "terrain.load",
    "terrain.save",
    "terrain.height",
    "terrain.blend",
    "terrain.validate",
    "terrain.mesh",
    "terrain.scatter.remove",
    "terrain.scatter.clear",
];

/// Kiste UE15: Argumente für eine Dokument-Tür aus den Deck-Feldern.
/// Leere Zahlenfelder nehmen die Vorgabe; leere Pflichttexte (Pfad,
/// Regelname) sagen ehrlich ab, statt eine Tür mit leerer Gabe zu quälen.
pub fn terrain_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let glatte_zahl = |s: &str, name: &str, vorgabe: u64| -> Result<u64, String> {
        if s.trim().is_empty() {
            return Ok(vorgabe);
        }
        s.trim()
            .parse::<u64>()
            .map_err(|_| format!("{name}: keine ganze Zahl: '{s}'"))
    };
    let dezimal = |s: &str, name: &str, vorgabe: f64| -> Result<f64, String> {
        if s.trim().is_empty() {
            return Ok(vorgabe);
        }
        s.trim()
            .parse::<f64>()
            .map_err(|_| format!("{name}: keine Zahl: '{s}'"))
    };
    match tuer {
        "terrain.new" => Ok(json!({
            "seiten": glatte_zahl(&st.terrain_dok_neu[0], "seiten", 64)?,
            "masche": dezimal(&st.terrain_dok_neu[1], "masche", 1.0)?,
            "seed": glatte_zahl(&st.terrain_dok_neu[2], "seed", 1)?,
            "okaven": glatte_zahl(&st.terrain_dok_neu[3], "okaven", 4)?,
            "hoehe": dezimal(&st.terrain_dok_neu[4], "hoehe", 8.0)?,
        })),
        "terrain.load" | "terrain.save" => {
            let pfad = st.terrain_dok_pfad.trim();
            if pfad.is_empty() {
                return Err("leerer Pfad".into());
            }
            Ok(json!({ "path": pfad }))
        }
        "terrain.height" => Ok(json!({
            "punkt": [
                dezimal(&st.terrain_dok_punkt[0], "x", 0.0)?,
                dezimal(&st.terrain_dok_punkt[1], "z", 0.0)?,
            ]
        })),
        "terrain.blend" => Ok(json!({ "punkt": glatte_zahl(&st.terrain_dok_blend, "punkt", 0)? })),
        "terrain.scatter.remove" => {
            let name = st.terrain_dok_regel.trim();
            if name.is_empty() {
                return Err("kein Regelname gewählt".into());
            }
            Ok(json!({ "name": name }))
        }
        "terrain.validate" | "terrain.mesh" | "terrain.scatter.clear" => Ok(json!({})),
        _ => Err(format!("unbekannte Dokument-Tür: {tuer}")),
    }
}

/// Kiste UE15: eine Dokument-Tür durchlaufen lassen und das Ergebnis in
/// die Konsole schreiben — der gleiche Weg, den Klick und Test gehen.
fn terrain_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match terrain_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// Kiste UE16: die Dokument-Türen der Verhaltens-Familie, die das
/// Verhalten-Panel jetzt mit der Maus bedient — Zustand anlegen und
/// entfernen, Uebergang setzen und tilgen, Eintrittswirkung und
/// Blackboard, Taktlauf, Speichern, Laden, Demo. Das Panel deckte diese
/// Türen vorher nicht; die übrigen (`behavior.get`, `validate`, `bind`,
/// `go`, `tick`, `reset`) bedient der Rest des Panels schon.
pub const BEHAVIOR_DOK_TUEREN: &[&str] = &[
    "behavior.state.add",
    "behavior.state.remove",
    "behavior.action.add",
    "behavior.transition.add",
    "behavior.transition.remove",
    "behavior.var.set",
    "behavior.run",
    "behavior.save",
    "behavior.load",
    "behavior.demo",
];

/// Kiste UE16: eine Zahl aus einem Deck-Feld — ehrliche Meldung statt
/// Vorgabe, weil die Verhaltenstüren Zahlen verlangen, wo sie fehlen.
fn behavior_zahl(text: &str, feld: &str) -> Result<f64, String> {
    text.trim()
        .parse::<f64>()
        .map_err(|_| format!("'{feld}' ist keine Zahl: {}", text.trim()))
}

/// Kiste UE16: Argumente für eine Tür des Verhalten-Decks — aus
/// denselben Feldern, die das Deck zeigt, damit Klick und Test
/// ununterscheidbar dieselbe Tür meinen. Wo eine Tür keinen Vorgabe-Wert
/// kennt (Uebergang, Wirkung), setzt das Deck sinnvolle Vorgaben ein.
pub fn behavior_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let name = st.behavior_dok_name.trim();
    let feld = |k: &str| {
        st.behavior_felder
            .get(k)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    match tuer {
        "behavior.state.add" | "behavior.state.remove" => {
            if name.is_empty() {
                return Err("Name (Feld 1) fehlt".into());
            }
            Ok(json!({ "name": name }))
        }
        "behavior.transition.add" => {
            let (von, nach) = (
                st.behavior_uebergang[0].trim(),
                st.behavior_uebergang[1].trim(),
            );
            if von.is_empty() || nach.is_empty() {
                return Err("Uebergang braucht 'von' und 'nach' (Feld 1/2)".into());
            }
            let variable = st.behavior_uebergang[2].trim();
            let op = st.behavior_uebergang[3].trim();
            let wert = st.behavior_uebergang[4].trim();
            Ok(json!({
                "von": von,
                "nach": nach,
                "variable": if variable.is_empty() { "alarm" } else { variable },
                "op": if op.is_empty() { "gt" } else { op },
                "wert": if wert.is_empty() { 1.0 } else { behavior_zahl(wert, "Wert")? },
            }))
        }
        "behavior.transition.remove" => {
            let (von, nach) = (
                st.behavior_uebergang[0].trim(),
                st.behavior_uebergang[1].trim(),
            );
            if von.is_empty() || nach.is_empty() {
                return Err("Uebergang braucht 'von' und 'nach' (Feld 1/2)".into());
            }
            Ok(json!({ "von": von, "nach": nach }))
        }
        "behavior.action.add" => {
            let zustand = st.behavior_wirkung[0].trim();
            if zustand.is_empty() {
                return Err("Wirkung braucht einen Zielzustand (Feld 1)".into());
            }
            let aktion = {
                let a = st.behavior_wirkung[1].trim();
                if a.is_empty() {
                    "emit"
                } else {
                    a
                }
            };
            let einzelheit = st.behavior_wirkung[2].trim();
            let zahl = st.behavior_wirkung[3].trim();
            match aktion {
                "set" | "add" => {
                    if einzelheit.is_empty() {
                        return Err(format!("Aktion '{aktion}' braucht eine Variable (Feld 3)"));
                    }
                    if zahl.is_empty() {
                        return Err(format!(
                            "Aktion '{aktion}' braucht Wert bzw. Delta (Feld 4)"
                        ));
                    }
                    let wert = behavior_zahl(zahl, "Wert")?;
                    let mut arg = json!({ "zustand": zustand, "aktion": aktion });
                    arg["variable"] = json!(einzelheit);
                    if aktion == "set" {
                        arg["wert"] = json!(wert);
                    } else {
                        arg["delta"] = json!(wert);
                    }
                    Ok(arg)
                }
                "emit" => Ok(json!({
                    "zustand": zustand,
                    "aktion": "emit",
                    "token": if einzelheit.is_empty() { "gesehen" } else { einzelheit },
                })),
                other => Err(format!("unbekannte Aktion '{other}' (set|add|emit)")),
            }
        }
        "behavior.var.set" => {
            let bb_name = feld("bb_name").ok_or("Blackboard braucht einen Namen (Feld 1)")?;
            let wert = match feld("bb_wert") {
                Some(v) => behavior_zahl(&v, "wert")?,
                None => 0.0,
            };
            Ok(json!({ "name": bb_name, "wert": wert }))
        }
        "behavior.run" => {
            let ticks = match feld("ticks") {
                Some(t) => t
                    .parse::<u64>()
                    .map_err(|_| format!("'ticks' ist keine ganze Zahl: {t}"))?,
                None => 1,
            };
            Ok(json!({ "ticks": ticks }))
        }
        "behavior.save" | "behavior.load" => {
            let pfad = feld("pfad").ok_or("Pfad (Feld 1) fehlt")?;
            Ok(json!({ "path": pfad }))
        }
        "behavior.demo" => Ok(json!({})),
        _ => Err(format!("{tuer} ist keine Tür des Verhalten-Decks")),
    }
}

/// Kiste UE16: eine Dokument-Tür durchlaufen lassen und das Ergebnis in
/// die Konsole schreiben — der gleiche Weg, den Klick und Test gehen.
fn behavior_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match behavior_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// Kiste UE17: die System-Türen, die in jedem Bau im Register stehen —
/// sieben aus der `editor.`-Familie (Kamera, Historie, Dock) und fünf
/// Wasm-Sandkisten-Türen (`plugin.wasm.*`). Das System-Panel nennt genau
/// diese zwölf als seine Türen; die zwei Türen des nativen Laders kommen
/// erst mit dem Feature `dynamic` ins Register.
pub const SYS_DOK_TUEREN: &[&str] = &[
    "editor.camera.get",
    "editor.camera.set",
    "editor.history",
    "editor.undo",
    "editor.redo",
    "editor.panels",
    "editor.panels.sicht",
    "plugin.wasm.status",
    "plugin.wasm.list",
    "plugin.wasm.load",
    "plugin.wasm.call",
    "plugin.wasm.unload",
];

/// Kiste UE17: die zwei Türen des nativen Laders (Stufe 2, ADR-0007) —
/// sie leben nur mit dem Feature `dynamic`; die Native-Zeile des Decks
/// zeichnet dann, ohne Feature fehlt sie samt ihrer Türen im Register.
pub const SYS_DYNAMIC_TUEREN: &[&str] = &["plugin.list", "plugin.load"];

/// Kiste UE17: eine Gabe aus dem Argument-Feld — Zahl, wahr/falsch oder
/// Text, genau so, wie die Agentin sie in die Konsole schreiben würde.
fn sys_gabe(text: &str) -> Value {
    let t = text.trim();
    if let Ok(n) = t.parse::<f64>() {
        return json!(n);
    }
    if t == "true" || t == "false" {
        return json!(t == "true");
    }
    json!(t)
}

/// Kiste UE17: das Deck baut für jede System-Tür die Gabe aus seinen
/// Feldern; fehlende Pflichtgaben (ein Flächenname, ein Pfad, ein Modul)
/// scheitern offen, statt eine Tür durch eine hohle Argumentation zu
/// schleifen. Leere Kamerafelder bleiben unverlangt — die Tür läßt sie.
pub fn sys_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let feld = |k: &str| {
        st.sys_felder
            .get(k)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    match tuer {
        "editor.camera.get" | "editor.history" | "editor.undo" | "editor.redo"
        | "editor.panels" | "plugin.list" | "plugin.wasm.status" | "plugin.wasm.list" => {
            Ok(json!({}))
        }
        "editor.camera.set" => {
            let mut arg = serde_json::Map::new();
            for (key, text) in ["x", "y", "z", "yaw", "pitch"].iter().zip(&st.sys_camera) {
                if !text.trim().is_empty() {
                    let zahl: f64 = text
                        .trim()
                        .parse()
                        .map_err(|_| format!("Feld '{key}' ist keine Zahl: {text}"))?;
                    arg.insert((*key).into(), json!(zahl));
                }
            }
            Ok(Value::Object(arg))
        }
        "editor.panels.sicht" => {
            let panel = feld("panel").ok_or("Flaeche (Feld 'panel') fehlt")?;
            Ok(json!({ "panel": panel }))
        }
        "plugin.load" | "plugin.wasm.load" => {
            let schlussel = if tuer == "plugin.load" {
                "plugin_pfad"
            } else {
                "wasm_pfad"
            };
            let pfad = feld(schlussel).ok_or(format!("Pfad ({schlussel}) fehlt"))?;
            Ok(json!({ "pfad": pfad }))
        }
        "plugin.wasm.call" => {
            let modul = feld("wasm_modul").ok_or("Modul (Feld 'wasm_modul') fehlt")?;
            let funktion = feld("wasm_funktion").ok_or("Funktion (Feld 'wasm_funktion') fehlt")?;
            let mut arg = json!({ "modul": modul, "funktion": funktion });
            if let Some(gabe) = feld("wasm_argument") {
                arg["argument"] = sys_gabe(&gabe);
            }
            Ok(arg)
        }
        "plugin.wasm.unload" => {
            let modul = feld("wasm_modul").ok_or("Modul (Feld 'wasm_modul') fehlt")?;
            Ok(json!({ "modul": modul }))
        }
        other => Err(format!("unbekannte Deck-Tür: {other}")),
    }
}

/// Kiste UE16/UE17: derselbe Ausführ-Weg für Klick und Test — die Tat
/// geht durch die Tür und meldet in die Konsole.
fn sys_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match sys_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// Kiste UE17: Zeigen/Verbergen-Klick — dieselbe Tür, nur mit ausdrück-
/// lichem Willen statt Umschalten; fehlt der Flächenname, scheitert offen.
fn sys_sicht_klick(ctx: &EditorContext, st: &mut PanelState, zeigen: bool) {
    let panel = match st
        .sys_felder
        .get("panel")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(p) => p,
        None => {
            st.log("editor.panels.sicht FEHLER: Flaeche (Feld 'panel') fehlt".to_string());
            return;
        }
    };
    let tat = if zeigen { "zeigen" } else { "verbergen" };
    match ctx.call(
        "editor.panels.sicht",
        json!({ "panel": panel, "sichtbar": zeigen }),
    ) {
        Ok(v) => st.log(format!("editor.panels.sicht {tat} → {}", summarize(&v))),
        Err(e) => st.log(format!("editor.panels.sicht {tat} FEHLER: {e}")),
    }
}

pub fn draw_terrain(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let data = ctx.call("terrain.get", json!({})).unwrap_or(Value::Null);
    let seed = data["seed"].as_u64().unwrap_or(0);
    let schichten = data["schichten"].as_array().map(|a| a.len()).unwrap_or(0);
    let regeln = data["regeln"].as_array().map(|a| a.len()).unwrap_or(0);
    // M16 Kiste 7: Splattierung — derselbe Schalter (TerrainDokment)
    // für Maus wie Agentin; die Taste zeigt den Zustand und kippt ihn.
    let splat_an = data["splat"]["an"].as_bool().unwrap_or(true);

    let acts: Vec<(&str, &str, Value)> = vec![
        ("terrain.action.demo", "terrain.demo", json!({})),
        (
            "terrain.action.refill",
            "terrain.fill",
            json!({ "seed": seed + 1 }),
        ),
        ("terrain.action.flatten", "terrain.flatten", json!({})),
        (
            "terrain.action.layer_add",
            "terrain.layer.add",
            json!({ "name": format!("Schicht {}", schichten + 1) }),
        ),
        (
            "terrain.action.saat_add",
            "terrain.scatter.add",
            json!({
                "name": format!("Saat {}", regeln + 1),
                "menge": 64,
                "untere": 0.5,
                "obere": 8.0,
            }),
        ),
        ("terrain.action.streuen", "terrain.scatter", json!({})),
        (
            "terrain.action.splat",
            "terrain.splat",
            json!({ "an": !splat_an }),
        ),
    ];
    let mut ax = body.x + pad;
    let ay = body.y + pad;
    for (key, cap, args) in &acts {
        let label = theme.label(key);
        let w = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        if ax + w > body.right() - pad {
            break;
        }
        if ui.button(key, Rect::new(ax, ay, w, row), label) {
            match ctx.call(cap, args.clone()) {
                Ok(v) => st.log(format!("{cap} → {}", summarize(&v))),
                Err(e) => st.log(format!("{cap} FEHLER: {e}")),
            }
        }
        ax += w + pad * 0.5;
    }

    // Box 3: Rohe-Zeile — Pfadfeld + dieselben zwei Türen wie für die
    // Agentin (terrain.raw.lade / terrain.raw.schreibe).
    let roh_y = ay + row + pad * 0.5;
    let roh: [(&str, &str); 2] = [
        ("Höhenbild laden", "terrain.raw.lade"),
        ("Rohe schreiben", "terrain.raw.schreibe"),
    ];
    let roh_breiten: Vec<f32> = roh
        .iter()
        .map(|(k, _)| atlas.measure(0, k, 0.0)[0] + pad * 2.0)
        .collect();
    let feld_w = (body.w - roh_breiten.iter().sum::<f32>() - pad * 3.0).max(60.0);
    {
        let feld = Rect::new(body.x + pad, roh_y, feld_w, row);
        let mut puffer = st.terrain_roh_pfad.clone();
        ui.text_field("terrain.roh.pfad", feld, &mut puffer);
        st.terrain_roh_pfad = puffer;
    }
    let mut rx = body.x + pad + feld_w + pad * 0.5;
    for ((k, tuer), bw) in roh.iter().zip(&roh_breiten) {
        if ui.button(k, Rect::new(rx, roh_y, *bw, row), k) {
            let pfad = st.terrain_roh_pfad.trim().to_string();
            if pfad.is_empty() {
                st.log(format!("{tuer} FEHLER: leerer Pfad"));
            } else {
                match ctx.call(tuer, json!({ "path": pfad })) {
                    Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
                    Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
                }
            }
        }
        rx += bw + pad * 0.5;
    }

    // Statuszeile: Raster, Masche, Seed, Höhenspanne, Layer und Streuung.
    let seiten = data["seiten"].as_u64().unwrap_or(0);
    let masche = data["masche"].as_f64().unwrap_or(0.0);
    let min = data["min"].as_f64().unwrap_or(0.0);
    let max = data["max"].as_f64().unwrap_or(0.0);
    let streu = data["streupunkte"].as_u64().unwrap_or(0);
    let stats = format!(
        "Relief {seiten}² · Masche {masche:.1} · Seed {seed} · Höhe {min:.1} … {max:.1} \
         · Schichten {schichten} · Punkte {streu}"
    );
    // ── Kiste UE9: Werkzeuge (Pinsel · Malen · Maske) und Schichten ─────
    // Ein laufender Cursor; jeder Block prüft den Restraum und lässt sich
    // aus, wenn das Panel zu niedrig ist. Jede Tat geht durch eine
    // vorhandene `terrain.*`-Tür — dieselbe wie für die Agentin.
    let mut y = roh_y + row + pad * 0.5;
    let modus_namen = ["anheben", "absenken", "gleichen"];
    let modus_labels = [
        "terrain.modus.anheben",
        "terrain.modus.absenken",
        "terrain.modus.gleichen",
    ];

    // Frische Felder mit brauchbaren Vorgaben füllen (Mitte des Rasters).
    if seiten > 0 {
        let mitte = (seiten / 2).to_string();
        if st.terrain_pinzel.iter().all(|s| s.is_empty()) {
            st.terrain_pinzel = [mitte.clone(), mitte.clone(), "3".into(), "2".into()];
        }
        if st.terrain_malen[1..].iter().all(|s| s.is_empty()) {
            st.terrain_malen[1] = mitte.clone();
            st.terrain_malen[2] = mitte;
            st.terrain_malen[3] = "3".into();
            st.terrain_malen[4] = "0.6".into();
        }
        if st.terrain_malen[0].is_empty() {
            if let Some(s) = data["schichten"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|s| s["name"].as_str())
            {
                st.terrain_malen[0] = s.to_string();
            }
        }
    }

    // ── Kiste UE15: Dokument-Deck ───────────────────────────────────────────
    // Die Dokument-Türen der Relief-Familie (anlegen, sichern, laden,
    // messen, mischen, prüfen, Meshing-Beweis, Streu-Pflege). Wie im
    // Klang-Pult sind die rohen Tür-IDs die Knopfbeschriftungen; jede Tat
    // geht durch dieselbe `terrain.*`-Tür wie für die Agentin
    // (ADR-0001, ADR-0007).
    if st.terrain_dok_neu.iter().all(|s| s.is_empty()) {
        st.terrain_dok_neu = [
            "64".into(),
            "1.0".into(),
            "1".into(),
            "4".into(),
            "8.0".into(),
        ];
    }
    if st.terrain_dok_punkt.iter().all(|s| s.is_empty()) {
        st.terrain_dok_punkt = ["0".into(), "0".into()];
    }
    if st.terrain_dok_blend.is_empty() {
        st.terrain_dok_blend = "0".into();
    }
    if st.terrain_dok_regel.is_empty() {
        if let Some(n) = data["regeln"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|r| r["name"].as_str())
        {
            st.terrain_dok_regel = n.to_string();
        }
    }
    // Datei-Zeile: Pfadfeld links, die drei Dokument-Knöpfe rechts.
    if y + row <= body.bottom() - pad {
        let knopfe = ["terrain.new", "terrain.load", "terrain.save"];
        let breiten: Vec<f32> = knopfe
            .iter()
            .map(|k| atlas.measure(0, k, 0.0)[0] + pad * 2.0)
            .collect();
        let feld_w = (body.w - pad * 2.0 - breiten.iter().sum::<f32>() - pad * 2.0)
            .max(80.0)
            .min(body.w - pad * 2.0);
        let feld = Rect::new(body.x + pad, y, feld_w, row);
        let mut puffer = st.terrain_dok_pfad.clone();
        ui.text_field("terrain.dok.pfad", feld, &mut puffer);
        st.terrain_dok_pfad = puffer;
        let mut bx = body.x + pad + feld_w + pad * 0.5;
        for (k, bw) in knopfe.iter().zip(&breiten) {
            if ui.button(k, Rect::new(bx, y, *bw, row), theme.label(k)) {
                terrain_dok_ausfuehren(ctx, st, k);
            }
            bx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Neubau-Zeile: die fünf Gaben von `terrain.new`.
    if y + row <= body.bottom() - pad {
        let labels = ["S", "M", "Se", "O", "H"];
        let mut fx = body.x + pad;
        for (i, label) in labels.iter().enumerate() {
            let id = format!("terrain.dok.neu/{i}");
            let used = terrain_feld(ui, atlas, fx, y, &id, label, &mut st.terrain_dok_neu[i]);
            fx += used + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Mess-Zeile: Höhe am Welt-Punkt, Mischfarbe am Stützpunkt-Index.
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        for (i, label) in ["x", "z"].iter().enumerate() {
            let id = format!("terrain.dok.punkt/{i}");
            let used = terrain_feld(ui, atlas, fx, y, &id, label, &mut st.terrain_dok_punkt[i]);
            fx += used + pad * 0.5;
        }
        let bl = "terrain.height";
        let bw = atlas.measure(0, theme.label(bl), 0.0)[0] + pad * 2.0;
        if ui.button(bl, Rect::new(fx, y, bw, row), theme.label(bl)) {
            terrain_dok_ausfuehren(ctx, st, bl);
        }
        fx += bw + pad;
        let used = terrain_feld(
            ui,
            atlas,
            fx,
            y,
            "terrain.dok.blend",
            "I",
            &mut st.terrain_dok_blend,
        );
        fx += used + pad * 0.5;
        let bl = "terrain.blend";
        let bw = atlas.measure(0, theme.label(bl), 0.0)[0] + pad * 2.0;
        if ui.button(bl, Rect::new(fx, y, bw, row), theme.label(bl)) {
            terrain_dok_ausfuehren(ctx, st, bl);
        }
        y += row + pad * 0.5;
    }
    // Prüf-Zeile: Validate, Meshing-Beweis, gestreute Punkte leeren.
    if y + row <= body.bottom() - pad {
        let mut bx = body.x + pad;
        for k in ["terrain.validate", "terrain.mesh", "terrain.scatter.clear"] {
            let bes = theme.label(k);
            let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
            if bx + bw > body.right() - pad {
                break;
            }
            if ui.button(k, Rect::new(bx, y, bw, row), bes) {
                terrain_dok_ausfuehren(ctx, st, k);
            }
            bx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Streu-Zeile: Regelname und ihr Entfernen.
    if y + row <= body.bottom() - pad {
        let bl = "terrain.scatter.remove";
        let bes = theme.label(bl);
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        let feld_w = (body.right() - pad * 3.0 - bw - 46.0).max(60.0);
        let mut fx = body.x + pad;
        ui.draw.text(
            atlas,
            0,
            "Regel",
            fx,
            y + ((row - line_h) * 0.5).max(0.0),
            line_h,
            theme.colors.text_dim,
        );
        fx += atlas.measure(0, "Regel", 0.0)[0] + pad * 0.5;
        let feld = Rect::new(fx, y, feld_w, row);
        let mut puffer = st.terrain_dok_regel.clone();
        ui.text_field("terrain.dok.regel", feld, &mut puffer);
        st.terrain_dok_regel = puffer;
        let bx = feld.right() + pad * 0.5;
        if ui.button(bl, Rect::new(bx, y, bw, row), bes) {
            terrain_dok_ausfuehren(ctx, st, bl);
        }
        y += row + pad * 0.5;
    }

    // Pinsel: Modus-Reihe + Zug-Knopf, darunter die vier Zahlenfelder.
    if y + row <= body.bottom() - pad {
        let mut mx = body.x + pad;
        for (i, lid) in modus_labels.iter().enumerate() {
            let label = theme.label(lid);
            let w = atlas.measure(0, label, 0.0)[0] + pad * 1.5;
            let id = format!("terrain.pinzel.modus/{i}");
            if ui.selectable(
                &id,
                Rect::new(mx, y, w, row),
                label,
                st.terrain_pinzel_modus == i,
            ) {
                st.terrain_pinzel_modus = i;
            }
            mx += w + pad * 0.5;
        }
        let bl = theme.label("terrain.action.pinzel");
        let bw = atlas.measure(0, bl, 0.0)[0] + pad * 2.0;
        let bx = (body.right() - pad - bw).max(mx);
        if ui.button("terrain.action.pinzel", Rect::new(bx, y, bw, row), bl) {
            let x = st.terrain_pinzel[0].trim().parse::<u32>();
            let z = st.terrain_pinzel[1].trim().parse::<u32>();
            let radius = st.terrain_pinzel[2].trim().parse::<u32>().unwrap_or(3);
            let staerke = st.terrain_pinzel[3].trim().parse::<f64>();
            match (x, z, staerke) {
                (Ok(x), Ok(z), Ok(s)) => {
                    let mut args = json!({
                        "modus": modus_namen[st.terrain_pinzel_modus.min(2)],
                        "x": x, "z": z, "radius": radius, "staerke": s,
                    });
                    if let Some(b) = terrain_bereich(st) {
                        args["bereich"] = b;
                    }
                    match ctx.call("terrain.brush", args) {
                        Ok(v) => st.log(format!("terrain.brush → {}", summarize(&v))),
                        Err(e) => st.log(format!("terrain.brush FEHLER: {e}")),
                    }
                }
                _ => st.log("terrain.brush FEHLER: x, z und staerke brauchen Zahlen"),
            }
        }
        y += row + pad * 0.5;
    }
    if y + row <= body.bottom() - pad {
        let labels = ["x", "z", "R", "S"];
        let mut fx = body.x + pad;
        for (i, label) in labels.iter().enumerate() {
            let id = format!("terrain.pinzel.feld/{i}");
            let used = terrain_feld(ui, atlas, fx, y, &id, label, &mut st.terrain_pinzel[i]);
            fx += used + pad * 0.5;
        }
        y += row + pad * 0.5;
    }

    // Malen: Layer-Ziel + Zug-Knopf, darunter die vier Zahlenfelder.
    if y + row <= body.bottom() - pad {
        let fx = body.x + pad;
        let mut puffer = st.terrain_malen[0].clone();
        ui.text_field(
            "terrain.malen.layer",
            Rect::new(fx, y, 130.0, row),
            &mut puffer,
        );
        st.terrain_malen[0] = puffer;
        let bl = theme.label("terrain.action.malen");
        let bw = atlas.measure(0, bl, 0.0)[0] + pad * 2.0;
        let bx = (body.right() - pad - bw).max(fx + 140.0);
        if ui.button("terrain.action.malen", Rect::new(bx, y, bw, row), bl) {
            let name = st.terrain_malen[0].trim().to_string();
            let x = st.terrain_malen[1].trim().parse::<u32>();
            let z = st.terrain_malen[2].trim().parse::<u32>();
            let radius = st.terrain_malen[3].trim().parse::<u32>().unwrap_or(3);
            let staerke = st.terrain_malen[4].trim().parse::<f64>();
            if name.is_empty() {
                st.log("terrain.paint FEHLER: kein Layer gewählt");
            } else {
                match (x, z, staerke) {
                    (Ok(x), Ok(z), Ok(s)) => {
                        let mut args = json!({
                            "name": name, "x": x, "z": z, "radius": radius, "staerke": s,
                        });
                        if let Some(b) = terrain_bereich(st) {
                            args["bereich"] = b;
                        }
                        match ctx.call("terrain.paint", args) {
                            Ok(v) => st.log(format!("terrain.paint → {}", summarize(&v))),
                            Err(e) => st.log(format!("terrain.paint FEHLER: {e}")),
                        }
                    }
                    _ => st.log("terrain.paint FEHLER: x, z und staerke brauchen Zahlen"),
                }
            }
        }
        y += row + pad * 0.5;
    }
    if y + row <= body.bottom() - pad {
        let labels = ["x", "z", "R", "S"];
        let mut fx = body.x + pad;
        for (j, label) in labels.iter().enumerate() {
            let idx = j + 1;
            let id = format!("terrain.malen.feld/{idx}");
            let used = terrain_feld(ui, atlas, fx, y, &id, label, &mut st.terrain_malen[idx]);
            fx += used + pad * 0.5;
        }
        y += row + pad * 0.5;
    }

    // Maske: Aus / Rechteck / Polygon — schränkt jeden Zug auf eine Fläche.
    if y + row <= body.bottom() - pad {
        let titel = theme.label("terrain.maske.titel");
        let mut mx = body.x + pad;
        ui.draw.text(
            atlas,
            0,
            titel,
            mx,
            y + ((row - line_h) * 0.5).max(0.0),
            line_h,
            theme.colors.text,
        );
        mx += atlas.measure(0, titel, 0.0)[0] + pad;
        let masken = [
            ("terrain.maske.aus", 0usize),
            ("terrain.maske.rechteck", 1),
            ("terrain.maske.polygon", 2),
        ];
        for (lid, idx) in masken {
            let label = theme.label(lid);
            let w = atlas.measure(0, label, 0.0)[0] + pad * 1.5;
            let id = format!("terrain.maske/{idx}");
            if ui.selectable(
                &id,
                Rect::new(mx, y, w, row),
                label,
                st.terrain_maske_modus == idx,
            ) {
                if st.terrain_maske_modus != idx {
                    st.terrain_rechteck_klick = 0;
                }
                st.terrain_maske_modus = idx;
            }
            mx += w + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    if st.terrain_maske_modus == 1 && y + row <= body.bottom() - pad {
        let labels = ["x0", "z0", "x1", "z1"];
        let mut fx = body.x + pad;
        for (i, label) in labels.iter().enumerate() {
            let id = format!("terrain.rechteck.feld/{i}");
            let used = terrain_feld(ui, atlas, fx, y, &id, label, &mut st.terrain_rechteck[i]);
            fx += used + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    if st.terrain_maske_modus == 2 {
        if y + row <= body.bottom() - pad {
            let mut bx = body.x + pad;
            for (lid, aktion) in [
                ("terrain.action.zurueck", 0usize),
                ("terrain.action.leeren2", 1),
            ] {
                let label = theme.label(lid);
                let w = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
                let id = format!("terrain.polygon.{aktion}");
                if ui.button(&id, Rect::new(bx, y, w, row), label) {
                    if aktion == 0 {
                        st.terrain_polygon.pop();
                    } else {
                        st.terrain_polygon.clear();
                    }
                }
                bx += w + pad * 0.5;
            }
            let anzahl = format!("{} Pkt", st.terrain_polygon.len());
            ui.draw.text(
                atlas,
                0,
                &anzahl,
                bx,
                y + ((row - line_h) * 0.5).max(0.0),
                line_h,
                theme.colors.text_dim,
            );
            y += row + pad * 0.5;
        }
        if y + row <= body.bottom() - pad {
            let mut txt = polygon_text(&st.terrain_polygon);
            let feld = Rect::new(body.x + pad, y, body.w - pad * 2.0, row);
            if ui.text_field("terrain.polygon.text", feld, &mut txt) {
                st.terrain_polygon = polygon_aus_text(&txt);
            }
            y += row + pad * 0.5;
        }
    }

    // Schichten: eine Zeile je Layer — Sichtbarkeit, Farbe, Deckung,
    // Leeren und Entfernen; Klick auf den Namen macht ihn zum Mal-Ziel.
    let schichten_liste = data["schichten"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default();
    if !schichten_liste.is_empty() && y + row <= body.bottom() - pad {
        let titel = theme.label("terrain.schichten.titel");
        ui.draw.text(
            atlas,
            0,
            titel,
            body.x + pad,
            y + ((row - line_h) * 0.5).max(0.0),
            line_h,
            theme.colors.text,
        );
        y += row;
        for schicht in schichten_liste.iter() {
            if y + row > body.bottom() - pad {
                break;
            }
            let name = schicht["name"].as_str().unwrap_or("?").to_string();
            let sichtbar = schicht["sichtbar"].as_bool().unwrap_or(true);
            let farbe = schicht["farbe"]
                .as_array()
                .map_or([0.8, 0.8, 0.8, 1.0], |a| {
                    [
                        a[0].as_f64().unwrap_or(0.8) as f32,
                        a[1].as_f64().unwrap_or(0.8) as f32,
                        a[2].as_f64().unwrap_or(0.8) as f32,
                        1.0,
                    ]
                });
            let deckung = schicht["deckung"].as_f64().unwrap_or(0.0) as f32;
            let rx = body.x + pad;
            let cb = Rect::new(rx, y, line_h + pad, row);
            if ui.checkbox(&format!("terrain.schicht.sicht/{name}"), cb, sichtbar, "") {
                match ctx.call(
                    "terrain.layer.show",
                    json!({ "name": name.clone(), "sichtbar": !sichtbar }),
                ) {
                    Ok(v) => st.log(format!("terrain.layer.show → {}", summarize(&v))),
                    Err(e) => st.log(format!("terrain.layer.show FEHLER: {e}")),
                }
            }
            let sx = rx + line_h + pad;
            ui.draw.rect(
                Rect::new(
                    sx,
                    y + (row - line_h) * 0.5 + 1.0,
                    line_h - 2.0,
                    line_h - 2.0,
                ),
                farbe,
            );
            let nx = sx + line_h + pad * 0.5;
            let nw = (body.right() - pad - nx - 170.0).max(48.0);
            ui.sem_region(
                &format!("terrain.schicht.name/{name}"),
                Rect::new(nx, y, nw, row),
                &name,
            );
            let (hover, traf) = ui.clickable(
                &format!("terrain.schicht.name/{name}"),
                Rect::new(nx, y, nw, row),
            );
            if traf {
                st.terrain_malen[0] = name.clone();
            }
            let anzeige = format!("{} · {:.0}%", name, deckung * 100.0);
            let ist_ziel = st.terrain_malen[0] == name;
            let farbe_text = if ist_ziel || hover {
                theme.colors.text
            } else {
                theme.colors.text_dim
            };
            ui.draw.text(
                atlas,
                0,
                &anzeige,
                nx + 2.0,
                y + ((row - line_h) * 0.5).max(0.0),
                line_h,
                farbe_text,
            );
            if ist_ziel {
                ui.draw
                    .stroke(Rect::new(nx, y, nw, row), 1.0, theme.colors.accent);
            }
            // Rechtsklick (Kiste UE10): die Schicht-Fläche bietet
            // Mal-Ziel, Sichtbarkeit und die beiden Layer-Türen.
            if ui.rechts_klick(Rect::new(nx, y, nw, row)) {
                st.kontext = Some(KontextMenue {
                    x: nx + 4.0,
                    y: y + row,
                    neu: true,
                    flaeche: format!("terrain.schicht.name/{name}"),
                    eintraege: vec![
                        KontextEintrag::marke(
                            theme.label("kontext.mal_ziel").to_string(),
                            ist_ziel,
                            json!({ "panel": "terrain.ziel", "name": name.clone() }),
                        ),
                        KontextEintrag::tat(
                            theme
                                .label(if sichtbar {
                                    "kontext.ausblenden"
                                } else {
                                    "kontext.einblenden"
                                })
                                .to_string(),
                            json!({
                                "tuer": "terrain.layer.show",
                                "args": { "name": name.clone(), "sichtbar": !sichtbar }
                            }),
                        ),
                        KontextEintrag::trennung(),
                        KontextEintrag::tat(
                            theme.label("terrain.action.schicht_leeren").to_string(),
                            json!({ "tuer": "terrain.layer.clear", "args": { "name": name.clone() } }),
                        ),
                        KontextEintrag::tat(
                            theme.label("terrain.action.schicht_weg").to_string(),
                            json!({ "tuer": "terrain.layer.remove", "args": { "name": name.clone() } }),
                        ),
                    ],
                    ..Default::default()
                });
            }
            let ll = theme.label("terrain.action.schicht_leeren");
            let lw = atlas.measure(0, ll, 0.0)[0] + pad;
            let lx = body.right() - pad - lw;
            if ui.button(
                &format!("terrain.schicht.leeren/{name}"),
                Rect::new(lx, y, lw, row),
                ll,
            ) {
                match ctx.call("terrain.layer.clear", json!({ "name": name.clone() })) {
                    Ok(v) => st.log(format!("terrain.layer.clear → {}", summarize(&v))),
                    Err(e) => st.log(format!("terrain.layer.clear FEHLER: {e}")),
                }
            }
            let el = theme.label("terrain.action.schicht_weg");
            let ew = atlas.measure(0, el, 0.0)[0] + pad;
            let ex = lx - pad * 0.5 - ew;
            if ui.button(
                &format!("terrain.schicht.weg/{name}"),
                Rect::new(ex, y, ew, row),
                el,
            ) {
                match ctx.call("terrain.layer.remove", json!({ "name": name.clone() })) {
                    Ok(v) => st.log(format!("terrain.layer.remove → {}", summarize(&v))),
                    Err(e) => st.log(format!("terrain.layer.remove FEHLER: {e}")),
                }
            }
            y += row;
        }
    }

    // Statuszeile: Raster, Masche, Seed, Höhenspanne, Layer und Streuung.
    if y + line_h <= body.bottom() - pad {
        ui.draw.text(
            atlas,
            0,
            &stats,
            body.x + pad,
            y,
            line_h,
            theme.colors.text_dim,
        );
        y += line_h + pad * 0.5;
    }

    // ── Kiste UE31: das Gewässer-Deck ───────────────────────────────────
    // Die fünf `wasser.*`-Türen des Gewässer-Kästchens (M14) unter dem
    // Relief-Pult: eine Kurve authorn oder melden, die Rinne unter einem
    // Punkt lesen, die nassen Clipmap-Zellen indexieren, das Band als
    // Geometrie und den Stich ins live Relief. Das Deck baut der Tür das
    // Dokument aus seinen Feldern — Stützpunkte als `x,z;`-Zeilen, Breite,
    // Tiefe, optional Fliessen, Spannung und Richtung; leer heißt Vorgabe,
    // krumme Zeilen scheitern offen, bevor eine Tür etwas hört. Darunter
    // schrumpft die Miniaturkarte ehrlich mit.
    y += pad * 0.5;
    ui.draw.text(
        atlas,
        1,
        "Dokument-Deck — Gewässer",
        body.x + pad,
        y,
        line_h,
        theme.colors.text,
    );
    y += line_h + pad * 0.5;
    #[allow(clippy::too_many_arguments)]
    fn wasserknopf(
        ui: &mut Ui,
        atlas: &FontAtlas,
        theme: &Theme,
        tuer: &str,
        rand: f32,
        y: f32,
        row: f32,
        pad: f32,
        ctx: &EditorContext,
        st: &mut PanelState,
    ) -> f32 {
        let k = theme.label(tuer);
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button(tuer, Rect::new(rand - w, y, w, row), k) {
            wasser_dok_ausfuehren(ctx, st, tuer);
        }
        w
    }
    #[allow(clippy::too_many_arguments)]
    fn wasserschalter(
        ui: &mut Ui,
        atlas: &FontAtlas,
        bes: &str,
        gabe: &str,
        x: f32,
        y: f32,
        row: f32,
        pad: f32,
        st: &mut PanelState,
    ) -> f32 {
        let an = st
            .wasser_felder
            .get(gabe)
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        let k = format!("{bes} {}", if an { "an" } else { "aus" });
        let w = atlas.measure(0, &k, 0.0)[0] + pad * 2.0;
        if ui.button(
            &format!("wasser/schalter.{gabe}"),
            Rect::new(x, y, w, row),
            &k,
        ) {
            let wert = if an { "" } else { "an" };
            st.wasser_felder.insert(gabe.into(), wert.into());
        }
        w
    }
    let bx = body.right() - pad;
    let fx = body.x + pad;
    // Zeile 1: Name und Schritt — die Kurve wird gemeldet oder authored;
    // der Entfern-Schalter macht aus demselben Knopf die Lösch-Tat.
    if y + row <= body.bottom() - pad {
        let bw = atlas.measure(0, theme.label("wasser.kurve"), 0.0)[0] + pad * 2.0;
        let w_name = (body.w - pad * 2.0 - bw - pad - 90.0) * 0.55;
        wasser_breitfeld(
            ui,
            atlas,
            fx,
            y,
            w_name,
            "name",
            "Name",
            &mut st.wasser_felder,
        );
        wasser_feld(
            ui,
            atlas,
            fx + w_name + pad,
            y,
            "schritt",
            "Schritt m",
            &mut st.wasser_felder,
        );
        wasserknopf(ui, atlas, theme, "wasser.kurve", bx, y, row, pad, ctx, st);
        y += row + pad * 0.5;
    }
    // Zeile 2: die Stützpunkte — `x,z;…`, zwei Zahlen je Zeile.
    if y + row <= body.bottom() - pad {
        wasser_breitfeld(
            ui,
            atlas,
            fx,
            y,
            body.w - pad * 2.0,
            "punkte",
            "Stützpunkte x,z;…",
            &mut st.wasser_felder,
        );
        y += row + pad * 0.5;
    }
    // Zeile 3: Uferquerschnitt — Breite, Tiefe, Fliessen; das Band legt
    // die Schienen in Uferbreite.
    if y + row <= body.bottom() - pad {
        let bw = atlas.measure(0, theme.label("wasser.band"), 0.0)[0] + pad * 2.0;
        let f = (body.w - pad * 2.0 - bw - pad * 2.0) / 3.0;
        wasser_breitfeld(
            ui,
            atlas,
            fx,
            y,
            f,
            "breite",
            "Breite m",
            &mut st.wasser_felder,
        );
        wasser_breitfeld(
            ui,
            atlas,
            fx + f + pad,
            y,
            f,
            "tiefe",
            "Tiefe m",
            &mut st.wasser_felder,
        );
        wasser_breitfeld(
            ui,
            atlas,
            fx + (f + pad) * 2.0,
            y,
            f,
            "fliessen",
            "Fliessen",
            &mut st.wasser_felder,
        );
        wasserknopf(ui, atlas, theme, "wasser.band", bx, y, row, pad, ctx, st);
        y += row + pad * 0.5;
    }
    // Zeile 4: Spannung, Richtung und der fragliche Punkt — die Tief-Tür
    // misst die exakte Distanz zur Polyline.
    if y + row <= body.bottom() - pad {
        let bw = atlas.measure(0, theme.label("wasser.tief"), 0.0)[0] + pad * 2.0;
        let f = (body.w - pad * 2.0 - bw - pad * 2.0) / 3.0;
        wasser_breitfeld(
            ui,
            atlas,
            fx,
            y,
            f,
            "spannung",
            "Spannung",
            &mut st.wasser_felder,
        );
        wasser_breitfeld(
            ui,
            atlas,
            fx + f + pad,
            y,
            f,
            "richtung",
            "Richtung",
            &mut st.wasser_felder,
        );
        wasser_breitfeld(
            ui,
            atlas,
            fx + (f + pad) * 2.0,
            y,
            f,
            "position",
            "Pos x,z",
            &mut st.wasser_felder,
        );
        wasserknopf(ui, atlas, theme, "wasser.tief", bx, y, row, pad, ctx, st);
        y += row + pad * 0.5;
    }
    // Zeile 5: die Clipmap-Kante — der Index der nassen Zellen.
    if y + row <= body.bottom() - pad {
        let bw = atlas.measure(0, theme.label("wasser.zellen"), 0.0)[0] + pad * 2.0;
        wasser_breitfeld(
            ui,
            atlas,
            fx,
            y,
            (body.w - pad * 2.0 - bw - pad) * 0.4,
            "kante",
            "Kante m",
            &mut st.wasser_felder,
        );
        wasserknopf(ui, atlas, theme, "wasser.zellen", bx, y, row, pad, ctx, st);
        y += row + pad * 0.5;
    }
    // Zeile 6: die Schalter und der Stich — Carve senkt das live Relief
    // durch die Historie, selben Weg wie der Pinsel.
    if y + row <= body.bottom() - pad {
        let mut sx = fx;
        sx += wasserschalter(
            ui,
            atlas,
            "Punkte melden",
            "mit_punkte",
            sx,
            y,
            row,
            pad,
            st,
        ) + pad * 0.5;
        sx +=
            wasserschalter(ui, atlas, "Scheitel", "mit_scheitel", sx, y, row, pad, st) + pad * 0.5;
        let _ = wasserschalter(ui, atlas, "Entfernen", "entfernen", sx, y, row, pad, st);
        wasserknopf(ui, atlas, theme, "wasser.carve", bx, y, row, pad, ctx, st);
        y += row + pad * 0.5;
    }
    // Zeile 7: der Stempel — die Meldung der letzten Tür, fürs Nachprüfen.
    if y + row <= body.bottom() - pad {
        wasser_breitfeld(
            ui,
            atlas,
            fx,
            y,
            body.w - pad * 2.0,
            "stempel",
            "Stempel — Meldung",
            &mut st.wasser_felder,
        );
        y += row + pad * 0.5;
    }

    // Miniaturprofil: unter Null blau, darüber grün zu felsgrau — plus
    // Overlay des aktiven Bereichs und Klick-Fang zum Setzen von Punkten.
    let zeilen = data["raster"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default();
    let spalten = zeilen
        .first()
        .and_then(|r| r.as_array())
        .map_or(0, |r| r.len());
    if zeilen.is_empty() || spalten == 0 {
        return;
    }
    let n_rows = zeilen.len();
    let verfuegbar = body.bottom() - pad - y;
    if verfuegbar <= 4.0 {
        return;
    }
    let s =
        (((body.w - pad * 2.0) / spalten as f32).min(verfuegbar / n_rows as f32)).clamp(1.0, 10.0);
    let mx = body.x + pad;
    let my = y;
    let mw = s * spalten as f32;
    let mh = s * n_rows as f32;
    ui.draw.rect(Rect::new(mx, my, mw, mh), theme.colors.input);
    for (j, zeile) in zeilen.iter().enumerate() {
        let Some(werte) = zeile.as_array() else {
            continue;
        };
        for (i, wert) in werte.iter().enumerate() {
            let h = wert.as_f64().unwrap_or(0.0) as f32;
            let farbe: re_render::ui::Rgba = if h < 0.0 {
                let t = -h.clamp(-1.0, 0.0);
                [0.40 - 0.24 * t, 0.62 - 0.30 * t, 0.85 - 0.35 * t, 1.0]
            } else {
                let t = h.clamp(0.0, 1.0);
                [0.24 + 0.60 * t, 0.46 + 0.40 * t, 0.24 + 0.60 * t, 1.0]
            };
            ui.draw
                .rect(Rect::new(mx + i as f32 * s, my + j as f32 * s, s, s), farbe);
        }
    }

    // Klick auf die Karte setzt Bereichspunkte (Rechteck: zwei Ecken,
    // Polygon: ein Punkt je Klick). Ohne Maske bleibt die Karte reine Anzeige.
    ui.sem_region("terrain.map", Rect::new(mx, my, mw, mh), "terrain.map");
    let karte = Rect::new(mx, my, mw, mh);
    let seitenf = seiten as f32;
    let stuetzpunkt = |p: [f32; 2]| -> [u32; 2] {
        [
            ((p[0] - mx) / mw * seitenf).clamp(0.0, seitenf - 1.0) as u32,
            ((p[1] - my) / mh * seitenf).clamp(0.0, seitenf - 1.0) as u32,
        ]
    };
    let (_hover_map, map_klick) = ui.clickable("terrain.map", karte);
    if map_klick && seiten > 0 {
        if let Some(p) = ui.pointer() {
            let [gx, gz] = stuetzpunkt(p);
            match st.terrain_maske_modus {
                2 => st.terrain_polygon.push([gx, gz]),
                1 => karten_rechteck_ecke(st, gx, gz),
                _ => {}
            }
        }
    }
    // Rechtsklick (Kiste UE10): die Karten-Fläche bietet beide
    // Masken-Formen an — der Stützpunkt ist schon in der Tat vermerkt.
    if ui.rechts_klick(karte) && seiten > 0 {
        if let Some(p) = ui.pointer() {
            let [gx, gz] = stuetzpunkt(p);
            let mut maske_aus = KontextEintrag::tat(
                theme.label("kontext.maske_aus").to_string(),
                json!({ "panel": "terrain.maske_aus" }),
            );
            maske_aus.erlaubt = st.terrain_maske_modus != 0;
            st.kontext = Some(KontextMenue {
                x: p[0],
                y: p[1],
                neu: true,
                flaeche: "terrain.map".to_string(),
                eintraege: vec![
                    KontextEintrag::marke(
                        theme.label("kontext.rechteck_ecke").to_string(),
                        st.terrain_maske_modus == 1,
                        json!({ "panel": "terrain.rechteck", "gx": gx, "gz": gz }),
                    ),
                    KontextEintrag::marke(
                        theme.label("kontext.polygon_punkt").to_string(),
                        st.terrain_maske_modus == 2,
                        json!({ "panel": "terrain.polygon", "gx": gx, "gz": gz }),
                    ),
                    KontextEintrag::trennung(),
                    maske_aus,
                ],
                ..Default::default()
            });
        }
    }

    // Overlay des aktiven Bereichs über der Karte (Stützpunkt → Pixel).
    if seiten > 0 {
        let seitenf = seiten as f32;
        let px = |x: f32| mx + (x / seitenf).clamp(0.0, 1.0) * mw;
        let pz = |z: f32| my + (z / seitenf).clamp(0.0, 1.0) * mh;
        let rand = [1.0, 0.75, 0.20, 1.0];
        if st.terrain_maske_modus == 1 {
            let e: Vec<Option<f32>> = st
                .terrain_rechteck
                .iter()
                .map(|s| s.trim().parse::<f32>().ok())
                .collect();
            if e.iter().all(|x| x.is_some()) {
                let (x0, z0, x1, z1) = (e[0].unwrap(), e[1].unwrap(), e[2].unwrap(), e[3].unwrap());
                let r = Rect::new(
                    px(x0.min(x1)),
                    pz(z0.min(z1)),
                    (px(x1.max(x0)) - px(x0.min(x1))).max(1.0),
                    (pz(z1.max(z0)) - pz(z0.min(z1))).max(1.0),
                );
                ui.draw.stroke(r, 1.5, rand);
            }
        } else if st.terrain_maske_modus == 2 && !st.terrain_polygon.is_empty() {
            let pts: Vec<[f32; 2]> = st
                .terrain_polygon
                .iter()
                .map(|[x, z]| [px(*x as f32), pz(*z as f32)])
                .collect();
            if pts.len() >= 2 {
                for i in 0..pts.len() {
                    let j = if pts.len() >= 3 {
                        (i + 1) % pts.len()
                    } else {
                        i + 1
                    };
                    if j < pts.len() || pts.len() >= 3 {
                        ui.draw
                            .line(pts[i][0], pts[i][1], pts[j][0], pts[j][1], 1.5, rand);
                    }
                }
            }
            for p in &pts {
                ui.draw
                    .rect(Rect::new(p[0] - 2.0, p[1] - 2.0, 4.0, 4.0), rand);
            }
        }
    }
}

// ── Kiste UE31: das Gewässer-Deck ────────────────────────────────────────
//
// Die fünf `wasser.*`-Türen des Gewässer-Kästchens (M14) — Kurve, Tief,
// Zellen, Band, Carve — rechnen und schnitzen am Relief, das das
// Terrain-Panel zeigt: `wasser.carve` senkt dasselbe live Relief über
// dasselbe Aetzprofil, durch dieselbe Historie — selben Weg wie der
// Pinsel des Panels. Die Türen sind Adressaten des Dokuments: das Deck baut
// ihm die Gewässer-Wurzel aus seinen Feldern (Stützpunkte `x,z;…`,
// Breite, Tiefe, Fliessen, Spannung, Richtung), und wer nur lesen will,
// lässt die Felder einfach stehen. Hinter jedem Feld steht die Vorgabe
// seiner Tür: was leer bleibt, ist der Tür eigene Wahl; nicht-numerischer
// Text und unpaarige Zeilen scheitern im Deck, bevor eine Tür etwas
// hört — Hüterbereiche, Kappe und Name meldet die Tür selbst offen.
// Was jede Tür an Stempel meldet, legt das Deck ins gemeinsame
// `stempel`-Feld — zweimal gleiche Parameter, derselbe Stempel.

/// Kiste UE31: die fünf Dokument-Türen der Gewässer.
pub const WASSER_DOK_TUEREN: &[&str] = &[
    "wasser.kurve",
    "wasser.tief",
    "wasser.zellen",
    "wasser.band",
    "wasser.carve",
];

/// Kiste UE31: ein gerahmtes Feld des Gewässer-Decks aus der Gaben-Sammlung.
fn wasser_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) {
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    terrain_feld(ui, atlas, x, y, &format!("wasser.{gabe}"), bes, &mut puffer);
    felder.insert(gabe.into(), puffer);
}

/// Kiste UE31: ein breites Feld — für den Namen und die Stützpunktliste
/// (`x,z;…`), in der 46-Pixel-Rinne läge keine Polyline.
#[allow(clippy::too_many_arguments)]
fn wasser_breitfeld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    breite: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) {
    let theme = ui.theme;
    let row = theme.metrics.row_h;
    let pad = theme.metrics.pad;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let bes_breite = atlas.measure(0, bes, 0.0)[0];
    ui.draw.text(
        atlas,
        0,
        bes,
        x,
        y + ((row - line_h) * 0.5).max(0.0),
        line_h,
        theme.colors.text_dim,
    );
    let fx = x + bes_breite + pad * 0.5;
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    ui.text_field(
        &format!("wasser.{gabe}"),
        Rect::new(fx, y, (breite - bes_breite - pad * 0.5).max(40.0), row),
        &mut puffer,
    );
    felder.insert(gabe.into(), puffer);
}

/// Kiste UE31: Zahl aus dem Feld (endliche Kommazahl); Hüterbereiche und
/// Kappe melden die Gewässer-Türen selbst offen.
fn wasser_zahl(feld: &str, text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or(format!("Feld '{feld}' ist keine Zahl: {text}"))
}

/// Kiste UE31: ein Zahlenpaar „x,z" — so erwartet die Tief-Tür die
/// Position des Punkts.
fn wasser_paar(feld: &str, text: &str) -> Result<Value, String> {
    let teile: Vec<&str> = text.split(',').map(str::trim).collect();
    if teile.len() != 2 {
        return Err(format!("Feld '{feld}' ist kein Zahlenpaar x,z: {text}"));
    }
    let a = wasser_zahl(feld, teile[0])?;
    let b = wasser_zahl(feld, teile[1])?;
    Ok(json!([a, b]))
}

/// Kiste UE31: die Stützpunktliste „x,z;x,z;…" — zwei Zahlen je Zeile,
/// jede krumme Zeile scheitert offen mit Zeile und Zahl.
fn wasser_stuetzpunkte(feld: &str, text: &str) -> Result<Value, String> {
    let mut liste = Vec::new();
    for zeile in text.split(';') {
        let zeile = zeile.trim();
        if zeile.is_empty() {
            continue;
        }
        let teile: Vec<&str> = zeile.split(',').map(str::trim).collect();
        if teile.len() != 2 {
            return Err(format!(
                "Feld '{feld}': '{zeile}' hat {} Zahlen statt 2",
                teile.len()
            ));
        }
        let x = wasser_zahl(feld, teile[0])?;
        let z = wasser_zahl(feld, teile[1])?;
        liste.push(json!([x, z]));
    }
    if liste.is_empty() {
        return Err(format!("Feld '{feld}' ist leer"));
    }
    Ok(Value::Array(liste))
}

/// Kiste UE31: der Deck-Weg sammelt für jede Gewässer-Tür die Gabe aus
/// seinen Feldern. Das `dokument` baut das Deck aus Name und Eintrag —
/// wer den Kern (Stützpunkte, Breite, Tiefe) ganz angibt, authored; wer
/// ihn leer lässt, fragt das leere Dokument, und die Tür meldet offen,
/// dass sie das Gewässer nicht kennt. Halbe Autorschaft (Kern ohne
/// Ganze oder Zierrat ohne Kern) scheitert im Deck, bevor eine Tür hört.
pub fn wasser_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    if !WASSER_DOK_TUEREN.contains(&tuer) {
        return Err(format!("unbekannte Deck-Tür: {tuer}"));
    }
    let gabe = |name: &str| {
        st.wasser_felder
            .get(name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let schalter = |name: &str| gabe(name).is_some();
    let name = gabe("name").ok_or("Feld 'name' fehlt (Name des Gewässers)")?;
    let mut arg = serde_json::Map::new();
    arg.insert("kurve".into(), json!(name));
    // Der Eintrag: Kern (Stützpunkte, Breite, Tiefe) ganz oder gar nicht;
    // Fliessen, Spannung und Richtung gehören nur zu einer Autorschaft.
    let punkte = gabe("punkte")
        .map(|t| wasser_stuetzpunkte("punkte", &t))
        .transpose()?;
    let breite = gabe("breite")
        .map(|t| wasser_zahl("breite", &t))
        .transpose()?;
    let tiefe = gabe("tiefe")
        .map(|t| wasser_zahl("tiefe", &t))
        .transpose()?;
    let zierrat = ["fliessen", "spannung", "richtung"]
        .iter()
        .any(|k| gabe(k).is_some());
    let kerne = [punkte.is_some(), breite.is_some(), tiefe.is_some()];
    if kerne.iter().any(|k| *k) && !kerne.iter().all(|k| *k) {
        return Err("zum Authorn fehlen 'punkte', 'breite', 'tiefe' — sie gehören zusammen".into());
    }
    if zierrat && punkte.is_none() {
        return Err("Zierrat (Fliessen, Spannung, Richtung) braucht die ganze Beschreibung".into());
    }
    let eintrag = match (punkte, breite, tiefe) {
        (Some(punkte), Some(breite), Some(tiefe)) => {
            let mut e = serde_json::Map::new();
            e.insert("punkte".into(), punkte);
            e.insert("breite".into(), json!(breite));
            e.insert("tiefe".into(), json!(tiefe));
            if let Some(text) = gabe("fliessen") {
                e.insert("fliessen".into(), json!(wasser_zahl("fliessen", &text)?));
            }
            if let Some(text) = gabe("spannung") {
                e.insert("spannung".into(), json!(wasser_zahl("spannung", &text)?));
            }
            if let Some(text) = gabe("richtung") {
                e.insert("richtung".into(), json!(text));
            }
            Some(Value::Object(e))
        }
        _ => None,
    };
    let gewaesser = match &eintrag {
        Some(e) => json!({ &name: e }),
        None => json!({}),
    };
    arg.insert("dokument".into(), json!({ "gewaesser": gewaesser }));
    if let Some(text) = gabe("schritt") {
        arg.insert("schritt".into(), json!(wasser_zahl("schritt", &text)?));
    }
    match tuer {
        "wasser.kurve" => {
            if let Some(e) = &eintrag {
                arg.insert("eintrag".into(), e.clone());
            }
            if schalter("mit_punkte") {
                arg.insert("mit_punkte".into(), json!(true));
            }
            if schalter("entfernen") {
                arg.insert("wirkung".into(), json!("entfernen"));
            }
        }
        "wasser.tief" => {
            let text = gabe("position").ok_or("Feld 'position' fehlt (erwartet x,z)")?;
            arg.insert("position".into(), wasser_paar("position", &text)?);
        }
        "wasser.zellen" => {
            if let Some(text) = gabe("kante") {
                arg.insert("kante".into(), json!(wasser_zahl("kante", &text)?));
            }
        }
        "wasser.band" => {
            if schalter("mit_scheitel") {
                arg.insert("mit_scheitel".into(), json!(true));
            }
        }
        "wasser.carve" => {}
        _ => unreachable!(),
    }
    Ok(Value::Object(arg))
}

/// Kiste UE31: derselbe Ausführ-Weg für Klick und Test — die Tat geht
/// durch die Tür und meldet in die Konsole; was die Tür an Stempel
/// meldet, wird zur Meldung des gemeinsamen Felds. Beim Carven ist der
/// Relief-Stempel die ehrliche Nachprüfung: zweimal derselbe Tritt auf
/// unversehrtem Relief, derselbe Stempel.
fn wasser_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match wasser_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => {
                st.log(format!("{tuer} → {}", summarize(&v)));
                if let Some(s) = v.get("stempel").and_then(|h| h.as_str()) {
                    st.wasser_felder.insert("stempel".into(), s.to_string());
                }
            }
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// Kiste UE19: die acht Dokument-Türen des Navigations-Rasters, die das
/// Deck des Nav-Panels bedient — Raster anlegen und prüfen, Rechtecke
/// blockieren und lösen, Hindernisvolumen und Sprunglink entfernen,
/// Datei sichern und laden. Die sieben Türen, die das Panel schon seit
/// seiner ersten Kiste treibt (`get`, `demo`, `build.world`, `path`,
/// `volume.add`, `link.add`, `clear`), stehen nicht darin.
pub const NAV_DOK_TUEREN: &[&str] = &[
    "nav.new",
    "nav.validate",
    "nav.block.rect",
    "nav.unblock.rect",
    "nav.volume.remove",
    "nav.link.remove",
    "nav.save",
    "nav.load",
];

/// Kiste UE19: ein gerahmtes Feld des Decks aus der Gaben-Sammlung.
fn nav_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    art: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) -> f32 {
    let mut puffer = felder.get(art).cloned().unwrap_or_default();
    let benutzt = terrain_feld(ui, atlas, x, y, &format!("nav.{art}"), bes, &mut puffer);
    felder.insert(art.into(), puffer);
    benutzt
}

/// Kiste UE19: ein Zahlfeld als Ganzzahl (Zellmaße, Rasterkanten); leere
/// oder krumme Gaben scheitern offen im Protokoll.
fn nav_zahl(st: &PanelState, art: &str) -> Result<u64, String> {
    let text = st
        .nav_felder
        .get(art)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or(format!("Feld '{art}' fehlt"))?;
    text.parse::<u64>()
        .map_err(|_| format!("Feld '{art}' ist keine Zahl: {text}"))
}

/// Kiste UE19: ein Zahlenpaar „x,y" — die Eckfelder des Decks, so wie
/// die Tür sie als Liste erwartet. Ganzzahlig für Zellrechtecke
/// (`ganzzahl`), sonst gleitend für Weltkoordinaten.
fn nav_paar(st: &PanelState, art: &str, ganzzahl: bool) -> Result<Value, String> {
    let text = st
        .nav_felder
        .get(art)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or(format!("Feld '{art}' fehlt (erwartet x,y)"))?;
    let kanten: Vec<&str> = text
        .split([',', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if kanten.len() != 2 {
        return Err(format!("Feld '{art}' ist kein Paar x,y: {text}"));
    }
    if ganzzahl {
        let paar: Result<Vec<u64>, _> = kanten.iter().map(|k| k.parse::<u64>()).collect();
        return Ok(json!(paar.map_err(|_| format!(
            "Feld '{art}' ist kein ganzzahliges Paar: {text}"
        ))?));
    }
    let paar: Result<Vec<f64>, _> = kanten.iter().map(|k| k.parse::<f64>()).collect();
    Ok(json!(paar.map_err(|_| format!(
        "Feld '{art}' ist kein Zahlenpaar: {text}"
    ))?))
}

/// Kiste UE19: das Deck baut für jede Nav-Tür die Gabe aus seinen
/// Feldern; fehlende Pflichtgaben scheitern offen, statt eine Tür durch
/// hohle Rede zu schleifen.
pub fn nav_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let text = |k: &str| {
        st.nav_felder
            .get(k)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    match tuer {
        "nav.new" => {
            let masche = text("masche").ok_or("Feld 'masche' fehlt (positiv)")?;
            let masche: f64 = masche
                .parse()
                .map_err(|_| format!("Feld 'masche' ist keine Zahl: {masche}"))
                .and_then(|v: f64| {
                    if v > 0.0 {
                        Ok(v)
                    } else {
                        Err("Feld 'masche' muss positiv sein".to_string())
                    }
                })?;
            Ok(json!({
                "columns": nav_zahl(st, "spalten")?,
                "rows": nav_zahl(st, "reihen")?,
                "cell": masche,
            }))
        }
        "nav.validate" => Ok(json!({})),
        "nav.block.rect" | "nav.unblock.rect" => Ok(json!({
            "min": nav_paar(st, "min", true)?,
            "max": nav_paar(st, "max", true)?,
        })),
        "nav.volume.remove" => {
            let name = text("name").ok_or("Volumenname (Feld 'name') fehlt")?;
            Ok(json!({ "name": name }))
        }
        "nav.link.remove" => Ok(json!({
            "von": nav_paar(st, "von", false)?,
            "nach": nav_paar(st, "nach", false)?,
        })),
        "nav.save" | "nav.load" => {
            let pfad = text("pfad").ok_or("Pfad (Feld 'pfad') fehlt")?;
            Ok(json!({ "path": pfad }))
        }
        other => Err(format!("unbekannte Deck-Tür: {other}")),
    }
}

/// Kiste UE16/UE17/UE18/UE19: derselbe Ausführ-Weg für Klick und Test —
/// die Tat geht durch die Tür und meldet in die Konsole.
fn nav_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match nav_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// Navigations-Panel (Box S): Demo/Bauen/Pfad/Leeren-Knöpfe, Statuszeile
/// und Miniaturkarte des Rasters — jede Tat geht durch eine
/// `nav.*`-Capability, dieselbe Tür wie für die Agentin (ADR-0001,
/// ADR-0007). Der Pfad-Knopf fragt die Diagonale des Rasters ab.
pub fn draw_nav(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let data = ctx.call("nav.get", json!({})).unwrap_or(Value::Null);

    // Pfad-Anfrage: Ecke zu Ecke des aktuellen Rasters (Vorschau).
    let columns = data["columns"].as_u64().unwrap_or(0);
    let rows = data["rows"].as_u64().unwrap_or(0);
    let cell = data["cell"].as_f64().unwrap_or(0.0);
    let origin: [f32; 2] = data["origin"]
        .as_array()
        .and_then(|a| Some([a[0].as_f64()? as f32, a[1].as_f64()? as f32]))
        .unwrap_or([0.0, 0.0]);
    let pfad_args = if columns > 1 && rows > 1 && cell > 0.0 {
        json!({
            "start": [origin[0] + 0.5 * cell as f32, origin[1] + 0.5 * cell as f32],
            "ziel": [
                origin[0] + (columns as f32 - 0.5) * cell as f32,
                origin[1] + (rows as f32 - 0.5) * cell as f32,
            ],
        })
    } else {
        json!({})
    };

    let acts: Vec<(&str, &str, Value)> = vec![
        ("nav.action.demo", "nav.demo", json!({})),
        ("nav.action.build", "nav.build.world", json!({})),
        ("nav.action.path", "nav.path", pfad_args),
        (
            "nav.action.volume",
            "nav.volume.add",
            json!({
                "name": "Turm",
                "min": [origin[0] + 2.0 * cell as f32, 0.0, origin[1] + 2.0 * cell as f32],
                "max": [origin[0] + 3.0 * cell as f32, 3.0, origin[1] + 3.0 * cell as f32],
            }),
        ),
        (
            "nav.action.link",
            "nav.link.add",
            json!({
                "von": [
                    origin[0] + 1.5 * cell as f32,
                    origin[1] + 1.5 * cell as f32,
                ],
                "nach": [
                    origin[0] + (columns as f32 - 2.5).max(2.0) * cell as f32,
                    origin[1] + (rows as f32 - 2.5).max(2.0) * cell as f32,
                ],
            }),
        ),
        ("nav.action.clear", "nav.clear", json!({})),
    ];
    let mut ax = body.x + pad;
    let ay = body.y + pad;
    for (key, cap, args) in &acts {
        let label = theme.label(key);
        let w = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        if ax + w > body.right() - pad {
            break;
        }
        if ui.button(key, Rect::new(ax, ay, w, row), label) {
            match ctx.call(cap, args.clone()) {
                Ok(v) => st.log(format!("{cap} → {}", summarize(&v))),
                Err(e) => st.log(format!("{cap} FEHLER: {e}")),
            }
        }
        ax += w + pad * 0.5;
    }

    // Statuszeile: Raster, Masche, Sperren (manuell plus Volumen),
    // Links und letzter Pfad.
    let blockiert = data["blockierte_zellen"].as_u64().unwrap_or(0);
    let wirksam = data["wirksame_sperrungen"].as_u64().unwrap_or(0);
    let volumen = data["volumina"].as_array().map(|a| a.len()).unwrap_or(0);
    let links = data["links"].as_array().map(|a| a.len()).unwrap_or(0);
    let punkte = data["pfad"]["punkte"].as_u64().unwrap_or(0);
    let laenge = data["pfad"]["laenge"].as_f64().unwrap_or(0.0);
    let stats = format!(
        "Raster {columns}×{rows} · Masche {cell} · blockiert {blockiert}+{volumen}V \
         · wirksam {wirksam} · Links {links} · Pfad {punkte} P / {laenge:.1}"
    );
    let stats_y = ay + row + pad * 0.5;
    ui.draw.text(
        atlas,
        0,
        &stats,
        body.x + pad,
        stats_y,
        line_h,
        theme.colors.text_dim,
    );

    // Kiste UE19: das Dokument-Deck unter der Statuszeile — fünf Reihen
    // für die acht Türen, die dem Panel noch fehlten. Rohe Tür-IDs als
    // Knopfschlüssel; leer gebliebene Pflichtgaben scheitern offen.
    let mut y = stats_y + line_h + pad * 0.5;
    // Raster-Zeile: Spalten, Reihen, Masche — anlegen und prüfen.
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        for (art, bes) in [("spalten", "sp"), ("reihen", "zh"), ("masche", "masche")] {
            let bw = nav_feld(ui, atlas, fx, y, art, bes, &mut st.nav_felder);
            fx += bw + pad * 0.5;
        }
        for (tuer, bes) in [("nav.new", "Anlegen"), ("nav.validate", "Prüfen")] {
            let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(fx, y, bw, row), bes) {
                nav_dok_ausfuehren(ctx, st, tuer);
            }
            fx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Sperren-Zeile: zwei Eckzellen — blockieren und lösen.
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        for art in ["min", "max"] {
            let bw = nav_feld(ui, atlas, fx, y, art, art, &mut st.nav_felder);
            fx += bw + pad * 0.5;
        }
        for (tuer, bes) in [
            ("nav.block.rect", "Blockieren"),
            ("nav.unblock.rect", "Lösen"),
        ] {
            let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(fx, y, bw, row), bes) {
                nav_dok_ausfuehren(ctx, st, tuer);
            }
            fx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Volumen-Zeile: ein Name — die Anlage treibt wie bisher der Knopf.
    if y + row <= body.bottom() - pad {
        let nw = nav_feld(
            ui,
            atlas,
            body.x + pad,
            y,
            "name",
            "Volumen",
            &mut st.nav_felder,
        );
        let fx = body.x + pad + nw + pad * 0.5;
        let bes = "Entfernen";
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        if ui.button("nav.volume.remove", Rect::new(fx, y, bw, row), bes) {
            nav_dok_ausfuehren(ctx, st, "nav.volume.remove");
        }
        y += row + pad * 0.5;
    }
    // Link-Zeile: zwei Weltkoordinatenpaare, Enden in beliebiger Reihenfolge.
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        for art in ["von", "nach"] {
            let bw = nav_feld(ui, atlas, fx, y, art, art, &mut st.nav_felder);
            fx += bw + pad * 0.5;
        }
        let bes = "Entknüpfen";
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        if ui.button("nav.link.remove", Rect::new(fx, y, bw, row), bes) {
            nav_dok_ausfuehren(ctx, st, "nav.link.remove");
        }
        y += row + pad * 0.5;
    }
    // Datei-Zeile: Pfad im Workspace, Sichern und Laden.
    if y + row <= body.bottom() - pad {
        let pw = nav_feld(
            ui,
            atlas,
            body.x + pad,
            y,
            "pfad",
            "pfad",
            &mut st.nav_felder,
        );
        let mut fx = body.x + pad + pw + pad * 0.5;
        for (tuer, bes) in [("nav.save", "Sichern"), ("nav.load", "Laden")] {
            let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(fx, y, bw, row), bes) {
                nav_dok_ausfuehren(ctx, st, tuer);
            }
            fx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }

    // Miniaturkarte: blockierte Zellen dunkel, der letzte Pfad als
    // Akzentpunkte. Reine Anzeige — die Daten kommen aus `nav.get`.
    let map_y = (y + pad * 0.5).min(body.bottom() - pad);
    let map_h = body.bottom() - pad - map_y;
    if columns == 0 || rows == 0 || map_h <= 4.0 {
        return;
    }
    let s = (((body.w - pad * 2.0) / columns.max(1) as f32).min(map_h / rows.max(1) as f32))
        .clamp(1.0, 8.0);
    ui.draw.rect(
        Rect::new(body.x + pad, map_y, s * columns as f32, s * rows as f32),
        theme.colors.input,
    );
    for z in data["blockiert"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
    {
        let cx = z[0].as_u64().unwrap_or(0) as f32;
        let cy = z[1].as_u64().unwrap_or(0) as f32;
        ui.draw.rect(
            Rect::new(body.x + pad + cx * s, map_y + cy * s, s, s),
            theme.colors.border,
        );
    }
    for p in data["pfad"]["liste"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
    {
        let px = p[0].as_f64().unwrap_or(0.0) as f32;
        let pz = p[1].as_f64().unwrap_or(0.0) as f32;
        let cx = ((px - origin[0]) / cell as f32).floor();
        let cy = ((pz - origin[1]) / cell as f32).floor();
        if cx < 0.0 || cy < 0.0 || cx >= columns as f32 || cy >= rows as f32 {
            continue;
        }
        ui.draw.rect(
            Rect::new(body.x + pad + cx * s, map_y + cy * s, s, s),
            theme.colors.accent,
        );
    }
}

/// Kiste UE21: die sieben Dokument-Türen der Scheibe, die das Deck des
/// Rts-Panels bedient — auswählen, Halt, Marschbefehl, Takt und Faden
/// gehen, in eine Einheit eintauchen und zum Überblick zurück. Die
/// Türen, die das Panel schon treibt (`stand`, `schau`, `aufbau`) und
/// die der Maus-Vertikalen (`klick`, `gruppe`), stehen nicht darin.
pub const RTS_DOK_TUEREN: &[&str] = &[
    "rts.waehle",
    "rts.halt",
    "rts.befehl",
    "rts.takt",
    "rts.faden",
    "rts.tauche",
    "rts.ueberblick",
];

/// Kiste UE21: ein gerahmtes Feld des Decks aus der Gaben-Sammlung.
fn rts_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) -> f32 {
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    let benutzt = terrain_feld(ui, atlas, x, y, &format!("rts.{gabe}"), bes, &mut puffer);
    felder.insert(gabe.into(), puffer);
    benutzt
}

/// Kiste UE21: Kommaliste aus Zahlen ("1,2,3"); krumme Gaben scheitern
/// offen mit der Feldmarke.
fn rts_zahlen(feld: &str, text: &str) -> Result<Vec<f64>, String> {
    let mut out = Vec::new();
    for brocken in text.split(',') {
        let brocken = brocken.trim();
        if brocken.is_empty() {
            continue;
        }
        out.push(
            brocken
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or(format!("Feld '{feld}' ist keine Zahlenliste: {text}"))?,
        );
    }
    if out.is_empty() {
        return Err(format!("Feld '{feld}' ist keine Zahlenliste: {text}"));
    }
    Ok(out)
}

/// Kiste UE21: eine Taktzeit (0..=2 Sekunden) aus dem Feld.
fn rts_taktzeit(st: &PanelState, gabe: &str) -> Result<f64, String> {
    let text = st
        .rts_felder
        .get(gabe)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or(format!("Feld '{gabe}' fehlt"))?;
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 2.0)
        .ok_or(format!("Feld '{gabe}' ist keine Zeit in 0..=2: {text}"))
}

/// Kiste UE21: das Deck baut für jede Rts-Tür die Gabe aus seinen
/// Feldern; fehlende Pflichtgaben scheitern offen, statt eine Tür durch
/// hohle Rede zu schleifen. Punkte und Rechtecke schreibt man als
/// Zahlenlisten ("x,z" bzw. "x0,z0,x1,z1"), die Wegfolge als durch
/// Semikolon getrennte Paare.
pub fn rts_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let text = |k: &str| {
        st.rts_felder
            .get(k)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    match tuer {
        "rts.waehle" => {
            let mut arg = serde_json::Map::new();
            if let Some(einheiten) = text("einheiten") {
                let zahlen = rts_zahlen("einheiten", &einheiten)?;
                let ids: Vec<u64> = zahlen
                    .into_iter()
                    .map(|z| {
                        u64::try_from(z as i64)
                            .ok()
                            .filter(|g| *g as f64 == z && z >= 0.0)
                            .ok_or(format!(
                                "Feld 'einheiten' verlangt ganze Kennungen: {einheiten}"
                            ))
                    })
                    .collect::<Result<_, _>>()?;
                arg.insert("ids".into(), json!(ids));
            }
            if let Some(punkt) = text("punkt") {
                let zahlen = rts_zahlen("punkt", &punkt)?;
                if zahlen.len() != 2 {
                    return Err(format!("Feld 'punkt' braucht zwei Zahlen 'x,z': {punkt}"));
                }
                arg.insert("punkt".into(), json!(zahlen));
                if let Some(radius) = text("radius") {
                    let radius = radius
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .ok_or(format!("Feld 'radius' ist keine Zahl: {radius}"))?;
                    arg.insert("radius".into(), json!(radius));
                }
            }
            if let Some(eckig) = text("rechteck") {
                let zahlen = rts_zahlen("rechteck", &eckig)?;
                if zahlen.len() != 4 {
                    return Err(format!(
                        "Feld 'rechteck' braucht vier Zahlen 'x0,z0,x1,z1': {eckig}"
                    ));
                }
                arg.insert("rechteck".into(), json!(zahlen));
            }
            if let Some(gruppe) = text("gruppe") {
                let nr = gruppe
                    .parse::<u64>()
                    .map_err(|_| format!("Feld 'gruppe' ist keine Zahl: {gruppe}"))?;
                arg.insert("gruppe".into(), json!(nr));
            }
            if arg.is_empty() {
                return Err(
                    "keine Wahlgabe — ein Feld 'einheiten', 'punkt', 'rechteck' oder 'gruppe' fehlt"
                        .to_string(),
                );
            }
            Ok(Value::Object(arg))
        }
        "rts.halt" | "rts.ueberblick" => Ok(json!({})),
        "rts.befehl" => {
            let ziel = text("ziel").ok_or("Marschziel (Feld 'ziel') fehlt")?;
            let zahlen = rts_zahlen("ziel", &ziel)?;
            if zahlen.len() != 2 {
                return Err(format!("Feld 'ziel' braucht zwei Zahlen 'x,z': {ziel}"));
            }
            let mut arg = json!({ "ziel": zahlen });
            if let Some(folge) = text("folge") {
                let mut beine = Vec::new();
                for paar in folge.split(';') {
                    let paar = paar.trim();
                    if paar.is_empty() {
                        continue;
                    }
                    let zahlen = rts_zahlen("folge", paar)?;
                    if zahlen.len() != 2 {
                        return Err(format!("Feld 'folge' braucht Paare 'x,z; x,z': {folge}"));
                    }
                    beine.push(json!(zahlen));
                }
                if beine.is_empty() {
                    return Err(format!("Feld 'folge' braucht Paare 'x,z; x,z': {folge}"));
                }
                arg["folge"] = json!(beine);
            }
            if let Some(formation) = text("formation") {
                arg["formation"] = json!(match formation.as_str() {
                    "ja" | "1" | "true" => true,
                    "nein" | "0" | "false" => false,
                    _ => {
                        return Err(format!("Feld 'formation' ist kein Ja/Nein: {formation}"));
                    }
                });
            }
            Ok(arg)
        }
        "rts.takt" | "rts.faden" => Ok(json!({ "dt": rts_taktzeit(st, "takt")? })),
        "rts.tauche" => {
            let einheit = text("einheit").ok_or("Einheit (Feld 'einheit') fehlt")?;
            let id = einheit
                .parse::<u64>()
                .map_err(|_| format!("Feld 'einheit' ist keine Zahl: {einheit}"))?;
            Ok(json!({ "id": id }))
        }
        other => Err(format!("unbekannte Deck-Tür: {other}")),
    }
}

/// Kiste UE16/UE17/UE18/UE19/UE20/UE21: derselbe Ausführ-Weg für Klick
/// und Test — die Tat geht durch die Tür und meldet in die Konsole.
fn rts_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match rts_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

// ── Kiste UE26: das Draht-Deck ─────────────────────────────────────────────
//
// Die acht `draht.*`-Türen des Netcode-Leitungsvertrags (Kiste G) sind
// reine Rechenlektüren — Kodex, Varint, Rahmen, Interest, Rückspulung,
// Nachspiel, Wartezimmer, Stimme —, aber keine hatte je ein Gesicht. Sie
// hängen unter der RTS-Scheibe, deren Mehrspieler-Protokoll sie prüfen.
// Leere Gaben lassen der Tür ihre Pflicht (was keine Pflicht haben darf,
// meldet die Tür offen); krumme Gaben — Zahlen, JSON — scheitern im Deck,
// bevor sie eine Tür sehen. Was eine Tür an Hex meldet, legt das Deck in
// sein gemeinsames `bytes`-Feld: der nächste Lese-Knopf liest denselben
// Block zurück — die Leitung antwortet aus einer Wahrheit.

/// Kiste UE26: die acht Dokument-Türen der Leitung.
pub const DRAHT_DOK_TUEREN: &[&str] = &[
    "draht.kodex",
    "draht.varint",
    "draht.rahmen",
    "draht.sicht",
    "draht.rolle",
    "draht.nachspiel",
    "draht.wartezimmer",
    "draht.stimme",
];

/// Kiste UE26: ein gerahmtes Feld des Draht-Decks aus der Gaben-Sammlung.
fn draht_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) {
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    terrain_feld(ui, atlas, x, y, &format!("draht.{gabe}"), bes, &mut puffer);
    felder.insert(gabe.into(), puffer);
}

/// Kiste UE26: Zahl aus dem Feld (endliche Kommazahl, wie im Stimm-Deck).
fn draht_zahl(feld: &str, text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or(format!("Feld '{feld}' ist keine Zahl: {text}"))
}

/// Kiste UE26: ganze Zahl aus dem Feld — Takte, Werte und Rahmenarten
/// stehen bei den Türen als vorzeichenlose Ganze; Krummes meldet offen.
fn draht_ganze(feld: &str, text: &str) -> Result<u64, String> {
    match draht_zahl(feld, text) {
        Ok(v) if v.fract() == 0.0 && v >= 0.0 => Ok(v as u64),
        Ok(_) => Err(format!("Feld '{feld}' ist keine ganze Zahl: {text}")),
        Err(e) => Err(e.replace("ist keine Zahl", "ist keine ganze Zahl")),
    }
}

/// Kiste UE26: JSON-Gabe aus dem Feld — Leitungslisten (Einheiten,
/// Eingaben, Befehle, Rahmen) stehen als JSON; Krummes meldet offen.
fn draht_json(feld: &str, text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|e| format!("Feld '{feld}' ist krummes JSON: {e}"))
}

/// Kiste UE26: die Zwei-Einheiten-Vorlage — wo ein Feld leer bleibt und
/// die Tür für ihren Schreib-Kopf Einheiten braucht (Knoten, Interest),
/// nimmt das Deck diese geordnete Saat. Die Schicht 1 macht sie sichtbar
/// (Schicht 0 wäre die leere Maske), die Teams 0 und 1 üben die Sicht.
fn draht_einheiten() -> Value {
    json!([
        { "id": 2, "kind": 1, "team": 0, "layer": 1, "pos": [1.0, 0.0, 0.0] },
        { "id": 5, "kind": 1, "team": 1, "layer": 1, "pos": [2.0, 0.0, 0.0] }
    ])
}

/// Kiste UE26: das Deck sammelt für jede Leitungs-Tür, was ihre Felder
/// wirklich geben; ungegebene Gaben bleiben bei der Tür-Pflicht. Jeder
/// Lese-Kopf (`knoten_lesen`, `delta_lesen`, `lies`, `schnitt`) nimmt
/// das gemeinsame `bytes`-Feld — dort liegt der Hex des letzten Knopfs.
pub fn draht_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let gabe = |name: &str| {
        st.draht_felder
            .get(name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let ganze = |name: &str| {
        gabe(name)
            .map(|t| draht_ganze(name, &t).map(|v| json!(v)))
            .transpose()
    };
    let zahl = |name: &str| {
        gabe(name)
            .map(|t| draht_zahl(name, &t).map(|v| json!(v)))
            .transpose()
    };
    let liste = |name: &str| gabe(name).map(|t| draht_json(name, &t)).transpose();
    let mut arg = serde_json::Map::new();
    let schiebe = |key: &str, feld: &str, arg: &mut serde_json::Map<String, Value>| {
        if let Some(v) = gabe(feld) {
            arg.insert(key.into(), json!(v));
        }
    };
    match tuer {
        "draht.kodex" => {
            schiebe("op", "op_kodex", &mut arg);
            if let Some(v) = ganze("takt")? {
                arg.insert("takt".into(), v);
            }
            let einheiten = liste("einheiten")?;
            let mut op = arg
                .get("op")
                .and_then(|o| o.as_str())
                .unwrap_or("knoten")
                .to_string();
            // „lies" ist der Deck-Lesebetrieb: die Tür kennt ihn als
            // `knoten_lesen` — sie liest das gemeinsame bytes-Feld.
            if op == "lies" {
                op = "knoten_lesen".into();
                arg.insert("op".into(), json!(op));
            }
            match op.as_str() {
                "knoten" => {
                    arg.insert(
                        "einheiten".into(),
                        einheiten.unwrap_or_else(draht_einheiten),
                    );
                }
                "delta" => {
                    if let Some(v) = einheiten {
                        arg.insert("hinzugefuegt".into(), v);
                    }
                    if let Some(v) = liste("entfernt")? {
                        arg.insert("entfernt".into(), v);
                    }
                }
                "schnitt" => {
                    // Die Gleichlauf-Maschine beginnt am gemeldeten
                    // Schnappschuss; ohne Fund mahnt die Tür ihn selbst.
                    if let Some(hex) = gabe("bytes") {
                        arg.insert("schnappschuss".into(), json!(hex));
                    }
                    if let Some(v) = gabe("deltas") {
                        arg.insert("deltas".into(), draht_json("deltas", &v)?);
                    }
                }
                // knoten_lesen, delta_lesen — und fremde op-Werte, die
                // die Tür selbst zurückweist — lesen das gemeinsame Feld.
                _ => {
                    if let Some(hex) = gabe("bytes") {
                        arg.insert("bytes".into(), json!(hex));
                    }
                }
            }
        }
        "draht.varint" => {
            schiebe("op", "op_varint", &mut arg);
            if let Some(v) = ganze("wert")? {
                arg.insert("wert".into(), v);
            }
            if let Some(hex) = gabe("bytes") {
                arg.insert("bytes".into(), json!(hex));
            }
        }
        "draht.rahmen" => {
            schiebe("op", "op_rahmen", &mut arg);
            if let Some(v) = ganze("art")? {
                arg.insert("art".into(), v);
            }
            schiebe("koerper", "koerper", &mut arg);
            if let Some(hex) = gabe("bytes") {
                arg.insert("bytes".into(), json!(hex));
            }
            // Der Assembler-Betrieb braucht einen Strom; ohne eigene
            // Gabe legt das Deck drei lückenlose Rahmen mit Letztzeichen
            // vor — genau den Fall, den der Kunde am Stückwerk übt.
            if arg.get("op").and_then(|o| o.as_str()) == Some("setze")
                && !arg.contains_key("rahmen")
            {
                if let Some(v) = gabe("rahmen") {
                    arg.insert("rahmen".into(), draht_json("rahmen", &v)?);
                } else {
                    arg.insert(
                        "rahmen".into(),
                        json!([
                            { "art": 3, "folge": 7, "koerper": "0102" },
                            { "art": 3, "folge": 8, "koerper": "0304" },
                            { "art": 3, "folge": 9, "zeichen": 1, "koerper": "05" }
                        ]),
                    );
                }
            } else if let Some(v) = gabe("rahmen") {
                arg.insert("rahmen".into(), draht_json("rahmen", &v)?);
            }
        }
        "draht.sicht" => {
            let pos = match gabe("pos") {
                Some(t) => draht_json("pos", &t)?,
                None => json!([0.0, 0.0, 0.0]),
            };
            arg.insert("pos".into(), pos);
            arg.insert("weite".into(), zahl("weite")?.unwrap_or(json!(3.0)));
            for (key, feld) in [("team", "team"), ("schichten", "schichten"), ("max", "max")] {
                if let Some(v) = ganze(feld)? {
                    arg.insert(key.into(), v);
                }
            }
            if let Some(s) = gabe("team_sicht") {
                arg.insert("team_sicht".into(), json!(voice_janein("team_sicht", &s)?));
            }
            arg.insert(
                "einheiten".into(),
                liste("einheiten")?.unwrap_or_else(draht_einheiten),
            );
        }
        "draht.rolle" => {
            schiebe("op", "op_rolle", &mut arg);
            if let Some(v) = ganze("takte")? {
                arg.insert("takte".into(), v);
            }
            if let Some(v) = ganze("fenster")? {
                arg.insert("fenster".into(), v);
            }
            let op = arg
                .get("op")
                .and_then(|o| o.as_str())
                .unwrap_or("lauf")
                .to_string();
            let eingaben = liste("eingaben")?;
            match op.as_str() {
                "eingaben" | "zwilling" => {
                    arg.insert(
                        "eingaben".into(),
                        eingaben.unwrap_or_else(|| {
                            json!([
                                { "spieler": 1, "takt": 1, "bits": "01" },
                                { "spieler": 1, "takt": 2, "bits": "02" }
                            ])
                        }),
                    );
                    // Der Zwilling ohne Taktangabe läuft sechs Takte —
                    // lang genug für die zwei Eingaben der Vorlage.
                    if op == "zwilling" && !arg.contains_key("takte") {
                        arg.insert("takte".into(), json!(6));
                    }
                }
                _ => {
                    if let Some(v) = eingaben {
                        arg.insert("eingaben".into(), v);
                    }
                    // Der Vorhersage-Lauf ohne eigene Schrift: ein Takt
                    // voraus, eine späte Gabe, ein Siegel — der Kern.
                    if let Some(v) = liste("ereignisse")? {
                        arg.insert("ereignisse".into(), v);
                    } else {
                        arg.insert(
                            "ereignisse".into(),
                            json!([
                                { "akt": "vor" },
                                { "akt": "gabe", "gabe": { "spieler": 1, "takt": 2, "bits": "05" } },
                                { "akt": "siegel", "siegel": { "takt": 2, "stand": 5 } }
                            ]),
                        );
                    }
                }
            }
        }
        "draht.nachspiel" => {
            schiebe("op", "op_nach", &mut arg);
            let op = arg
                .get("op")
                .and_then(|o| o.as_str())
                .unwrap_or("backen")
                .to_string();
            if op == "backen" {
                arg.insert(
                    "spiel".into(),
                    json!(gabe("spiel").unwrap_or_else(|| "inseln".into())),
                );
                if let Some(v) = ganze("rate")? {
                    arg.insert("rate".into(), v);
                }
                arg.insert(
                    "eingaben".into(),
                    liste("eingaben")?.unwrap_or_else(|| {
                        json!([
                            { "spieler": 1, "takt": 1, "bits": "01" },
                            { "spieler": 2, "takt": 1, "bits": "02" }
                        ])
                    }),
                );
            } else {
                // Das Lesen nimmt den Strom, den der Back-Knopf meldete.
                if let Some(hex) = gabe("bytes") {
                    arg.insert("bytes".into(), json!(hex));
                }
            }
        }
        "draht.wartezimmer" => {
            // Ein vollständiger Zimmer-Umlauf: Sitzung auf, zwei bei,
            // einer ohne Schlüssel abgewiesen, eine Liste ans Ende.
            arg.insert(
                "befehle".into(),
                liste("befehle")?.unwrap_or_else(|| {
                    json!([
                        { "op": "lobby_create", "name": "Inseln", "region": "nord",
                          "max": 3, "owner": "ana", "secret": "k" },
                        { "op": "lobby_join", "session": 1, "player": "ben", "secret": "k" },
                        { "op": "lobby_join", "session": 1, "player": "ca" },
                        { "op": "lobby_list" }
                    ])
                }),
            );
        }
        "draht.stimme" => {
            schiebe("op", "op_stimme", &mut arg);
            let op = arg
                .get("op")
                .and_then(|o| o.as_str())
                .unwrap_or("rahmen")
                .to_string();
            // Die Gabe `stimme` ist je Betrieb ein Rahmen (Objekt) oder
            // die Paketliste des Ruckelpuffers.
            let gabe_liste = liste("stimme")?;
            match op.as_str() {
                "empfang" => {
                    arg.insert(
                        "pakete".into(),
                        gabe_liste.unwrap_or_else(|| {
                            json!([
                                { "folge": 1, "tone": [0, 64, 128] },
                                { "folge": 3, "tone": [128, 64, 0] }
                            ])
                        }),
                    );
                }
                // „rahmen" baut (Gabe oder Vorlage) — gelesen wird nur
                // auf ausdrückliches „lies": der Strom des letzten Knopfs.
                "lies" => {
                    arg.insert("op".into(), json!("rahmen"));
                    if let Some(v) = gabe_liste {
                        arg.insert("rahmen".into(), v);
                    } else if let Some(hex) = gabe("bytes") {
                        arg.insert("bytes".into(), json!(hex));
                    } else {
                        return Err("Feld 'bytes' ist leer — zum Lesen fehlt der Strom".into());
                    }
                }
                _ => {
                    arg.insert(
                        "rahmen".into(),
                        gabe_liste
                            .unwrap_or_else(|| json!({ "folge": 1, "tone": [0, 64, 128, 64] })),
                    );
                }
            }
            for (key, feld) in [
                ("fenster", "fenster"),
                ("geduld", "geduld"),
                ("ziehen", "ziehen"),
            ] {
                if let Some(v) = ganze(feld)? {
                    arg.insert(key.into(), v);
                }
            }
        }
        other => return Err(format!("unbekannte Deck-Tür: {other}")),
    }
    Ok(Value::Object(arg))
}

/// Kiste UE26: derselbe Ausführ-Weg für Klick und Test — die Tat geht
/// durch die Tür und meldet in die Konsole; was die Tür an Hex meldet,
/// wird zur Gabe des nächsten Lese-Knopfs.
fn draht_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match draht_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => {
                st.log(format!("{tuer} → {}", summarize(&v)));
                if let Some(hex) = v.get("hex").and_then(|h| h.as_str()) {
                    st.draht_felder.insert("bytes".into(), hex.to_string());
                }
            }
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// RTS-Schau-Panel (RTS-Vertikale, letzter Schlag): Start/Stopp/Neu
/// der Skript-Schau, Takt- und Auswahl-Zeile, Roster und der Ring der
/// letzten Meldungen — jede Tat geht durch eine `rts.`-Capability,
/// dieselbe Tür wie für die Agentin und die Maus (ADR-0001,
/// ADR-0007). Alle Zeilen kommen aus `rts.stand` — reine Anzeige.
pub fn draw_rts(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let daten = ctx.call("rts.stand", json!({})).unwrap_or(Value::Null);
    let schau = &daten["schau"];

    let acts: Vec<(&str, &str, Value)> = vec![
        ("rts.action.start", "rts.schau", json!({ "start": true })),
        ("rts.action.stop", "rts.schau", json!({ "stop": true })),
        ("rts.action.neu", "rts.aufbau", json!({})),
    ];
    let mut ax = body.x + pad;
    let ay = body.y + pad;
    for (key, cap, args) in &acts {
        let label = theme.label(key);
        let w = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        if ax + w > body.right() - pad {
            break;
        }
        if ui.button(key, Rect::new(ax, ay, w, row), label) {
            match ctx.call(cap, args.clone()) {
                Ok(v) => st.log(format!("{cap} → {}", summarize(&v))),
                Err(e) => st.log(format!("{cap} FEHLER: {e}")),
            }
        }
        ax += w + pad * 0.5;
    }

    // Statuszeilen: Takt, Auswahl und belegte Plaetze; dann die Schau-
    // Uhr mit ihrem Schritt; dann die Ansicht der Kamera. Drei kurze
    // Zeilen — eine lange wuerde am Rand des Panels abgeschnitten.
    let takt = daten["takt"].as_u64().unwrap_or(0);
    let waehl = daten["gewaehlt"].as_array().map(|a| a.len()).unwrap_or(0);
    let gruppen = daten["gruppen"].as_array().map(|a| a.len()).unwrap_or(0);
    let vortrag = match schau.as_object() {
        Some(s) => format!(
            "Schau {}/{} bei {:.1}s",
            s["schritt"].as_u64().unwrap_or(0) + 1,
            s["schritte"].as_u64().unwrap_or(0),
            s["uhr"].as_f64().unwrap_or(0.0),
        ),
        None => "Schau aus".to_string(),
    };
    let ansicht = daten["ansicht"]["ansicht"].as_str().unwrap_or("?");
    let zeilen = [
        format!("Takt {takt} · Auswahl {waehl} · Gruppen {gruppen}"),
        vortrag,
        format!("Ansicht {ansicht}"),
    ];
    let mut y = ay + row + pad * 0.5;
    for z in &zeilen {
        ui.draw
            .text(atlas, 0, z, body.x + pad, y, line_h, theme.colors.text_dim);
        y += line_h + 1.0;
    }

    // Kiste UE21: Dokument-Deck — die sieben türlosen rts.*-Türen der
    // Scheibe liegen als vier Zeilen zwischen dem Stand und dem Roster.
    // Jede Zeile: Felder für die Gaben, Knöpfe rechts, die die Tür durch
    // die Registry treiben; leere Pflichtgaben und krumme Zahlen melden
    // offen in die Konsole.
    {
        ui.draw.text(
            atlas,
            0,
            "Dokument-Deck",
            body.x + pad,
            y,
            line_h * 0.8,
            theme.colors.text_dim,
        );
        y += line_h + 1.0;
        let fx = body.x + pad;
        let f = (body.w - pad * 2.0 - 208.0) / 3.0;
        let bx = body.right() - pad;
        // Zeile 1: auswählen und anhalten (ids/punkt/rechteck/gruppe).
        if y + row <= body.bottom() - pad {
            rts_feld(ui, atlas, fx, y, "einheiten", "Ids 1,2", &mut st.rts_felder);
            rts_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "punkt",
                "Punkt x,z",
                &mut st.rts_felder,
            );
            rts_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "gruppe",
                "Gruppe 1..9",
                &mut st.rts_felder,
            );
            let w_halt = atlas.measure(0, theme.label("rts.halt"), 0.0)[0] + pad * 2.0;
            if ui.button(
                "rts.halt",
                Rect::new(bx - w_halt, y, w_halt, row),
                theme.label("rts.halt"),
            ) {
                rts_dok_ausfuehren(ctx, st, "rts.halt");
            }
            let k = theme.label("rts.waehle");
            let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
            if ui.button("rts.waehle", Rect::new(bx - w_halt - pad - w, y, w, row), k) {
                rts_dok_ausfuehren(ctx, st, "rts.waehle");
            }
            y += row + pad * 0.5;
        }
        // Zeile 2: Marschbefehl an die Auswahl (ziel, [folge, formation]).
        if y + row <= body.bottom() - pad {
            rts_feld(ui, atlas, fx, y, "ziel", "Ziel x,z", &mut st.rts_felder);
            rts_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "folge",
                "Folge x,z; …",
                &mut st.rts_felder,
            );
            rts_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "formation",
                "Formation",
                &mut st.rts_felder,
            );
            let k = theme.label("rts.befehl");
            let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
            if ui.button("rts.befehl", Rect::new(bx - w, y, w, row), k) {
                rts_dok_ausfuehren(ctx, st, "rts.befehl");
            }
            y += row + pad * 0.5;
        }
        // Zeile 3: Takt und Faden — dieselbe Zeit, zwei Türen.
        if y + row <= body.bottom() - pad {
            rts_feld(
                ui,
                atlas,
                fx,
                y,
                "takt",
                "Takt dt (0..2)",
                &mut st.rts_felder,
            );
            let k = theme.label("rts.faden");
            let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
            if ui.button("rts.faden", Rect::new(bx - w, y, w, row), k) {
                rts_dok_ausfuehren(ctx, st, "rts.faden");
            }
            let k2 = theme.label("rts.takt");
            let w2 = atlas.measure(0, k2, 0.0)[0] + pad * 2.0;
            if ui.button("rts.takt", Rect::new(bx - w - pad - w2, y, w2, row), k2) {
                rts_dok_ausfuehren(ctx, st, "rts.takt");
            }
            y += row + pad * 0.5;
        }
        // Zeile 4: Kamera — in eine Einheit tauchen, zurück zum Überblick.
        if y + row <= body.bottom() - pad {
            rts_feld(ui, atlas, fx, y, "einheit", "Einheit #", &mut st.rts_felder);
            let k = theme.label("rts.ueberblick");
            let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
            if ui.button("rts.ueberblick", Rect::new(bx - w, y, w, row), k) {
                rts_dok_ausfuehren(ctx, st, "rts.ueberblick");
            }
            let k2 = theme.label("rts.tauche");
            let w2 = atlas.measure(0, k2, 0.0)[0] + pad * 2.0;
            if ui.button("rts.tauche", Rect::new(bx - w - pad - w2, y, w2, row), k2) {
                rts_dok_ausfuehren(ctx, st, "rts.tauche");
            }
            y += row + pad * 0.5;
        }
        y += pad * 0.5;
    }

    // Kiste UE26: Leitungsschein — darunter die acht `draht.*`-Türen des
    // Netcode-Vertrags (Kiste G): reine Rechenlektüren, dieselbe Leitung,
    // deren Stand oben wohnt. Jeder Knopf treibt seine Tür durch die
    // Registry; was eine Tür an Hex meldet, legt sie ins bytes-Feld — der
    // nächste Lese-Knopf liest denselben Block zurück.
    {
        #[allow(clippy::too_many_arguments)]
        fn leitungsknopf(
            ui: &mut Ui,
            atlas: &FontAtlas,
            theme: &Theme,
            tuer: &str,
            rand: f32,
            y: f32,
            row: f32,
            pad: f32,
            ctx: &EditorContext,
            st: &mut PanelState,
        ) -> f32 {
            let k = theme.label(tuer);
            let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(rand - w, y, w, row), k) {
                draht_dok_ausfuehren(ctx, st, tuer);
            }
            w
        }
        ui.draw.text(
            atlas,
            0,
            "Dokument-Deck — Leitung",
            body.x + pad,
            y,
            line_h * 0.8,
            theme.colors.text_dim,
        );
        y += line_h + 1.0;
        let fx = body.x + pad;
        let f = (body.w - pad * 2.0 - 120.0) / 3.0;
        let bx = body.right() - pad;
        // Zeile 1: Kodex — Takt und Einheiten-Saat; Leseopern nehmen das
        // bytes-Feld der Zeile 2.
        if y + row <= body.bottom() - pad {
            draht_feld(
                ui,
                atlas,
                fx,
                y,
                "op_kodex",
                "op: knoten …",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "takt",
                "Takt",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "einheiten",
                "Einheiten json",
                &mut st.draht_felder,
            );
            leitungsknopf(ui, atlas, theme, "draht.kodex", bx, y, row, pad, ctx, st);
            y += row + pad * 0.5;
        }
        // Zeile 2: Varint — Wert hinschreiben, gemeldeten Strom lesen.
        if y + row <= body.bottom() - pad {
            draht_feld(
                ui,
                atlas,
                fx,
                y,
                "op_varint",
                "op: schreib …",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "wert",
                "Wert",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "bytes",
                "hex — Meldung",
                &mut st.draht_felder,
            );
            leitungsknopf(ui, atlas, theme, "draht.varint", bx, y, row, pad, ctx, st);
            y += row + pad * 0.5;
        }
        // Zeile 3: Rahmen — Art und Körper; „setze" fährt den Strom.
        if y + row <= body.bottom() - pad {
            draht_feld(
                ui,
                atlas,
                fx,
                y,
                "op_rahmen",
                "op: schreib …",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "art",
                "Art 0..=255",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "koerper",
                "Körper hex",
                &mut st.draht_felder,
            );
            leitungsknopf(ui, atlas, theme, "draht.rahmen", bx, y, row, pad, ctx, st);
            y += row + pad * 0.5;
        }
        // Zeile 4: Interest — Beobachter an Ort und Weite.
        if y + row <= body.bottom() - pad {
            draht_feld(ui, atlas, fx, y, "pos", "Pos x,y,z", &mut st.draht_felder);
            draht_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "weite",
                "Weite",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "team_sicht",
                "Team ja/nein",
                &mut st.draht_felder,
            );
            leitungsknopf(ui, atlas, theme, "draht.sicht", bx, y, row, pad, ctx, st);
            y += row + pad * 0.5;
        }
        // Zeile 5: Rückspulung — Lauf, Eingabe-Strom, Zwillingstakte.
        if y + row <= body.bottom() - pad {
            draht_feld(
                ui,
                atlas,
                fx,
                y,
                "op_rolle",
                "op: lauf …",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "takte",
                "Takte",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "eingaben",
                "Eingaben json",
                &mut st.draht_felder,
            );
            leitungsknopf(ui, atlas, theme, "draht.rolle", bx, y, row, pad, ctx, st);
            y += row + pad * 0.5;
        }
        // Zeile 6: Nachspiel — Kopf und Rate; „lies" nimmt das bytes-Feld.
        if y + row <= body.bottom() - pad {
            draht_feld(
                ui,
                atlas,
                fx,
                y,
                "op_nach",
                "op: backen …",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "spiel",
                "Spiel",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "rate",
                "Rate",
                &mut st.draht_felder,
            );
            leitungsknopf(
                ui,
                atlas,
                theme,
                "draht.nachspiel",
                bx,
                y,
                row,
                pad,
                ctx,
                st,
            );
            y += row + pad * 0.5;
        }
        // Zeile 7: Stimme und Wartezimmer — Rahmen bzw. Befehlsliste.
        if y + row <= body.bottom() - pad {
            draht_feld(
                ui,
                atlas,
                fx,
                y,
                "op_stimme",
                "op: rahmen …",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "stimme",
                "Rahmen/Pakete",
                &mut st.draht_felder,
            );
            draht_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "befehle",
                "Zimmer json",
                &mut st.draht_felder,
            );
            let w_s = leitungsknopf(ui, atlas, theme, "draht.stimme", bx, y, row, pad, ctx, st);
            leitungsknopf(
                ui,
                atlas,
                theme,
                "draht.wartezimmer",
                bx - w_s - pad * 0.5,
                y,
                row,
                pad,
                ctx,
                st,
            );
            y += row + pad * 0.5;
        }
        y += pad * 0.5;
    }

    // Roster-Zeilen: Name, Platz, Weg — reine Anzeige; ein Stern
    // markiert die Auswahl (gewaehlt wird durchs Viewport-Pick).
    let gewaehlt: Vec<u64> = daten["gewaehlt"]
        .as_array()
        .map(|a| a.iter().filter_map(|w| w.as_u64()).collect())
        .unwrap_or_default();
    y += pad * 0.5;
    for e in daten["einheiten"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
    {
        if y + line_h > body.bottom() - pad {
            break;
        }
        let id = e["id"].as_u64().unwrap_or(0);
        let name = e["name"].as_str().unwrap_or("?");
        let x = e["x"].as_f64().unwrap_or(0.0);
        let z = e["z"].as_f64().unwrap_or(0.0);
        let stern = if gewaehlt.contains(&id) { "*" } else { " " };
        let weg = if e["unterwegs"].as_bool().unwrap_or(false) {
            "unterwegs"
        } else {
            "steht"
        };
        let text = format!("{stern}#{id} {name} · ({x:.1}, {z:.1}) · {weg}");
        ui.draw
            .text(atlas, 0, &text, body.x + pad, y, line_h, theme.colors.text);
        y += line_h + 1.0;
    }

    // Ereignis-Ring: die letzten Meldungen, neueste zuerst — derselbe
    // Ring, den die Konsole und die Agentin durch `rts.stand` lesen.
    y += pad * 0.5;
    let meldungen = daten["ereignisse"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default();
    if meldungen.is_empty() {
        ui.draw.text(
            atlas,
            0,
            theme.label("rts.empty"),
            body.x + pad,
            y,
            line_h,
            theme.colors.text_dim,
        );
        return;
    }
    for m in meldungen.iter().rev().take(6) {
        if y + line_h > body.bottom() - pad {
            break;
        }
        if let Some(t) = m.as_str() {
            ui.draw
                .text(atlas, 0, t, body.x + pad, y, line_h, theme.colors.text_dim);
        }
        y += line_h + 1.0;
    }
}

/// Teilt Text greedy wortweise in Zeilen von höchstens `max_w` Pixel;
/// einzelne zu lange Wörter stehen für sich auf einer Zeile.
fn wickle(atlas: &FontAtlas, text: &str, max_w: f32) -> Vec<String> {
    let mut out = Vec::new();
    let mut aktuell = String::new();
    let mut breit = 0.0f32;
    let leer = atlas.measure(0, " ", 0.0)[0];
    for wort in text.split_whitespace() {
        let w = atlas.measure(0, wort, 0.0)[0];
        if !aktuell.is_empty() && breit + leer + w > max_w {
            out.push(std::mem::take(&mut aktuell));
            breit = 0.0;
        }
        if !aktuell.is_empty() {
            aktuell.push(' ');
            breit += leer;
        }
        aktuell.push_str(wort);
        breit += w;
    }
    if !aktuell.is_empty() {
        out.push(aktuell);
    }
    out
}

/// API-Browser-Panel: der Katalog hinter den `api.*`-Türen. Ein
/// Pfad-Feld mit `api.laden`, ein Filterfeld mit Live-Suche über
/// `api.suche` (leerer Filter zeigt alles), eine klickbare Treffer-
/// liste und darunter das Blatt des gewählten Treffers aus `api.blatt`.
/// Das Panel weiß nichts selbst — es hält nur Feldertexte und die
/// Auswahl (Kiste, id); alle Werte kommen durch dieselben Türen wie
/// bei der Agentin (ADR-0007).
pub fn draw_api(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let max_w = (body.w - pad * 2.0).max(40.0);

    // ── Zeile 1: Dump-Pfad und „Laden" ───────────────────────────────
    let laden = theme.label("api.action.laden");
    let laden_w = atlas.measure(0, laden, 0.0)[0] + pad * 2.0;
    let mut y = body.y + pad;
    let pfad_w = (body.w - pad * 3.0 - laden_w).max(60.0);
    ui.text_field(
        "api/pfad",
        Rect::new(body.x + pad, y, pfad_w, row),
        &mut st.api_pfad,
    );
    if ui.button(
        "api/laden",
        Rect::new(body.right() - pad - laden_w, y, laden_w, row),
        laden,
    ) {
        let pfad = st.api_pfad.trim().to_string();
        if pfad.is_empty() {
            st.log("api.laden: kein Pfad eingegeben");
        } else {
            match ctx.call("api.laden", json!({ "pfad": pfad })) {
                Ok(v) => {
                    st.log(format!("api.laden → {}", summarize(&v)));
                    st.api_gewaehlt = None;
                }
                Err(e) => st.log(format!("api.laden FEHLER: {e}")),
            }
        }
    }
    y += row + pad * 0.5;

    // ── Zeile 2: Filter und „Leeren" ─────────────────────────────────
    let leeren = theme.label("api.action.leeren");
    let leeren_w = atlas.measure(0, leeren, 0.0)[0] + pad * 2.0;
    let filt_w = (body.w - pad * 3.0 - leeren_w).max(60.0);
    ui.text_field(
        "api/filt",
        Rect::new(body.x + pad, y, filt_w, row),
        &mut st.api_filt,
    );
    if ui.button(
        "api/leeren",
        Rect::new(body.right() - pad - leeren_w, y, leeren_w, row),
        leeren,
    ) {
        match ctx.call("api.leeren", json!({})) {
            Ok(v) => st.log(format!("api.leeren → {}", summarize(&v))),
            Err(e) => st.log(format!("api.leeren FEHLER: {e}")),
        }
        st.api_gewaehlt = None;
    }
    y += row + pad * 0.5;

    // ── Trefferliste: api.suche, live am Filter ──────────────────────
    let suche = ctx
        .call("api.suche", json!({ "text": st.api_filt, "grenze": 80 }))
        .unwrap_or(Value::Null);
    let treffer = suche["treffer"].as_u64().unwrap_or(0);
    let status = format!(
        "{} {treffer} · {} {}",
        theme.label("api.stat.treffer"),
        theme.label("api.stat.gezeigt"),
        suche["gezeigt"].as_u64().unwrap_or(0),
    );
    ui.label(Rect::new(body.x, y, max_w + pad, line_h), &status);
    y += line_h + pad * 0.5;

    // Die Blattfläche unten behält sieben Zeilen (Kopf, Pfad, Quelle,
    // Eltern und zwei Docuseiten); der Rest der Höhe gehört der Liste.
    let liste_bis = (body.bottom() - pad - (line_h + 1.0) * 7.0).max(y);
    let liste = suche["liste"].as_array().cloned().unwrap_or_default();
    let mut geklickt: Option<(String, String)> = None;
    for (i, e) in liste.iter().enumerate() {
        if y + row > liste_bis {
            break;
        }
        let name = e["name"].as_str().unwrap_or("?");
        let art = e["art"].as_str().unwrap_or("?");
        let kiste = e["kiste"].as_str().unwrap_or("?");
        let id = e["id"].as_str().unwrap_or("").to_string();
        let gew = st
            .api_gewaehlt
            .as_ref()
            .is_some_and(|(k, i2)| k == kiste && i2 == &id);
        let r = Rect::new(body.x + pad, y, (body.w - pad * 2.0).max(0.0), row);
        if ui.selectable(
            &format!("api/zeile/{i}"),
            r,
            &format!("{name} · {art} · {kiste}"),
            gew,
        ) {
            geklickt = Some((kiste.to_string(), id));
        }
        y += row;
    }
    if let Some(p) = geklickt {
        st.api_gewaehlt = Some(p);
    }
    if liste.is_empty() {
        ui.label(
            Rect::new(body.x, y, max_w + pad, line_h),
            theme.label("api.leer"),
        );
    }

    // ── Blattfläche: api.blatt auf die Auswahl ───────────────────────
    let mut by = liste_bis + pad * 0.5;
    let mut malen = |ui: &mut Ui, text: &str| {
        if by + line_h > body.bottom() - pad || text.is_empty() {
            return;
        }
        ui.label(Rect::new(body.x, by, max_w + pad, row), text);
        by += line_h + 1.0;
    };
    match st.api_gewaehlt.clone() {
        Some((kiste, id)) => match ctx.call("api.blatt", json!({ "id": id, "kiste": kiste })) {
            Ok(b) => {
                let name = b["name"].as_str().unwrap_or("?");
                let art = b["art"].as_str().unwrap_or("?");
                malen(ui, &format!("{name} ({art})"));
                malen(ui, b["pfad"].as_str().unwrap_or("?"));
                let quelle = b["quelle"].as_str().unwrap_or("?");
                let linie = b["linie"].as_u64().unwrap_or(0);
                malen(ui, &format!("{quelle} · Zeile {linie}"));
                let eltern = b["eltern"].as_str().unwrap_or("");
                if !eltern.is_empty() {
                    for z in wickle(atlas, &format!("Eltern: {eltern}"), max_w) {
                        malen(ui, &z);
                    }
                }
                for z in wickle(atlas, b["docs"].as_str().unwrap_or(""), max_w) {
                    malen(ui, &z);
                }
                let kinder: Vec<String> = b["kinder"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|k| k["name"].as_str())
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if !kinder.is_empty() {
                    for z in wickle(atlas, &format!("Kinder: {}", kinder.join(", ")), max_w) {
                        malen(ui, &z);
                    }
                }
            }
            Err(_) => {
                // Der Eintrag ist fort (Katalog geleert) — ehrlich
                // abwählen statt einen Geist zeigen.
                st.api_gewaehlt = None;
                malen(ui, theme.label("api.fort"));
            }
        },
        None => {
            if treffer > 0 {
                malen(ui, theme.label("api.hint"));
            }
        }
    }
}

/// Kiste UE13: x-Positionen eines Knopf-Blocks, dessen rechte Kante an
/// `right` liegt — Breite je Knopf, Abstand `gap`, erste Position links.
/// Zeichen-code und Tests teilen sich diese Rechnung, damit die
/// Klick-Geometrie keine zweite Wahrheit braucht.
fn rechts_band(right: f32, gap: f32, breiten: &[f32]) -> Vec<f32> {
    let sum: f32 = breiten.iter().sum::<f32>() + gap * breiten.len().saturating_sub(1) as f32;
    let mut x = right - sum;
    breiten
        .iter()
        .map(|w| {
            let kante = x;
            x += w + gap;
            kante
        })
        .collect()
}

/// System-Panel (Kiste UE17): die System-Türen von Editor und Plugin
/// bekommen ein Gesicht — Kamera-Zeile, Historie-Zeile und Dock-Zeile,
/// darunter die Reihen der Wasm-Sandkiste und (mit Feature `dynamic`)
/// die des nativen Laders. Die Fläche ist nie vorgegeben sichtbar; sie
/// holt sich ihren Platz über `editor.panels.sicht`. Jede Tat geht durch
/// dieselbe Tür wie für die Agentin (ADR-0001, ADR-0007).
pub fn draw_sys(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    if st.sys_felder.get("panel").map(|s| s.trim().is_empty()) == Some(true) {
        st.sys_felder.insert("panel".into(), "outliner".into());
    }
    let mut y = body.y + pad;
    let meldung = format!(
        "Deck: {} Türen, davon {} nur mit Feature `dynamic`",
        SYS_DOK_TUEREN.len(),
        SYS_DYNAMIC_TUEREN.len()
    );
    ui.draw.text(
        atlas,
        0,
        &meldung,
        body.x + pad,
        y,
        line_h,
        theme.colors.text_dim,
    );
    y += line_h + pad * 0.5;
    // Kamera-Zeile: fünf Zahlen, Holen und Setzen.
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        for (i, label) in ["x", "y", "z", "yaw", "pitch"].iter().enumerate() {
            let used = terrain_feld(
                ui,
                atlas,
                fx,
                y,
                &format!("sys.kamera/{i}"),
                label,
                &mut st.sys_camera[i],
            );
            fx += used + pad * 0.5;
        }
        for (tuer, bes) in [("editor.camera.get", "Hol"), ("editor.camera.set", "Setz")] {
            let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(fx, y, bw, row), bes) {
                sys_dok_ausfuehren(ctx, st, tuer);
            }
            fx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Historie-Zeile: Verlauf ansehen, zurück, vor.
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        for (tuer, bes) in [
            ("editor.history", "Verlauf"),
            ("editor.undo", "Rueck"),
            ("editor.redo", "Vor"),
        ] {
            let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(fx, y, bw, row), bes) {
                sys_dok_ausfuehren(ctx, st, tuer);
            }
            fx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Dock-Zeile: Kompass lesen, dann Fläche zeigen, verbergen, umschalten.
    if y + row <= body.bottom() - pad {
        let bes0 = "Flaechen";
        let bw0 = atlas.measure(0, bes0, 0.0)[0] + pad * 2.0;
        if ui.button("editor.panels", Rect::new(body.x + pad, y, bw0, row), bes0) {
            sys_dok_ausfuehren(ctx, st, "editor.panels");
        }
        let knopfe = [
            ("sys/sicht.z", "Zeigen", Some(true)),
            ("sys/sicht.v", "Verbergen", Some(false)),
            ("sys/sicht.u", "Umschalten", None),
        ];
        let breiten: Vec<f32> = knopfe
            .iter()
            .map(|(_, b, _)| atlas.measure(0, b, 0.0)[0] + pad * 2.0)
            .collect();
        let feld_w = (body.w - pad * 4.0 - bw0 - breiten.iter().sum::<f32>() - pad * 3.0)
            .max(60.0)
            .min(body.w - pad * 2.0);
        let fx = body.x + pad + bw0 + pad * 0.5;
        let mut puffer = st.sys_felder.get("panel").cloned().unwrap_or_default();
        ui.text_field("sys.panel", Rect::new(fx, y, feld_w, row), &mut puffer);
        st.sys_felder.insert("panel".into(), puffer);
        let mut bx = fx + feld_w + pad * 0.5;
        for ((id, bes, wille), bw) in knopfe.iter().zip(&breiten) {
            if ui.button(id, Rect::new(bx, y, *bw, row), bes) {
                match wille {
                    Some(zeigen) => sys_sicht_klick(ctx, st, *zeigen),
                    None => sys_dok_ausfuehren(ctx, st, "editor.panels.sicht"),
                }
            }
            bx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Sandkisten-Zeile: steht die Kiste, welche Module leben?
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        for (tuer, bes) in [
            ("plugin.wasm.status", "Kiste"),
            ("plugin.wasm.list", "Module"),
        ] {
            let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(fx, y, bw, row), bes) {
                sys_dok_ausfuehren(ctx, st, tuer);
            }
            fx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    // Lade-Zeile: ein Pfad aus dem Workspace in die Sandkiste.
    if y + row <= body.bottom() - pad {
        let bes = "Wasm laden";
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        let feld_w = (body.w - pad * 2.5 - bw).max(60.0).min(body.w - pad * 2.0);
        let mut puffer = st.sys_felder.get("wasm_pfad").cloned().unwrap_or_default();
        ui.text_field(
            "sys.wasm.pfad",
            Rect::new(body.x + pad, y, feld_w, row),
            &mut puffer,
        );
        st.sys_felder.insert("wasm_pfad".into(), puffer);
        if ui.button(
            "plugin.wasm.load",
            Rect::new(body.x + pad + feld_w + pad * 0.5, y, bw, row),
            bes,
        ) {
            sys_dok_ausfuehren(ctx, st, "plugin.wasm.load");
        }
        y += row + pad * 0.5;
    }
    // Ruf-Zeile: Modul, Funktion, Gabe — daneben das Entladen.
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        for (key, label) in [
            ("wasm_modul", "modul"),
            ("wasm_funktion", "funktion"),
            ("wasm_argument", "gabe"),
        ] {
            let b_breite = atlas.measure(0, label, 0.0)[0];
            ui.draw.text(
                atlas,
                0,
                label,
                fx,
                y + ((row - line_h) * 0.5).max(0.0),
                line_h,
                theme.colors.text_dim,
            );
            let feld = Rect::new(fx + b_breite + pad * 0.5, y, 46.0, row);
            let mut puffer = st.sys_felder.get(key).cloned().unwrap_or_default();
            ui.text_field(&format!("sys.{key}"), feld, &mut puffer);
            st.sys_felder.insert(key.into(), puffer);
            fx = feld.right() + pad * 0.5;
        }
        for (tuer, bes) in [
            ("plugin.wasm.call", "Ruf"),
            ("plugin.wasm.unload", "Entladen"),
        ] {
            let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(fx, y, bw, row), bes) {
                sys_dok_ausfuehren(ctx, st, tuer);
            }
            fx += bw + pad * 0.5;
        }
        y += row + pad * 0.5;
    }
    let _ = y;
    // Native-Zeile (Feature `dynamic`): der Stufe-2-Lader meldet seine
    // Liste und holt eine .so aus dem Workspace — dieselbe Tür wie für
    // die Agentin, der Operators-Weg `--plugin` ist der zweite.
    #[cfg(feature = "dynamic")]
    if y + row <= body.bottom() - pad {
        let mut fx = body.x + pad;
        let bes = "plugin.list";
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        if ui.button("plugin.list", Rect::new(fx, y, bw, row), bes) {
            sys_dok_ausfuehren(ctx, st, "plugin.list");
        }
        fx += bw + pad * 0.5;
        let bes = "plugin.load";
        let bw = atlas.measure(0, bes, 0.0)[0] + pad * 2.0;
        let feld_w = (body.w - pad * 3.5 - bw * 2.0)
            .max(60.0)
            .min(body.w - pad * 2.0);
        let mut puffer = st
            .sys_felder
            .get("plugin_pfad")
            .cloned()
            .unwrap_or_default();
        ui.text_field(
            "sys.plugin.pfad",
            Rect::new(fx, y, feld_w, row),
            &mut puffer,
        );
        st.sys_felder.insert("plugin_pfad".into(), puffer);
        if ui.button(
            "plugin.load",
            Rect::new(fx + feld_w + pad * 0.5, y, bw, row),
            bes,
        ) {
            sys_dok_ausfuehren(ctx, st, "plugin.load");
        }
    }
}

// ── Kiste UE22: das Stimmen-Deck ─────────────────────────────────────────
//
// Die sieben türlosen `voice.*`-Türen der Stimmen-Schiene (kernel,
// config, say, lipsync, bake, dialogue, convert) liegen als vier Zeilen
// unter dem Mischpult des Audio-Panels. Das Deck malt keine neuen Türen:
// jede Tat geht durch eine vorhandene Registry-Tür, dieselbe Tür wie für
// die Agentin (ADR-0001).

/// Kiste UE22: die sieben Dokument-Türen der Stimmen-Schiene.
pub const VOICE_DOK_TUEREN: &[&str] = &[
    "voice.kernel",
    "voice.config",
    "voice.say",
    "voice.lipsync",
    "voice.bake",
    "voice.dialogue",
    "voice.convert",
];

/// Kiste UE22: ein gerahmtes Feld des Stimmen-Decks aus der Gaben-Sammlung.
fn voice_feld(
    ui: &mut Ui,
    atlas: &FontAtlas,
    x: f32,
    y: f32,
    gabe: &str,
    bes: &str,
    felder: &mut std::collections::HashMap<String, String>,
) {
    let mut puffer = felder.get(gabe).cloned().unwrap_or_default();
    terrain_feld(ui, atlas, x, y, &format!("voice.{gabe}"), bes, &mut puffer);
    felder.insert(gabe.into(), puffer);
}

/// Kiste UE22: Ja/Nein-Wort aus dem Feld („ja/nein, 1/0, true/false").
fn voice_janein(feld: &str, text: &str) -> Result<bool, String> {
    match text {
        "ja" | "1" | "true" => Ok(true),
        "nein" | "0" | "false" => Ok(false),
        _ => Err(format!("Feld '{feld}' ist kein Ja/Nein: {text}")),
    }
}

/// Kiste UE22: Zahl aus dem Feld (endliche Kommazahl).
fn voice_zahl(feld: &str, text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or(format!("Feld '{feld}' ist keine Zahl: {text}"))
}

/// Kiste UE22: ganze Zahl aus dem Feld.
fn voice_ganze(feld: &str, text: &str) -> Result<u64, String> {
    text.parse::<u64>()
        .ok()
        .ok_or(format!("Feld '{feld}' ist keine ganze Zahl: {text}"))
}

/// Kiste UE22: Lipsync-Kurve aus Punktpaaren „zeit,offnung; …" — leer
/// ist keine Kurve, krumme Zahlen scheitern offen mit der Feldmarke.
fn voice_kurve(text: &str) -> Result<Vec<Value>, String> {
    let mut kurve = Vec::new();
    for paar in text.split(';') {
        let paar = paar.trim();
        if paar.is_empty() {
            continue;
        }
        let brocken: Vec<&str> = paar.split(',').map(str::trim).collect();
        if brocken.len() != 2 {
            return Err(format!(
                "Feld 'kurve' braucht Paare 'zeit,offnung; …': {text}"
            ));
        }
        kurve.push(json!({
            "zeit": voice_zahl("kurve", brocken[0])?,
            "offnung": voice_zahl("kurve", brocken[1])?,
        }));
    }
    if kurve.is_empty() {
        return Err(format!(
            "Feld 'kurve' braucht Punkte 'zeit,offnung; …': {text}"
        ));
    }
    Ok(kurve)
}

/// Kiste UE22: das Deck baut für jede Stimmen-Tür die Gabe aus seinen
/// Feldern; fehlende Pflichtgaben scheitern offen, statt eine Tür durch
/// hohle Rede zu schleifen. Leere Felder zählen als nicht gegeben
/// (Ausnahme `voice.config`: dort tilgt die leere Basis den Endpunkt).
pub fn voice_dok_argumente(st: &PanelState, tuer: &str) -> Result<Value, String> {
    let text = |k: &str| {
        st.voice_felder
            .get(k)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    match tuer {
        "voice.kernel" => Ok(json!({})),
        "voice.config" => {
            let mut arg = serde_json::Map::new();
            if let Some(basis) = st.voice_felder.get("basis").map(|s| s.trim().to_string()) {
                arg.insert("basis".into(), json!(basis));
            }
            if let Some(modell) = text("modell") {
                arg.insert("modell".into(), json!(modell));
            }
            if let Some(stimme) = text("stimme") {
                arg.insert("stimme".into(), json!(stimme));
            }
            if arg.is_empty() {
                return Err(
                    "keine Stimmen-Gabe — ein Feld 'basis', 'modell' oder 'stimme' fehlt"
                        .to_string(),
                );
            }
            Ok(Value::Object(arg))
        }
        "voice.say" => {
            let mut arg = json!({ "text": text("text").ok_or("Sprechtext (Feld 'text') fehlt")? });
            if let Some(stimme) = text("stimme") {
                arg["stimme"] = json!(stimme);
            }
            if let Some(spielen) = text("spielen") {
                arg["spielen"] = json!(voice_janein("spielen", &spielen)?);
            }
            // Das Feld 'kurve' gehört den Lipsync-Zeilen (Paarliste);
            // die Hüllkurven-Meldung der Say-Tür bleibt der Agentin.
            for gabe in ["tempo", "lautstaerke", "pan"] {
                if let Some(wert) = text(gabe) {
                    arg[gabe] = json!(voice_zahl(gabe, &wert)?);
                }
            }
            Ok(arg)
        }
        "voice.lipsync" => {
            let mut arg = serde_json::Map::new();
            if let Some(kurve) = text("kurve") {
                arg.insert("kurve".into(), json!(voice_kurve(&kurve)?));
            }
            for gabe in ["datei", "text", "stimme", "pfad"] {
                if let Some(wert) = text(gabe) {
                    arg.insert(gabe.into(), json!(wert));
                }
            }
            if !arg.contains_key("kurve") && !arg.contains_key("datei") && !arg.contains_key("text")
            {
                return Err(
                    "keine Kurvenquelle — ein Feld 'kurve', 'datei' oder 'text' fehlt".to_string(),
                );
            }
            Ok(Value::Object(arg))
        }
        "voice.bake" => {
            let mut arg = serde_json::Map::new();
            if let Some(kurve) = text("kurve") {
                arg.insert("kurve".into(), json!(voice_kurve(&kurve)?));
            }
            for gabe in ["datei", "text", "stimme", "gelenk"] {
                if let Some(wert) = text(gabe) {
                    arg.insert(gabe.into(), json!(wert));
                }
            }
            if let Some(clip) = text("clip") {
                arg.insert("clip".into(), json!(voice_ganze("clip", &clip)?));
            }
            if let Some(winkel) = text("winkel") {
                arg.insert("winkel".into(), json!(voice_zahl("winkel", &winkel)?));
            }
            if !arg.contains_key("kurve") && !arg.contains_key("datei") && !arg.contains_key("text")
            {
                return Err(
                    "keine Kurvenquelle — ein Feld 'kurve', 'datei' oder 'text' fehlt".to_string(),
                );
            }
            Ok(Value::Object(arg))
        }
        "voice.dialogue" => {
            let mut arg = json!({
                "anweisung": text("anweisung")
                    .ok_or("Regie-Anweisung (Feld 'anweisung') fehlt")?
            });
            if let Some(budget) = text("max_zeichen") {
                arg["max_zeichen"] = json!(voice_ganze("max_zeichen", &budget)?);
            }
            if let Some(stimme) = text("stimme") {
                arg["stimme"] = json!(stimme);
            }
            if let Some(spielen) = text("spielen") {
                arg["spielen"] = json!(voice_janein("spielen", &spielen)?);
            }
            Ok(arg)
        }
        "voice.convert" => {
            let mut arg = json!({
                "datei": text("datei")
                    .ok_or("Wellen-Datei (Feld 'datei') fehlt — z. B. mikrofon/aufnahme.wav")?
            });
            if let Some(stimme) = text("stimme") {
                arg["stimme"] = json!(stimme);
            }
            if let Some(spielen) = text("spielen") {
                arg["spielen"] = json!(voice_janein("spielen", &spielen)?);
            }
            if let Some(pfad) = text("pfad") {
                arg["pfad"] = json!(pfad);
            }
            Ok(arg)
        }
        other => Err(format!("unbekannte Deck-Tür: {other}")),
    }
}

/// Kiste UE16/…/UE21/UE22: derselbe Ausführ-Weg für Klick
/// und Test — die Tat geht durch die Tür und meldet in die Konsole.
fn voice_dok_ausfuehren(ctx: &EditorContext, st: &mut PanelState, tuer: &str) {
    match voice_dok_argumente(st, tuer) {
        Ok(arg) => match ctx.call(tuer, arg) {
            Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
            Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
        },
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    }
}

/// Audio-Panel (Box Q): Demo, Misch- und Stop-Knopf, KI- und
/// Sample-Zeile, dazu die Werkbank-Zeile und klickbare Ereignis- und
/// Rezept-Zeilen (Kiste 4, zweiter Schlag). Kiste UE13 hängt das
/// Mischpult an: Takt-Zeile, Datei-Zeile (laden, speichern, WAV),
/// Bus-Zeile mit Vorrat, Geräte-Zeile und der Bus-Streifen mit
/// Verstärkungs-Schritten und Sidechain-Schalter; Kiste UE22 hängt das
/// Stimmen-Deck an. Jede Tat geht durch eine `audio.*`- oder
/// `voice.*`-Capability, dieselbe Tür wie für die Agentin
/// (ADR-0001, ADR-0007).
pub fn draw_audio(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let data = ctx.call("audio.get", json!({})).unwrap_or(Value::Null);

    let acts: [(&str, &str, Value); 3] = [
        ("audio.action.demo", "audio.demo", json!({})),
        ("audio.action.mix", "audio.mix", json!({})),
        ("audio.action.stop", "audio.stop", json!({})),
    ];
    let mut ax = body.x + pad;
    let ay = body.y + pad;
    for (key, cap, args) in &acts {
        let label = theme.label(key);
        let w = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        if ax + w > body.right() - pad {
            break;
        }
        if ui.button(key, Rect::new(ax, ay, w, row), label) {
            match ctx.call(cap, args.clone()) {
                Ok(v) => st.log(format!("{cap} → {}", summarize(&v))),
                Err(e) => st.log(format!("{cap} FEHLER: {e}")),
            }
        }
        ax += w + pad * 0.5;
    }

    // Statuszeile: Busse, Ereignisse, Stimmen, letzte Mix-Zahlen.
    let busse = data["busse"].as_array().map(|a| a.len()).unwrap_or(0);
    let ereignisse = data["ereignisse"].as_array().map(|a| a.len()).unwrap_or(0);
    let stimmen = data["stimmen"].as_u64().unwrap_or(0);
    let mix = &data["letzter_mix"];
    let mixtext = if mix.is_null() {
        "kein Mix".to_string()
    } else {
        format!(
            "Peak {} · RMS {}",
            trim_real(mix["peak"].as_f64().unwrap_or(0.0)),
            trim_real(mix["rms"].as_f64().unwrap_or(0.0))
        )
    };
    let stats = format!("Busse {busse} · Ereignisse {ereignisse} · Stimmen {stimmen} · {mixtext}");
    let stats_y = ay + row + pad * 0.5;
    ui.draw.text(
        atlas,
        0,
        &stats,
        body.x + pad,
        stats_y,
        line_h,
        theme.colors.text_dim,
    );

    // Box AI: die KI-Zeile — Prompt-Feld und zwei Knöpfe durch die
    // Türen audio.ai.generate / audio.ai.music (Parität mit der
    // Agentin: derselbe Weg, dieselben Schranken).
    let ki_y = stats_y + line_h + pad * 0.5;
    let ki_labeln = ["audio.ki.erzeugen", "audio.ki.musik"];
    let ki_tueren = ["audio.ai.generate", "audio.ai.music"];
    let ki_breiten: Vec<f32> = ki_labeln
        .iter()
        .map(|k| atlas.measure(0, theme.label(k), 0.0)[0] + pad * 2.0)
        .collect();
    let feld_w = (body.w - ki_breiten.iter().sum::<f32>() - pad * 3.0).max(60.0);
    {
        let prompt_feld = Rect::new(body.x + pad, ki_y, feld_w, row);
        let prompt = st.ki_prompt.clone();
        let mut puffer = prompt;
        ui.text_field("audio.ki.prompt", prompt_feld, &mut puffer);
        st.ki_prompt = puffer;
    }
    let mut kx = body.x + pad + feld_w + pad * 0.5;
    for ((k, tuer), bw) in ki_labeln.iter().zip(ki_tueren).zip(&ki_breiten) {
        let label = theme.label(k);
        if ui.button(k, Rect::new(kx, ki_y, *bw, row), label) {
            let prompt = st.ki_prompt.trim().to_string();
            if prompt.is_empty() {
                st.log(format!("{tuer} FEHLER: leerer Prompt"));
            } else {
                match ctx.call(tuer, json!({ "prompt": prompt })) {
                    Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
                    Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
                }
            }
        }
        kx += bw + pad * 0.5;
    }

    // Box 3: Sample-Zeile — Pfad-Feld und ein Knopf durch die Tür
    // audio.sample.lade (Parität: dieselbe Tür wie für die Agentin).
    let sample_y = ki_y + row + pad * 0.5;
    {
        let label = "Sample laden";
        let bw = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        let feld_w = (body.w - bw - pad * 3.0).max(60.0);
        let feld = Rect::new(body.x + pad, sample_y, feld_w, row);
        let mut puffer = st.audio_sample_pfad.clone();
        ui.text_field("audio.sample.pfad", feld, &mut puffer);
        st.audio_sample_pfad = puffer;
        if ui.button(
            "audio.action.sample",
            Rect::new(body.x + pad + feld_w + pad, sample_y, bw, row),
            label,
        ) {
            let pfad = st.audio_sample_pfad.trim().to_string();
            if pfad.is_empty() {
                st.log("audio.sample.lade FEHLER: leerer Pfad".to_string());
            } else {
                match ctx.call(
                    "audio.sample.lade",
                    json!({ "path": pfad, "spielen": true }),
                ) {
                    Ok(v) => st.log(format!("audio.sample.lade → {}", summarize(&v))),
                    Err(e) => st.log(format!("audio.sample.lade FEHLER: {e}")),
                }
            }
        }
    }

    // Kiste 4, zweiter Schlag: die Werkbank-Zeile — Namensfeld und Backen-Knopf
    // durch die Tür audio.sfx.set (das eigene Rezept entsteht im
    // Hausmaß; Zahlen feiner stellt Agentin oder Tür pro Feld um).
    // Kiste UE13: derselbe Name füttert links vorbei das Ereignis-Feld
    // durch die Tür audio.event.add.
    let werk_y = sample_y + row + pad * 0.5;
    {
        let back_l = theme.label("audio.werkbank.backen").to_string();
        let evt_l = theme.label("audio.werkbank.event").to_string();
        let breiten = [
            atlas.measure(0, &back_l, 0.0)[0] + pad * 2.0,
            atlas.measure(0, &evt_l, 0.0)[0] + pad * 2.0,
        ];
        let band = rechts_band(body.right() - pad, pad * 0.5, &breiten);
        let feld_w = (band[0] - pad * 0.5 - body.x - pad).max(60.0);
        let feld = Rect::new(body.x + pad, werk_y, feld_w, row);
        let mut puffer = st.audio_werk_name.clone();
        ui.text_field("audio.werkbank.name", feld, &mut puffer);
        st.audio_werk_name = puffer;
        if ui.button(
            "audio.action.werkbank",
            Rect::new(band[0], werk_y, breiten[0], row),
            &back_l,
        ) {
            let name = st.audio_werk_name.trim().to_string();
            if name.is_empty() {
                st.log("audio.sfx.set FEHLER: leerer Name".to_string());
            } else {
                match ctx.call("audio.sfx.set", json!({ "name": name })) {
                    Ok(v) => st.log(format!("audio.sfx.set → {}", summarize(&v))),
                    Err(e) => st.log(format!("audio.sfx.set FEHLER: {e}")),
                }
            }
        }
        if ui.button(
            "audio.action.ereignis",
            Rect::new(band[1], werk_y, breiten[1], row),
            &evt_l,
        ) {
            let name = st.audio_werk_name.trim().to_string();
            if name.is_empty() {
                st.log("audio.event.add FEHLER: leerer Name".to_string());
            } else {
                match ctx.call(
                    "audio.event.add",
                    json!({ "name": name, "art": "sinus", "dauer": 0.5, "gain": 1.0 }),
                ) {
                    Ok(v) => st.log(format!("audio.event.add → {}", summarize(&v))),
                    Err(e) => st.log(format!("audio.event.add FEHLER: {e}")),
                }
            }
        }
    }

    // Ereignis-Zeilen: ein Klick wirft das Ereignis live an
    // (audio.play — dieselbe Tür wie für die Agentin).
    let liste_y = werk_y + row + pad * 0.5;
    let mut zehen = 0usize;
    if ereignisse == 0 {
        ui.draw.text(
            atlas,
            0,
            theme.label("audio.empty"),
            body.x + pad,
            liste_y,
            line_h,
            theme.colors.text_dim,
        );
        zehen = 1;
    } else {
        for (i, ev) in data["ereignisse"]
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or_default()
            .iter()
            .take(6)
            .enumerate()
        {
            let y = liste_y + i as f32 * (row + 2.0);
            if y + row > body.bottom() - pad {
                break;
            }
            let name = ev["name"].as_str().unwrap_or("?");
            let dauer = ev["dauer"].as_f64().unwrap_or(0.0);
            let text = format!(
                "{} · {}{} · {}",
                name,
                trim_real(dauer),
                theme.label("audio.unit.s"),
                ev["art"].as_str().unwrap_or("?")
            );
            // Kiste UE13: rechts auf der Zeile schaltet „S" die Schleife
            // durch audio.event.set und „x" entfernt das Ereignis durch
            // audio.event.remove; die Zeile selbst bleibt klangfertig.
            let kn = row;
            let band = rechts_band(body.right() - pad, pad * 0.5, &[kn, kn]);
            let id = format!("audio.zeile/{name}");
            if ui.selectable(
                &id,
                Rect::new(body.x + pad, y, band[0] - pad * 0.5 - body.x - pad, row),
                &text,
                false,
            ) {
                match ctx.call("audio.play", json!({ "name": name })) {
                    Ok(v) => st.log(format!("audio.play → {}", summarize(&v))),
                    Err(e) => st.log(format!("audio.play FEHLER: {e}")),
                }
            }
            let schleife = ev["looping"].as_bool().unwrap_or(false);
            if ui.button(
                &format!("audio.ev.s/{name}"),
                Rect::new(band[0], y, kn, row),
                "S",
            ) {
                match ctx.call(
                    "audio.event.set",
                    json!({ "name": name, "looping": !schleife }),
                ) {
                    Ok(v) => st.log(format!("audio.event.set → {}", summarize(&v))),
                    Err(e) => st.log(format!("audio.event.set FEHLER: {e}")),
                }
            }
            if ui.button(
                &format!("audio.ev.x/{name}"),
                Rect::new(band[1], y, kn, row),
                "x",
            ) {
                match ctx.call("audio.event.remove", json!({ "name": name })) {
                    Ok(v) => st.log(format!("audio.event.remove → {}", summarize(&v))),
                    Err(e) => st.log(format!("audio.event.remove FEHLER: {e}")),
                }
            }
            zehen = i + 1;
        }
    }

    // Rezept-Zeilen (zweiter Schlag): ein Klick backt das eigene Rezept live
    // an (audio.sfx.play — wieder dieselbe Tür wie für die Agentin).
    let sfx_y = liste_y + zehen as f32 * (row + 2.0);
    let mut sfx_gez = 0usize;
    for (i, rz) in data["rezepte"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .take(4)
        .enumerate()
    {
        let y = sfx_y + i as f32 * (row + 2.0);
        if y + row > body.bottom() - pad {
            break;
        }
        let name = rz["name"].as_str().unwrap_or("?");
        let text = format!(
            "{} · {}{} · {}",
            name,
            trim_real(rz["dauer"].as_f64().unwrap_or(0.0)),
            theme.label("audio.unit.s"),
            rz["welle"].as_str().unwrap_or("?")
        );
        let id = format!("audio.werk.{name}");
        if ui.selectable(
            &id,
            Rect::new(body.x + pad, y, body.w - pad * 2.0, row),
            &text,
            false,
        ) {
            match ctx.call("audio.sfx.play", json!({ "name": name })) {
                Ok(v) => st.log(format!("audio.sfx.play → {}", summarize(&v))),
                Err(e) => st.log(format!("audio.sfx.play FEHLER: {e}")),
            }
        }
        sfx_gez = i + 1;
    }

    // ── Kiste UE13: das Mischpult unter der Werkbank ──────────────────────
    // Takt, Datei, Busse, Gerät — jede Tat geht durch eine vorhandene
    // `audio.*`-Tür, dieselbe Tür wie für die Agentin (ADR-0001). Was im
    // Panel keinen Platz mehr findet, wird nicht gemalt: was fehlt, kann
    // man auch nicht drücken.
    let gap = pad * 0.5;
    let ruf = |tuer: &str, gabe: Value, st: &mut PanelState| match ctx.call(tuer, gabe) {
        Ok(v) => st.log(format!("{tuer} → {}", summarize(&v))),
        Err(e) => st.log(format!("{tuer} FEHLER: {e}")),
    };
    let mut y = sfx_y + sfx_gez as f32 * (row + 2.0) + gap;

    // Takt-Zeile: fünf Schläge hin oder her durch audio.tempo.set.
    if y + row <= body.bottom() - pad {
        let tempo = &data["tempo"];
        let bpm = tempo["bpm"].as_f64().unwrap_or(120.0);
        let text = format!(
            "Takt {} · {} Schläge · {} Stufen",
            trim_real(bpm),
            tempo["schlaege"].as_u64().unwrap_or(4),
            tempo["stufen"].as_u64().unwrap_or(4),
        );
        let kn = row;
        let band = rechts_band(body.right() - pad, gap, &[kn, kn]);
        ui.draw.text(
            atlas,
            0,
            &text,
            body.x + pad,
            y + (row - line_h) * 0.5,
            line_h,
            theme.colors.text_dim,
        );
        if ui.button("audio.tempo.langsamer", Rect::new(band[0], y, kn, row), "-") {
            ruf(
                "audio.tempo.set",
                json!({ "bpm": (bpm - 5.0).clamp(20.0, 300.0) }),
                st,
            );
        }
        if ui.button("audio.tempo.schneller", Rect::new(band[1], y, kn, row), "+") {
            ruf(
                "audio.tempo.set",
                json!({ "bpm": (bpm + 5.0).clamp(20.0, 300.0) }),
                st,
            );
        }
        y += row + gap;
    }

    // Datei-Zeile: Pfad-Feld und die Türen audio.load, audio.save, audio.wav.
    if y + row <= body.bottom() - pad {
        let lagen = [
            theme.label("audio.action.laden").to_string(),
            theme.label("audio.action.speichern").to_string(),
            theme.label("audio.action.wav").to_string(),
        ];
        let tueren = ["audio.load", "audio.save", "audio.wav"];
        let breiten: Vec<f32> = lagen
            .iter()
            .map(|l| atlas.measure(0, l, 0.0)[0] + pad * 2.0)
            .collect();
        let band = rechts_band(body.right() - pad, gap, &breiten);
        let feld_w = (band[0] - gap - body.x - pad).max(60.0);
        let mut puffer = st.audio_datei_pfad.clone();
        ui.text_field(
            "audio.datei.pfad",
            Rect::new(body.x + pad, y, feld_w, row),
            &mut puffer,
        );
        st.audio_datei_pfad = puffer;
        for ((label, tuer), (kante, breite)) in
            lagen.iter().zip(tueren).zip(band.iter().zip(&breiten))
        {
            if ui.button(tuer, Rect::new(*kante, y, *breite, row), label) {
                let pfad = st.audio_datei_pfad.trim().to_string();
                if pfad.is_empty() {
                    st.log(format!("{tuer} FEHLER: leerer Pfad"));
                } else {
                    ruf(tuer, json!({ "path": pfad }), st);
                }
            }
        }
        y += row + gap;
    }

    // Bus-Zeile: Namensfeld, die Tür audio.bus.add und der Blick in den
    // Vorrat des Baukastens durch audio.sfx.list.
    if y + row <= body.bottom() - pad {
        let bus_l = theme.label("audio.action.bus.add").to_string();
        let vor_l = theme.label("audio.action.vorrat").to_string();
        let breiten = [
            atlas.measure(0, &bus_l, 0.0)[0] + pad * 2.0,
            atlas.measure(0, &vor_l, 0.0)[0] + pad * 2.0,
        ];
        let band = rechts_band(body.right() - pad, gap, &breiten);
        let feld_w = (band[0] - gap - body.x - pad).max(60.0);
        let mut puffer = st.audio_bus_name.clone();
        ui.text_field(
            "audio.bus.name",
            Rect::new(body.x + pad, y, feld_w, row),
            &mut puffer,
        );
        st.audio_bus_name = puffer;
        if ui.button(
            "audio.bus.anlegen",
            Rect::new(band[0], y, breiten[0], row),
            &bus_l,
        ) {
            let name = st.audio_bus_name.trim().to_string();
            if name.is_empty() {
                st.log("audio.bus.add FEHLER: leerer Name".to_string());
            } else {
                ruf("audio.bus.add", json!({ "name": name, "gain": 1.0 }), st);
            }
        }
        if ui.button(
            "audio.vorrat.knopf",
            Rect::new(band[1], y, breiten[1], row),
            &vor_l,
        ) {
            ruf("audio.sfx.list", json!({}), st);
        }
        y += row + gap;
    }

    // Geräte-Zeile: der Lautsprecher geht an durch audio.geraet.an und aus
    // durch audio.geraet.aus — ohne Ton-Kasten ehrliche Absage im Protokoll.
    if y + row <= body.bottom() - pad {
        let an_l = theme.label("audio.action.geraet.an").to_string();
        let aus_l = theme.label("audio.action.geraet.aus").to_string();
        let breiten = [
            atlas.measure(0, &an_l, 0.0)[0] + pad * 2.0,
            atlas.measure(0, &aus_l, 0.0)[0] + pad * 2.0,
        ];
        let band = rechts_band(body.right() - pad, gap, &breiten);
        if ui.button(
            "audio.action.geraet.an",
            Rect::new(band[0], y, breiten[0], row),
            &an_l,
        ) {
            ruf("audio.geraet.an", json!({}), st);
        }
        if ui.button(
            "audio.action.geraet.aus",
            Rect::new(band[1], y, breiten[1], row),
            &aus_l,
        ) {
            ruf("audio.geraet.aus", json!({}), st);
        }
        y += row + gap;
    }

    // Bus-Streifen: eine Zeile je Bus — Viertel-Schritte der Verstärkung
    // durch audio.bus.gain.set und der Sidechain-Schalter „D" durch
    // audio.bus.duck.set (Schlüssel = master, leer schaltet aus).
    for b in data["busse"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .take(5)
    {
        if y + row > body.bottom() - pad {
            break;
        }
        let name = b["name"].as_str().unwrap_or("?");
        let gain = b["gain"].as_f64().unwrap_or(1.0);
        let duckt = !b["ducking"].is_null();
        let text = if duckt {
            format!("{name} · {} · Duck", trim_real(gain))
        } else {
            format!("{name} · {}", trim_real(gain))
        };
        let kn = row;
        let band = rechts_band(body.right() - pad, gap, &[kn, kn, kn]);
        ui.draw.text(
            atlas,
            0,
            &text,
            body.x + pad,
            y + (row - line_h) * 0.5,
            line_h,
            theme.colors.text_dim,
        );
        if ui.button(
            &format!("audio.bus.min/{name}"),
            Rect::new(band[0], y, kn, row),
            "-",
        ) {
            ruf(
                "audio.bus.gain.set",
                json!({ "name": name, "gain": (gain - 0.25).clamp(0.0, 4.0) }),
                st,
            );
        }
        if ui.button(
            &format!("audio.bus.plus/{name}"),
            Rect::new(band[1], y, kn, row),
            "+",
        ) {
            ruf(
                "audio.bus.gain.set",
                json!({ "name": name, "gain": (gain + 0.25).clamp(0.0, 4.0) }),
                st,
            );
        }
        if name != "master"
            && ui.button(
                &format!("audio.bus.duck/{name}"),
                Rect::new(band[2], y, kn, row),
                "D",
            )
        {
            let gabe = if duckt {
                json!({ "name": name, "key": "" })
            } else {
                json!({
                    "name": name, "key": "master", "threshold": 0.5,
                    "ratio": 4.0, "attack_ms": 20.0, "release_ms": 250.0,
                })
            };
            ruf("audio.bus.duck.set", gabe, st);
        }
        y += row + 2.0;
    }

    // ── Kiste UE22: das Stimmen-Deck ──────────────────────────────────────
    // Die sieben türlosen voice.*-Türen der Stimmen-Schiene liegen hier
    // unter dem Bus-Streifen in vier Zeilen: Kern und Stellung, Sprech-
    // text, Lipsync-Kurve mit Backen, Satz und Wandlung. Leere Pflicht-
    // gaben und krumme Zahlen melden offen in die Konsole.
    let luecke = body.bottom() - pad;
    if y + row <= luecke {
        ui.draw.text(
            atlas,
            0,
            "Dokument-Deck",
            body.x + pad,
            y,
            line_h * 0.8,
            theme.colors.text_dim,
        );
        y += line_h + 1.0;
    }
    let fx = body.x + pad;
    let f = (body.w - pad * 2.0 - 208.0) / 3.0;
    let bx = body.right() - pad;
    // Zeile 1: Kern berichten und Stellung setzen (basis/modell/stimme).
    if y + row <= luecke {
        voice_feld(
            ui,
            atlas,
            fx,
            y,
            "basis",
            "Basis http://",
            &mut st.voice_felder,
        );
        voice_feld(
            ui,
            atlas,
            fx + f + pad,
            y,
            "modell",
            "Modell",
            &mut st.voice_felder,
        );
        voice_feld(
            ui,
            atlas,
            fx + (f + pad) * 2.0,
            y,
            "stimme",
            "Stimme",
            &mut st.voice_felder,
        );
        let w_ks = atlas.measure(0, theme.label("voice.kernel"), 0.0)[0] + pad * 2.0;
        if ui.button(
            "voice.kernel",
            Rect::new(bx - w_ks, y, w_ks, row),
            theme.label("voice.kernel"),
        ) {
            voice_dok_ausfuehren(ctx, st, "voice.kernel");
        }
        let k = theme.label("voice.config");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button("voice.config", Rect::new(bx - w_ks - pad - w, y, w, row), k) {
            voice_dok_ausfuehren(ctx, st, "voice.config");
        }
        y += row + pad * 0.5;
    }
    // Zeile 2: Sprechtext durch den Live-Mischer (text, [stimme,
    // spielen, tempo, lautstaerke, pan]).
    if y + row <= luecke {
        voice_feld(ui, atlas, fx, y, "text", "Sprechtext", &mut st.voice_felder);
        voice_feld(
            ui,
            atlas,
            fx + f + pad,
            y,
            "spielen",
            "Spielen ja/nein",
            &mut st.voice_felder,
        );
        voice_feld(
            ui,
            atlas,
            fx + (f + pad) * 2.0,
            y,
            "tempo",
            "Tempo",
            &mut st.voice_felder,
        );
        let k = theme.label("voice.say");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button("voice.say", Rect::new(bx - w, y, w, row), k) {
            voice_dok_ausfuehren(ctx, st, "voice.say");
        }
        y += row + pad * 0.5;
    }
    // Zeile 3: Lipsync-Kurve — als Datei sichern oder in den aktiven
    // Clip backen (kurve/datei/text; clip, gelenk, pfad).
    if y + row <= luecke {
        voice_feld(
            ui,
            atlas,
            fx,
            y,
            "kurve",
            "Kurve zeit,oeffnung; …",
            &mut st.voice_felder,
        );
        voice_feld(
            ui,
            atlas,
            fx + f + pad,
            y,
            "clip",
            "Clip",
            &mut st.voice_felder,
        );
        voice_feld(
            ui,
            atlas,
            fx + (f + pad) * 2.0,
            y,
            "gelenk",
            "Gelenk",
            &mut st.voice_felder,
        );
        let w_bake = atlas.measure(0, theme.label("voice.bake"), 0.0)[0] + pad * 2.0;
        if ui.button(
            "voice.bake",
            Rect::new(bx - w_bake, y, w_bake, row),
            theme.label("voice.bake"),
        ) {
            voice_dok_ausfuehren(ctx, st, "voice.bake");
        }
        let k = theme.label("voice.lipsync");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button(
            "voice.lipsync",
            Rect::new(bx - w_bake - pad - w, y, w, row),
            k,
        ) {
            voice_dok_ausfuehren(ctx, st, "voice.lipsync");
        }
        y += row + pad * 0.5;
    }
    // Zeile 4: NPC-Satz aus dem Sprachmodell und Wandlung gesprochener
    // Wellen (anweisung; datei, pfad).
    if y + row <= luecke {
        voice_feld(
            ui,
            atlas,
            fx,
            y,
            "anweisung",
            "Anweisung",
            &mut st.voice_felder,
        );
        voice_feld(
            ui,
            atlas,
            fx + f + pad,
            y,
            "datei",
            "Wellen .wav",
            &mut st.voice_felder,
        );
        voice_feld(
            ui,
            atlas,
            fx + (f + pad) * 2.0,
            y,
            "pfad",
            "Sichern als",
            &mut st.voice_felder,
        );
        let w_dial = atlas.measure(0, theme.label("voice.dialogue"), 0.0)[0] + pad * 2.0;
        if ui.button(
            "voice.dialogue",
            Rect::new(bx - w_dial, y, w_dial, row),
            theme.label("voice.dialogue"),
        ) {
            voice_dok_ausfuehren(ctx, st, "voice.dialogue");
        }
        let k = theme.label("voice.convert");
        let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
        if ui.button(
            "voice.convert",
            Rect::new(bx - w_dial - pad - w, y, w, row),
            k,
        ) {
            voice_dok_ausfuehren(ctx, st, "voice.convert");
        }
    }
}

/// Viewport-Rahmen: die Szene malt durch dieses Panel durch — hier gibt
/// es nur eine feine Kontur und ein kleines Label.
pub fn draw_viewport_frame(ui: &mut Ui, pl: &PanelPlacement, theme: &Theme, atlas: &FontAtlas) {
    let r = pl.rect;
    ui.draw.stroke(r, 1.0, theme.colors.border);
    let label = theme.label("panel.viewport").to_string();
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let pad = theme.metrics.pad;
    let w = atlas.measure(0, &label, 0.0)[0] + pad;
    ui.draw.rect(
        Rect::new(r.x + pad, r.y + pad, w, line_h + pad * 0.5),
        [0.0, 0.0, 0.0, 0.45],
    );
    ui.draw.text(
        atlas,
        0,
        &label,
        r.x + pad * 1.5,
        r.y + pad * 0.75,
        line_h,
        theme.colors.text_dim,
    );
}

/// VFX-Panel (M8 Box C): malt den Effekt-Graphen aus `vfx.get` —
/// Knoten als beschriftete Kästen in Kettenreihenfolge, Kanten als
/// Ellbogen-Züge, Klick selektiert. Knöpfe und Statuszeile sprechen
/// ausschließlich `vfx.*`-Capabilities an (doppelte Adressierbarkeit).
pub fn draw_vfx(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    input: &UiInput,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let data = ctx.call("vfx.get", json!({})).unwrap_or(Value::Null);

    // ── Aktionen (Label aus Theme, Weg über die Registry) ─────────────
    let acts: [(&str, &str, Value); 10] = [
        ("vfx.add.emit", "vfx.node.add", json!({ "typ": "emit" })),
        (
            "vfx.add.gravity",
            "vfx.node.add",
            json!({ "typ": "gravity" }),
        ),
        ("vfx.add.drag", "vfx.node.add", json!({ "typ": "drag" })),
        ("vfx.add.swirl", "vfx.node.add", json!({ "typ": "swirl" })),
        (
            "vfx.add.ramp",
            "vfx.node.add",
            json!({ "typ": "size_ramp", "keys": [[0.0, 1.0], [1.0, 0.1]] }),
        ),
        ("vfx.remove", "vfx.node.remove", json!({})),
        ("vfx.action.validate", "vfx.validate", json!({})),
        ("vfx.action.play", "vfx.play", json!({})),
        ("vfx.action.stop", "vfx.stop", json!({})),
        (
            "vfx.action.save",
            "vfx.save",
            json!({ "path": "effekt.fxgraph.json" }),
        ),
    ];
    let mut ax = body.x + pad;
    let ay = body.y + pad;
    for (key, cap, args) in &acts {
        let label = theme.label(key);
        let mut a = args.clone();
        if *cap == "vfx.node.remove" {
            // Ohne Auswahl kein Ziel: Der Knopf bleibt wirksam, die
            // Capability meldet den Fehler in die Konsole.
            if let Some(sel) = data.get("selected") {
                a = json!({ "id": sel });
            }
        }
        let w = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        if ax + w > body.right() - pad {
            break;
        }
        if ui.button(key, Rect::new(ax, ay, w, row), label) {
            match ctx.call(cap, a) {
                Ok(v) => st.log(format!("{cap} → {}", summarize(&v))),
                Err(e) => st.log(format!("{cap} FEHLER: {e}")),
            }
        }
        ax += w + pad * 0.5;
    }

    // ── Statuszeile: Zahlen, Bindung aus dem Theme ────────────────────
    let n_knoten = data.get("knoten").and_then(|v| v.as_u64()).unwrap_or(0);
    let n_kanten = data.get("kanten").and_then(|v| v.as_u64()).unwrap_or(0);
    let n_teilchen = data.get("teilchen").and_then(|v| v.as_u64()).unwrap_or(0);
    let stats = format!(
        "{} {n_knoten} · {} {n_kanten} · {} {n_teilchen}",
        theme.label("vfx.stat.nodes"),
        theme.label("vfx.stat.links"),
        theme.label("vfx.stat.alive"),
    );
    let stats_y = ay + row + pad * 0.5;
    ui.draw.text(
        atlas,
        0,
        &stats,
        body.x + pad,
        stats_y,
        line_h,
        theme.colors.text_dim,
    );

    // ── Graph-Fläche ──────────────────────────────────────────────────
    let area = Rect::new(
        body.x,
        stats_y + line_h + pad,
        body.w,
        (body.bottom() - stats_y - line_h - pad * 2.0).max(0.0),
    );
    let zeige: Vec<&Value> = data
        .get("zeige")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    if zeige.is_empty() {
        ui.draw.text(
            atlas,
            0,
            theme.label("vfx.hint"),
            area.x + pad,
            area.y + pad,
            line_h,
            theme.colors.text_dim,
        );
        return;
    }

    // Platz 1: Knotenrechtecke in umbrochenen Reihenfolge ausmessen.
    let node_h = pad * 2.0 + line_h * 2.0 + 2.0;
    let gap = 26.0;
    let mut rects: Vec<(u32, Rect)> = Vec::with_capacity(zeige.len());
    let mut x = area.x + pad;
    let mut y = area.y + pad;
    let right = area.right() - pad - 6.0;
    for k in &zeige {
        let titel = theme.label(k.get("titel").and_then(|v| v.as_str()).unwrap_or(""));
        let text = k.get("text").and_then(|v| v.as_str()).unwrap_or("");
        let w = (atlas.measure(1, titel, 0.0)[0].max(atlas.measure(0, text, 0.0)[0]) + pad * 2.0)
            .max(96.0)
            .ceil();
        if x + w > right && x > area.x + pad {
            x = area.x + pad;
            y += node_h + gap;
        }
        let id = k.get("id").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        rects.push((id, Rect::new(x, y, w, node_h)));
        x += w + gap;
    }
    let content_h = (y - area.y) + node_h + pad * 2.0;
    let off = ui.scroll("vfx/graph", area, content_h);

    ui.draw.push_clip(area);
    // Kanten zuerst, damit die Kästen darüber liegen.
    let links: Vec<(u32, u32)> = data
        .get("kanten_ids")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|l| {
                    let p = l.as_array()?;
                    Some((p.first()?.as_u64()? as u32, p.get(1)?.as_u64()? as u32))
                })
                .collect()
        })
        .unwrap_or_default();
    let selected = data
        .get("selected")
        .and_then(|v| v.as_u64())
        .map(|v| v as u32);
    for (from, to) in &links {
        let (Some((_, a)), Some((_, b))) = (
            rects.iter().find(|(i, _)| i == from),
            rects.iter().find(|(i, _)| i == to),
        ) else {
            continue;
        };
        let x0 = a.right();
        let y0 = a.y + a.h * 0.5 - off;
        let x1 = b.x;
        let y1 = b.y + b.h * 0.5 - off;
        let mid = (x0 + x1) * 0.5;
        let farbe = if Some(*from) == selected || Some(*to) == selected {
            theme.colors.accent
        } else {
            theme.colors.border
        };
        ui.draw.line(x0, y0, mid, y0, 1.0, farbe);
        ui.draw.line(mid, y0, mid, y1, 1.0, farbe);
        ui.draw.line(mid, y1, x1, y1, 1.0, farbe);
    }
    for (id, r) in &rects {
        let rr = Rect::new(r.x, r.y - off, r.w, r.h);
        let titel_key = zeige
            .iter()
            .find(|k| k.get("id").and_then(|v| v.as_u64()) == Some(*id as u64))
            .and_then(|k| k.get("titel"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let text = zeige
            .iter()
            .find(|k| k.get("id").and_then(|v| v.as_u64()) == Some(*id as u64))
            .and_then(|k| k.get("text"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        ui.draw.rect(rr, theme.colors.header);
        ui.draw.stroke(
            rr,
            if Some(*id) == selected { 1.5 } else { 1.0 },
            if Some(*id) == selected {
                theme.colors.accent
            } else {
                theme.colors.border
            },
        );
        ui.draw.text(
            atlas,
            1,
            theme.label(titel_key),
            rr.x + pad,
            rr.y + pad * 0.5,
            line_h,
            theme.colors.text,
        );
        ui.draw.text(
            atlas,
            0,
            text,
            rr.x + pad,
            rr.y + pad * 0.5 + line_h + 2.0,
            line_h,
            theme.colors.text_dim,
        );
        // Klick ins Rechteck: auswählen / ab wählen (Toggle).
        if input.pressed {
            if let Some(p) = input.pointer {
                if rr.contains(p[0], p[1]) {
                    let args = if selected == Some(*id) {
                        json!({})
                    } else {
                        json!({ "id": *id })
                    };
                    let _ = ctx.call("vfx.select", args);
                }
            }
        }
    }
    ui.draw.pop_clip();
}

/// Gitterweite des Zeit-Lineals: die erste "schöne" Stufe aus dem
/// Vorrat, die acht Striche in die Clip-Dauer legt.
fn zeit_raster(dauer: f32) -> f32 {
    let ziel = dauer / 8.0;
    [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .find(|s| *s >= ziel)
        .unwrap_or(10.0)
}

/// Timeline- & Kurven-Panel (M8 Animation Box C): Lineal zum Scrubben,
/// eine Spur je Kanal, Kurven-Lane für den gewählten Kanal. Der Panel
/// rechnet nichts — Pose, Kurve und Tasten kommen aus `anim.*`, und
/// jeder Klick endet als Capability-Aufruf (ADR-0001).
pub fn draw_timeline(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    input: &UiInput,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    // Spur-Geometrie steht fest, bevor Daten fließen — der Tast-Zug
    // braucht sie, um die Zeiger-x in Zeit zu biegen.
    let label_w = 120.0;
    let lane_x = body.x + pad + label_w;
    let lane_w = (body.right() - pad - lane_x).max(10.0);
    let mut data = ctx.call("anim.get", json!({})).unwrap_or(Value::Null);
    let mut dauer = data["dauer"].as_f64().unwrap_or(0.0) as f32;
    let mut zeit = data["time"].as_f64().unwrap_or(0.0) as f32;
    let ausgewählt = data["selected"].as_u64().map(|v| v as usize);

    // Dopesheet-Zug: eine gegriffene Taste folgt dem Zeiger — Zug um Zug
    // durch die Tür `anim.key.move`, ihr Wert wandert mit, der Spielkopf
    // folgt. Stoßt sie an eine Nachbar-Taste, bleibt sie ehrlich stehen.
    if let Some((kanal, aktuell)) = st.tl_zug {
        if input.released {
            st.tl_zug = None;
        } else if let Some(p) = input.pointer {
            let ziel = ((p[0] - lane_x) / lane_w * dauer).clamp(0.0, dauer);
            if (ziel - aktuell).abs() > 1e-4 {
                let bewegt = ctx.call(
                    "anim.key.move",
                    json!({ "channel": kanal, "von": aktuell, "nach": ziel }),
                );
                if let Some(t) = bewegt.as_ref().ok().and_then(|v| v["t"].as_f64()) {
                    let _ = ctx.call("anim.seek", json!({ "t": t }));
                    st.tl_zug = Some((kanal, t as f32));
                    data = ctx.call("anim.get", json!({})).unwrap_or(Value::Null);
                    dauer = data["dauer"].as_f64().unwrap_or(0.0) as f32;
                    zeit = data["time"].as_f64().unwrap_or(0.0) as f32;
                }
            }
        }
    }

    // ── Aktionen (Weg über die Registry, Label aus dem Theme) ─────────
    let mut acts: Vec<(&str, &str, Value)> = vec![
        ("anim.action.demo", "anim.demo", json!({})),
        (
            "anim.action.clip",
            "anim.clip.add",
            json!({ "name": "clip" }),
        ),
        ("anim.action.play", "anim.play", json!({})),
        ("anim.action.pause", "anim.pause", json!({})),
        ("anim.action.home", "anim.seek", json!({ "t": 0.0 })),
    ];
    if ausgewählt.is_some() {
        acts.push(("anim.action.keyadd", "anim.key.capture", json!({})));
        acts.push((
            "anim.action.keydel",
            "anim.key.remove",
            json!({ "channel": ausgewählt.map(|i| i as u64), "t": zeit }),
        ));
    }
    let mut ax = body.x + pad;
    let ay = body.y + pad;
    for (key, cap, args) in &acts {
        let label = theme.label(key);
        let w = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        if ax + w > body.right() - pad {
            break;
        }
        if ui.button(key, Rect::new(ax, ay, w, row), label) {
            match ctx.call(cap, args.clone()) {
                Ok(v) => st.log(format!("{cap} → {}", summarize(&v))),
                Err(e) => st.log(format!("{cap} FEHLER: {e}")),
            }
        }
        ax += w + pad * 0.5;
    }

    // ── Statuszeile ────────────────────────────────────────────────────
    let clip_name = data["clips"]
        .as_array()
        .and_then(|cs| {
            cs.iter()
                .find(|c| c["id"].as_u64() == data["active"].as_u64())
        })
        .and_then(|c| c["name"].as_str())
        .unwrap_or("—");
    let kanäle: Vec<&Value> = data["clips"]
        .as_array()
        .and_then(|cs| {
            cs.iter()
                .find(|c| c["id"].as_u64() == data["active"].as_u64())
                .and_then(|c| c["kanale"].as_array())
        })
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let (spur_text, n_keys) = match ausgewählt.and_then(|i| kanäle.get(i)) {
        Some(k) => (
            format!(
                "{}·{}",
                k["ziel"].as_str().unwrap_or("?"),
                k["pfad"].as_str().unwrap_or("?")
            ),
            k["schluessel"].as_u64().unwrap_or(0),
        ),
        None => ("—".to_string(), 0),
    };
    let stats = format!(
        "{} {clip_name} · {} {zeit:.2}/{dauer:.2} · {} {spur_text} · {n_keys} {}",
        theme.label("timeline.stat.clip"),
        theme.label("timeline.stat.time"),
        theme.label("timeline.stat.channel"),
        theme.label("timeline.stat.keys"),
    );

    // ── Szenen-Zeile (M8 Editor-Häutung) ───────────────────────────────
    // Projekt-Animationen als Häut-Quelle. Sie erscheint nur, wenn das
    // Projekt Häute *und* Animationen hat — ein leeres Projekt lässt
    // Lineal und Klick-Ziele auf den angestammten Orten (Idle-Bild und
    // Box-C-Tore dürfen nicht wandern).
    let szene = ctx.call("anim.scene", json!({})).unwrap_or(Value::Null);
    let häute = szene["häute"].as_array().map(|a| a.len()).unwrap_or(0);
    let animationen: Vec<&Value> = szene["animationen"]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let bind = data["skin_bind"].as_u64();
    let mut stats_y = ay + row + pad * 0.5;
    if häute > 0 && !animationen.is_empty() {
        let sy = stats_y;
        let vorlabel = theme.label("timeline.scene");
        ui.draw.text(
            atlas,
            0,
            vorlabel,
            body.x + pad,
            sy + (row - line_h) * 0.5,
            line_h,
            theme.colors.text_dim,
        );
        let mut sx = body.x + pad + atlas.measure(0, vorlabel, 0.0)[0] + pad;
        for (i, a) in animationen.iter().enumerate().take(4) {
            let name = a["name"].as_str().unwrap_or("clip");
            let w = atlas.measure(0, name, 0.0)[0] + pad * 2.0;
            if sx + w > body.right() - pad {
                break;
            }
            let key = format!("anim.scene.{i}");
            if ui.button(&key, Rect::new(sx, sy, w, row), name) {
                let mut args = json!({ "animation": a["id"] });
                // Eindeutiges Skelett darf mit — sonst entscheidet die
                // Capability (Auto oder ausdrücklich gewünscht).
                if let Some(eindeutig) = szene
                    .get("skelette")
                    .and_then(|s| s.as_array())
                    .filter(|v| v.len() == 1)
                    .and_then(|v| v[0].get("id"))
                    .and_then(|v| v.as_u64())
                {
                    args["skelett"] = json!(eindeutig);
                }
                let _ = ctx.call("anim.scene.import", args);
            }
            sx += w + pad * 0.5;
        }
        if let Some(s) = bind {
            let text = format!("haut:{s}");
            ui.draw.text(
                atlas,
                0,
                &text,
                sx + pad * 0.5,
                sy + (row - line_h) * 0.5,
                line_h,
                theme.colors.accent,
            );
            sx += atlas.measure(0, &text, 0.0)[0] + pad;
            let lösen = theme.label("timeline.scene.unbind");
            let w = atlas.measure(0, lösen, 0.0)[0] + pad * 2.0;
            if sx + w <= body.right() - pad
                && ui.button("anim.scene.unbind", Rect::new(sx, sy, w, row), lösen)
            {
                let _ = ctx.call("anim.scene.clear", json!({}));
            }
        }
        stats_y = sy + row + pad * 0.5;
    }
    ui.draw.text(
        atlas,
        0,
        &stats,
        body.x + pad,
        stats_y,
        line_h,
        theme.colors.text_dim,
    );

    // ── Fläche: Lineal, Spuren, Kurven-Lane ────────────────────────────
    let top = stats_y + line_h + pad;
    let bottom = body.bottom() - pad;
    if dauer <= 0.0 || kanäle.is_empty() {
        ui.draw.text(
            atlas,
            0,
            theme.label("timeline.hint"),
            body.x + pad,
            top + pad,
            line_h,
            theme.colors.text_dim,
        );
        return;
    }
    let ruler_h = line_h + 6.0;
    let n = kanäle.len() as f32;
    let track_h = row * n;
    let rest = (bottom - top - ruler_h - track_h - pad * 2.0).max(0.0);
    let curve_h = (rest * 0.55).max(40.0).min(rest);
    let ruler_y = top;
    let track_y = top + ruler_h;
    let curve_y = track_y + track_h + pad;
    let scale_x = |t: f32| lane_x + (t / dauer).clamp(0.0, 1.0) * lane_w;

    // Lineal mit schöne Stufen und beschrifteten Strichen.
    ui.draw.rect(
        Rect::new(lane_x, ruler_y, lane_w, ruler_h - 3.0),
        theme.colors.header,
    );
    let stufe = zeit_raster(dauer);
    let mut t = 0.0f32;
    while t <= dauer + 1e-5 {
        let x = scale_x(t);
        ui.draw.line(
            x,
            ruler_y,
            x,
            ruler_y + ruler_h - 3.0,
            1.0,
            theme.colors.border,
        );
        let text = format!("{t:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string();
        ui.draw.text(
            atlas,
            0,
            &text,
            x + 2.0,
            ruler_y + 1.0,
            line_h,
            theme.colors.text_dim,
        );
        t += stufe;
    }
    // Spur-Namen links vom Lineal (Spaltenkopf).
    ui.draw.text(
        atlas,
        1,
        clip_name,
        body.x + pad,
        ruler_y + 1.0,
        line_h,
        theme.colors.text,
    );

    // Scrubben: Klick/Press im Lineal oder in den Spur-Lanes. Ein Press
    // auf einem Tastpunkt greift stattdessen die Taste (Dopesheet-Zug).
    if input.pressed {
        if let Some(p) = input.pointer {
            let im_lineal = Rect::new(lane_x, ruler_y, lane_w, ruler_h).contains(p[0], p[1]);
            let in_lane =
                Rect::new(lane_x, track_y, lane_w, track_h + pad + curve_h).contains(p[0], p[1]);
            let gegriffen = kanäle.iter().enumerate().find_map(|(i, k)| {
                let zy = track_y + i as f32 * row + row * 0.5;
                if (p[1] - zy).abs() > row * 0.5 {
                    return None;
                }
                k["zeiten"]
                    .as_array()?
                    .iter()
                    .filter_map(|v| v.as_f64())
                    .map(|t| (i, t as f32))
                    .find(|(_, t)| (p[0] - scale_x(*t)).abs() <= 4.0)
            });
            if let Some((i, t)) = gegriffen {
                let _ = ctx.call("anim.select", json!({ "channel": i }));
                let _ = ctx.call("anim.seek", json!({ "t": t }));
                st.tl_zug = Some((i, t));
            } else if im_lineal || in_lane {
                let t = ((p[0] - lane_x) / lane_w * dauer).clamp(0.0, dauer);
                let _ = ctx.call("anim.seek", json!({ "t": t }));
            }
        }
    }

    // Spuren: eine Zeile je Kanal, Tastpunkte auf der Zeit-Skala.
    for (i, k) in kanäle.iter().enumerate() {
        let r = Rect::new(
            body.x + pad,
            track_y + i as f32 * row,
            body.w - pad * 2.0,
            row,
        );
        if Some(i) == ausgewählt {
            ui.draw.rect(r, theme.colors.select);
        }
        let text = format!(
            "{}·{}",
            k["ziel"].as_str().unwrap_or("?"),
            k["pfad"].as_str().unwrap_or("?")
        );
        ui.draw.text(
            atlas,
            0,
            &text,
            body.x + pad * 2.0,
            r.y + (row - line_h) * 0.5,
            line_h,
            theme.colors.text,
        );
        for kt in k["zeiten"].as_array().map(|a| a.iter()).unwrap_or_default() {
            let Some(t) = kt.as_f64() else { continue };
            // Die gezogene Taste tritt größer und heller heraus.
            let gez = st.tl_zug == Some((i, t as f32));
            let (seite, halb) = if gez { (9.0, 4.5) } else { (5.0, 2.5) };
            ui.draw.rect(
                Rect::new(
                    scale_x(t as f32) - halb,
                    r.y + row * 0.5 - halb,
                    seite,
                    seite,
                ),
                if gez {
                    theme.colors.accent_hover
                } else {
                    theme.colors.accent
                },
            );
        }
        ui.draw.line(
            body.x + pad,
            r.bottom(),
            body.right() - pad,
            r.bottom(),
            1.0,
            theme.colors.border,
        );
        // Klick in die Zeile: Kanal wählen (Curves-Lane folgt).
        if input.pressed {
            if let Some(p) = input.pointer {
                if r.contains(p[0], p[1]) && p[0] < lane_x {
                    let _ = ctx.call("anim.select", json!({ "channel": i }));
                }
            }
        }
    }

    // ── Kurven-Lane: der Kern probt, hier wird nur gemalt ─────────────
    if ausgewählt.is_some() {
        let cv = ctx
            .call("anim.curve", json!({ "samples": 64 }))
            .unwrap_or(Value::Null);
        let kurve: Vec<&Value> = cv["kurve"]
            .as_array()
            .map(|a| a.iter().collect())
            .unwrap_or_default();
        let feld = Rect::new(
            lane_x - label_w,
            curve_y,
            body.right() - pad - (lane_x - label_w),
            curve_h,
        );
        ui.draw.rect(feld, theme.colors.input);
        ui.draw.stroke(feld, 1.0, theme.colors.border);
        if kurve.len() >= 2 {
            let n_kompo = cv["komponenten"].as_u64().unwrap_or(3) as usize;
            let mut lo = f32::MAX;
            let mut hi = f32::MIN;
            for z in &kurve {
                for c in 1..=n_kompo {
                    if let Some(v) = z.get(c).and_then(|v| v.as_f64()) {
                        lo = lo.min(v as f32);
                        hi = hi.max(v as f32);
                    }
                }
            }
            if !lo.is_finite() || (hi - lo) < 1e-6 {
                hi = lo + 1.0;
            }
            let rand = (hi - lo) * 0.08;
            lo -= rand;
            hi += rand;
            let innen = Rect::new(lane_x, curve_y + 2.0, lane_w, (curve_h - 4.0).max(8.0));
            let scale_y = |v: f32| innen.y + (1.0 - (v - lo) / (hi - lo)) * innen.h;
            let farben: [re_render::ui::Rgba; 4] = [
                theme.colors.accent,
                theme.colors.text_dim,
                [0.45, 0.60, 0.85, 1.0],
                [0.80, 0.55, 0.35, 1.0],
            ];
            for (c, &farbe) in farben.iter().enumerate().take(n_kompo.min(4)) {
                for w in kurve.windows(2) {
                    let (Some(a), Some(b)) = (w[0].get(c + 1), w[1].get(c + 1)) else {
                        continue;
                    };
                    let (Some(ta), Some(tb)) = (w[0][0].as_f64(), w[1][0].as_f64()) else {
                        continue;
                    };
                    ui.draw.line(
                        scale_x(ta as f32),
                        scale_y(a.as_f64().unwrap_or(0.0) as f32),
                        scale_x(tb as f32),
                        scale_y(b.as_f64().unwrap_or(0.0) as f32),
                        if c == 0 { 1.5 } else { 1.0 },
                        farbe,
                    );
                }
            }
            // Basisachse bei Null, wenn sie im Feld liegt.
            if lo < 0.0 && hi > 0.0 {
                let y = scale_y(0.0);
                ui.draw
                    .line(lane_x, y, lane_x + lane_w, y, 1.0, theme.colors.border);
            }
        }
    }

    // Spielkopf über Lineal, Spuren und Kurven-Lane — eine Nadel, drei
    // Blickkanäle.
    let ph_x = scale_x(zeit);
    ui.draw.line(
        ph_x,
        ruler_y,
        ph_x,
        (curve_y + curve_h).max(track_y + track_h),
        1.5,
        theme.colors.accent,
    );
    ui.draw.rect(
        Rect::new(ph_x - 3.0, ruler_y, 6.0, 4.0),
        theme.colors.accent_hover,
    );
}

/// Unbekanntes Panel: sichtbarer Hinweis statt Stille (Manifest-Fehler
/// soll im Fenster auffallen, nicht crashen).
/// Das Weltuhr-Panel (Kiste UE8, «Welt & Licht»). Die Weltuhr ist die
/// einzige Look-Einstellung, die der Editor wirklich lebig anwendet:
/// steht im Projekt-Blatt unter `weltuhr.stellung`, fährt der Host
/// Sonnenrichtung und Himmelsfarbe daraufhin hoch (binar gleich zur
/// Agentin — dasselbe Blatt, dieselben Türen). Nebel, Film, VSM und
/// Glanz sind dagegen zustandslose Rechen-Spiegel: sie beweisen den
/// Shader Zug um Zug, schreiben aber keine dauernde Einstellung. Darum
/// steuert dieses Panel ehrlich nur die Uhr — über die vorhandenen
/// `project.cfg.*`- und `weltuhr.*`-Türen, ohne eine einzige neue.
///
/// Sechs Zahlenfelder (Tageslänge, Tage im Jahr, Breite, Neigung,
/// Startzeit, Zeitfaktor), eine Vorschau der Sonnenlage und drei Knöpfe:
/// *Anwenden* schreibt den Satz durch `project.cfg.set`, *Vorgabe* setzt
/// ihn zurück, *Uhr aus* entfernt den Schlüssel durch `project.cfg.unset`
/// — danach kehrt das Licht auf die Nennrichtung zurück.
pub fn draw_weltuhr(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];

    // Die Vorgabe-Werte der Uhr — dienen als Füllwert leerer Felder und
    // als Ziel des Zurücksetzens. Der Host nutzt dieselbe Vorgabe.
    let vorgabe: [f64; 6] = [86_400.0, 360.0, 52.0, 23.44, 43_200.0, 1.0];
    let schluessel = "weltuhr.stellung";

    // Stand des Blatts lesen (None = Uhr aus). Fehler sind hier ungefaehrlich:
    // ein fehlendes Feld ist einfach «keine Uhr», kein Grund zum Abbruch.
    let stand = ctx
        .call("project.cfg.get", json!({ "schluessel": schluessel }))
        .ok();
    let blatt = stand
        .as_ref()
        .and_then(|v| v.get("wert"))
        .cloned()
        .unwrap_or(Value::Null);
    let an = blatt.is_object();

    // Leere Felder aus dem Blatt (oder der Vorgabe) auffüllen, damit das
    // Panel den echten Stand zeigt, bevor jemand etwas tippt.
    let felder = [
        "tag_s",
        "jahres_tage",
        "breite",
        "neigung",
        "start_s",
        "faktor",
    ];
    for (i, name) in felder.iter().enumerate() {
        if st.weltuhr_felder[i].is_empty() {
            let wert = blatt
                .get(*name)
                .and_then(|v| v.as_f64())
                .unwrap_or(vorgabe[i]);
            st.weltuhr_felder[i] = trim_real(wert);
        }
    }

    // ── Zahlenfelder: zwei Spalten, drei Reihen ────────────────────────
    let spalte = (body.w - pad * 3.0) / 2.0;
    let beschriftung = (spalte * 0.42).max(58.0);
    let feld_breite = (spalte - beschriftung - pad * 0.5).max(40.0);
    for (i, name) in felder.iter().enumerate() {
        let sp = i % 2;
        let re = i / 2;
        let x = body.x + pad + sp as f32 * (spalte + pad);
        let y = body.y + pad + re as f32 * (row + pad * 0.5);
        if y + row > body.bottom() - pad {
            break;
        }
        let beschriftungs_schluessel = format!("weltuhr.f.{name}");
        let text = theme.label(&beschriftungs_schluessel);
        ui.draw.text(
            atlas,
            0,
            text,
            x,
            y + ((row - line_h) * 0.5).max(0.0),
            line_h,
            theme.colors.text_dim,
        );
        let fx = x + beschriftung;
        {
            let mut puffer = st.weltuhr_felder[i].clone();
            ui.text_field(
                &format!("weltuhr.feld/{name}"),
                Rect::new(fx, y, feld_breite, row),
                &mut puffer,
            );
            st.weltuhr_felder[i] = puffer;
        }
    }

    // ── Vorschau: Sonnenlage zur gewählten Startzeit ───────────────────
    let werte: Vec<Result<f64, std::num::ParseFloatError>> = st
        .weltuhr_felder
        .iter()
        .map(|s| s.trim().parse::<f64>())
        .collect();
    let zeile = body.y + pad + 3.0 * (row + pad * 0.5);
    if zeile + line_h <= body.bottom() - pad {
        let start = warte(&werte[4]);
        let frage = json!({
            "zeit": start,
            "tag_s": warte(&werte[0]),
            "jahres_tage": warte(&werte[1]),
            "breite": warte(&werte[2]),
            "neigung": warte(&werte[3]),
        });
        let vorschau = ctx.call("weltuhr.abfrage", frage).unwrap_or(Value::Null);
        let hoche = vorschau["sonne"]["hoehe"].as_f64();
        let tag = vorschau["sonne"]["tag"].as_bool().unwrap_or(false);
        let saison = vorschau["jahreszeit"]["name"].as_str().unwrap_or("—");
        let waerme = vorschau["jahreszeit"]["waerme"].as_f64();
        let himmel = &vorschau["himmel"];
        let status = match (an, hoche) {
            (false, _) => "Uhr aus — Licht auf Nennrichtung".to_string(),
            (_, None) => "Satz ungültig — Grenzen prüfen".to_string(),
            (true, Some(h)) => format!(
                "{} · Sonne {} · {saison}{} · Faktor {}",
                if tag { "Tag" } else { "Nacht" },
                grad(h),
                waerme
                    .map(|w| format!(" · Wärme {}", trim_real(w)))
                    .unwrap_or_default(),
                trim_real(warte(&werte[5])),
            ),
        };
        ui.draw.text(
            atlas,
            0,
            &status,
            body.x + pad,
            zeile,
            line_h,
            if an {
                theme.colors.text
            } else {
                theme.colors.text_dim
            },
        );
        // Himmelsfarbe als Farbfeld rechts neben der Statuszeile.
        let (rot, gruen, blau) = (
            himmel["rot"].as_f64().unwrap_or(0.4) as f32,
            himmel["gruen"].as_f64().unwrap_or(0.55) as f32,
            himmel["blau"].as_f64().unwrap_or(0.75) as f32,
        );
        let kaestchen = line_h.max(12.0);
        let kx = body.right() - pad - kaestchen;
        if kx > body.x + pad {
            ui.draw.rect(
                Rect::new(kx, zeile, kaestchen, kaestchen),
                [rot, gruen, blau, 1.0],
            );
            ui.draw.stroke(
                Rect::new(kx, zeile, kaestchen, kaestchen),
                1.0,
                theme.colors.border,
            );
        }
    }

    // Kiste UE28: Nachthimmel-Schein — darunter die sechs `film.*`-Türen
    // des Nach-Kästchens: alle Pässe rubern über dem Nachtgrund, genau
    // dem Himmel, dessen Farbe die Uhr zeigt. Jeder Knopf treibt seine
    // Tür durch die Registry; der gemeldete Stempel wandert ins
    // gemeinsame Feld — zweimal gleiche Parameter, derselbe Stempel.
    {
        #[allow(clippy::too_many_arguments)]
        fn filmknopf(
            ui: &mut Ui,
            atlas: &FontAtlas,
            theme: &Theme,
            tuer: &str,
            rand: f32,
            y: f32,
            row: f32,
            pad: f32,
            ctx: &EditorContext,
            st: &mut PanelState,
        ) -> f32 {
            let k = theme.label(tuer);
            let w = atlas.measure(0, k, 0.0)[0] + pad * 2.0;
            if ui.button(tuer, Rect::new(rand - w, y, w, row), k) {
                film_dok_ausfuehren(ctx, st, tuer);
            }
            w
        }
        let deck_y = zeile + line_h + pad;
        let fx = body.x + pad;
        let f = (body.w - pad * 2.0 - 130.0) / 3.0;
        let bx = body.right() - pad;
        // Die untere Grenze: über den fest stehenden Knopfzeilen der Uhr
        // (deren eigene y-Zeile ist body.bottom() − pad − row).
        let deck_boden = body.bottom() - pad - row - pad * 0.5;
        ui.draw.text(
            atlas,
            0,
            "Dokument-Deck — Film",
            fx,
            deck_y,
            line_h * 0.8,
            theme.colors.text_dim,
        );
        let mut y = deck_y + line_h + 1.0;
        // Zeile 1: die Treppe — Baustufe und Blendenwert der Blüte.
        if y + row <= deck_boden {
            film_feld(ui, atlas, fx, y, "browser", "Browser", &mut st.film_felder);
            film_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "schwelle",
                "Schwelle",
                &mut st.film_felder,
            );
            film_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "rand",
                "Rand",
                &mut st.film_felder,
            );
            let w_b = filmknopf(ui, atlas, theme, "film.bloom", bx, y, row, pad, ctx, st);
            filmknopf(
                ui,
                atlas,
                theme,
                "film.stufe",
                bx - w_b - pad * 0.5,
                y,
                row,
                pad,
                ctx,
                st,
            );
            y += row + pad * 0.5;
        }
        // Zeile 2: Stärke und Schärfe — wie hart geleuchtet, wie tief
        // die Scheibe der Unschärfe greift.
        if y + row <= deck_boden {
            film_feld(ui, atlas, fx, y, "staeke", "Stärke", &mut st.film_felder);
            film_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "fokus",
                "Fokus",
                &mut st.film_felder,
            );
            film_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "skala",
                "Skala",
                &mut st.film_felder,
            );
            filmknopf(ui, atlas, theme, "film.schaerfe", bx, y, row, pad, ctx, st);
            y += row + pad * 0.5;
        }
        // Zeile 3: der Zug — Schritte und Stärke der Bewegung.
        if y + row <= deck_boden {
            film_feld(ui, atlas, fx, y, "max", "Max", &mut st.film_felder);
            film_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "schritte",
                "Schritte",
                &mut st.film_felder,
            );
            film_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "staerke",
                "Stärke",
                &mut st.film_felder,
            );
            filmknopf(ui, atlas, theme, "film.zug", bx, y, row, pad, ctx, st);
            y += row + pad * 0.5;
        }
        // Zeile 4: das Korn — Störung, Körnung, Saat.
        if y + row <= deck_boden {
            film_feld(ui, atlas, fx, y, "stoerung", "Störung", &mut st.film_felder);
            film_feld(
                ui,
                atlas,
                fx + f + pad,
                y,
                "koernung",
                "Körnung",
                &mut st.film_felder,
            );
            film_feld(
                ui,
                atlas,
                fx + (f + pad) * 2.0,
                y,
                "saat",
                "Saat",
                &mut st.film_felder,
            );
            filmknopf(ui, atlas, theme, "film.korn", bx, y, row, pad, ctx, st);
            y += row + pad * 0.5;
        }
        // Zeile 5: Aberration und der Boden — ohne jede Gabe.
        if y + row <= deck_boden {
            film_feld(
                ui,
                atlas,
                fx,
                y,
                "aberration",
                "Aberration",
                &mut st.film_felder,
            );
            filmknopf(ui, atlas, theme, "film.fxaa", bx, y, row, pad, ctx, st);
            y += row + pad * 0.5;
        }
        // Zeile 6: die Meldung — letzter Stempel; derselbe Knopf, noch
        // einmal gedrückt, muss ihn wortgleich zurückgeben.
        if y + row <= deck_boden {
            film_feld(
                ui,
                atlas,
                fx,
                y,
                "stempel",
                "Stempel — Meldung",
                &mut st.film_felder,
            );
        }
    }

    // ── Knöpfe: Anwenden / Vorgabe / Uhr aus ───────────────────────────
    let knopf_y = body.bottom() - pad - row;
    let aktionen = [
        (
            "weltuhr.action.anwenden",
            theme.label("weltuhr.action.anwenden"),
        ),
        (
            "weltuhr.action.vorgabe",
            theme.label("weltuhr.action.vorgabe"),
        ),
        ("weltuhr.action.aus", theme.label("weltuhr.action.aus")),
    ];
    let breiten: Vec<f32> = aktionen
        .iter()
        .map(|(_, l)| atlas.measure(0, l, 0.0)[0] + pad * 2.0)
        .collect();
    let summe: f32 = breiten.iter().sum::<f32>() + pad * (aktionen.len() as f32 - 1.0);
    let mut bx = body.right() - pad - summe;
    for ((key, label), bw) in aktionen.iter().zip(&breiten) {
        if ui.button(key, Rect::new(bx, knopf_y, *bw, row), label) {
            match key.split('.').next_back().unwrap_or("") {
                "vorgabe" => {
                    for (i, v) in vorgabe.iter().enumerate() {
                        st.weltuhr_felder[i] = trim_real(*v);
                    }
                    st.log("Weltuhr: Vorgabe eingesetzt — Anwenden wirkt sie".to_string());
                }
                "aus" => match ctx.call("project.cfg.unset", json!({ "schluessel": schluessel })) {
                    Ok(v) => {
                        st.log(format!("project.cfg.unset → {}", summarize(&v)));
                        for f in st.weltuhr_felder.iter_mut() {
                            f.clear();
                        }
                    }
                    Err(e) => st.log(format!("project.cfg.unset FEHLER: {e}")),
                },
                _ => {
                    if werte.iter().any(|w| w.is_err()) {
                        st.log("project.cfg.set FEHLER: keine Zahl im Feld".to_string());
                    } else {
                        let satz = json!({
                            "tag_s": warte(&werte[0]),
                            "jahres_tage": warte(&werte[1]),
                            "breite": warte(&werte[2]),
                            "neigung": warte(&werte[3]),
                            "start_s": warte(&werte[4]),
                            "faktor": warte(&werte[5]),
                        });
                        match ctx.call(
                            "project.cfg.set",
                            json!({ "schluessel": schluessel, "wert": satz }),
                        ) {
                            Ok(v) => st.log(format!("project.cfg.set → {}", summarize(&v))),
                            Err(e) => st.log(format!("project.cfg.set FEHLER: {e}")),
                        }
                    }
                }
            }
        }
        bx += bw + pad * 0.5;
    }
}

/// Zahl aus einem Parse-Feld (Vorgabe 0 bei Fehler — der Knopf prüft
/// vorher gesondert und schreibt nur vollständige Sätze).
fn warte(w: &Result<f64, std::num::ParseFloatError>) -> f64 {
    w.as_ref().copied().unwrap_or(0.0)
}

/// Sonnenhöhe als Grad-Angabe (Arcussinus, auf ganze Grad).
fn grad(sinushoehe: f64) -> String {
    let g = sinushoehe.clamp(-1.0, 1.0).asin().to_degrees();
    format!("{g:.0} Grad")
}

fn draw_unknown(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    let msg = format!("unbekanntes Panel: {}", pl.panel);
    ui.draw.text(
        atlas,
        0,
        &msg,
        body.x + theme.metrics.pad,
        body.y + theme.metrics.pad,
        line_h,
        theme.colors.accent,
    );
}

/// Dispatch: Platzierung → Panel-Funktion.
pub fn draw_panel(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    input: &UiInput,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    match pl.panel.as_str() {
        "outliner" => draw_outliner(ui, pl, theme, atlas, ctx, st),
        "place" => draw_place_actors(ui, pl, theme, atlas, ctx, st),
        "content" => draw_content_browser(ui, pl, theme, atlas, ctx, st),
        "inspector" => draw_inspector(ui, pl, theme, atlas, ctx, st),
        "console" => draw_console(ui, pl, theme, atlas, input, ctx, st),
        "assistant" => draw_assistant(ui, pl, theme, atlas, input, st),
        "viewport" => draw_viewport_frame(ui, pl, theme, atlas),
        "vfx" => draw_vfx(ui, pl, theme, atlas, input, ctx, st),
        "timeline" => draw_timeline(ui, pl, theme, atlas, input, ctx, st),
        "level" => draw_level(ui, pl, theme, atlas, ctx, st),
        "seq" => draw_seq(ui, pl, theme, atlas, ctx, st),
        "audio" => draw_audio(ui, pl, theme, atlas, ctx, st),
        "behavior" => draw_behavior(ui, pl, theme, atlas, ctx, st),
        "nav" => draw_nav(ui, pl, theme, atlas, ctx, st),
        "terrain" => draw_terrain(ui, pl, theme, atlas, ctx, st),
        "meer" => draw_meer(ui, pl, theme, atlas, ctx, st),
        "pcg" => draw_pcg(ui, pl, theme, atlas, ctx, st),
        "klang" => draw_klang(ui, pl, theme, atlas, ctx, st),
        "prof" => draw_prof(ui, pl, theme, atlas, ctx, st),
        "script" => draw_script(ui, pl, theme, atlas, input, ctx, st),
        "material" => draw_material(ui, pl, theme, atlas, ctx, st),
        "rts" => draw_rts(ui, pl, theme, atlas, ctx, st),
        "weltuhr" => draw_weltuhr(ui, pl, theme, atlas, ctx, st),
        "api" => draw_api(ui, pl, theme, atlas, ctx, st),
        "sys" => draw_sys(ui, pl, theme, atlas, ctx, st),
        _ => draw_unknown(ui, pl, theme, atlas, st),
    }
}

/// Das Skript-Panel (M11, ADR-0008): eine Zeile Lua, ein Knopf, ein
/// Bericht. Alles läuft durch `script.run` — dasselbe Werkzeug wie
/// für Konsole und Agentin; das Panel ist nur ein Kunde dieser Tür.
pub fn draw_script(
    ui: &mut Ui,
    pl: &PanelPlacement,
    theme: &Theme,
    atlas: &FontAtlas,
    input: &UiInput,
    ctx: &EditorContext,
    st: &mut PanelState,
) {
    let body = panel_frame(ui, pl, theme, atlas, st);
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];

    // Knopfreihe: nur Ausführen — Dateien laufen durch die Konsole
    // (`script.run_file {"pfad": …}`), das Feld ist für den schnellen Takt.
    let key = "script.action.run";
    let label = theme.label(key);
    let bw = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
    if ui.button(key, Rect::new(body.x + pad, body.y + pad, bw, row), label) {
        run_skript(ctx, st);
    }

    // Code-Feld unter dem Knopf; Enter führt aus (wie in der Konsole).
    let feld_r = Rect::new(
        body.x + pad,
        body.y + pad + row + pad * 0.5,
        (body.w - pad * 2.0).max(10.0),
        row,
    );
    let mut buf = st.skript_feld.clone();
    ui.text_field("script/feld", feld_r, &mut buf);
    if input.enter && !buf.trim().is_empty() {
        st.skript_feld = buf;
        run_skript(ctx, st);
    } else {
        st.skript_feld = buf;
    }

    // Bericht: Protokollzeilen oben, letzte Zeile Rückgabe + Schritte.
    let out_r = Rect::new(
        body.x,
        feld_r.bottom() + pad * 0.5,
        body.w,
        (body.bottom() - feld_r.bottom() - pad).max(0.0),
    );
    ui.draw.push_clip(out_r);
    for (i, line) in st.skript_bericht.iter().enumerate() {
        let y = out_r.y + i as f32 * (line_h + 2.0);
        if y > out_r.bottom() - line_h {
            break;
        }
        let farbe = if line.starts_with("FEHLER:") {
            theme.colors.accent
        } else {
            theme.colors.text_dim
        };
        ui.draw
            .text(atlas, 0, line, out_r.x + pad, y, line_h, farbe);
    }
    ui.draw.pop_clip();
}

/// Den Inhalt des Code-Felds durch `script.run` schicken und den
/// Bericht in den Panel-Zustand schreiben — der einzige Weg nach innen.
fn run_skript(ctx: &EditorContext, st: &mut PanelState) {
    let code = st.skript_feld.clone();
    match ctx.call("script.run", json!({ "code": code })) {
        Ok(v) => {
            let mut zeilen: Vec<String> = v["protokoll"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|z| z.as_str().unwrap_or_default().to_string())
                        .collect()
                })
                .unwrap_or_default();
            zeilen.push(format!(
                "→ {} · {} Schritte",
                summarize(&v["rueckgabe"]),
                v["schritte"].as_u64().unwrap_or(0)
            ));
            st.skript_bericht = zeilen;
            st.log("script.run ok".to_string());
        }
        Err(e) => {
            st.skript_bericht = vec![format!("FEHLER: {e}")];
            st.log(format!("script.run FEHLER: {e}"));
        }
    }
}

/// Das zentrale Einstell-Fenster (Box AH): Engine oder Projekt — eine
/// Uhr, ein Titel, ein Weg. Jede Tat geht durch eine Tuer
/// (`engine.cfg.*`, `project.cfg.*`, `agent.config`, `settings.window`)
/// — dieselbe Tuer wie fuer Konsole, MCP und Agentin (ADR-0001,
/// ADR-0007). Das Fenster oeffnet nur, wenn eine Tuer die Flagge hebt.
/// M16 Kiste 9: Prop-Kit-Zeile des Settings-Fensters — sieben
/// Grundformen, jeder Knopf geht durch dieselbe Tür wie die Agentin
/// (`scene.grundform`); die Maße kuratiert der Kasten, gestellt wird
/// auf den Reliefboden — derselbe Spawn-Weg wie bei scene.spawn.
/// Eigene Funktion, damit der Paritäts-Test sie klicken kann, ohne
/// das ganze Fensterlayout nachzubauen. Gibt die y-Zeile nach der
/// (mehrzeiligen) Taste-Reihe zurück.
pub(crate) fn grundformen_zeile(
    ui: &mut Ui,
    atlas: &FontAtlas,
    theme: &Theme,
    ctx: &EditorContext,
    puffer: &mut SettingsPuffer,
    win: Rect,
    y: f32,
) -> f32 {
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let kasten: [(&str, &str, Value); 7] = [
        (
            "Würfel",
            "settings.grundform.box",
            json!({ "art": "box", "masse": 0.6, "masse_b": 1.2 }),
        ),
        (
            "Kugel",
            "settings.grundform.sphere",
            json!({ "art": "sphere", "masse": 0.5 }),
        ),
        (
            "Walze",
            "settings.grundform.cylinder",
            json!({ "art": "cylinder", "masse": 0.3, "masse_b": 1.5 }),
        ),
        (
            "Kegel",
            "settings.grundform.cone",
            json!({ "art": "cone", "masse": 0.5, "masse_b": 1.2 }),
        ),
        (
            "Kapsel",
            "settings.grundform.capsule",
            json!({ "art": "capsule", "masse": 0.3, "masse_b": 1.4 }),
        ),
        (
            "Ring",
            "settings.grundform.torus",
            json!({ "art": "torus", "masse": 0.6, "masse_b": 0.5 }),
        ),
        (
            "Platte",
            "settings.grundform.plane",
            json!({ "art": "plane", "masse": 2.0, "masse_b": 2.0 }),
        ),
    ];
    let mut gx = win.x + pad;
    let mut reihe = 0usize;
    for (label, key, form) in kasten {
        let bw = atlas.measure(0, label, 0.0)[0] + pad * 2.0;
        if gx + bw > win.right() - pad {
            gx = win.x + pad;
            reihe += 1;
        }
        let yy = y + reihe as f32 * (row + pad * 0.5);
        if ui.button(key, Rect::new(gx, yy, bw, row), label) {
            let mut args = form.clone();
            args["auf_boden"] = json!(true);
            match ctx.call("scene.grundform", args) {
                Ok(v) => puffer.meldung = format!("grundform → {}", summarize(&v)),
                Err(e) => puffer.meldung = format!("grundform FEHLER: {e}"),
            }
        }
        gx += bw + pad * 0.5;
    }
    y + (reihe + 1) as f32 * (row + pad * 0.5) + pad * 0.5
}

pub fn draw_settings_window(
    ui: &mut Ui,
    screen: Rect,
    theme: &Theme,
    atlas: &FontAtlas,
    ctx: &EditorContext,
    st: &mut PanelState,
    engine: bool,
) {
    let pad = theme.metrics.pad;
    let row = theme.metrics.row_h;
    let line_h = atlas.measure(0, "Ag", 0.0)[1];
    // Schleier darueber — das Fenster ist die oberste Ebene.
    ui.draw.rect(screen, [0.0, 0.0, 0.0, 0.35]);
    let w = (screen.w * 0.62).clamp(360.0, 620.0).min(screen.w - 24.0);
    let h = (screen.h * 0.72).clamp(280.0, 520.0).min(screen.h - 24.0);
    let win = Rect::new(
        screen.x + (screen.w - w) * 0.5,
        screen.y + (screen.h - h) * 0.5,
        w,
        h,
    );
    let prae = if engine { "engine.cfg" } else { "project.cfg" };
    let titel = if engine {
        "Engine-Einstellungen"
    } else {
        "Projekt-Einstellungen"
    };

    ui.draw.rect(win, theme.colors.panel);
    ui.draw.stroke(win, 1.0, theme.colors.border);
    let head = Rect::new(win.x, win.y, win.w, row);
    ui.draw.rect(head, theme.colors.header);
    ui.draw.text(
        atlas,
        1,
        titel,
        win.x + pad,
        head.y + ((head.h - line_h) * 0.5).max(0.0),
        line_h,
        theme.colors.text,
    );
    let close_w = atlas.measure(0, "Schließen", 0.0)[0] + pad * 2.0;
    if ui.button(
        &format!("settings.{prae}.close"),
        Rect::new(
            win.right() - close_w - 2.0,
            head.y + 1.0,
            close_w,
            head.h - 2.0,
        ),
        "Schließen",
    ) {
        let _ = ctx.call(
            "settings.window",
            json!({ "fenster": if engine { "engine" } else { "projekt" }, "zustand": "aus" }),
        );
    }

    let mut y = head.bottom() + pad * 0.5;
    // Engine-Fenster: die EINE Provider-Einstellung zuerst — sie wird
    // durch agent.config gesetzt, dieselbe Tuer wie fuer die Agentin.
    if engine {
        let p = ctx
            .call("agent.config.get", json!({}))
            .unwrap_or(Value::Null);
        let zeile = if p["gesetzt"].as_bool().unwrap_or(false) {
            format!(
                "Provider: {} · {} {} · Modell {} · Schlüssel {}",
                p["quelle"].as_str().unwrap_or("?"),
                p["kind"].as_str().unwrap_or("?"),
                p["base_url"].as_str().unwrap_or("?"),
                p["model"].as_str().unwrap_or("?"),
                p["api_key_env"].as_str().unwrap_or("—"),
            )
        } else {
            "Provider: keiner — unten setzen (nur http://)".to_string()
        };
        ui.draw.text(
            atlas,
            0,
            &zeile,
            win.x + pad,
            y,
            line_h,
            theme.colors.text_dim,
        );
        y += line_h + pad * 0.5;
        let feld_w = ((win.w - pad * 5.0) / 4.0).max(40.0);
        let puffer = &mut st.settings_engine;
        let keys = ["kind", "basis", "modell", "key"];
        for (i, key) in keys.iter().enumerate() {
            let r = Rect::new(
                win.x + pad + i as f32 * (feld_w + pad * 0.5),
                y,
                feld_w,
                row,
            );
            {
                let feld = match i {
                    0 => &mut puffer.provider_kind,
                    1 => &mut puffer.provider_basis,
                    2 => &mut puffer.provider_modell,
                    _ => &mut puffer.provider_schluessel,
                };
                ui.text_field(&format!("settings.engine.provider.{key}"), r, feld);
            }
            if i == 0 {
                let bw = atlas.measure(0, "Provider setzen", 0.0)[0] + pad * 2.0;
                let button_r = Rect::new(win.right() - bw - pad, y + row + pad * 0.5, bw, row);
                if ui.button("settings.engine.provider.set", button_r, "Provider setzen") {
                    let mut args = json!({
                        "kind": puffer.provider_kind.trim(),
                        "base_url": puffer.provider_basis.trim(),
                        "model": puffer.provider_modell.trim(),
                    });
                    if !puffer.provider_schluessel.trim().is_empty() {
                        args["api_key_env"] = json!(puffer.provider_schluessel.trim());
                    }
                    match ctx.call("agent.config", args) {
                        Ok(v) => puffer.meldung = format!("provider → {}", summarize(&v)),
                        Err(e) => puffer.meldung = format!("provider FEHLER: {e}"),
                    }
                }
            }
        }
        y += row * 2.0 + pad * 1.5;
    }

    // M16-Vorlage: Zielplattform und Füllung — jeder Klick geht durch die
    // Tür `project.vorlage.set`, dieselbe Tür wie für die Agentin.
    if !engine {
        let info = ctx.call("project.info", json!({})).unwrap_or(Value::Null);
        let geladen = info["geladen"].as_bool().unwrap_or(false);
        let akt_ziel = info["ziel"].as_str().unwrap_or("").to_string();
        let akt_welt = info["welt"].as_str().unwrap_or("").to_string();
        let titel = if geladen {
            format!(
                "Vorlage — Ziel {akt_ziel} · Welt {akt_welt} (was das Ziel nicht trägt, sagt ab — die Tafel zeigt der Registry-Audit)"
            )
        } else {
            "Vorlage — Zielplattform: erst ein Projekt öffnen".to_string()
        };
        ui.draw.text(
            atlas,
            0,
            &titel,
            win.x + pad,
            y,
            line_h,
            theme.colors.text_dim,
        );
        y += line_h + 2.0;
        let spalten = 3usize;
        let b_w = ((win.w - pad * (spalten as f32 + 1.0)) / spalten as f32).max(60.0);
        {
            let puffer = &mut st.settings_projekt;
            for (i, z) in re_core::project::Ziel::ALLE.iter().enumerate() {
                let r = Rect::new(
                    win.x + pad + (i % spalten) as f32 * (b_w + pad),
                    y + (i / spalten) as f32 * (row + pad * 0.5),
                    b_w,
                    row,
                );
                if ui.selectable(
                    &format!("settings.vorlage.ziel/{}", z.schluessel()),
                    r,
                    z.schluessel(),
                    geladen && z.schluessel() == akt_ziel,
                ) {
                    match ctx.call("project.vorlage.set", json!({ "ziel": z.schluessel() })) {
                        Ok(r) => puffer.meldung = format!("vorlage → {}", summarize(&r)),
                        Err(e) => puffer.meldung = format!("vorlage FEHLER: {e}"),
                    }
                }
            }
            y += re_core::project::Ziel::ALLE.len().div_ceil(spalten) as f32 * (row + pad * 0.5);
            for (i, w) in re_core::project::Welt::ALLE.iter().enumerate() {
                let r = Rect::new(win.x + pad + i as f32 * (b_w + pad), y, b_w, row);
                if ui.selectable(
                    &format!("settings.vorlage.welt/{}", w.schluessel()),
                    r,
                    &format!("Welt: {}", w.schluessel()),
                    geladen && w.schluessel() == akt_welt,
                ) {
                    match ctx.call("project.vorlage.set", json!({ "welt": w.schluessel() })) {
                        Ok(r) => puffer.meldung = format!("vorlage → {}", summarize(&r)),
                        Err(e) => puffer.meldung = format!("vorlage FEHLER: {e}"),
                    }
                }
            }
            y += row + pad;
            // M16 1c: dieselbe Bautür wie für die Agentin — ein Knopf,
            // ein Klick, das Ziel-Rezept im Blatt.
            if geladen {
                let bauteil = info["rezept"].is_null();
                let bauen_label = if bauteil {
                    "Welt bestücken (vorlage.bauen)".to_string()
                } else {
                    "Welt neu bauen (vorlage.bauen)".to_string()
                };
                let r = Rect::new(win.x + pad, y, win.w - pad * 2.0, row);
                if ui.button("settings.vorlage.bauen", r, &bauen_label) {
                    match ctx.call("vorlage.bauen", json!({})) {
                        Ok(v) => puffer.meldung = format!("bauen → {}", summarize(&v)),
                        Err(e) => puffer.meldung = format!("bauen FEHLER: {e}"),
                    }
                }
                y += row + pad;
                // Box 3: Import-Zeile — Pfad-Feld, Material-Nummer und
                // drei Knöpfe, jeder durch dieselbe Tür wie die Agentin
                // (asset.lade / material.import / material.export).
                let feld_w = (win.w - pad * 4.0) * 0.5;
                {
                    let feld = Rect::new(win.x + pad, y, feld_w, row);
                    ui.text_field("settings.import.pfad", feld, &mut puffer.import_pfad);
                    let nr_x = win.x + pad + feld_w + pad;
                    let nr_w = (win.w - pad * 4.0 - feld_w).min(64.0);
                    let nr_feld = Rect::new(nr_x, y, nr_w, row);
                    ui.text_field(
                        "settings.import.material_nr",
                        nr_feld,
                        &mut puffer.material_nr,
                    );
                }
                {
                    let laden = atlas.measure(0, "Modell laden", 0.0)[0] + pad * 2.0;
                    let ein = atlas.measure(0, "Material rein", 0.0)[0] + pad * 2.0;
                    let aus = atlas.measure(0, "Material raus", 0.0)[0] + pad * 2.0;
                    let x0 =
                        win.x + pad + feld_w + pad + (win.w - pad * 4.0 - feld_w).min(64.0) + pad;
                    let btns: [(f32, &str, &str); 3] = [
                        (laden, "settings.import.modell", "Modell laden"),
                        (ein, "settings.import.material", "Material rein"),
                        (aus, "settings.export.material", "Material raus"),
                    ];
                    let mut bx = x0;
                    for (bw, key, label) in btns {
                        if bx + bw > win.right() - pad {
                            break;
                        }
                        if ui.button(key, Rect::new(bx, y, bw, row), label) {
                            let pfad = puffer.import_pfad.trim().to_string();
                            if pfad.is_empty() {
                                puffer.meldung = format!("{key} FEHLER: leerer Pfad");
                            } else if key == "settings.export.material" {
                                let nr = puffer.material_nr.trim().parse::<u64>();
                                match nr {
                                    Ok(material) => {
                                        match ctx.call(
                                            "material.export",
                                            json!({ "material": material, "pfad": pfad }),
                                        ) {
                                            Ok(v) => {
                                                puffer.meldung =
                                                    format!("export → {}", summarize(&v))
                                            }
                                            Err(e) => {
                                                puffer.meldung = format!("export FEHLER: {e}")
                                            }
                                        }
                                    }
                                    Err(_) => {
                                        puffer.meldung = "export FEHLER: Nummer fehlt".to_string()
                                    }
                                }
                            } else {
                                let tuer = if key == "settings.import.modell" {
                                    "asset.lade"
                                } else {
                                    "material.import"
                                };
                                match ctx.call(tuer, json!({ "pfad": pfad })) {
                                    Ok(v) => puffer.meldung = format!("{tuer} → {}", summarize(&v)),
                                    Err(e) => puffer.meldung = format!("{tuer} FEHLER: {e}"),
                                }
                            }
                        }
                        bx += bw + pad * 0.5;
                    }
                }
                y += row + pad;
                // Box 9: Prop-Kit-Zeile — dieselbe Tür wie die Agentin.
                y = grundformen_zeile(ui, atlas, theme, ctx, puffer, win, y);
            }
        }
    }

    let puffer = if engine {
        &mut st.settings_engine
    } else {
        &mut st.settings_projekt
    };
    if !puffer.meldung.is_empty() {
        ui.draw.text(
            atlas,
            0,
            &puffer.meldung.clone(),
            win.x + pad,
            y,
            line_h,
            theme.colors.accent,
        );
        y += line_h + 2.0;
    }

    // Blatt: Liste mit Loesch-Knoepfen — Daten nur durch die Tuer.
    let daten = ctx
        .call(&format!("{prae}.list"), json!({}))
        .unwrap_or_else(|e| {
            let mut v = Value::Null;
            v["_fehler"] = json!(e);
            v
        });
    let fehler = daten["_fehler"].as_str().unwrap_or("").to_string();
    let felder: Vec<(String, String)> = daten["felder"]
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), summarize(v))).collect())
        .unwrap_or_default();
    let zeile_h = row;
    let boden_h = row * 2.0 + pad * 2.0 + line_h;
    let liste = Rect::new(
        win.x + 1.0,
        y,
        win.w - 2.0,
        (win.bottom() - pad - boden_h - y).max(0.0),
    );
    let content_h = if fehler.is_empty() {
        felder.len() as f32 * zeile_h
    } else {
        line_h
    };
    let off = ui.scroll(&format!("settings.{prae}.scroll"), liste, content_h);
    ui.draw.push_clip(liste);
    if !fehler.is_empty() {
        ui.draw.text(
            atlas,
            0,
            &fehler,
            liste.x + pad,
            liste.y,
            line_h,
            theme.colors.text_dim,
        );
    }
    let loesch_w = atlas.measure(0, "löschen", 0.0)[0] + pad;
    for (i, (k, v)) in felder.iter().enumerate() {
        let zy = liste.y + i as f32 * zeile_h - off;
        if zy > liste.bottom() {
            continue;
        }
        let text = format!("{k} = {v}");
        ui.draw.text(
            atlas,
            0,
            &text,
            liste.x + pad,
            zy + (zeile_h - line_h) * 0.5,
            line_h,
            theme.colors.text,
        );
        if ui.button(
            &format!("settings.{prae}.del/{k}"),
            Rect::new(liste.right() - loesch_w - pad, zy, loesch_w, zeile_h),
            "löschen",
        ) {
            match ctx.call(&format!("{prae}.unset"), json!({ "schluessel": k })) {
                Ok(r) => puffer.meldung = format!("{} → {}", prae, summarize(&r)),
                Err(e) => puffer.meldung = format!("{prae} FEHLER: {e}"),
            }
        }
    }
    ui.draw.pop_clip();

    // Unterster Rand: Neu/Setzen — Schluessel + JSON-Wert (oder Text).
    let boden = Rect::new(
        win.x + pad,
        win.bottom() - pad - row,
        win.w - pad * 2.0,
        row,
    );
    let knopf_w = atlas.measure(0, "Setzen", 0.0)[0] + pad * 2.0;
    let feld_w = ((boden.w - knopf_w - pad * 3.0) * 0.42).max(30.0);
    let mut kbuf = puffer.schluessel.clone();
    let mut vbuf = puffer.wert.clone();
    ui.text_field(
        &format!("settings.{prae}.neu.key"),
        Rect::new(boden.x, boden.y, feld_w, row),
        &mut kbuf,
    );
    ui.text_field(
        &format!("settings.{prae}.neu.wert"),
        Rect::new(boden.x + feld_w + pad * 0.5, boden.y, feld_w * 1.4, row),
        &mut vbuf,
    );
    if ui.button(
        &format!("settings.{prae}.neu.set"),
        Rect::new(boden.right() - knopf_w, boden.y, knopf_w, row),
        "Setzen",
    ) {
        let wert = serde_json::from_str::<Value>(&vbuf).unwrap_or_else(|_| json!(vbuf));
        match ctx.call(
            &format!("{prae}.set"),
            json!({ "schluessel": kbuf, "wert": wert }),
        ) {
            Ok(r) => puffer.meldung = format!("{} → {}", prae, summarize(&r)),
            Err(e) => puffer.meldung = format!("{prae} FEHLER: {e}"),
        }
    }
    puffer.schluessel = kbuf;
    puffer.wert = vbuf;
    let hinweis = "Wert: JSON (0.8, true, [1,2], \"text\") — sonst Text";
    ui.draw.text(
        atlas,
        0,
        hinweis,
        win.x + pad,
        boden.y - line_h - 2.0,
        line_h,
        theme.colors.text_dim,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Preset;
    use glam::Vec3;
    use re_render::ui::widgets::UiState;
    use re_render::ui::{dock_layout, DockNode};

    const FONT: &[u8] = include_bytes!("../../../assets/fonts/inter/Inter-Regular.ttf");
    const FONT_BOLD: &[u8] = include_bytes!("../../../assets/fonts/inter/Inter-Bold.ttf");

    fn atlas() -> FontAtlas {
        FontAtlas::build(&[FONT, FONT_BOLD], 15.0, "äöüÄÖÜß—→…", 1024, 512).expect("Atlas")
    }

    fn input() -> UiInput {
        UiInput {
            pointer: None,
            pressed: false,
            released: false,
            right: false,
            scroll: 0.0,
            chars: String::new(),
            backspace: false,
            enter: false,
            shift: false,
            ctrl: false,
            tab: false,
            space: false,
        }
    }

    /// Das ue5-Preset (P2) malt denselben Rahmen wie das default-Preset
    /// — nur andere Daten: Menüleiste mit deutschen Titeln. Beweist,
    /// dass Chrome und Panels ausschließlich aus Manifest + Theme gebaut
    /// werden (ADR-0001: Preset = Daten, nicht Code).
    #[test]
    fn ue5_preset_malt_alle_panels_und_deutsche_menuetitel() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ctx = EditorContext::new(Vec3::ZERO);
        preset
            .manifest
            .validate_against(|c| ctx.has(c))
            .expect("ue5-Manifest-Bindings");
        let atlas = atlas();
        let theme = &preset.theme;
        // Menüleiste: Titel werden nach ihrem LABEL bemessen, nicht nach
        // der rohen ID — sonst laufen deutsche Titel über ihre Slots.
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let slots = menu_bar_layout(
            &preset.manifest.menu_bar,
            &atlas,
            Rect::new(0.0, 0.0, 1280.0, theme.metrics.row_h),
            theme.metrics.pad,
            theme,
        );
        assert_eq!(slots.len(), preset.manifest.menu_bar.len());
        for (id, r) in &slots {
            let label = theme.label(id);
            assert_ne!(label, id.as_str(), "Menütitel zeigt rohe ID {id}");
            let text_w = atlas.measure(0, label, 0.0)[0].ceil();
            assert!(
                r.w >= text_w,
                "Slot {id} ({:.1}) schmaler als sein Titel {label} ({:.1})",
                r.w,
                text_w
            );
        }
        // Panels wie im default-Preset, plus die UE-Leiste unten: fünf
        // Dock-Zellen (Viewport, Outliner, Inspektor, Tab-Spalte,
        // Content/Place-Leiste), alle Inhalte.
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let inp = input();
        let chrome = theme.metrics.row_h * 2.0 + 4.0;
        let dock = Rect::new(0.0, chrome, 1280.0, 720.0 - chrome - theme.metrics.row_h);
        let placements = dock_layout(
            &preset.manifest.dock,
            dock,
            theme.metrics.tab_h,
            theme.metrics.splitter,
        );
        assert_eq!(placements.len(), 5);
        let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
        for pl in &placements {
            draw_panel(&mut ui, pl, theme, &atlas, &inp, &ctx, &mut pst);
        }
        ui.end();
        assert!(!ui.draw.cmds().is_empty(), "Draw-List ist leer");
    }

    /// Kiste UE1: das Datei-Menü des ue5-Presets trägt den Import als
    /// Unterknopf. Überfahren öffnet das Flyout, der Klick auf einen
    /// Unterknopf ruft seine Capability und schließt das Menü —
    /// dasselbe Adressierungsprinzip (nur durch Türen) gilt im Chrome.
    #[test]
    fn ue5_menueflyout_oeffnet_unterknopfe_und_ruft_durch_die_tuer() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ctx = EditorContext::new(Vec3::ZERO);
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let bar = Rect::new(0.0, 0.0, 1280.0, theme.metrics.row_h);
        let row = theme.metrics.row_h;
        let mut state = UiState::default();
        let mut pst = PanelState {
            open_menu: Some("menu.file".into()),
            ..Default::default()
        };
        // Der Index des Unterknopf-Eintrags ("Importieren") aus dem Manifest.
        let fi = preset.manifest.menu_bar[0]
            .items
            .iter()
            .position(|i| !i.submenu.is_empty())
            .expect("Datei-Menü hat einen Unterknopf");

        // Takt 1: Zeiger über der Unterknopf-Zeile — Flyout geht auf.
        let zy = bar.bottom() + 1.0 + (fi as f32 + 0.5) * row;
        let inp = UiInput {
            pointer: Some([120.0, zy]),
            ..input()
        };
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_menu_popup(
                &mut ui,
                &preset.manifest.menu_bar,
                &preset.manifest.shortcuts,
                theme,
                &atlas,
                bar,
                &ctx,
                &mut pst,
            );
            ui.end();
        }
        assert_eq!(pst.flyout, Some(fi), "Hover über Unterknopf öffnet Flyout");
        assert_eq!(pst.popup.len(), 2, "Popup- und Flyout-Rechteck");
        // Das Popup hält die Mindestbreite ein und rechnet die
        // Kürzel-Spalte ("Strg+S" bei Projekt speichern) mit ein.
        assert!(pst.popup[0].w >= 180.0, "Popup unter Mindestbreite");
        let menu = &preset.manifest.menu_bar[0];
        let breit = menu
            .items
            .iter()
            .filter(|i| !i.separator)
            .map(|i| atlas.measure(0, theme.label(&i.id), 0.0)[0])
            .fold(0.0f32, f32::max);
        let kurzel = atlas.measure(0, "Strg+S", 0.0)[0];
        assert!(
            pst.popup[0].w >= breit + kurzel,
            "Kürzel-Spalte fehlt in der Breite: {:.1} < {:.1} + {:.1}",
            pst.popup[0].w,
            breit,
            kurzel
        );

        // Takt 2: Klick auf den obersten Unterknopf ("glTF importieren").
        let fly = pst.popup[1];
        let inp = UiInput {
            pointer: Some([fly.x + 10.0, fly.y + row * 0.5]),
            pressed: true,
            released: true,
            ..input()
        };
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_menu_popup(
                &mut ui,
                &preset.manifest.menu_bar,
                &preset.manifest.shortcuts,
                theme,
                &atlas,
                bar,
                &ctx,
                &mut pst,
            );
            ui.end();
        }
        assert!(pst.open_menu.is_none(), "Klick im Flyout schließt das Menü");
        assert!(
            pst.log.iter().any(|l| l.starts_with("import.gltf")),
            "Unterknopf ruft durch seine Tür: {:?}",
            pst.log
        );
    }

    /// Kiste UE7: Funktionsflächen-Parität. Beide Presets müssen genau
    /// dieselbe Tür im Chrome binden — unterscheiden darf sich nur
    /// Aussehen und Anordnung, nie der Umfang. Und: das Fenster-Menü
    /// beider Presets deckt den ganzen Panel-Katalog ab, jede Fläche
    /// ist also in beiden Presets zeigbar.
    #[test]
    fn presets_binden_die_gleiche_funktionsflaeche() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let d = Preset::embedded("default").expect("default-Preset");
        let u = Preset::embedded("ue5").expect("ue5-Preset");
        assert_eq!(
            d.manifest.bound_capabilities(),
            u.manifest.bound_capabilities(),
            "die Chrome-Bindungen der Presets sind auseinandergeraten"
        );
        let soll: Vec<String> = {
            let mut v: Vec<String> = ctx
                .panels
                .lock()
                .unwrap()
                .iter()
                .map(|p| p.id.clone())
                .collect();
            v.sort();
            v
        };
        for preset in [&d, &u] {
            let mut schalter: Vec<String> = preset
                .manifest
                .menu_bar
                .iter()
                .filter(|me| me.id == "menu.window")
                .flat_map(|me| me.items.iter())
                .filter(|i| i.capability == "editor.panels.sicht")
                .filter_map(|i| {
                    i.args
                        .get("panel")
                        .and_then(|v| v.as_str())
                        .map(String::from)
                })
                .collect();
            schalter.sort();
            assert_eq!(schalter, soll, "Fenster-Menü deckt nicht den Katalog");
        }
    }

    /// Kiste UE8: Die Weltuhr hat ein Gesicht. Das Panel «Welt & Licht»
    /// malt (sechs Zahlenfelder, Vorschau, drei Knöpfe) und die Knöpfe
    /// treffen genau die lebige Tür: `project.cfg.set` auf
    /// `weltuhr.stellung` ist derselbe Satz, den der Host alle 32 Takte
    /// abliest, um Sonne und Himmel zu fahren — nachgewiesen über den
    /// Round-Trip und die Sonnenstands-Vorschau (Mittag = Tag,
    /// Mitternacht = Nacht).
    #[test]
    fn weltuhr_panel_malt_und_traegt_die_lebige_stellung() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ordner = std::env::temp_dir().join(format!("re-weltuhr-panel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        let ctx = EditorContext::new_gebootet_mit_workspace(
            Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        );
        ctx.call("project.new", json!({ "name": "welt" }))
            .expect("neues Projekt");
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let pl = PanelPlacement {
            panel: "weltuhr".into(),
            rect: Rect::new(0.0, 0.0, 560.0, 360.0),
            tabs: vec![],
        };

        // Malen: das Panel zeichnet Felder und Knöpfe, ohne zu paniken.
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let inp = input();
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_panel(&mut ui, &pl, theme, &atlas, &inp, &ctx, &mut pst);
            ui.end();
            assert!(!ui.draw.cmds().is_empty(), "Weltuhr-Panel malt nichts");
        }

        // Der Schreibweg des Anwenden-Knopfes: ein Satz ins Projekt-Blatt.
        let mittag = json!({
            "tag_s": 86_400.0, "jahres_tage": 360.0, "breite": 52.0,
            "neigung": 23.44, "start_s": 43_200.0, "faktor": 1.0,
        });
        ctx.call(
            "project.cfg.set",
            json!({ "schluessel": "weltuhr.stellung", "wert": mittag }),
        )
        .expect("Stellung setzen");
        let gelesen = ctx
            .call(
                "project.cfg.get",
                json!({ "schluessel": "weltuhr.stellung" }),
            )
            .expect("Stellung lesen");
        assert_eq!(gelesen["wert"]["start_s"].as_f64(), Some(43_200.0));

        // Vorschau wie im Panel: Mittag ist Tag, Mitternacht ist Nacht.
        let so_mittag = ctx
            .call(
                "weltuhr.sonnenstand",
                json!({ "zeit": 43_200.0, "breite": 52.0 }),
            )
            .expect("Sonne Mittag");
        assert_eq!(so_mittag["tag"].as_bool(), Some(true));
        let so_nacht = ctx
            .call(
                "weltuhr.sonnenstand",
                json!({ "zeit": 0.0, "breite": 52.0 }),
            )
            .expect("Sonne Mitternacht");
        assert_eq!(so_nacht["tag"].as_bool(), Some(false));

        // Der Uhr-aus-Knopf: Schlüssel weg, das Blatt trägt ihn nicht mehr.
        ctx.call(
            "project.cfg.unset",
            json!({ "schluessel": "weltuhr.stellung" }),
        )
        .expect("Stellung entfernen");
        assert!(ctx
            .call(
                "project.cfg.get",
                json!({ "schluessel": "weltuhr.stellung" })
            )
            .is_err());
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE9: Das Terrain-Panel arbeitet durch die vorhandenen Türen.
    /// Der Pinsen-Knopf hebt im offenen Raster; die Bereichs-Maske — als
    /// Rechteck aus den Feldern, als Polygon aus Karten-Klicks — hält
    /// Punkte außerhalb ruhig; die Schichtzeile schaltet Sichtbarkeit
    /// und macht per Namens-Klick das Mal-Ziel.
    #[test]
    fn terrain_panel_werkzeuge_und_maske_wirken() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ordner = std::env::temp_dir().join(format!("re-terrain-panel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        let ctx = EditorContext::new_gebootet_mit_workspace(
            Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        );
        ctx.call("project.new", json!({ "name": "welt" }))
            .expect("neues Projekt");
        ctx.call(
            "terrain.new",
            json!({ "seiten": 16, "masche": 1.0, "seed": 9, "okaven": 3, "hoehe": 4.0 }),
        )
        .expect("neues Relief");
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let pl = PanelPlacement {
            panel: "terrain".into(),
            rect: Rect::new(0.0, 0.0, 560.0, 640.0),
            tabs: vec![],
        };
        let mut state = UiState::default();
        let mut pst = PanelState::default();

        // Ein Frame, der die Semantic-Türen meldet; gibt das Mittel eines
        // Knotens zurück (dasselbe Lesegerät-Protokoll wie der api-Browser).
        let knoten = |pst: &mut PanelState, state: &mut UiState, id: &str| -> Option<[f32; 2]> {
            let inp = input();
            let mut ui = Ui::new(area, theme, &atlas, None, state, &inp);
            ui.track_semantics(true);
            draw_panel(&mut ui, &pl, theme, &atlas, &inp, &ctx, pst);
            ui.end();
            ui.take_semantics()
                .into_iter()
                .find(|n| n.id == id)
                .map(|n| [n.rect.x + n.rect.w * 0.5, n.rect.y + n.rect.h * 0.5])
        };
        let rechteck_von = |pst: &mut PanelState, state: &mut UiState, id: &str| -> Option<Rect> {
            let inp = input();
            let mut ui = Ui::new(area, theme, &atlas, None, state, &inp);
            ui.track_semantics(true);
            draw_panel(&mut ui, &pl, theme, &atlas, &inp, &ctx, pst);
            ui.end();
            ui.take_semantics()
                .into_iter()
                .find(|n| n.id == id)
                .map(|n| n.rect)
        };
        let klick = |punkt: [f32; 2], pst: &mut PanelState, state: &mut UiState| {
            let inp = UiInput {
                pointer: Some(punkt),
                pressed: true,
                released: true,
                ..input()
            };
            let mut ui = Ui::new(area, theme, &atlas, None, state, &inp);
            draw_panel(&mut ui, &pl, theme, &atlas, &inp, &ctx, pst);
            ui.end();
        };
        let hoehe = |ctx: &EditorContext, x: f64, z: f64| {
            ctx.call("terrain.height", json!({ "punkt": [x, z] }))
                .unwrap()["hoehe"]
                .as_f64()
                .unwrap()
        };
        let protokoll_endet_mit =
            |st: &PanelState, t: &str| -> bool { st.log.iter().any(|l| l.starts_with(t)) };

        // Der Pinsen-Knopf und die Pinsel-Felder sind da; das erste Malen
        // füllt die leeren Felder mit der Raster-Mitte.
        let pinsel_kopf = knoten(&mut pst, &mut state, "terrain.action.pinzel");
        assert!(pinsel_kopf.is_some(), "Pinsen-Knopf fehlt im Panel");
        assert!(knoten(&mut pst, &mut state, "terrain.pinzel.feld/0").is_some());
        assert_eq!(pst.terrain_pinzel[0], "8", "Feld folgt der Raster-Mitte");

        // Offener Zug: hebt (3,3) und alles im Radius.
        pst.terrain_pinzel = ["3".into(), "3".into(), "4".into(), "3".into()];
        let vor_33 = hoehe(&ctx, 3.0, 3.0);
        klick(pinsel_kopf.unwrap(), &mut pst, &mut state);
        assert!(
            protokoll_endet_mit(&pst, "terrain.brush →"),
            "{:?}",
            pst.log
        );
        assert!(hoehe(&ctx, 3.0, 3.0) > vor_33);
        ctx.call("editor.undo", json!({})).unwrap();

        // Rechteck-Maske [0..2]²: derselbe Zug hebt innerhalb, lässt (3,3)
        // — mitten im Radius, aber außerhalb der Maske — unberührt.
        let maske_kopf = knoten(&mut pst, &mut state, "terrain.maske/1");
        assert!(maske_kopf.is_some(), "Maske-Umschalter fehlen");
        klick(maske_kopf.unwrap(), &mut pst, &mut state);
        assert_eq!(pst.terrain_maske_modus, 1);
        pst.terrain_rechteck = ["0".into(), "0".into(), "2".into(), "2".into()];
        let (vor_22, vor_33) = (hoehe(&ctx, 2.0, 2.0), hoehe(&ctx, 3.0, 3.0));
        klick(pinsel_kopf.unwrap(), &mut pst, &mut state);
        assert!(hoehe(&ctx, 2.0, 2.0) > vor_22 + 2.0, "innerhalb der Maske");
        assert_eq!(hoehe(&ctx, 3.0, 3.0), vor_33, "außerhalb bleibt ruhig");
        ctx.call("editor.undo", json!({})).unwrap();

        // Polygon aus drei Karten-Klicks: Klicks setzen Stützpunkte,
        // der Zug wirkt nur im Dreieck (0,0)-(12,0)-(0,12).
        klick(
            knoten(&mut pst, &mut state, "terrain.maske/2").unwrap(),
            &mut pst,
            &mut state,
        );
        let karte = rechteck_von(&mut pst, &mut state, "terrain.map").expect("Karten-Rechteck");
        let zelle = |i: u32, j: u32| {
            [
                karte.x + (i as f32 + 0.5) / 16.0 * karte.w,
                karte.y + (j as f32 + 0.5) / 16.0 * karte.h,
            ]
        };
        for punkt in [(0u32, 0u32), (12, 0), (0, 12)] {
            klick(zelle(punkt.0, punkt.1), &mut pst, &mut state);
        }
        assert_eq!(pst.terrain_polygon, vec![[0, 0], [12, 0], [0, 12]]);
        pst.terrain_pinzel = ["5".into(), "5".into(), "4".into(), "2".into()];
        let (vor_innen, vor_aussen) = (hoehe(&ctx, 3.0, 3.0), hoehe(&ctx, 8.0, 8.0));
        klick(pinsel_kopf.unwrap(), &mut pst, &mut state);
        assert!(hoehe(&ctx, 3.0, 3.0) > vor_innen, "im Polygon gehoben");
        assert_eq!(hoehe(&ctx, 8.0, 8.0), vor_aussen, "vor dem Polygon ruhig");
        assert_eq!(pst.terrain_maske_modus, 2, "Modus bleibt stehen");

        // „Punkte löschen“ leert das Feld — die Maske ist damit aus.
        klick(
            knoten(&mut pst, &mut state, "terrain.polygon.1").unwrap(),
            &mut pst,
            &mut state,
        );
        assert!(pst.terrain_polygon.is_empty(), "Polygon-Feld ist geleert");

        // Schichtzeile: Häkchen blendet über terrain.layer.show, Klick auf
        // den Namen macht die Schicht zum Mal-Ziel.
        ctx.call("terrain.layer.add", json!({ "name": "Test" }))
            .expect("Schicht adds");
        let name = ctx.call("terrain.get", json!({})).unwrap()["schichten"][0]["name"]
            .as_str()
            .expect("erste Schicht")
            .to_string();
        klick(
            knoten(
                &mut pst,
                &mut state,
                &format!("terrain.schicht.sicht/{name}"),
            )
            .unwrap(),
            &mut pst,
            &mut state,
        );
        let nach = ctx.call("terrain.get", json!({})).unwrap();
        assert_eq!(
            nach["schichten"][0]["sichtbar"].as_bool(),
            Some(false),
            "Häkchen blendet über die Tür"
        );
        pst.terrain_malen[0] = String::new();
        klick(
            knoten(
                &mut pst,
                &mut state,
                &format!("terrain.schicht.name/{name}"),
            )
            .unwrap(),
            &mut pst,
            &mut state,
        );
        assert_eq!(
            pst.terrain_malen[0], name,
            "Namens-Klick setzt das Mal-Ziel"
        );
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE5: Die Transport-Gruppe der ue5-Werkzeugleiste spielt
    /// und hält die Folge über dieselben Türen (`cutscene.*`), die auch
    /// die Agentin nähme; während der Spieler läuft, ist die Play-Taste
    /// markiert. Die Knopflage kommt aus der geteilten Slots-Formel.
    #[test]
    fn toolbar_transport_spielt_und_haelt_ueber_tueren() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ctx = EditorContext::new(Vec3::ZERO);
        ctx.call("seq.demo", json!({})).expect("demo-folge");
        let atlas = atlas();
        let theme = &preset.theme;
        let leiste = Rect::new(0.0, 0.0, 1280.0, theme.metrics.row_h);
        let slots = leiste_slots(&preset.manifest.toolbar, theme, &atlas, leiste);
        let knopf = |id: &str| {
            let i = preset
                .manifest
                .toolbar
                .iter()
                .position(|c| c.id == id)
                .expect("transport-knopf im manifest");
            let r = slots[i].expect("knopf-slot");
            [r.x + r.w * 0.5, r.y + r.h * 0.5]
        };
        let laeuft = || {
            ctx.call("cutscene.status", json!({})).unwrap()["laeuft"]
                .as_bool()
                .unwrap()
        };
        let frame = |punkt: [f32; 2], st: &mut UiState, pst: &mut PanelState| {
            let inp = UiInput {
                pointer: Some(punkt),
                pressed: true,
                released: true,
                ..input()
            };
            let mut ui = Ui::new(
                Rect::new(0.0, 0.0, 1280.0, 720.0),
                theme,
                &atlas,
                None,
                st,
                &inp,
            );
            draw_toolbar(
                &mut ui,
                leiste,
                &preset.manifest.toolbar,
                theme,
                &atlas,
                &ctx,
                pst,
            );
            ui.end();
            !ui.draw.cmds().is_empty()
        };
        assert!(!laeuft(), "frisch hält der Spieler");
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        assert!(frame(knopf("transport.play"), &mut state, &mut pst));
        assert!(laeuft(), "Play-Klick startet über cutscene.play");
        // Während er läuft, muss der Rahmen weiterhin malbar bleiben
        // (Knopf mit Statusfarbe) — die Prüfung steckt im Render selbst.
        assert!(frame([4.0, 4.0], &mut state, &mut pst));
        assert!(frame(knopf("transport.stop"), &mut state, &mut pst));
        assert!(!laeuft(), "Stop-Klick hält über cutscene.stop");
    }

    /// Kiste UE6: Status-Bindungen prüfen gegen echte Türen. Die
    /// Raster-Marke trifft genau die Klasse, deren Wert der Raster
    /// gerade meldet — gelesen durch `level.snap.get`, dieselbe Tür,
    /// die auch die Agentin läse.
    #[test]
    fn check_aktiv_liest_status_uber_turen() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let binde = |wert: f64| CommandCheck {
            capability: "level.snap.get".into(),
            field: "snap_pos".into(),
            equals: Some(json!(wert)),
            enthalten: None,
            funk: true,
        };
        ctx.call("level.snap.set", json!({ "pos": 0.5, "rot": 0 }))
            .expect("snap");
        assert!(!check_aktiv(&binde(0.0), &ctx));
        assert!(check_aktiv(&binde(0.5), &ctx));
        assert!(!check_aktiv(&binde(1.0), &ctx));
        // membership: die Dock-Zelle meldet Listen-Treffer.
        {
            let mut z = ctx.dock.lock().unwrap();
            z.sichtbar = vec!["outliner".into(), "viewport".into()];
        }
        let zeiger = CommandCheck {
            capability: "editor.panels".into(),
            field: "sichtbar".into(),
            equals: None,
            enthalten: Some("outliner".into()),
            funk: false,
        };
        let fremd = CommandCheck {
            enthalten: Some("geist".into()),
            ..zeiger.clone()
        };
        assert!(check_aktiv(&zeiger, &ctx));
        assert!(!check_aktiv(&fremd, &ctx));
        // Fehlerhafte Bindung: keine Marke, kein Panic.
        let kaputt = CommandCheck {
            capability: "gibt.es.nicht".into(),
            field: String::new(),
            equals: None,
            enthalten: None,
            funk: false,
        };
        assert!(!check_aktiv(&kaputt, &ctx));
    }

    /// Kiste UE6: Das Fenster-Menü malt die Dock-Marken — sind Flächen
    /// sichtbar, liegen mehr Draw-Befehle an als im Leerstand; das
    /// Raster-Flyout setzt genau einen Funk auf die treffende Klasse.
    #[test]
    fn menue_marken_fuer_dock_und_raster() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ctx = EditorContext::new(Vec3::ZERO);
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let bar = Rect::new(0.0, 0.0, 1280.0, theme.metrics.row_h);
        let inp = input();
        let malen = |menu: &str, flyout: Option<usize>, st: &mut UiState, pst: &mut PanelState| {
            pst.open_menu = Some(menu.into());
            pst.flyout = flyout;
            let mut ui = Ui::new(area, theme, &atlas, None, st, &inp);
            draw_menu_popup(
                &mut ui,
                &preset.manifest.menu_bar,
                &preset.manifest.shortcuts,
                theme,
                &atlas,
                bar,
                &ctx,
                pst,
            );
            ui.end();
            // Nicht Batch-Zahl, sondern Vertex-Menge zählen: Marken
            // können mit Nachbarn batchen, ihre Fläche fehlt nie.
            ui.draw
                .cmds()
                .iter()
                .map(|c| c.vertices.len())
                .sum::<usize>()
        };
        let mut state = UiState::default();
        let mut pst = PanelState::default();

        // Dock-Kompass: sieben Kerntafeln, sieben Marken mehr als leer.
        {
            let mut z = ctx.dock.lock().unwrap();
            z.sichtbar = vec![];
        }
        let leer = malen("menu.window", None, &mut state, &mut pst);
        {
            let mut z = ctx.dock.lock().unwrap();
            z.sichtbar = vec![
                "viewport".into(),
                "outliner".into(),
                "inspector".into(),
                "console".into(),
                "assistant".into(),
                "place".into(),
                "content".into(),
            ];
        }
        let voll = malen("menu.window", None, &mut state, &mut pst);
        assert!(
            voll >= leer + 7 * 6,
            "Dock-Marken fehlen: {voll} Vertex gegen {leer}"
        );

        // Raster-Flyout: bei 0,5 steht genau ein Funk, bei 0,7 keiner.
        ctx.call("level.snap.set", json!({ "pos": 0.5, "rot": 0 }))
            .expect("snap");
        let treffer = malen("menu.actor", Some(0), &mut state, &mut pst);
        ctx.call("level.snap.set", json!({ "pos": 0.7, "rot": 0 }))
            .expect("snap");
        let keiner = malen("menu.actor", Some(0), &mut state, &mut pst);
        assert!(
            treffer == keiner + 6,
            "genau ein Funk (6 Vertex) darf stehen: {treffer} gegen {keiner}"
        );
    }

    /// Kiste UE2: Der Outliner filtert live am Suchtext und das Auge
    /// schaltet die `Visible`-Component — beides ausschließlich über
    /// die ecs-Türen (ADR-0007: Panel und Agentin teilen dieselbe Welt).
    #[test]
    fn outliner_filter_und_auge_wirken_ueber_tueren() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ctx = EditorContext::new(Vec3::ZERO);
        let ids: Vec<u32> = {
            let mut w = ctx.world.lock().unwrap();
            ["Player", "Lager-Halle", "Sendeantenne"]
                .iter()
                .map(|name| {
                    let e = w.spawn();
                    w.insert(e, re_core::transform::Transform::default());
                    w.insert(e, crate::outliner::Name::new(*name));
                    e.index()
                })
                .collect()
        };
        // Unit-Ebene: Filter case-insensitiv, leerer Text = alles.
        assert_eq!(filter_sichtbar(&ctx, &ids, ""), ids);
        assert_eq!(filter_sichtbar(&ctx, &ids, " LAGER "), vec![ids[1]]);
        assert!(filter_sichtbar(&ctx, &ids, "nichts").is_empty());

        // UI-Ebene: Suchfeld vorbelegt, Klick auf die Trefferzeile
        // selektiert nur sie — Klick auf eine ausgefilterte Zeile nicht.
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let chrome = theme.metrics.row_h * 2.0 + 4.0;
        let dock = Rect::new(0.0, chrome, 1280.0, 720.0 - chrome - theme.metrics.row_h);
        let placements = dock_layout(
            &preset.manifest.dock,
            dock,
            theme.metrics.tab_h,
            theme.metrics.splitter,
        );
        let out = placements
            .iter()
            .find(|p| p.panel == "outliner")
            .expect("Outliner-Panel im ue5-Preset");
        pst.out_suche = "sende".into();
        let row = theme.metrics.row_h;
        let pad = theme.metrics.pad;
        let body = Rect::new(out.rect.x, out.rect.y + row, out.rect.w, out.rect.h - row);
        let liste_y = body.y + pad * 0.5 + row * 0.9 + 5.0;
        let zeile = |i: usize| {
            Rect::new(
                body.x,
                liste_y + i as f32 * row,
                (body.w - 5.0).max(0.0),
                row,
            )
        };
        let klick = |x: f32, y: f32| UiInput {
            pointer: Some([x, y]),
            pressed: true,
            released: true,
            ..input()
        };
        // Trefferzeile (Index 0): Sendeantenne wird selektiert.
        let z0 = zeile(0);
        {
            let inp = klick(z0.x + row + 20.0, z0.y + row * 0.5);
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_outliner(&mut ui, out, theme, &atlas, &ctx, &mut pst);
            ui.end();
        }
        assert_eq!(pst.selected, Some(ids[2]), "Trefferzeile selektiert");
        // Zweite Zeile existiert nicht (alles ausgefiltert): kein Klick.
        let z1 = zeile(1);
        {
            let inp = klick(z1.x + row + 20.0, z1.y + row * 0.5);
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_outliner(&mut ui, out, theme, &atlas, &ctx, &mut pst);
            ui.end();
        }
        assert_eq!(
            pst.selected,
            Some(ids[2]),
            "ausgefilterte Zeile greift nicht"
        );
        // Auge der Trefferzeile: blendet über die Türen aus — die
        // Component fehlt noch, der Klick legt sie erst an (add+set).
        assert!(out_sichtbar(&ctx, ids[2]));
        let auge = Rect::new(
            z0.x + pad * 0.5,
            z0.y + (row * 0.2).max(0.0),
            row * 0.6,
            row * 0.6,
        );
        {
            let inp = klick(auge.x + auge.w * 0.5, auge.y + auge.h * 0.5);
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_outliner(&mut ui, out, theme, &atlas, &ctx, &mut pst);
            ui.end();
        }
        assert!(!out_sichtbar(&ctx, ids[2]), "Auge blendet über Visible aus");
        // Nochmal klicken: wieder sichtbar — dasselbe Spiel rückwärts.
        {
            let inp = klick(auge.x + auge.w * 0.5, auge.y + auge.h * 0.5);
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_outliner(&mut ui, out, theme, &atlas, &ctx, &mut pst);
            ui.end();
        }
        assert!(out_sichtbar(&ctx, ids[2]), "zweiter Klick schaltet zurück");
    }

    /// Animation Box C: das `anim`-Preset bindet gültig, das Timeline-
    /// Panel malt Lineal/Spuren/Kurve — und ein Klick ins Lineal
    /// scrubbt über die Capability (Panel ⇄ Registry, kein Direktzugriff).
    #[test]
    fn anim_preset_malt_timeline_und_scrubbt_ueber_capability() {
        let preset = Preset::embedded("anim").expect("anim-Preset");
        let ctx = EditorContext::new(Vec3::ZERO);
        preset
            .manifest
            .validate_against(|c| ctx.has(c))
            .expect("anim-Manifest-Bindings");
        ctx.call("anim.demo", json!({})).unwrap();
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let inp = input();
        let chrome = theme.metrics.row_h * 2.0 + 4.0;
        let dock = Rect::new(0.0, chrome, 1280.0, 720.0 - chrome - theme.metrics.row_h);
        let placements = dock_layout(
            &preset.manifest.dock,
            dock,
            theme.metrics.tab_h,
            theme.metrics.splitter,
        );
        let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
        for pl in &placements {
            draw_panel(&mut ui, pl, theme, &atlas, &inp, &ctx, &mut pst);
        }
        ui.end();
        assert!(!ui.draw.cmds().is_empty(), "Draw-List ist leer");
        let tl = placements
            .iter()
            .find(|p| p.panel == "timeline")
            .expect("Timeline-Panel im anim-Preset");
        // Klick ins Lineal bei 3/4 der Clip-Dauer: die Nadel muss
        // dorthin wandern — der Weg führt über anim.seek.
        let pad = theme.metrics.pad;
        let row = theme.metrics.row_h;
        let line_h = atlas.measure(0, "Ag", 0.0)[1];
        let body = Rect::new(
            tl.rect.x,
            tl.rect.y + row,
            tl.rect.w,
            (tl.rect.h - row).max(0.0),
        );
        let ruler_y = body.y + pad + row + pad * 0.5 + line_h + pad;
        let lane_x = body.x + pad + 120.0;
        let lane_w = body.right() - pad - lane_x;
        let mut scrub = input();
        scrub.pressed = true;
        scrub.pointer = Some([lane_x + lane_w * 0.75, ruler_y + 2.0]);
        let mut ui2 = Ui::new(area, theme, &atlas, None, &mut state, &scrub);
        for pl in &placements {
            draw_panel(&mut ui2, pl, theme, &atlas, &scrub, &ctx, &mut pst);
        }
        ui2.end();
        let zeit = ctx.call("anim.get", json!({})).unwrap()["time"]
            .as_f64()
            .unwrap();
        assert!(
            (zeit - 0.75).abs() < 0.05,
            "Lineal-Klick bei 3/4 muss scrubben, Zeit ist {zeit}"
        );
    }

    /// Dopesheet-Zug: ein Press auf einem Tastpunkt greift die Taste,
    /// der Zug schiebt sie Zug um Zug durch `anim.key.move` — Wert und
    /// Spielkopf wandern mit. Eine besetzte Zielzeit hält die Taste
    /// ehrlich an, und Loslassen endet den Zug.
    #[test]
    fn timeline_zug_schiebt_taste_ueber_die_tuer() {
        let preset = Preset::embedded("anim").expect("anim-Preset");
        let ctx = EditorContext::new(Vec3::ZERO);
        preset
            .manifest
            .validate_against(|c| ctx.has(c))
            .expect("anim-Manifest-Bindings");
        ctx.call("anim.demo", json!({})).unwrap();
        ctx.call("anim.select", json!({ "clip": 1, "channel": 0 }))
            .unwrap();
        // Eine Zug-Taste bei 0.25 (y = 0.9) und eine Hinderer-Taste bei 0.6.
        ctx.call(
            "anim.key.set",
            json!({ "channel": 0, "t": 0.25, "wert": [0.0, 0.9, 0.0] }),
        )
        .unwrap();
        ctx.call(
            "anim.key.set",
            json!({ "channel": 0, "t": 0.6, "wert": [0.0, 0.2, 0.0] }),
        )
        .unwrap();
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let inp = input();
        let chrome = theme.metrics.row_h * 2.0 + 4.0;
        let dock = Rect::new(0.0, chrome, 1280.0, 720.0 - chrome - theme.metrics.row_h);
        let placements = dock_layout(
            &preset.manifest.dock,
            dock,
            theme.metrics.tab_h,
            theme.metrics.splitter,
        );
        let tl = placements
            .iter()
            .find(|p| p.panel == "timeline")
            .expect("Timeline-Panel im anim-Preset");
        let mut malen = |ui_input: &UiInput, pst: &mut PanelState| {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, ui_input);
            for pl in &placements {
                draw_panel(&mut ui, pl, theme, &atlas, ui_input, &ctx, pst);
            }
            ui.end();
        };
        malen(&inp, &mut pst);
        let probe = |t: f32| -> f32 {
            let kurve = ctx
                .call("anim.curve", json!({ "channel": 0, "samples": 21 }))
                .unwrap();
            kurve["kurve"]
                .as_array()
                .unwrap()
                .iter()
                .find(|z| (z[0].as_f64().unwrap() as f32 - t).abs() < 1e-3)
                .map(|z| z[2].as_f64().unwrap() as f32)
                .expect("Abtastpunkt")
        };
        let zeit = || {
            ctx.call("anim.get", json!({})).unwrap()["time"]
                .as_f64()
                .unwrap() as f32
        };
        let pad = theme.metrics.pad;
        let row = theme.metrics.row_h;
        let line_h = atlas.measure(0, "Ag", 0.0)[1];
        let body = Rect::new(
            tl.rect.x,
            tl.rect.y + row,
            tl.rect.w,
            (tl.rect.h - row).max(0.0),
        );
        let ruler_y = body.y + pad + row + pad * 0.5 + line_h + pad;
        let track_y = ruler_y + line_h + 6.0;
        let lane_x = body.x + pad + 120.0;
        let lane_w = body.right() - pad - lane_x;
        let dauer = ctx.call("anim.get", json!({})).unwrap()["dauer"]
            .as_f64()
            .unwrap() as f32;
        let x_bei = |t: f32| lane_x + (t / dauer) * lane_w;
        let reihe = track_y + row * 0.5;

        // 1) Press auf die Taste bei 0.25: gegriffen, Kanal gewählt,
        // die Nadel folgt dem Griff — gewandert ist noch nichts.
        let mut press = input();
        press.pressed = true;
        press.pointer = Some([x_bei(0.25), reihe]);
        malen(&press, &mut pst);
        assert_eq!(
            pst.tl_zug.map(|(k, _)| k),
            Some(0),
            "ein Press auf der Taste muss sie greifen"
        );
        assert!((pst.tl_zug.unwrap().1 - 0.25).abs() < 1e-4);
        assert!((zeit() - 0.25).abs() < 1e-3, "die Nadel folgt dem Griff");
        assert!((probe(0.25) - 0.9).abs() < 1e-4, "die Taste steht noch");

        // 2) Zug nach 0.45 (freie Zielzeit): Taste wandert, Wert bleibt.
        let mut zug = input();
        zug.pointer = Some([x_bei(0.45), reihe]);
        malen(&zug, &mut pst);
        assert!((probe(0.45) - 0.9).abs() < 1e-4, "der Wert muss mitwandern");
        assert!((pst.tl_zug.unwrap().1 - 0.45).abs() < 1e-3);
        assert!((zeit() - 0.45).abs() < 1e-3, "die Nadel zieht mit");

        // 3) Zug auf die besetzte Zielzeit 0.6: die Hinderer-Taste hält
        // ehrlich auf — kein Überspringen.
        let mut block = input();
        block.pointer = Some([x_bei(0.6), reihe]);
        malen(&block, &mut pst);
        assert!(
            (pst.tl_zug.unwrap().1 - 0.45).abs() < 1e-3,
            "die Taste darf nicht durch die Nachbar-Taste springen"
        );
        assert!((probe(0.45) - 0.9).abs() < 1e-4);
        assert!(
            (probe(0.6) - 0.2).abs() < 1e-4,
            "die Hinderer-Taste steht frei"
        );

        // 4) Loslassen: der Zug endet, die Taste bleibt stehen.
        let mut loslass = input();
        loslass.released = true;
        loslass.pointer = Some([x_bei(0.6), reihe]);
        malen(&loslass, &mut pst);
        assert_eq!(pst.tl_zug, None, "Loslassen muss den Zug beenden");
        assert!((probe(0.45) - 0.9).abs() < 1e-4);
    }

    /// API-Browser-Panel: Pfad ins Feld tippen, „Laden" per Knopf
    /// (`api.laden`), live filtern (`api.suche`), einen Treffer wählen
    /// und sein Blatt lesen (`api.blatt`) — und „Leeren" macht alles
    /// wieder frei. Das Panel spricht nur durch die Türen.
    #[test]
    fn api_browser_ladt_filtert_und_blattert() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ctx = EditorContext::new(Vec3::ZERO);
        // Ein kleiner Auswurf vom Blech — echtes Feldschema; der lange
        // Absatz für den Umbruch wird unten aus demselben Atlas
        // ausgemessen, den das Panel benutzt.
        let pfad =
            std::env::temp_dir().join(format!("re-api-browser-test-{}.json", std::process::id()));
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let chrome = theme.metrics.row_h * 2.0 + 4.0;
        let dock = Rect::new(0.0, chrome, 1280.0, 720.0 - chrome - theme.metrics.row_h);
        let mut baum = preset.manifest.dock.clone();
        {
            // Den Browser-Tab aktivieren: dock_layout stellt nur das
            // aktive Tab-Panel als Blatt dar — hier biege ich den Test.
            fn aktivierte(node: &mut DockNode) -> bool {
                match node {
                    DockNode::Tabs { active, panels } => {
                        if let Some(i) = panels.iter().position(|p| p == "api") {
                            *active = i;
                            return true;
                        }
                        false
                    }
                    DockNode::Split { first, second, .. } => {
                        aktivierte(first) || aktivierte(second)
                    }
                    DockNode::Leaf { .. } => false,
                }
            }
            assert!(aktivierte(&mut baum), "api-Tab im ue5-Layout");
        }
        let placements = dock_layout(&baum, dock, theme.metrics.tab_h, theme.metrics.splitter);
        let api = placements
            .iter()
            .find(|p| p.panel == "api")
            .expect("api-Panel im ue5-Layout angetabbt");
        let mut malen = |ui_input: &UiInput, pst: &mut PanelState| {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, ui_input);
            ui.track_semantics(true);
            for pl in &placements {
                draw_panel(&mut ui, pl, theme, &atlas, ui_input, &ctx, pst);
            }
            ui.end();
            let sems = ui.take_semantics();
            let namen: Vec<String> = sems.iter().map(|s| s.name.clone()).collect();
            namen
        };
        let treffer = || {
            ctx.call("api.suche", json!({})).unwrap()["treffer"]
                .as_u64()
                .unwrap()
        };

        // Geometrie des Browsers — dieselbe Rechnung wie im Panel.
        let pad = theme.metrics.pad;
        let row = theme.metrics.row_h;
        let laden = theme.label("api.action.laden");
        let leeren = theme.label("api.action.leeren");
        let laden_w = atlas.measure(0, laden, 0.0)[0] + pad * 2.0;
        let leeren_w = atlas.measure(0, leeren, 0.0)[0] + pad * 2.0;
        let body = Rect::new(
            api.rect.x,
            api.rect.y + row,
            api.rect.w,
            (api.rect.h - row).max(0.0),
        );
        let pfad_r = Rect::new(
            body.x + pad,
            body.y + pad,
            (body.w - pad * 3.0 - laden_w).max(60.0),
            row,
        );
        let laden_r = Rect::new(body.right() - pad - laden_w, body.y + pad, laden_w, row);
        let filt_y = body.y + pad + row + pad * 0.5;
        let filt_r = Rect::new(
            body.x + pad,
            filt_y,
            (body.w - pad * 3.0 - leeren_w).max(60.0),
            row,
        );
        let leeren_r = Rect::new(body.right() - pad - leeren_w, filt_y, leeren_w, row);
        let line_h = atlas.measure(0, "Ag", 0.0)[1];
        let liste_y = filt_y + row + pad * 0.5 + line_h + pad * 0.5;
        let zeile = |i: usize| {
            Rect::new(
                body.x + pad,
                liste_y + i as f32 * row,
                (body.w - pad * 2.0).max(0.0),
                row,
            )
        };

        // Der Doku-Absatz: mit demselben Atlas auf ~1,3 Blattbreiten
        // gebaut, damit er sicher auf zwei Zeilen bricht und das
        // Schlusswort in die zweite fällt.
        let max_w = (body.w - pad * 2.0).max(40.0);
        let f_w = atlas.measure(0, "fuellen", 0.0)[0];
        let leer_w = atlas.measure(0, " ", 0.0)[0];
        let anzahl = ((max_w * 1.3 + leer_w) / (f_w + leer_w)).ceil() as usize;
        let doku = format!("{} SCHLUSSWORT", vec!["fuellen"; anzahl.max(4)].join(" "));
        let text = r#"{"root":0,"format_version":42,
                "crate": {"name": "probe_kiste", "root_id": 0},
                "index": {
                  "0": {"name": "probe_kiste", "kind": "module", "docs": "Wurzelmodul.",
                        "source": {"filename": "src/lib.rs", "line": 1}, "children": [1, 2]},
                  "1": {"name": "Host", "kind": "struct",
                        "docs": "LANGER_TEX",
                        "source": {"filename": "src/host.rs", "line": 10}, "parent": 0, "children": []},
                  "2": {"name": "neu", "kind": "function", "docs": "Erzeugt einen Gastgeber.",
                        "source": {"filename": "src/host.rs", "line": 14}, "parent": 1, "children": []}
                },
                "paths": {
                  "0": {"crate_name": "probe_kiste", "path": ["probe_kiste"]},
                  "1": {"crate_name": "probe_kiste", "path": ["probe_kiste", "Host"]},
                  "2": {"crate_name": "probe_kiste", "path": ["probe_kiste", "Host", "neu"]}
                }}"#
        .replace("LANGER_TEX", &doku);
        std::fs::write(&pfad, text).unwrap();

        // 1) Leer: der Hinweis steht, die Türen sind noch nicht gefüttert.
        let namen = malen(&input(), &mut pst);
        assert!(
            namen.iter().any(|n| n == theme.label("api.leer")),
            "leerer Katalog meldet seinen Hinweis"
        );
        assert_eq!(treffer(), 0);

        // 2) Pfad tippen und „Laden": die Tür füllt den Katalog.
        let mut greif = input();
        greif.pressed = true;
        greif.pointer = Some([pfad_r.x + 4.0, pfad_r.y + row * 0.5]);
        malen(&greif, &mut pst);
        let mut tipp = input();
        tipp.chars = pfad.to_str().unwrap().to_string();
        malen(&tipp, &mut pst);
        assert_eq!(pst.api_pfad, pfad.to_str().unwrap());
        for inp in [true, false] {
            let mut klick = input();
            klick.pressed = inp;
            klick.released = !inp;
            klick.pointer = Some([laden_r.x + laden_w * 0.5, laden_r.y + row * 0.5]);
            malen(&klick, &mut pst);
        }
        assert_eq!(treffer(), 3, "der Auswurf ist geladen");
        assert!(
            pst.log.iter().any(|z| z.starts_with("api.laden →")),
            "die Tat meldet sich im Protokoll: {:?}",
            pst.log
        );

        // 3) Filter „host": nur der Treffer bleibt in der Liste.
        let namen = malen(&input(), &mut pst);
        assert!(
            namen.iter().any(|n| n == "Host · struct · probe_kiste"),
            "ohne Filter steht alles in der Liste"
        );
        let mut greif = input();
        greif.pressed = true;
        greif.pointer = Some([filt_r.x + 4.0, filt_r.y + row * 0.5]);
        malen(&greif, &mut pst);
        let mut tipp = input();
        tipp.chars = "host".to_string();
        malen(&tipp, &mut pst);
        let namen = malen(&input(), &mut pst);
        assert!(namen.iter().any(|n| n == "Host · struct · probe_kiste"));
        assert!(
            !namen
                .iter()
                .any(|n| n.ends_with("· function · probe_kiste")),
            "der Filter hat ausgesiebt"
        );

        // 4) Treffer wählen: das Blatt zieht ein — Kopf, Pfad und die
        // gebrochene Doku stehen als eigene Zeilen da.
        for inp in [true, false] {
            let mut klick = input();
            klick.pressed = inp;
            klick.released = !inp;
            let r = zeile(0);
            klick.pointer = Some([r.x + 8.0, r.y + row * 0.5]);
            malen(&klick, &mut pst);
        }
        assert_eq!(
            pst.api_gewaehlt,
            Some(("probe_kiste".to_string(), "1".to_string())),
            "die Auswahl ist (Kiste, id)"
        );
        let namen = malen(&input(), &mut pst);
        assert!(namen.iter().any(|n| n == "Host (struct)"), "{namen:?}");
        assert!(namen.iter().any(|n| n == "probe_kiste::Host"));
        assert!(namen.iter().any(|n| n == "src/host.rs · Zeile 10"));
        assert!(
            namen.iter().any(|n| n.starts_with("fuellen")),
            "die Doku liegt gebrochen auf Zeilen: {namen:?}"
        );
        assert!(
            namen.iter().all(|n| !n.contains(doku.as_str())),
            "kein Zeilentrag trägt den ganzen Absatz"
        );
        assert!(
            namen.iter().any(|n| n.contains("SCHLUSSWORT")),
            "der Absatzschwanz steht noch da"
        );
        assert!(
            namen
                .iter()
                .filter(|n| n.contains("fuellen") || n.contains("SCHLUSSWORT"))
                .count()
                >= 2,
            "der Absatz füllt mehr als eine Zeile"
        );
        assert!(namen.iter().any(|n| n.starts_with("Eltern: probe_kiste")));

        // 5) „Leeren": die Tür leert den Katalog, das Blatt wählt sich aus.
        for inp in [true, false] {
            let mut klick = input();
            klick.pressed = inp;
            klick.released = !inp;
            klick.pointer = Some([leeren_r.x + leeren_w * 0.5, leeren_r.y + row * 0.5]);
            malen(&klick, &mut pst);
        }
        assert_eq!(treffer(), 0, "der Katalog ist leer");
        assert_eq!(pst.api_gewaehlt, None, "ohne Katalog gibt es kein Blatt");
        let namen = malen(&input(), &mut pst);
        assert!(namen
            .iter()
            .any(|n| n == "Keine Treffer — Filter leeren oder Dump laden"));
        let _ = std::fs::remove_file(&pfad);
    }

    /// M8 Editor-Häutung: Die Szenen-Zeile des `anim`-Presets zeigt die
    /// Projekt-Animationen, und ein Klick darauf bindet die Häut über die
    /// Capability — Panel ⇄ Registry, kein Direktzugriff. Ein leeres
    /// Projekt lässt die Zeile fehlen (Lineal-Orte wandern nicht).
    #[test]
    fn szenenzeile_der_timeline_bindet_ueber_capability() {
        use crate::project::ProjectDoc;
        use re_core::animation::{Animation, ChannelPath, Interpolation, KeyValue, Space, Target};
        use re_core::id::{AnimationId, MeshId, SkeletonId};
        use re_core::mesh::{Mesh, Skin};
        use re_core::project::Project;
        use re_core::skeleton::Skeleton;
        use re_core::transform::Transform;

        let preset = Preset::embedded("anim").expect("anim-Preset");
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(
            ctx.call("anim.scene", json!({})).unwrap()["häute"]
                .as_array()
                .unwrap()
                .len(),
            0,
            "leeres Projekt: keine Häute"
        );
        // Projekt mit einer Haut und einer Animation.
        let mut p = Project::new("geladen");
        let mut skel = Skeleton::new("figur");
        skel.add_joint("root", None, Transform::default());
        skel.add_joint("arm", Some(0), Transform::default());
        p.library.skeletons.insert(SkeletonId(3), skel);
        let mut winken = Animation::new("winken");
        let mut arm = re_core::animation::Channel {
            target: Target::Joint("arm".into()),
            path: ChannelPath::Rotation,
            interpolation: Interpolation::Linear,
            space: Space::Absolute,
            keys: Vec::new(),
        };
        arm.set_key(0.0, KeyValue::Quat([0.0, 0.0, 0.0, 1.0]));
        arm.set_key(1.0, KeyValue::Quat([0.0, 0.0, 0.6, 0.8]));
        winken.channels.push(arm);
        p.library.animations.insert(AnimationId(2), winken);
        p.library.meshes.insert(
            MeshId(1),
            Mesh {
                name: "körper".into(),
                skin: Some(Skin {
                    skeleton: SkeletonId(3),
                    joints: Vec::new(),
                    weights: Vec::new(),
                }),
                ..Default::default()
            },
        );
        *ctx.project.lock().unwrap() = ProjectDoc {
            project: Some(p),
            path: None,
            dirty: false,
        };
        let übersicht = ctx.call("anim.scene", json!({})).unwrap();
        assert_eq!(
            übersicht["häute"].as_array().unwrap().len(),
            1,
            "geladenes Projekt: eine Haut"
        );

        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let inp = input();
        let chrome = theme.metrics.row_h * 2.0 + 4.0;
        let dock = Rect::new(0.0, chrome, 1280.0, 720.0 - chrome - theme.metrics.row_h);
        let placements = dock_layout(
            &preset.manifest.dock,
            dock,
            theme.metrics.tab_h,
            theme.metrics.splitter,
        );
        let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
        for pl in &placements {
            draw_panel(&mut ui, pl, theme, &atlas, &inp, &ctx, &mut pst);
        }
        ui.end();
        assert!(!ui.draw.cmds().is_empty(), "Draw-List ist leer");
        let tl = placements
            .iter()
            .find(|p| p.panel == "timeline")
            .expect("Timeline-Panel im anim-Preset");

        // Klick auf den ersten Szenen-Knopf („winken"): Die Haut muss
        // gebunden werden — der Weg führt über anim.scene.import.
        let pad = theme.metrics.pad;
        let row = theme.metrics.row_h;
        let body = Rect::new(
            tl.rect.x,
            tl.rect.y + row,
            tl.rect.w,
            (tl.rect.h - row).max(0.0),
        );
        let sy = body.y + pad + row + pad * 0.5;
        let vorlabel = theme.label("timeline.scene");
        let knopf_x = body.x + pad + atlas.measure(0, vorlabel, 0.0)[0] + pad + 4.0;
        let mut klick = input();
        // Der Bausatz feuert auf der Loslass-Kante — ein Beweis-Frame
        // mit Pressung *und* Loslass an Ort und Stelle genügt.
        klick.pressed = true;
        klick.released = true;
        klick.pointer = Some([knopf_x, sy + row * 0.5]);
        let mut ui2 = Ui::new(area, theme, &atlas, None, &mut state, &klick);
        for pl in &placements {
            draw_panel(&mut ui2, pl, theme, &atlas, &klick, &ctx, &mut pst);
        }
        ui2.end();
        let zustand = ctx.call("anim.get", json!({})).unwrap();
        assert_eq!(
            zustand["skin_bind"],
            serde_json::json!(3),
            "Szenen-Klick muss die Haut binden"
        );
    }

    // ── M15-2: Verwaltungszeile der Bibliothek ──────────────────────

    #[test]
    fn verwaltungszeile_oeffnet_umbenennt_dupliziert_klickend() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ordner = std::env::temp_dir().join(format!("re-m152-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        let ctx = EditorContext::new_gebootet_mit_workspace(
            Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        );
        // Zwei Folgen durch die Tueren: demo→intro, leer→outro.
        ctx.call("seq.demo", json!({})).unwrap();
        ctx.call("seq.lib.save", json!({ "name": "intro" }))
            .unwrap();
        ctx.call("seq.lib.new", json!({ "name": "outro" })).unwrap();
        ctx.call("seq.lib.save", json!({})).unwrap();

        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let pl = PanelPlacement {
            panel: "seq".into(),
            rect: Rect::new(0.0, 0.0, 560.0, 380.0),
            tabs: vec![],
        };
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let inp = input();
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_panel(&mut ui, &pl, theme, &atlas, &inp, &ctx, &mut pst);
            ui.end();
            assert!(!ui.draw.cmds().is_empty(), "Draw-List ist leer");
        }

        let pad = theme.metrics.pad;
        let row = theme.metrics.row_h;
        // Geometrie wie in draw_seq: body unter dem Titelstreifen,
        // bib2_y die Verwaltungszeile; Klick mittig in ihre Zeile.
        let body = Rect::new(pl.rect.x, pl.rect.y + row, pl.rect.w, pl.rect.h - row);
        let ay = body.y + pad;
        let bib_y = ay + row + pad * 0.5;
        let bib2_y = bib_y + row + pad * 0.5;
        let mittig = bib2_y + row * 0.5;

        // Erster Eintrag ("intro") — der Klick oeffnet durch seq.lib.open.
        // Der Knopf feuert auf der Loslass-Kante — ein Frame mit
        // Pressung und Loslass an Ort und Stelle genuegt.
        let w_intro = atlas.measure(0, "intro", 0.0)[0] + pad * 2.0;
        let mut klick = input();
        klick.pressed = true;
        klick.released = true;
        klick.pointer = Some([body.x + pad + w_intro * 0.5, mittig]);
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &klick);
            draw_panel(&mut ui, &pl, theme, &atlas, &klick, &ctx, &mut pst);
            ui.end();
        }
        assert_eq!(
            ctx.call("seq.lib.list", json!({})).unwrap()["aktiv"],
            json!("intro"),
            "Eintrag-Klick muss die Folge oeffnen"
        );

        // Umbenennen: Zielname im Namensfeld, Quelle ist die aktive Folge.
        let dup_l = theme.label("seq.lib.duplizieren").to_string();
        let um_l = theme.label("seq.lib.umbenennen").to_string();
        let dup_w = atlas.measure(0, &dup_l, 0.0)[0] + pad * 2.0;
        let um_w = atlas.measure(0, &um_l, 0.0)[0] + pad * 2.0;
        let dup_x = body.right() - pad - dup_w;
        let um_x = dup_x - pad * 0.5 - um_w;
        pst.seq_lib_name = "kapitel-1".into();
        let mut klick = input();
        klick.pressed = true;
        klick.released = true;
        klick.pointer = Some([um_x + um_w * 0.5, mittig]);
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &klick);
            draw_panel(&mut ui, &pl, theme, &atlas, &klick, &ctx, &mut pst);
            ui.end();
        }
        let liste = ctx.call("seq.lib.list", json!({})).unwrap();
        let namen: Vec<&str> = liste["sequenzen"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert!(
            namen.contains(&"kapitel-1") && !namen.contains(&"intro"),
            "{namen:?}"
        );
        assert_eq!(
            liste["aktiv"],
            json!("kapitel-1"),
            "die Aktive folgt dem Namen"
        );

        // Duplizieren: aktive Folge, Ziel aus dem Feld — Aktive bleibt.
        pst.seq_lib_name = "kapitel-1-kopie".into();
        let mut klick = input();
        klick.pressed = true;
        klick.released = true;
        klick.pointer = Some([dup_x + dup_w * 0.5, mittig]);
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &klick);
            draw_panel(&mut ui, &pl, theme, &atlas, &klick, &ctx, &mut pst);
            ui.end();
        }
        let liste = ctx.call("seq.lib.list", json!({})).unwrap();
        let namen: Vec<&str> = liste["sequenzen"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert!(namen.contains(&"kapitel-1-kopie"), "{namen:?}");
        assert_eq!(
            liste["aktiv"],
            json!("kapitel-1"),
            "Kopieren laesst die Aktive in Ruhe"
        );
        let _ = std::fs::remove_dir_all(&ordner);
    }

    // ── M15-6: Regie-Zeile ───────────────────────────────────────────

    #[test]
    fn regiezeile_klickt_dieselbe_tuer_wie_die_agentin() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        // Ohne Provider muss der Klick die Tuer ehrlich scheitern
        // lassen — das Protokoll beweist, dass das Panel durch genau
        // die seq.ai.direct-Tuer geht wie die Agentin.
        let ctx = EditorContext::new(Vec3::ZERO);
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let pl = PanelPlacement {
            panel: "seq".into(),
            rect: Rect::new(0.0, 0.0, 560.0, 380.0),
            tabs: vec![],
        };
        let mut state = UiState::default();
        let mut pst = PanelState {
            seq_regie: "Ein Drohnenflug naehert sich einem Turm.".to_string(),
            ..PanelState::default()
        };
        let inp = input();
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_panel(&mut ui, &pl, theme, &atlas, &inp, &ctx, &mut pst);
            ui.end();
        }
        let pad = theme.metrics.pad;
        let row = theme.metrics.row_h;
        let body = Rect::new(pl.rect.x, pl.rect.y + row, pl.rect.w, pl.rect.h - row);
        let regie_y = body.bottom() - pad - row;
        let kn_l = theme.label("seq.regie.knopf");
        let kn_w = atlas.measure(0, kn_l, 0.0)[0] + pad * 2.0;
        let mut klick = input();
        klick.pressed = true;
        klick.released = true;
        klick.pointer = Some([body.right() - pad - kn_w * 0.5, regie_y + row * 0.5]);
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &klick);
            draw_panel(&mut ui, &pl, theme, &atlas, &klick, &ctx, &mut pst);
            ui.end();
        }
        assert!(
            pst.log.iter().any(|l| l.contains("seq.ai.direct FEHLER")),
            "{:?}",
            pst.log
        );
        assert!(
            pst.log.iter().any(|l| l.contains("kein Provider")),
            "die Tuer muss ehrlich ihren Grund melden: {:?}",
            pst.log
        );
    }

    /// Vollständiger Preset-Aufbau: Manifest → Platzierungen → alle
    /// Panels gemalt (CPU-Referenz). Beweist, dass das default-Preset
    /// rendert, ohne ein Fenster zu öffnen.
    #[test]
    fn default_preset_malt_alle_panels() {
        let preset = Preset::embedded_default();
        let ctx = EditorContext::new(Vec3::ZERO);
        preset
            .manifest
            .validate_against(|c| ctx.has(c))
            .expect("Manifest-Bindings");
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let inp = input();

        let chrome = theme.metrics.row_h * 2.0 + 4.0;
        let dock = Rect::new(0.0, chrome, 1280.0, 720.0 - chrome - theme.metrics.row_h);
        let placements = dock_layout(
            &preset.manifest.dock,
            dock,
            theme.metrics.tab_h,
            theme.metrics.splitter,
        );
        assert_eq!(
            placements.len(),
            4,
            "vier Dock-Zellen (Tab-Gruppe zählt eine aktive)"
        );

        let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
        for pl in &placements {
            draw_panel(&mut ui, pl, theme, &atlas, &inp, &ctx, &mut pst);
        }
        ui.end();
        assert!(!ui.draw.cmds().is_empty(), "Draw-List ist leer");
        // Nichts darf außerhalb des Fensters malen: alle Pfade durch
        // push_clip abgesichert — hier genügt der Befund nicht-leer.
    }

    #[test]
    fn konsole_fuehrt_kommandozeile_als_capability_call() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut st = PanelState::default();
        exec_line(&ctx, &mut st, "project.new {\"name\":\"Konsole\"}");
        assert!(
            st.log.iter().any(|l| l.contains("project.new")),
            "{:?}",
            st.log
        );
        let info = ctx.call("project.info", json!({})).unwrap();
        assert_eq!(info["name"], json!("Konsole"));
        // Müll wird abgewiesen, ohne zu paniken.
        exec_line(&ctx, &mut st, "project.new {kein json");
        assert!(st.log.iter().any(|l| l.contains("argumente")));
    }

    #[test]
    fn run_command_loggt_fehler_stattzu_crashen() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut st = PanelState::default();
        run_command(
            &ctx,
            &mut st,
            &Command {
                id: "x".into(),
                capability: "gibt.es.nicht".into(),
                args: json!({}),
                submenu: Vec::new(),
                check: None,
                separator: false,
            },
        );
        assert!(st.log.iter().any(|l| l.contains("FEHLER")));
    }

    #[test]
    fn dropzonen_kanten_schlagen_mitte() {
        let ps = vec![PanelPlacement {
            panel: "viewport".into(),
            rect: Rect::new(100.0, 0.0, 400.0, 300.0),
            tabs: vec![],
        }];
        let zones = drop_zones(&ps, "console");
        assert!(
            !zones.iter().any(|(_, t, _)| t == "console"),
            "eigenes Panel hat keine Zonen"
        );
        let hit = drop_target_at(&zones, [110.0, 150.0]).expect("linker Randstreifen");
        assert_eq!(hit.2, DockEdge::Left);
        let hit = drop_target_at(&zones, [300.0, 150.0]).expect("Flächenmitte");
        assert_eq!(hit.2, DockEdge::Center);
        assert!(
            drop_target_at(&zones, [10.0, 10.0]).is_none(),
            "außerhalb ist kein Ziel"
        );
    }

    #[test]
    fn patched_value_setzt_blatt_und_laesst_rest() {
        let wert = json!({ "translation": [1.0, 2.0, 3.0], "rotation": [0.0, 0.0, 0.0, 1.0] });
        let p = patched_value(&wert, "translation[1]", "2.5", false);
        assert_eq!(p["translation"][1], json!(2.5));
        assert_eq!(p["translation"][2], json!(3.0), "Nachbarn bleiben");
        assert_eq!(p["rotation"][3], json!(1.0), "andere Schlüssel bleiben");
        let i = patched_value(&json!({ "energie": 40 }), "energie", "40.7", true);
        assert_eq!(i["energie"], json!(41), "integer-Blatt rundet");
    }

    /// Transform-Header aufklappen, dann das erste Zahlenblatt am Namen
    /// scrubben — die Welt muss sich über die Capability geändert haben.
    #[test]
    fn inspektor_scrubbt_zahlenblatt_ueber_capability() {
        use re_core::transform::Transform;
        let ctx = EditorContext::new(Vec3::ZERO);
        let id = {
            let mut w = ctx.world.lock().unwrap();
            let ent = w.spawn();
            w.insert(
                ent,
                Transform {
                    translation: [1.0, 0.0, 0.0],
                    ..Default::default()
                },
            );
            ent.index()
        };
        let vorher = ctx
            .call(
                "ecs.entity.get",
                json!({ "entity": id, "component": "Transform" }),
            )
            .unwrap()["wert"]
            .clone();

        let a = atlas();
        let t = Theme::default();
        let row = t.metrics.row_h;
        let pad = t.metrics.pad;
        let line_h = a.measure(0, "Ag", 0.0)[1];
        let pl = PanelPlacement {
            panel: "inspector".into(),
            rect: Rect::new(0.0, 0.0, 300.0, 400.0),
            tabs: vec![],
        };
        let mut st = UiState::default();
        let mut pst = PanelState {
            selected: Some(id),
            ..Default::default()
        };
        // body = unten am Titelstreifen; über den Komponenten sitzt die
        // Entity-Kopfzeile (Kiste UE3), dann der offene Komponenten-Header.
        // Die Blätter laufen in JSON-Schlüsselreihenfolge (sortiert):
        // rotation(4), scale(3), translation(3) — translation[0] ist
        // die 8. Zeile.
        let zeilen_start = row + pad + line_h + row;
        let ziel_y = zeilen_start + 7.0 * (row + 2.0) + row * 0.5;
        let frame = |pointer: Option<[f32; 2]>,
                     pressed: bool,
                     released: bool,
                     st: &mut UiState,
                     pst: &mut PanelState| {
            let i = UiInput {
                pointer,
                pressed,
                released,
                ..Default::default()
            };
            let mut ui = Ui::new(Rect::new(0.0, 0.0, 300.0, 400.0), &t, &a, None, st, &i);
            draw_inspector(&mut ui, &pl, &t, &a, &ctx, pst);
            ui.end();
        };
        // Komponenten-Header sind offen per Vorgabe — direkt ans Blatt.
        // Ziehen am Namen des ersten Zahlenblatts: 30 px nach rechts.
        frame(Some([40.0, ziel_y]), true, false, &mut st, &mut pst);
        frame(Some([60.0, ziel_y]), false, false, &mut st, &mut pst);
        frame(Some([70.0, ziel_y]), false, false, &mut st, &mut pst);
        let (chip, anker) = pst.scrub.clone().expect("Wert-Kästchen läuft mit");
        assert!(anker[1] > ziel_y, "Kästchen-Anker sitzt unter der Zeile");
        assert!(
            chip.trim().parse::<f64>().is_ok(),
            "Kästchen zeigt eine Zahl: {chip}"
        );
        frame(Some([70.0, ziel_y]), false, true, &mut st, &mut pst);

        let nachher = ctx
            .call(
                "ecs.entity.get",
                json!({ "entity": id, "component": "Transform" }),
            )
            .unwrap()["wert"]
            .clone();
        assert_ne!(
            vorher, nachher,
            "Scrubben muss die Welt über die Capability ändern"
        );
        assert!(pst.scrub.is_none(), "nach dem Loslass kein Chip mehr");

        // Kiste UE3: Weicht der Wert von der Vorgabe ab, sitzt rechts
        // vom Label der Reset-Pfeil — ein Klick schreibt das Blatt über
        // dieselbe Tür zurück, die auch die Agentin nähme.
        let label_w = (300.0f32 * 0.45).max(70.0);
        let pfeil_x = 4.0 + (label_w - 6.0 - 20.0).max(30.0) + 3.0 + 7.0;
        frame(Some([pfeil_x, ziel_y]), true, true, &mut st, &mut pst);
        let nach_reset = ctx
            .call(
                "ecs.entity.get",
                json!({ "entity": id, "component": "Transform" }),
            )
            .unwrap()["wert"]["translation"][0]
            .clone();
        assert_eq!(
            nach_reset,
            json!(0.0),
            "Reset-Pfeil schreibt die Vorgabe zurück"
        );
    }

    /// Kiste UE4: Place Actors stellt Grundformen über dieselbe Tür
    /// (`scene.grundform`) ins Blatt, die auch die Agentin näme — und
    /// der Suchfilter blendet die anderen Klassen aus.
    #[test]
    fn place_actors_klick_stellt_grundform_und_filtert() {
        let ctx = EditorContext::new(Vec3::ZERO);
        ctx.call("project.new", json!({ "name": "platz" }))
            .expect("projekt");
        let knoten = |ctx: &EditorContext| {
            ctx.call("project.info", json!({})).unwrap()["knoten"]
                .as_u64()
                .unwrap()
        };
        let vorher = knoten(&ctx);

        let a = atlas();
        let t = Theme::default();
        let row = t.metrics.row_h;
        let pad = t.metrics.pad;
        let pl = PanelPlacement {
            panel: "place".into(),
            rect: Rect::new(0.0, 0.0, 220.0, 400.0),
            tabs: vec![],
        };
        let mut st = UiState::default();
        let mut pst = PanelState::default();
        let klick = |x: f32, y: f32| UiInput {
            pointer: Some([x, y]),
            pressed: true,
            released: true,
            ..input()
        };
        // Zeilenanfang: unter Titel (row) + Suchfeld (row*0.9 + 5).
        let liste_y = row + pad * 0.5 + row * 0.9 + 5.0;
        let zeile = |i: usize| liste_y + i as f32 * (row + 2.0) + row * 0.5;
        // Zweite Klasse = Kugel.
        let inp = klick(110.0, zeile(1));
        let mut ui = Ui::new(
            Rect::new(0.0, 0.0, 220.0, 400.0),
            &t,
            &a,
            None,
            &mut st,
            &inp,
        );
        draw_place_actors(&mut ui, &pl, &t, &a, &ctx, &mut pst);
        ui.end();
        assert_eq!(knoten(&ctx), vorher + 1, "Klick stellt eine Grundform");
        assert!(
            pst.log.iter().any(|l| l.contains("place sphere")),
            "Konsole meldet den Spawn: {:?}",
            pst.log.last()
        );

        // Filter "zapfen": keine Klasse trifft, ein Klick stellt nichts.
        let vorher = knoten(&ctx);
        pst.pla_suche = "zapfen".into();
        let inp = klick(110.0, zeile(0));
        let mut ui = Ui::new(
            Rect::new(0.0, 0.0, 220.0, 400.0),
            &t,
            &a,
            None,
            &mut st,
            &inp,
        );
        draw_place_actors(&mut ui, &pl, &t, &a, &ctx, &mut pst);
        ui.end();
        assert_eq!(knoten(&ctx), vorher, "Filter ohne Treffer stellt nichts");
        // Filter "kugel": nur diese Klasse bleibt — ihr Klick stellt.
        pst.pla_suche = "kugel".into();
        let inp = klick(110.0, zeile(0));
        let mut ui = Ui::new(
            Rect::new(0.0, 0.0, 220.0, 400.0),
            &t,
            &a,
            None,
            &mut st,
            &inp,
        );
        draw_place_actors(&mut ui, &pl, &t, &a, &ctx, &mut pst);
        ui.end();
        assert_eq!(knoten(&ctx), vorher + 1, "Trefferzeile stellt die Kugel");
    }

    /// Kiste UE4: Der Content Browser liest die Bibliothek über
    /// `asset.liste` und stellt ein Modell per Klick über `scene.spawn`
    /// ins Blatt; ohne Projekt bleibt es beim ehrlichen Hinweis.
    #[test]
    fn content_browser_listet_bibliothek_und_spawn_klickt() {
        // Ohne Projekt: ehrlicher Hinweis, kein Spawn, kein Panic.
        let ctx = EditorContext::new(Vec3::ZERO);
        let a = atlas();
        let t = Theme::default();
        let row = t.metrics.row_h;
        let pad = t.metrics.pad;
        let pl = PanelPlacement {
            panel: "content".into(),
            rect: Rect::new(0.0, 0.0, 320.0, 400.0),
            tabs: vec![],
        };
        let mut st = UiState::default();
        let mut pst = PanelState::default();
        let frame = |x: f32, y: f32, st: &mut UiState, pst: &mut PanelState| {
            let inp = UiInput {
                pointer: Some([x, y]),
                pressed: true,
                released: true,
                ..input()
            };
            let mut ui = Ui::new(Rect::new(0.0, 0.0, 320.0, 400.0), &t, &a, None, st, &inp);
            draw_content_browser(&mut ui, &pl, &t, &a, &ctx, pst);
            ui.end();
        };
        frame(160.0, row + pad, &mut st, &mut pst);
        assert!(pst.log.is_empty(), "ohne Projekt läuft kein Spawn");

        // Mit Projekt und einem Bibliotheks-Mesh: die erste Modell-
        // zeile liegt unter Titel + Suchfeld + "Modelle"-Überschrift.
        ctx.call("project.new", json!({ "name": "kur" }))
            .expect("projekt");
        ctx.call("scene.grundform", json!({ "art": "box" }))
            .expect("grundform");
        let knoten = ctx.call("project.info", json!({})).unwrap()["knoten"]
            .as_u64()
            .unwrap();
        let lin = a.measure(0, "Ag", 0.0)[1];
        let erste_zeile = row + pad * 0.5 + row * 0.9 + 5.0 + lin + 2.0 + row * 0.5;
        frame(160.0, erste_zeile, &mut st, &mut pst);
        assert_eq!(
            ctx.call("project.info", json!({})).unwrap()["knoten"]
                .as_u64()
                .unwrap(),
            knoten + 1,
            "Modell-Klick stellt das Mesh ins Blatt"
        );
        assert!(pst.log.iter().any(|l| l.contains("spawn #")));
    }

    /// VFX-Preset (M8 Box C): Manifest bindet an `vfx.*`, das Panel
    /// malt den Beispielgraphen mit Kanten, und die Vorschau läuft.
    /// Mit `RE_VFX_PNG=out.png` entsteht ein Raster-Beweis (1280×800).
    #[test]
    fn vfx_preset_malt_graph_und_kanten() {
        let preset = Preset::embedded("vfx").expect("vfx-Preset");
        let ctx = EditorContext::new(Vec3::ZERO);
        preset
            .manifest
            .validate_against(|c| ctx.has(c))
            .expect("vfx-Manifest-Bindings");
        // Beispielgraph: Brunnen → Schwerkraft → Größen-Rampe.
        let e = ctx
            .call("vfx.node.add", json!({ "typ": "emit", "burst": 12 }))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let g = ctx
            .call("vfx.node.add", json!({ "typ": "gravity" }))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let r = ctx
            .call(
                "vfx.node.add",
                json!({ "typ": "size_ramp", "keys": [[0.0, 1.0], [1.0, 0.1]] }),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        ctx.call("vfx.link", json!({ "from": e, "to": g })).unwrap();
        ctx.call("vfx.link", json!({ "from": g, "to": r })).unwrap();
        ctx.call("vfx.play", json!({})).unwrap();
        for _ in 0..20 {
            ctx.call("vfx.step", json!({ "dt": 1.0 / 60.0 })).unwrap();
        }

        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let inp = input();
        let chrome = theme.metrics.row_h * 2.0 + 4.0;
        let dock = Rect::new(0.0, chrome, 1280.0, 800.0 - chrome - theme.metrics.row_h);
        let placements = dock_layout(
            &preset.manifest.dock,
            dock,
            theme.metrics.tab_h,
            theme.metrics.splitter,
        );
        assert_eq!(placements.len(), 4);
        assert!(
            placements.iter().any(|p| p.panel == "vfx"),
            "vfx-Panel ist die aktive Tab-Zelle"
        );
        let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
        for pl in &placements {
            draw_panel(&mut ui, pl, theme, &atlas, &inp, &ctx, &mut pst);
        }
        ui.end();
        assert!(!ui.draw.cmds().is_empty(), "Draw-List ist leer");

        if let Ok(out) = std::env::var("RE_VFX_PNG") {
            let rgba =
                re_render::rasterize(&ui.draw, Some(&atlas), 1280, 800, theme.colors.background);
            let img = image::RgbaImage::from_raw(1280, 800, rgba).expect("puffer");
            img.save(&out).expect("PNG");
        }
    }

    /// M16 Kiste 9: Ein Klick auf „Kugel" in der Prop-Kit-Zeile muss
    /// dasselbe im Blatt anlegen wie der Tür Ruf der Agentin — beide
    /// gehen durch scene.grundform und stellen auf den Reliefboden.
    #[test]
    fn prop_kasten_klickt_dieselbe_tuer_wie_die_agentin() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ordner = std::env::temp_dir().join(format!("re-box9-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        let ctx = EditorContext::new_gebootet_mit_workspace(
            Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        );
        ctx.call("project.new", json!({ "name": "Kasten" }))
            .unwrap();

        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let mut state = UiState::default();
        let mut puffer = SettingsPuffer::default();
        // Fenstergeometrie wie in draw_settings_window.
        let w = (area.w * 0.62).clamp(360.0, 620.0).min(area.w - 24.0);
        let h = (area.h * 0.72).clamp(280.0, 520.0).min(area.h - 24.0);
        let win = Rect::new(
            area.x + (area.w - w) * 0.5,
            area.y + (area.h - h) * 0.5,
            w,
            h,
        );
        let pad = theme.metrics.pad;
        let row = theme.metrics.row_h;
        // Knopfgeometrie: der zweite Knopf („Kugel") — dieselbe Formel
        // wie in der Zeilenfunktion selbst.
        let bw_kugel_nachbar = atlas.measure(0, "Würfel", 0.0)[0] + pad * 2.0;
        let bw_kugel = atlas.measure(0, "Kugel", 0.0)[0] + pad * 2.0;
        let ky = 240.0;
        let kx = win.x + pad + bw_kugel_nachbar + pad * 0.5;
        let mut klick = input();
        klick.pressed = true;
        klick.released = true;
        klick.pointer = Some([kx + bw_kugel * 0.5, ky + row * 0.5]);
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &klick);
            grundformen_zeile(&mut ui, &atlas, theme, &ctx, &mut puffer, win, ky);
            ui.end();
        }
        assert!(
            puffer.meldung.starts_with("grundform →"),
            "Knopf-Klick muss melden: {}",
            puffer.meldung
        );
        assert_eq!(
            ctx.call("project.info", json!({})).unwrap()["knoten"],
            json!(1)
        );
        // Die Parität: derselbe Ruf über die Tür, von der Agentin gewählt,
        // legt das zweite gleichartige Stück ins Blatt.
        let agentin = ctx
            .call(
                "scene.grundform",
                json!({ "art": "sphere", "masse": 0.5, "auf_boden": true }),
            )
            .unwrap();
        assert_eq!(agentin["name"], json!("sphere"));
        assert_eq!(
            ctx.call("project.info", json!({})).unwrap()["knoten"],
            json!(2)
        );
        // Der Klick rief genau diese Tür: die Meldung trägt ihre Antwort,
        // keinen Fehlerpfad.
        assert!(
            puffer.meldung.contains("ok") && !puffer.meldung.contains("FEHLER"),
            "Klick-Meldung: {}",
            puffer.meldung
        );
        let _ = std::fs::remove_dir_all(&ordner);
    }

    // ── Ton-Kit Kiste 4, zweiter Schlag: die Werkbank im Audio-Panel ──

    #[test]
    fn die_werkbank_backt_und_klingt_klickend() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ctx = EditorContext::new(Vec3::ZERO);
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let pl = PanelPlacement {
            panel: "audio".into(),
            rect: Rect::new(0.0, 0.0, 560.0, 480.0),
            tabs: vec![],
        };
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let inp = input();
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_panel(&mut ui, &pl, theme, &atlas, &inp, &ctx, &mut pst);
            ui.end();
            assert!(!ui.draw.cmds().is_empty(), "Draw-List ist leer");
        }

        // Geometrie wie in draw_audio: body unter dem Titelstreifen,
        // dann Aktionen, Status, KI-, Sample- und Werkbank-Zeile.
        let pad = theme.metrics.pad;
        let row = theme.metrics.row_h;
        let line_h = atlas.measure(0, "Ag", 0.0)[1];
        let body = Rect::new(pl.rect.x, pl.rect.y + row, pl.rect.w, pl.rect.h - row);
        let ay = body.y + pad;
        let stats_y = ay + row + pad * 0.5;
        let ki_y = stats_y + line_h + pad * 0.5;
        let sample_y = ki_y + row + pad * 0.5;
        let werk_y = sample_y + row + pad * 0.5;
        let liste_y = werk_y + row + pad * 0.5;
        let back_l = theme.label("audio.werkbank.backen").to_string();
        let evt_l = theme.label("audio.werkbank.event").to_string();
        let bw = atlas.measure(0, &back_l, 0.0)[0] + pad * 2.0;
        let evt_bw = atlas.measure(0, &evt_l, 0.0)[0] + pad * 2.0;
        let feld_w = (body.w - bw - evt_bw - pad * 3.0).max(60.0);
        let knopf_x = body.x + pad + feld_w + pad * 0.5;

        let mut klicke = |x: f32, y: f32, pst: &mut PanelState| {
            let mut klick = input();
            klick.pressed = true;
            klick.released = true;
            klick.pointer = Some([x, y]);
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &klick);
            draw_panel(&mut ui, &pl, theme, &atlas, &klick, &ctx, pst);
            ui.end();
        };

        // Leeres Feld: die Werkbank mahnt, die Tür ruft sie nicht.
        klicke(knopf_x + bw * 0.5, werk_y + row * 0.5, &mut pst);
        assert!(
            pst.log.iter().any(|l| l.contains("audio.sfx.set FEHLER")),
            "{:?}",
            pst.log
        );
        assert!(ctx.call("audio.get", json!({})).unwrap()["rezepte"]
            .as_array()
            .unwrap()
            .is_empty());

        // Backen: Name ins Feld, Knopf-Knopf — die Tür audio.sfx.set
        // legt das Hausrezept an, die Bank zeigt eine Zeile.
        pst.audio_werk_name = "donner".into();
        klicke(knopf_x + bw * 0.5, werk_y + row * 0.5, &mut pst);
        assert!(
            pst.log.iter().any(|l| l.contains("audio.sfx.set")),
            "{:?}",
            pst.log
        );
        assert_eq!(
            ctx.call("audio.get", json!({})).unwrap()["rezepte"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        // Rezept-Zeile: der Klick wirft sie durch audio.sfx.play live an —
        // die Stimme läuft und trägt ihren Namen.
        let sfx_y = liste_y + (row + 2.0);
        klicke(body.x + pad + 30.0, sfx_y + row * 0.5, &mut pst);
        assert!(
            pst.log.iter().any(|l| l.contains("audio.sfx.play")),
            "{:?}",
            pst.log
        );
        let get = ctx.call("audio.get", json!({})).unwrap();
        let laufende: Vec<&str> = get["laufende"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap_or_default())
            .collect();
        assert!(laufende.contains(&"donner"), "{laufende:?}");
    }

    /// Kiste UE10: Rechtsklick auf eine Outliner-Zeile öffnet das
    /// Kontext-Menü; der Klick auf „Auswählen" führt die Tat aus,
    /// ein Druck außerhalb schließt ohne Tat — alles über vorhandene
    /// Türen und Panel-Zustand.
    #[test]
    fn rechtsklick_menue_im_outliner_waehlt_und_schliesst() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ctx = EditorContext::new(Vec3::ZERO);
        let ids: Vec<u32> = {
            let mut w = ctx.world.lock().unwrap();
            ["Player", "Lager-Halle", "Sendeantenne"]
                .iter()
                .map(|name| {
                    let e = w.spawn();
                    w.insert(e, re_core::transform::Transform::default());
                    w.insert(e, crate::outliner::Name::new(*name));
                    e.index()
                })
                .collect()
        };
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let chrome = theme.metrics.row_h * 2.0 + 4.0;
        let dock = Rect::new(0.0, chrome, 1280.0, 720.0 - chrome - theme.metrics.row_h);
        let placements = dock_layout(
            &preset.manifest.dock,
            dock,
            theme.metrics.tab_h,
            theme.metrics.splitter,
        );
        let out = placements
            .iter()
            .find(|p| p.panel == "outliner")
            .expect("Outliner-Panel im ue5-Preset");
        let row = theme.metrics.row_h;
        let pad = theme.metrics.pad;
        let body = Rect::new(out.rect.x, out.rect.y + row, out.rect.w, out.rect.h - row);
        let liste_y = body.y + pad * 0.5 + row * 0.9 + 5.0;
        let zeile = |i: usize| {
            Rect::new(
                body.x,
                liste_y + i as f32 * row,
                (body.w - 5.0).max(0.0),
                row,
            )
        };
        // Ein Rahmen wie im Editor: Panel zeichnen (bei offenem Menü
        // gedämpft), dann das Menü darüber — mit demselben Roheingabe-Puls.
        let rahmen = |pst: &mut PanelState, state: &mut UiState, inp: &UiInput| {
            let gedämpft = if pst.kontext.is_some() {
                UiInput {
                    pressed: false,
                    released: false,
                    right: false,
                    ..inp.clone()
                }
            } else {
                inp.clone()
            };
            let mut ui = Ui::new(area, theme, &atlas, None, state, &gedämpft);
            draw_outliner(&mut ui, out, theme, &atlas, &ctx, pst);
            draw_kontext_menue(&mut ui, area, theme, &atlas, &ctx, pst, inp);
            ui.end();
        };
        let rechts = |p: [f32; 2]| UiInput {
            pointer: Some(p),
            right: true,
            ..input()
        };
        let druck = |p: [f32; 2]| UiInput {
            pointer: Some(p),
            pressed: true,
            ..input()
        };
        let loslass = |p: [f32; 2]| UiInput {
            pointer: Some(p),
            released: true,
            ..input()
        };
        pst.out_suche = "sende".into();
        let z = zeile(0);
        let punkt = [z.x + row + 20.0, z.y + row * 0.5];

        // Öffnen: Der Rechtsklick-Frame erzeugt das Menü und lässt es
        // stehen (`neu` schützt vor dem sofortigen Außen-Druck).
        rahmen(&mut pst, &mut state, &rechts(punkt));
        let menue = pst.kontext.clone().expect("Rechtsklick öffnet Menü");
        assert_eq!(menue.flaeche, format!("outliner/{}", ids[2]));
        assert_eq!(menue.eintraege.len(), 5);
        assert!(!menue.eintraege[1].erlaubt, "Aufheben ohne Auswahl grau");
        assert!(pst.selected.is_none(), "Öffnen allein selektiert nicht");

        // Tat: Druck auf den ersten Eintrag, Lösen im selben — die
        // Auswahl folgt wie beim Zeilenklick.
        let eintrag = [menue.x + 10.0, menue.y + 1.0 + row * 0.5];
        rahmen(&mut pst, &mut state, &druck(eintrag));
        assert_eq!(pst.kontext.as_ref().and_then(|m| m.druck), Some(0));
        rahmen(&mut pst, &mut state, &loslass(eintrag));
        assert!(pst.kontext.is_none(), "nach der Tat ist das Menü zu");
        assert_eq!(pst.selected, Some(ids[2]));
        assert_eq!(pst.log.len(), 0, "Panel-Taten protokollieren nicht");

        // Schließen ohne Tat: zweiter Rechtsklick öffnet, ein
        // Linksdruck außerhalb macht es wieder zu.
        rahmen(&mut pst, &mut state, &rechts(punkt));
        assert!(pst.kontext.is_some());
        rahmen(&mut pst, &mut state, &druck([area.x + 5.0, area.y + 5.0]));
        assert!(pst.kontext.is_none(), "Druck außerhalb schließt");
        assert_eq!(pst.selected, Some(ids[2]), "ohne Tat bleibt die Wahl");
    }

    /// Kiste UE10: Rechtsklick auf die Terrain-Karte bietet beide
    /// Masken-Formen; die gewählte Ecke spricht dieselben Felder an
    /// wie zwei Links-Klicks von Hand.
    #[test]
    fn rechtsklick_menue_auf_der_karte_setzt_rechteck_ecke() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let ordner = std::env::temp_dir().join(format!("re-kontext-karte-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        let ctx = EditorContext::new_gebootet_mit_workspace(
            Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        );
        ctx.call("project.new", json!({ "name": "welt" }))
            .expect("neues Projekt");
        ctx.call(
            "terrain.new",
            json!({ "seiten": 16, "masche": 1.0, "seed": 9, "okaven": 3, "hoehe": 4.0 }),
        )
        .expect("neues Relief");
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let pl = PanelPlacement {
            panel: "terrain".into(),
            rect: Rect::new(0.0, 0.0, 560.0, 640.0),
            tabs: vec![],
        };
        // Karten-Rechteck über die Semantic-Tür ermitteln — der
        // Maschen-Modus verschiebt das Layout, also vor jedem Klick
        // frisch holen.
        let karten_rechteck = |pst: &mut PanelState, state: &mut UiState| -> Rect {
            let inp = input();
            let mut ui = Ui::new(area, theme, &atlas, None, state, &inp);
            ui.track_semantics(true);
            draw_panel(&mut ui, &pl, theme, &atlas, &inp, &ctx, pst);
            ui.end();
            ui.take_semantics()
                .into_iter()
                .find(|n| n.id == "terrain.map")
                .map(|n| n.rect)
                .expect("Karten-Fläche")
        };
        let karte = karten_rechteck(&mut pst, &mut state);
        let mittig = [karte.x + karte.w * 0.5, karte.y + karte.h * 0.5];
        let rahmen = |pst: &mut PanelState, state: &mut UiState, inp: &UiInput| {
            let gedämpft = if pst.kontext.is_some() {
                UiInput {
                    pressed: false,
                    released: false,
                    right: false,
                    ..inp.clone()
                }
            } else {
                inp.clone()
            };
            let mut ui = Ui::new(area, theme, &atlas, None, state, &gedämpft);
            draw_panel(&mut ui, &pl, theme, &atlas, &gedämpft, &ctx, pst);
            draw_kontext_menue(&mut ui, area, theme, &atlas, &ctx, pst, inp);
            ui.end();
        };
        // Rechtsklick in der Kartenmitte: Menü mit beiden Masken-Formen.
        rahmen(
            &mut pst,
            &mut state,
            &UiInput {
                pointer: Some(mittig),
                right: true,
                ..input()
            },
        );
        let menue = pst.kontext.clone().expect("Rechtsklick öffnet Menü");
        assert_eq!(menue.flaeche, "terrain.map");
        assert_eq!(menue.eintraege.len(), 4);
        assert_eq!(pst.terrain_maske_modus, 0, "Öffnen ändert nichts");
        // Erster Eintrag: Rechteck-Ecke — Druck und Lösen.
        let eintrag = [menue.x + 10.0, menue.y + 1.0 + theme.metrics.row_h * 0.5];
        rahmen(
            &mut pst,
            &mut state,
            &UiInput {
                pointer: Some(eintrag),
                pressed: true,
                ..input()
            },
        );
        rahmen(
            &mut pst,
            &mut state,
            &UiInput {
                pointer: Some(eintrag),
                released: true,
                ..input()
            },
        );
        assert!(pst.kontext.is_none(), "nach der Tat ist das Menü zu");
        assert_eq!(pst.terrain_maske_modus, 1);
        assert_eq!(pst.terrain_rechteck_klick, 1);
        assert_eq!(
            [
                pst.terrain_rechteck[0].as_str(),
                pst.terrain_rechteck[1].as_str()
            ],
            ["8", "8"],
            "Mitte der 16er-Rasterkarte"
        );
        // Zweiter Rechtsklick weiter rechts, wieder über das Menü:
        // dieselbe Zählweise wie beim Links-Klick — zweite Ecke.
        let karte = karten_rechteck(&mut pst, &mut state);
        // Nicht auf 0.75 greifen — das traf nach dem Gewässer-Deck genau
        // eine Zellgrenze; 0.80 liegt mittig in der Zelle 12.
        let zweiter = [karte.x + karte.w * 0.80, karte.y + karte.h * 0.80];
        rahmen(
            &mut pst,
            &mut state,
            &UiInput {
                pointer: Some(zweiter),
                right: true,
                ..input()
            },
        );
        let menue = pst.kontext.clone().expect("erneut offen");
        let eintrag = [menue.x + 10.0, menue.y + 1.0 + theme.metrics.row_h * 0.5];
        rahmen(
            &mut pst,
            &mut state,
            &UiInput {
                pointer: Some(eintrag),
                pressed: true,
                ..input()
            },
        );
        rahmen(
            &mut pst,
            &mut state,
            &UiInput {
                pointer: Some(eintrag),
                released: true,
                ..input()
            },
        );
        assert_eq!(pst.terrain_rechteck_klick, 2);
        assert_eq!(
            [
                pst.terrain_rechteck[2].as_str(),
                pst.terrain_rechteck[3].as_str()
            ],
            ["12", "12"]
        );
        let _ = std::fs::remove_dir_all(&ordner);
    }

    // ── Kiste UE11: Meer-Werkbank ──────────────────────────────────────

    /// Kontext im vollen Aufbau — die Meertueren leben erst mit den
    /// Plugins, das einfache `new` kennt sie nicht.
    fn meer_welt() -> (EditorContext, std::path::PathBuf) {
        // Der Zaehler haelt jede Einladung in ihrem eigenen Ordner — die
        // Tests laufen auf Threads desselben Prozesses, und ein Spaht-
        // Schreibender darf nicht den Ordner eines schon fertigen treffen.
        static MEER_NUM: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let ordner = std::env::temp_dir().join(format!(
            "re-meer-panel-{}-{}",
            std::process::id(),
            MEER_NUM.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        let ctx = EditorContext::new_gebootet_mit_workspace(
            Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        );
        (ctx, ordner)
    }

    fn meer_pl() -> PanelPlacement {
        PanelPlacement {
            panel: "meer".into(),
            rect: Rect::new(0.0, 0.0, 320.0, 480.0),
            tabs: vec![],
        }
    }

    /// Kiste UE11: die Werkbank deckt jede Meertuer — und nur diese.
    /// Die Tabelle gegen die Registry, der gemalte Plan gegen beide.
    #[test]
    fn meer_werkbank_deeckt_alle_meertueren() {
        let (ctx, ordner) = meer_welt();
        let offen: std::collections::BTreeSet<String> = ctx
            .capabilities
            .names()
            .into_iter()
            .filter(|n| n.starts_with("meer."))
            .collect();
        let oben: std::collections::BTreeSet<String> =
            MEER_ZEILEN.iter().map(|z| z.tuer.to_string()).collect();
        assert_eq!(
            oben, offen,
            "Tabelle und Registry divergieren bei den Meer-Türen"
        );
        let plan = meer_plan(&ctx);
        let knopfe: Vec<&str> = plan
            .iter()
            .filter_map(|p| match p {
                WerkbankPunkt::Knopf(t) => Some(*t),
                _ => None,
            })
            .collect();
        assert_eq!(
            knopfe.len(),
            MEER_ZEILEN.len(),
            "jede Tür hat genau einen Knopf"
        );
        let felder: Vec<String> = plan
            .iter()
            .filter_map(|p| match p {
                WerkbankPunkt::Feld(f) | WerkbankPunkt::Schalter(f) => Some(f.clone()),
                _ => None,
            })
            .collect();
        for z in MEER_ZEILEN {
            let spec = ctx
                .capabilities
                .specs()
                .into_iter()
                .find(|s| s.name == z.tuer)
                .expect("Meertuer existiert");
            for feld in spec.params["felder"]
                .as_object()
                .expect("Feldobjekt")
                .keys()
            {
                if !MEER_BLOCKE.contains(&feld.as_str()) {
                    assert!(
                        felder.contains(feld),
                        "Feld {feld} der Tür {} fehlt im Plan",
                        z.tuer
                    );
                }
            }
        }
        assert!(
            !felder.iter().any(|f| MEER_BLOCKE.contains(&f.as_str())),
            "Block-Felder nie im Plan"
        );
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE11: jede Tuer kommt mit leeren Gaben durch oder meldet
    /// Pflicht-Parameter — und mit passenden Werten dazu tut sie durch.
    /// Das Panel darf also leere Felder weglassen: eine fehlende
    /// Vorgabe wird zum ehrlichen, lesbaren Fehler.
    #[test]
    fn jede_meertuer_raeumt_leere_gaben_ein() {
        // Wert-Leiter fuer gemeldete Pflicht-Zahlen: Ziele wie
        // "zwischen 5 und 35" treffen spaetestens den dritten Tritt.
        const LEITER: [f64; 4] = [1.0, 10.0, 20.0, 0.5];
        let (ctx, ordner) = meer_welt();
        for z in MEER_ZEILEN {
            let mut arg = serde_json::Map::new();
            let mut letzter = String::new();
            let mut tritt = 0usize;
            for _ in 0..16 {
                match ctx.call(z.tuer, Value::Object(arg.clone())) {
                    Ok(_) => break,
                    Err(e) => {
                        // Name des Fehlenden: gemeldeter Parameter oder
                        // der erste wie ein Feldname aussehende
                        // Einzel-Anfuehrungs-Text ("'start' braucht
                        // zwei Zahlen" — Tuer-Namen haben einen Punkt).
                        let gemeldet = e
                            .find("Parameter '")
                            .map(|wo| &e[wo + 11..])
                            .and_then(|s| s.split('\'').next())
                            .or_else(|| {
                                e.split('\'').skip(1).find(|n| {
                                    !n.is_empty()
                                        && n.len() < 24
                                        && !n.contains('.')
                                        && n.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                                })
                            })
                            .map(str::to_string);
                        // Gemeldeter Name, sonst der zuletzt angebotene
                        // (Range-Fehler nennen den Parameter frei Text).
                        let name = match gemeldet {
                            Some(n) => n,
                            None if !letzter.is_empty() => letzter.clone(),
                            None => {
                                panic!("{}: kein Halte im Fehler {e}", z.tuer)
                            }
                        };
                        if name != letzter {
                            tritt = 0;
                            letzter = name.clone();
                        } else {
                            tritt += 1;
                        }
                        if tritt >= LEITER.len() {
                            panic!("{}: {name} auf vier Tritten dicht nicht: {e}", z.tuer);
                        }
                        let gabe = if name == "hoehen" {
                            arg.insert("kanten".into(), json!(2));
                            json!([0.2, 0.5, 0.4, 0.1])
                        } else if e.contains("zwei Zahlen")
                            || matches!(
                                name.as_str(),
                                "wind" | "seewaerts" | "wellenrichtung" | "wandnormal"
                            )
                        {
                            json!([0.2, 0.5])
                        } else if MEER_LISTEN.contains(&name.as_str()) {
                            json!([0.2, 0.5, 0.4])
                        } else {
                            json!(LEITER[tritt])
                        };
                        arg.insert(name, gabe);
                    }
                }
            }
            ctx.call(z.tuer, Value::Object(arg))
                .unwrap_or_else(|e| panic!("{} auch mit Gaben dicht nicht: {e}", z.tuer));
        }
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE11: Feldtext wird Tuer-Gabe — Zahl bleibt Zahl (auch 0),
    /// Same darf ein Wort sein, Listen werden Zahlenfelder, leere
    /// Felder und Block-Strukturen werden nie gesendet, und ein
    /// unlesbares Feld meldet sich, statt still zu verschwinden.
    #[test]
    fn meer_felder_werden_tuergaben() {
        let (ctx, ordner) = meer_welt();
        let mut st = PanelState::default();
        st.meer_felder.insert("kanten".into(), "9".into());
        st.meer_felder.insert("samen".into(), "777".into());
        st.meer_felder.insert("staerke".into(), "0".into());
        let arg = meer_argumente(&ctx, &st, "meer.kachel").expect("Gaben");
        assert_eq!(arg["kanten"], json!(9.0));
        assert_eq!(arg["samen"], json!(777.0));
        assert_eq!(arg["staerke"], json!(0.0), "Null bleibt ein Wert");
        assert!(arg.get("mit_hohen").is_none(), "leeres Feld nie senden");
        st.meer_felder.insert("samen".into(), "foxx16".into());
        let arg = meer_argumente(&ctx, &st, "meer.kachel").expect("Same-Wort");
        assert_eq!(arg["samen"], json!("foxx16"));
        st.meer_felder
            .insert("hoehen".into(), "0.2 0.5, 0.4".into());
        let arg = meer_argumente(&ctx, &st, "meer.hs").expect("Blattliste");
        assert_eq!(arg["hoehen"], json!([0.2, 0.5, 0.4]));
        st.meer_felder.insert("segl".into(), "5".into());
        let arg = meer_argumente(&ctx, &st, "meer.wetter_drift").expect("Drift ohne Block");
        assert!(
            arg.get("segl").is_none(),
            "Block-Felder bleiben Agenten-Sache"
        );
        st.meer_felder.insert("zeit".into(), "vorgestern".into());
        let err = meer_argumente(&ctx, &st, "meer.kachel").unwrap_err();
        assert!(err.contains("zeit"), "unlesbares Feld meldet sich: {err}");
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE11: Zeiger fern, kein Klick — das Panel malt still und
    /// meldet nichts.
    #[test]
    fn meer_panel_malt_ruhig_ohne_klick() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let (ctx, ordner) = meer_welt();
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 320.0, 480.0);
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let inp = UiInput {
            pointer: Some([9000.0, 9000.0]),
            ..input()
        };
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_meer(&mut ui, &meer_pl(), theme, &atlas, &ctx, &mut pst);
            ui.end();
            assert!(!ui.draw.cmds().is_empty(), "Meer-Panel malt etwas");
        }
        assert!(pst.meer_ber.is_empty(), "ohne Klick wird nichts gemeldet");
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE11: ein Klick-Wunsch ruft die Tuer durch den Kern und
    /// die Meldung landet im Berichtfeld; die Werkbank-Zeile liest das
    /// Raster aus den Blattfeldern.
    #[test]
    fn meer_klick_ruft_die_tuer_und_meldet() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let (ctx, ordner) = meer_welt();
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 320.0, 480.0);
        let mut state = UiState::default();
        let mut pst = PanelState {
            meer_klick: Some("meer.walze".into()),
            ..Default::default()
        };
        let inp = UiInput {
            pointer: Some([9000.0, 9000.0]),
            ..input()
        };
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_meer(&mut ui, &meer_pl(), theme, &atlas, &ctx, &mut pst);
            ui.end();
        }
        assert!(
            pst.meer_ber.contains("roehrenlaenge"),
            "Walze meldet: {}",
            pst.meer_ber
        );
        assert!(!pst.meer_ber.contains("FEHLER") && !pst.meer_ber.contains("VERSAGT"));
        pst.meer_felder.insert("kanten".into(), "32".into());
        pst.meer_werk = meer_werkbank(&pst);
        assert_eq!(pst.meer_werk, "32 128");
        let _ = std::fs::remove_dir_all(&ordner);
    }

    // ── Kiste UE12: PCG-Werkbank ──────────────────────────────────────

    fn pcg_pl() -> PanelPlacement {
        PanelPlacement {
            panel: "pcg".into(),
            rect: Rect::new(0.0, 0.0, 320.0, 480.0),
            tabs: vec![],
        }
    }

    /// Vollgabe der Werkbank: ein Wert je Feld, der das Vorlagen-Dokument
    /// durch die Kernel-Türen trägt.
    fn pcg_voll() -> PanelState {
        let mut st = PanelState::default();
        st.pcg_dok = PCG_VORLAGE.to_string();
        let gaben: &[(&str, &str)] = &[
            ("schicht", "streusaat"),
            ("zaehler", "0"),
            ("anzahl", "8"),
            ("okaven", "4"),
            ("x", "1"),
            ("z", "2"),
            ("y", "0"),
            ("cx", "1"),
            ("cz", "2"),
            ("kante", "64"),
            ("stufe", "1"),
            ("basis", "64"),
            ("frames", "2"),
            ("radius", "1"),
            ("stufen", "1"),
            ("inflight", "1"),
            ("skala", "1"),
            ("index", "0"),
            ("neuer_wert", "5"),
            ("karte", "biom"),
            ("graph", "wiese"),
            ("von_a", "-1"),
            ("von_b", "-1"),
            ("bis_a", "2"),
            ("bis_b", "2"),
            ("zelle_a", "0"),
            ("zelle_b", "0"),
            ("pos_a", "5"),
            ("pos_b", "5"),
            (
                "knoten_json",
                r#"[{"id":"streu","typ":"streuung","schicht":"streusaat"}]"#,
            ),
        ];
        for (schluessel, wert) in gaben {
            st.pcg_felder
                .insert((*schluessel).to_string(), (*wert).to_string());
        }
        st
    }

    /// Formfehler, die die Tuer ueber die Panel-Gaben faellen wuerde,
    /// wenn das Panel Felder falsch zusammenbaut. Alles andere (fehlende
    /// Karte, fehlender Graph) ist Domain der Tuer und erlaubt.
    fn pcg_formfehler(e: &str) -> bool {
        [
            "ganze Zahl",
            "muss [",
            "Parameter '",
            "muss eine Liste",
            "muss eine ganze",
        ]
        .iter()
        .any(|marke| e.contains(marke))
    }

    /// Kiste UE12: die Werkbank deckt jede prozedurale Tuer — und nur
    /// diese; jedes Schema-Feld bekommt einen editierbaren Schluessel.
    #[test]
    fn pcg_werkbank_deeckt_alle_pcg_tueren() {
        let (ctx, ordner) = meer_welt();
        let offen: std::collections::BTreeSet<String> = ctx
            .capabilities
            .names()
            .into_iter()
            .filter(|n| n.starts_with("pcg."))
            .collect();
        let oben: std::collections::BTreeSet<String> =
            PCG_ZEILEN.iter().map(|z| z.tuer.to_string()).collect();
        assert_eq!(
            oben, offen,
            "Tabelle und Registry divergieren bei den PCG-Türen"
        );
        let plan = pcg_plan(&ctx);
        let knopfe: Vec<&str> = plan
            .iter()
            .filter_map(|p| match p {
                WerkbankPunkt::Knopf(t) => Some(*t),
                _ => None,
            })
            .collect();
        assert_eq!(
            knopfe.len(),
            PCG_ZEILEN.len(),
            "jede Tür hat genau einen Knopf"
        );
        let felder: Vec<String> = plan
            .iter()
            .filter_map(|p| match p {
                WerkbankPunkt::Feld(f) | WerkbankPunkt::Schalter(f) => Some(f.clone()),
                _ => None,
            })
            .collect();
        for z in PCG_ZEILEN {
            let spec = ctx
                .capabilities
                .specs()
                .into_iter()
                .find(|s| s.name == z.tuer)
                .expect("PCG-Tür existiert");
            for feld in spec.params["felder"]
                .as_object()
                .expect("Feldobjekt")
                .keys()
            {
                if PCG_BLOCKE.contains(&feld.as_str()) {
                    continue;
                }
                for schluessel in pcg_schluessel(feld) {
                    assert!(
                        felder.contains(&schluessel),
                        "Feld {feld} der Tür {} hat keinen Schluessel {schluessel}",
                        z.tuer
                    );
                }
            }
        }
        assert!(
            !felder.iter().any(|f| PCG_BLOCKE.contains(&f.as_str())),
            "Block-Felder (dokument) nie im Plan"
        );
        // Die Anmeldung: fünf repräsentative Türen, nichts default-sichtbar.
        let spec = {
            let katalog = ctx.panels.lock().unwrap();
            katalog.iter().find(|p| p.id == "pcg").cloned()
        }
        .expect("das pcg-Panel im Katalog");
        assert!(!spec.default_visible, "die Werkbank startet unsichtbar");
        let namen: std::collections::BTreeSet<String> =
            ctx.capabilities.names().into_iter().collect();
        for tuer in &spec.capabilities {
            assert!(namen.contains(tuer), "Panel bindet tote Tür {tuer}");
        }
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE12: mit vollen Gaben baut das Panel fuer jede Tuer
    /// formfeste Argumente — keine Tuer weist die Gestalt zurueck;
    /// Domain-Absagen (Karte, Graph) sind erlaubt und ehrlich.
    #[test]
    fn pcg_gaben_sind_formfest() {
        let (ctx, ordner) = meer_welt();
        let st = pcg_voll();
        for z in PCG_ZEILEN {
            let arg =
                pcg_argumente(&st, z.tuer).unwrap_or_else(|e| panic!("{} Gaben: {e}", z.tuer));
            if let Err(e) = ctx.call(z.tuer, arg) {
                assert!(!pcg_formfehler(&e), "{}: Formfehler {e}", z.tuer);
            }
        }
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE12: Feldtext wird Tuer-Gabe — ganze Zahlen bleiben
    /// welche, Paare sind ganz oder fehlerhaft, leere Felder fehlen,
    /// und das Dokument ist kein Formularfeld.
    #[test]
    fn pcg_felder_werden_tuergaben() {
        let leer = PanelState::default();
        assert!(pcg_argumente(&leer, "pcg.describe")
            .unwrap_err()
            .contains("Dokument"));
        let mut st = PanelState {
            pcg_dok: "kein json".into(),
            ..Default::default()
        };
        assert!(pcg_argumente(&st, "pcg.describe")
            .unwrap_err()
            .contains("kein JSON"));
        st.pcg_dok = PCG_VORLAGE.to_string();
        let arg = pcg_argumente(&st, "pcg.describe").expect("describe-Gaben");
        assert_eq!(
            arg.as_object().expect("Objekt").len(),
            1,
            "ohne Felder nur das Dokument"
        );
        st.pcg_felder.insert("x".into(), "3".into());
        st.pcg_felder.insert("z".into(), "2.5".into());
        let arg = pcg_argumente(&st, "pcg.feld").expect("feld-Gaben");
        assert_eq!(
            arg["x"].as_i64(),
            Some(3),
            "ganze Zahlen gehen als Ganzzahlen"
        );
        assert_eq!(arg["z"], json!(2.5), "Krumme bleiben Zahlen");
        st.pcg_felder.insert("von_a".into(), "-1".into());
        assert!(pcg_argumente(&st, "pcg.backe").unwrap_err().contains("von"));
        st.pcg_felder.insert("von_b".into(), "-1".into());
        st.pcg_felder.insert("bis_a".into(), "2".into());
        st.pcg_felder.insert("bis_b".into(), "2".into());
        st.pcg_felder.insert("punkte".into(), "wahr".into());
        st.pcg_felder.insert("schicht".into(), "streusaat".into());
        let arg = pcg_argumente(&st, "pcg.backe").expect("backe-Gaben");
        assert_eq!(arg["von"], json!([-1, -1]));
        assert_eq!(arg["bis"], json!([2, 2]));
        assert_eq!(arg["punkte"], json!(true));
        st.pcg_felder.insert("anker_a".into(), "10".into());
        st.pcg_felder.insert("anker_b".into(), "10".into());
        let arg = pcg_argumente(&st, "pcg.stream").expect("stream-Gaben");
        assert_eq!(
            arg["anker"],
            json!([[10, 10]]),
            "Anker als Liste von Paaren"
        );
        assert!(
            pcg_argumente(&st, "pcg.chip")
                .expect("chip-Gaben")
                .get("anker")
                .is_none(),
            "Anker nur beim Streamer"
        );
        st.pcg_felder.insert("radius".into(), "grob".into());
        assert!(pcg_argumente(&st, "pcg.inpaint")
            .unwrap_err()
            .contains("radius"));
    }

    /// Kiste UE12: die Klickfolge treibt den echten Kernel — Lesen,
    /// Graphen bauen, Dokument uebernehmen, Kapitel fahren, Uebermalen.
    #[test]
    fn pcg_werkbank_treibt_den_kernel() {
        let (ctx, ordner) = meer_welt();
        let mut st = pcg_voll();
        for tuer in [
            "pcg.describe",
            "pcg.variation",
            "pcg.strom",
            "pcg.feld",
            "pcg.chip",
            "pcg.zelle",
            "pcg.stream",
        ] {
            pcg_ausfuehren(&ctx, &mut st, tuer);
            assert!(
                !st.pcg_ber.contains("FEHLER") && !st.pcg_ber.contains("VERSAGT"),
                "{tuer}: {}",
                st.pcg_ber
            );
        }
        pcg_ausfuehren(&ctx, &mut st, "pcg.graph");
        assert!(
            !st.pcg_ber.contains("FEHLER") && !st.pcg_ber.contains("VERSAGT"),
            "graph: {}",
            st.pcg_ber
        );
        assert!(
            st.pcg_dok_neu.is_some(),
            "die Graphentuer meldet ein Dokument"
        );
        pcg_uebernehmen(&mut st);
        assert!(
            st.pcg_dok.contains("graphen"),
            "das neue Dokument traegt den Graphen"
        );
        assert!(st.pcg_dok_neu.is_none(), "der Vorrat ist verbraucht");
        pcg_ausfuehren(&ctx, &mut st, "pcg.erzeuge");
        assert!(
            !st.pcg_ber.contains("FEHLER") && !st.pcg_ber.contains("VERSAGT"),
            "erzeuge: {}",
            st.pcg_ber
        );
        st.pcg_felder.insert("wirkung".into(), "setzen".into());
        pcg_ausfuehren(&ctx, &mut st, "pcg.ueber");
        assert!(
            !st.pcg_ber.contains("FEHLER") && !st.pcg_ber.contains("VERSAGT"),
            "ueber: {}",
            st.pcg_ber
        );
        assert!(
            st.pcg_dok_neu.is_some(),
            "die Edit-Tuer meldet ein Dokument"
        );
        pcg_uebernehmen(&mut st);
        assert!(
            st.pcg_dok.contains("uebermalt"),
            "das Dokument traegt die Uebermalung"
        );
        pcg_ausfuehren(&ctx, &mut st, "pcg.chip");
        assert!(
            !st.pcg_ber.contains("FEHLER") && !st.pcg_ber.contains("VERSAGT"),
            "chip auf der uebermalten Welt: {}",
            st.pcg_ber
        );
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE12: Zeiger fern, kein Klick — die Werkbank malt still.
    #[test]
    fn pcg_panel_malt_ruhig_ohne_klick() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let (ctx, ordner) = meer_welt();
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 320.0, 480.0);
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let inp = UiInput {
            pointer: Some([9000.0, 9000.0]),
            ..input()
        };
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_pcg(&mut ui, &pcg_pl(), theme, &atlas, &ctx, &mut pst);
            ui.end();
            assert!(!ui.draw.cmds().is_empty(), "PCG-Panel malt etwas");
        }
        assert!(pst.pcg_ber.is_empty(), "ohne Klick wird nichts gemeldet");
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE12: ein Klick-Wunsch laeuft durch draw_pcg in den Kernel
    /// und meldet ins Berichtfeld; der Wunsch ist danach verbraucht.
    #[test]
    fn pcg_klick_ruft_die_tuer_und_meldet() {
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let (ctx, ordner) = meer_welt();
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 320.0, 480.0);
        let mut state = UiState::default();
        let mut pst = PanelState {
            pcg_klick: Some("pcg.describe".into()),
            pcg_dok: PCG_VORLAGE.to_string(),
            ..Default::default()
        };
        let inp = UiInput {
            pointer: Some([9000.0, 9000.0]),
            ..input()
        };
        {
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &inp);
            draw_pcg(&mut ui, &pcg_pl(), theme, &atlas, &ctx, &mut pst);
            ui.end();
        }
        assert!(
            pst.pcg_ber.starts_with("pcg.describe →"),
            "describe meldet: {}",
            pst.pcg_ber
        );
        assert!(!pst.pcg_ber.contains("FEHLER") && !pst.pcg_ber.contains("VERSAGT"));
        assert!(pst.pcg_klick.is_none(), "der Klick ist verbraucht");
        let _ = std::fs::remove_dir_all(&ordner);
    }

    // ── Kiste UE13: das Audio-Mischpult ─────────────────────────────────

    /// Kiste UE13: das Audio-Panel deckt jede `audio.*`-Tür bis auf die
    /// Editor-Uhr (`audio.tick`, die der Lauf-Loop spannt) — und der
    /// Katalog bindet genau diese Türen.
    #[test]
    fn audio_pult_deeckt_alle_audio_tueren() {
        const PULT: &[&str] = &[
            "audio.ai.generate",
            "audio.ai.music",
            "audio.bus.add",
            "audio.bus.duck.set",
            "audio.bus.gain.set",
            "audio.demo",
            "audio.event.add",
            "audio.event.remove",
            "audio.event.set",
            "audio.geraet.an",
            "audio.geraet.aus",
            "audio.get",
            "audio.load",
            "audio.mix",
            "audio.play",
            "audio.sample.lade",
            "audio.save",
            "audio.sfx.list",
            "audio.sfx.play",
            "audio.sfx.set",
            "audio.stop",
            "audio.tempo.set",
            "audio.wav",
        ];
        let ctx = EditorContext::new(Vec3::ZERO);
        let offen: std::collections::BTreeSet<String> = ctx
            .capabilities
            .names()
            .into_iter()
            .filter(|n| n.starts_with("audio.") && *n != "audio.tick")
            .collect();
        let oben: std::collections::BTreeSet<String> = PULT.iter().map(|t| t.to_string()).collect();
        assert_eq!(
            oben, offen,
            "Tabelle und Registry divergieren bei den Audio-Türen"
        );
        // Die Uhr ist keine Panel-Tat: der Lauf-Loop spannt sie.
        assert!(include_str!("bin/editor.rs").contains("\"audio.tick\""));
        // Der Katalog-Eintrag bindet genau die Türen, die das Panel geht.
        let spec = {
            let katalog = ctx.panels.lock().unwrap();
            katalog.iter().find(|p| p.id == "audio").cloned()
        }
        .expect("das audio-Panel im Katalog");
        let gebunden: std::collections::BTreeSet<String> =
            spec.capabilities.iter().cloned().collect();
        assert_eq!(
            gebunden, oben,
            "Katalog und Panel-Werk sollen dieselbe Türliste tragen"
        );
    }

    /// Kiste UE13: Knopf-Klicks treiben die Türen — die Bus-Zeile legt
    /// Busse an, der Streifen führt Verstärkung und Sidechain, die
    /// Werkbank gibt Schleifen und entfernt Ereignisse, Takt und
    /// Datei-Werk treffen das Dokument, und das Gerät sagt ohne
    /// Ton-Kasten ehrlich ab.
    #[test]
    fn audio_pult_treibt_die_tueren() {
        let (ctx, ordner) = meer_welt();
        let preset = Preset::embedded("ue5").expect("ue5-Preset");
        let atlas = atlas();
        let theme = &preset.theme;
        let area = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let pl = PanelPlacement {
            panel: "audio".into(),
            rect: Rect::new(0.0, 0.0, 560.0, 720.0),
            tabs: vec![],
        };
        let mut state = UiState::default();
        let mut pst = PanelState::default();
        let pad = theme.metrics.pad;
        let row = theme.metrics.row_h;
        let line_h = atlas.measure(0, "Ag", 0.0)[1];
        let gap = pad * 0.5;
        let body = Rect::new(pl.rect.x, pl.rect.y + row, pl.rect.w, pl.rect.h - row);
        // Die Zeilen-Leiter genau wie in draw_audio — das leere Dokument
        // zählt seine Stille als eine Ereignis-Zeile.
        let ay = body.y + pad;
        let stats_y = ay + row + gap;
        let ki_y = stats_y + line_h + gap;
        let sample_y = ki_y + row + gap;
        let werk_y = sample_y + row + gap;
        let liste_y = werk_y + row + gap;
        let takt_y = liste_y + (row + 2.0) + gap;
        let datei_y = takt_y + row + gap;
        let bus_y = datei_y + row + gap;
        let geraet_y = bus_y + row + gap;
        let busliste_y = geraet_y + row + gap;

        let mut klicke = |x: f32, y: f32, pst: &mut PanelState| {
            let mut klick = input();
            klick.pressed = true;
            klick.released = true;
            klick.pointer = Some([x, y]);
            let mut ui = Ui::new(area, theme, &atlas, None, &mut state, &klick);
            draw_panel(&mut ui, &pl, theme, &atlas, &klick, &ctx, pst);
            ui.end();
        };
        let log_je = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.contains(tuer)),
                "{tuer}: {:?}",
                pst.log
            );
        };

        // Bus-Zeile: Name hinein, Tür durch — der Bus lebt auf dem Streifen.
        pst.audio_bus_name = "drums".into();
        let bus_l = theme.label("audio.action.bus.add").to_string();
        let vor_l = theme.label("audio.action.vorrat").to_string();
        let band = rechts_band(
            body.right() - pad,
            gap,
            &[
                atlas.measure(0, &bus_l, 0.0)[0] + pad * 2.0,
                atlas.measure(0, &vor_l, 0.0)[0] + pad * 2.0,
            ],
        );
        let bw = atlas.measure(0, &bus_l, 0.0)[0] + pad * 2.0;
        klicke(band[0] + bw * 0.5, bus_y + row * 0.5, &mut pst);
        log_je(&pst, "audio.bus.add");
        let get = ctx.call("audio.get", json!({})).unwrap();
        assert_eq!(get["busse"].as_array().unwrap().len(), 1);

        // Vorrat: audio.sfx.list meldet die Ware des Baukastens.
        let vw = atlas.measure(0, &vor_l, 0.0)[0] + pad * 2.0;
        klicke(band[1] + vw * 0.5, bus_y + row * 0.5, &mut pst);
        log_je(&pst, "audio.sfx.list");

        // Bus-Streifen: Viertel-Schritt nach oben, Sidechain an und aus.
        let kn = row;
        let band = rechts_band(body.right() - pad, gap, &[kn, kn, kn]);
        klicke(band[1] + kn * 0.5, busliste_y + row * 0.5, &mut pst);
        let get = ctx.call("audio.get", json!({})).unwrap();
        let gain = get["busse"][0]["gain"].as_f64().unwrap();
        assert!((gain - 1.25).abs() < 1e-3, "{gain}");
        klicke(band[2] + kn * 0.5, busliste_y + row * 0.5, &mut pst);
        assert!(!ctx.call("audio.get", json!({})).unwrap()["busse"][0]["ducking"].is_null());
        klicke(band[2] + kn * 0.5, busliste_y + row * 0.5, &mut pst);
        assert!(ctx.call("audio.get", json!({})).unwrap()["busse"][0]["ducking"].is_null());

        // Werkbank-Feld füttert auch das Ereignis: „Ereignis +" legt an,
        // „S" schaltet die Schleife, „x" entfernt wieder.
        pst.audio_werk_name = "piep".into();
        let evt_l = theme.label("audio.werkbank.event").to_string();
        let ew = atlas.measure(0, &evt_l, 0.0)[0] + pad * 2.0;
        klicke(body.right() - pad - ew * 0.5, werk_y + row * 0.5, &mut pst);
        log_je(&pst, "audio.event.add");
        assert_eq!(
            ctx.call("audio.get", json!({})).unwrap()["ereignisse"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let band = rechts_band(body.right() - pad, gap, &[kn, kn]);
        klicke(band[0] + kn * 0.5, liste_y + row * 0.5, &mut pst);
        assert!(
            ctx.call("audio.get", json!({})).unwrap()["ereignisse"][0]["looping"]
                .as_bool()
                .unwrap()
        );
        klicke(band[1] + kn * 0.5, liste_y + row * 0.5, &mut pst);
        log_je(&pst, "audio.event.remove");
        assert!(ctx.call("audio.get", json!({})).unwrap()["ereignisse"]
            .as_array()
            .unwrap()
            .is_empty());

        // Takt-Zeile: fünf Schläge schneller durch audio.tempo.set.
        klicke(body.right() - pad - kn * 0.5, takt_y + row * 0.5, &mut pst);
        let bpm = ctx.call("audio.get", json!({})).unwrap()["tempo"]["bpm"]
            .as_f64()
            .unwrap();
        assert!((bpm - 125.0).abs() < 1e-3, "{bpm}");

        // Datei-Zeile: speichern, laden, als WAV in den Workspace.
        let lagen = [
            theme.label("audio.action.laden").to_string(),
            theme.label("audio.action.speichern").to_string(),
            theme.label("audio.action.wav").to_string(),
        ];
        let breiten: Vec<f32> = lagen
            .iter()
            .map(|l| atlas.measure(0, l, 0.0)[0] + pad * 2.0)
            .collect();
        let band = rechts_band(body.right() - pad, gap, &breiten);
        pst.audio_datei_pfad = "pult.json".into();
        klicke(band[1] + breiten[1] * 0.5, datei_y + row * 0.5, &mut pst);
        log_je(&pst, "audio.save");
        assert!(ordner.join("pult.json").exists());
        klicke(band[0] + breiten[0] * 0.5, datei_y + row * 0.5, &mut pst);
        assert!(
            pst.log.iter().any(|l| l.contains("audio.load →")),
            "{:?}",
            pst.log
        );
        pst.audio_datei_pfad = "pult.wav".into();
        klicke(band[2] + breiten[2] * 0.5, datei_y + row * 0.5, &mut pst);
        log_je(&pst, "audio.wav");

        // Geräte-Zeile: ohne gebaute Ton-Kiste (Test-Lauf) die ehrliche
        // Absage — aber durch die Tür audio.geraet.aus.
        let aus_l = theme.label("audio.action.geraet.aus").to_string();
        let aw = atlas.measure(0, &aus_l, 0.0)[0] + pad * 2.0;
        klicke(
            body.right() - pad - aw * 0.5,
            geraet_y + row * 0.5,
            &mut pst,
        );
        log_je(&pst, "audio.geraet.aus");
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE14: das Klang-Pult deckt jede Mikrofon- und Schall-Tuer —
    /// und nur diese; jedes Schema-Feld bekommt einen editierbaren
    /// Schluessel, und der Katalog bindet genau die Pult-Liste.
    #[test]
    fn klang_pult_deeckt_alle_klang_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let offen: std::collections::BTreeSet<String> = ctx
            .capabilities
            .names()
            .into_iter()
            .filter(|n| n.starts_with("mikro.") || n.starts_with("schall."))
            .collect();
        let oben: std::collections::BTreeSet<String> =
            KLANG_ZEILEN.iter().map(|z| z.tuer.to_string()).collect();
        assert_eq!(
            oben, offen,
            "Tabelle und Registry divergieren bei den Klang-Türen"
        );
        let plan = klang_plan(&ctx);
        let knopfe: Vec<&str> = plan
            .iter()
            .filter_map(|p| match p {
                WerkbankPunkt::Knopf(t) => Some(*t),
                _ => None,
            })
            .collect();
        assert_eq!(
            knopfe.len(),
            KLANG_ZEILEN.len(),
            "jede Tür hat genau einen Knopf"
        );
        let felder: Vec<String> = plan
            .iter()
            .filter_map(|p| match p {
                WerkbankPunkt::Feld(f) | WerkbankPunkt::Schalter(f) => Some(f.clone()),
                _ => None,
            })
            .collect();
        for z in KLANG_ZEILEN {
            let spec = ctx
                .capabilities
                .specs()
                .into_iter()
                .find(|s| s.name == z.tuer)
                .expect("Klang-Tür existiert");
            for feld in spec.params["felder"]
                .as_object()
                .expect("Feldobjekt")
                .keys()
            {
                for schluessel in klang_schluessel(feld) {
                    assert!(
                        felder.contains(&schluessel),
                        "Feld {feld} der Tür {} hat keinen Schluessel {schluessel}",
                        z.tuer
                    );
                }
            }
        }
        // Die Anmeldung: genau die Pult-Türen, nichts default-sichtbar.
        let spec = {
            let katalog = ctx.panels.lock().unwrap();
            katalog.iter().find(|p| p.id == "klang").cloned()
        }
        .expect("das klang-Panel im Katalog");
        assert!(!spec.default_visible, "das Klang-Pult startet unsichtbar");
        let gebunden: std::collections::BTreeSet<String> =
            spec.capabilities.iter().cloned().collect();
        assert_eq!(
            gebunden, oben,
            "Katalog und Pult-Werk sollen dieselbe Türliste tragen"
        );
    }

    /// Kiste UE14: mit vollen Gaben baut das Pult fuer jede Tuer
    /// formfeste Argumente — keine Tuer weist die Gestalt zurueck;
    /// Domain-Absagen (Sound-Feature, Provider) sind erlaubt und ehrlich.
    #[test]
    fn klang_gaben_sind_formfest() {
        let (ctx, ordner) = meer_welt();
        let mut st = PanelState::default();
        for (key, wert) in [
            ("geraet", "0"),
            ("ziel", "mikrofon/aufnahme.wav"),
            ("quelle_a", "3"),
            ("quelle_b", "2"),
            ("hoerer_a", "0"),
            ("hoerer_b", "0"),
            ("blick_a", "0"),
            ("blick_b", "1"),
            ("rechts_a", "1"),
            ("rechts_b", "0"),
            ("bezug", "1"),
            ("horizont", "100"),
            ("tiefe", "1.5"),
            (
                "zonen_json",
                r#"[{"pos":[0,0],"radius":5,"preset":"halle","anteil":0.5}]"#,
            ),
            ("waende_json", "[]"),
            ("bett", "stereo"),
            ("seite", "0.5"),
            ("vorne", "-0.5"),
            ("gewinn", "1"),
            ("rate", "48000"),
            ("preset", "halle"),
            ("eax", "wahr"),
        ] {
            st.klang_felder.insert(key.into(), wert.into());
        }
        for z in KLANG_ZEILEN {
            let arg = klang_argumente(&ctx, &st, z.tuer)
                .unwrap_or_else(|e| panic!("{} Gaben: {e}", z.tuer));
            if let Err(e) = ctx.call(z.tuer, arg) {
                assert!(!klang_formfehler(&e), "{}: Formfehler {e}", z.tuer);
            }
        }
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Die Marken echter Formfehler (Gestalt-Absagen der Türen);
    /// Domain-Absagen („Feature fehlt", „kein Provider") sind es nicht.
    fn klang_formfehler(e: &str) -> bool {
        [
            "falsche Form",
            "ist keine Zahl",
            "(Zahl) fehlt",
            "unbekanntes Feld",
        ]
        .iter()
        .any(|marke| e.contains(marke))
    }

    /// Kiste UE14: der Pult-Weg treibt die Tueren — die fuenf reinen
    /// Akustik-Tueren liefern ihre Zahlen, `mikro.status` antwortet auch
    /// ohne Ton-Kasten, und jede Tat steht mit ihrem Namen im Bericht.
    #[test]
    fn klang_pult_treibt_die_tueren() {
        let (ctx, ordner) = meer_welt();
        let mut st = PanelState::default();
        st.klang_felder.insert("quelle_a".into(), "3".into());
        st.klang_felder.insert("quelle_b".into(), "-2".into());
        // Ort: reine Zahlenlektuere, immer zu haben.
        klang_ausfuehren(&ctx, &mut st, "schall.ort");
        assert!(st.klang_ber.starts_with("schall.ort →"), "{}", st.klang_ber);
        assert!(st.klang_ber.contains("pan"), "{}", st.klang_ber);
        // Die vier andern Lese-Türen: Betten, Lage, Bett, Hall-Weiche.
        for (key, wert) in [
            ("bett", "binaural"),
            ("seite", "1"),
            ("vorne", "0"),
            ("preset", "kammer"),
        ] {
            st.klang_felder.insert(key.into(), wert.into());
        }
        for tuer in ["schall.betten", "schall.lage", "schall.bett", "schall.hall"] {
            klang_ausfuehren(&ctx, &mut st, tuer);
            assert!(
                st.klang_ber.starts_with(&format!("{tuer} →")),
                "{tuer}: {}",
                st.klang_ber
            );
        }
        // Status antwortet auch ohne Ton-Kasten — er meldet die Blende.
        klang_ausfuehren(&ctx, &mut st, "mikro.status");
        assert!(
            st.klang_ber.starts_with("mikro.status →"),
            "{}",
            st.klang_ber
        );
        assert!(st.klang_ber.contains("gebaut"), "{}", st.klang_ber);
        // Hoeren mit Workspace-Datei: ohne Provider die ehrliche
        // Domain-Absage — der Name steht trotzdem im Bericht.
        std::fs::write(ordner.join("horn.wav"), b"RIFF....WAVEfmt ").unwrap();
        st.klang_felder.insert("datei".into(), "horn.wav".into());
        klang_ausfuehren(&ctx, &mut st, "mikro.hear");
        assert!(st.klang_ber.contains("mikro.hear"), "{}", st.klang_ber);
        // Die Aufnahme-Türen: ohne Ton-Kasten sagen sie ehrlich ab, mit
        // ihm tun sie ihr Werk — der Bericht traegt in beiden Faellen den
        // Tuer-Namen, nie ein Bruch.
        for tuer in ["mikro.geraete", "mikro.start", "mikro.stop"] {
            klang_ausfuehren(&ctx, &mut st, tuer);
            assert!(st.klang_ber.contains(tuer), "{tuer}: {}", st.klang_ber);
        }
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE15: das Dokument-Deck deckt genau die neun Terrain-Türen,
    /// die dem Panel fehlten — jede ist registriert, und der Audit meldet
    /// das Terrain-Panel weiter grün.
    #[test]
    fn terrain_deck_deeckt_die_dokument_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(TERRAIN_DOK_TUEREN.len(), 9, "genau neun Dokument-Türen");
        for tuer in TERRAIN_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"]
            .as_array()
            .unwrap()
            .contains(&json!("terrain")));
    }

    /// Marken echter Formfehler (Gestalt-Absagen der Terrain-Türen);
    /// Domain-Absagen („kein Relief", „Regel nicht gefunden") sind es nicht.
    fn terrain_formfehler(e: &str) -> bool {
        ["fehlt", "keine Zahl", "keine ganze Zahl", "zwischen"]
            .iter()
            .any(|marke| e.contains(marke))
    }

    /// Kiste UE15: mit vollen Gaben baut das Deck für jede Tür
    /// formfeste Argumente — keine Tür weist die Gestalt zurück.
    #[test]
    fn terrain_gaben_sind_formfest() {
        let (ctx, ordner) = meer_welt();
        ctx.call("terrain.demo", json!({})).unwrap();
        let mut st = PanelState::default();
        st.terrain_dok_pfad = "relief.json".into();
        st.terrain_dok_neu = [
            "32".into(),
            "2.0".into(),
            "7".into(),
            "3".into(),
            "6.0".into(),
        ];
        st.terrain_dok_punkt = ["4".into(), "-2".into()];
        st.terrain_dok_blend = "3".into();
        st.terrain_dok_regel = "Fichte".into();
        for tuer in TERRAIN_DOK_TUEREN {
            let arg = terrain_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg) {
                assert!(!terrain_formfehler(&e), "{tuer}: Formfehler {e}");
            }
        }
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE15: der Deck-Weg treibt die Türen — Anlegen, Sichern,
    /// Laden, Messen, Mischen, Prüfen, Beweis und Streu-Pflege melden
    /// ihren Tür-Namen in die Konsole; die Datei überlebt den Umweg.
    #[test]
    fn terrain_deck_treibt_die_tueren() {
        let (ctx, ordner) = meer_welt();
        ctx.call("terrain.demo", json!({})).unwrap();
        let mut st = PanelState::default();
        st.terrain_dok_pfad = "relief.json".into();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Anlegen, Prüfen, Beweis: reine Dokument-Türen, immer zu haben.
        for tuer in ["terrain.new", "terrain.validate", "terrain.mesh"] {
            terrain_dok_ausfuehren(&ctx, &mut st, tuer);
            meldet(&st, tuer);
        }
        // Sichern und Laden über den Workspace — die Datei muß bleiben.
        terrain_dok_ausfuehren(&ctx, &mut st, "terrain.save");
        meldet(&st, "terrain.save");
        assert!(ordner.join("relief.json").exists(), "die Datei fehlt");
        terrain_dok_ausfuehren(&ctx, &mut st, "terrain.load");
        meldet(&st, "terrain.load");
        // Messen und Mischen auf dem frischen 64er-Raster.
        st.terrain_dok_punkt = ["10".into(), "10".into()];
        terrain_dok_ausfuehren(&ctx, &mut st, "terrain.height");
        meldet(&st, "terrain.height");
        terrain_dok_ausfuehren(&ctx, &mut st, "terrain.blend");
        meldet(&st, "terrain.blend");
        // Streu-Pflege: die Demo-Regel heißt „Fichte"; Entfernen und
        // Leeren melden ihren Namen, egal ob Punkte da waren.
        st.terrain_dok_regel = "Fichte".into();
        terrain_dok_ausfuehren(&ctx, &mut st, "terrain.scatter.remove");
        meldet(&st, "terrain.scatter.remove");
        terrain_dok_ausfuehren(&ctx, &mut st, "terrain.scatter.clear");
        meldet(&st, "terrain.scatter.clear");
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE16: das Verhalten-Deck deckt genau die zehn Dokument-Türen
    /// der Familie, die dem Panel fehlten — jede ist registriert, und der
    /// Audit meldet das Verhalten-Panel weiter grün.
    #[test]
    fn behavior_deck_deeckt_die_dokument_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(BEHAVIOR_DOK_TUEREN.len(), 10, "genau zehn Dokument-Türen");
        for tuer in BEHAVIOR_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"]
            .as_array()
            .unwrap()
            .contains(&json!("behavior")));
    }

    /// Marken echter Formfehler (Gestalt-Absagen der Verhaltenstüren);
    /// Domain-Absagen („existiert nicht", „existiert schon") sind es nicht.
    fn behavior_formfehler(e: &str) -> bool {
        [
            "fehlt",
            "keine Zahl",
            "keine ganze Zahl",
            "unbekannte Aktion",
        ]
        .iter()
        .any(|marke| e.contains(marke))
    }

    /// Kiste UE16: mit vollen Gaben baut das Deck für jede Tür formfeste
    /// Argumente — keine Tür weist die Gestalt zurück.
    #[test]
    fn behavior_gaben_sind_formfest() {
        let (ctx, ordner) = meer_welt();
        ctx.call("behavior.demo", json!({})).unwrap();
        let mut felder = std::collections::HashMap::new();
        felder.insert("bb_name".into(), "sicht".into());
        felder.insert("bb_wert".into(), "12.5".into());
        felder.insert("ticks".into(), "2".into());
        felder.insert("pfad".into(), "verhalten.json".into());
        let st = PanelState {
            behavior_dok_name: "spaeher".into(),
            behavior_uebergang: [
                "ruhig".into(),
                "alarm".into(),
                "laerm".into(),
                "ge".into(),
                "3".into(),
            ],
            behavior_wirkung: ["ruhig".into(), "set".into(), "laerm".into(), "1.5".into()],
            behavior_felder: felder,
            ..Default::default()
        };
        for tuer in BEHAVIOR_DOK_TUEREN {
            let arg = behavior_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg) {
                assert!(!behavior_formfehler(&e), "{tuer}: Formfehler {e}");
            }
        }
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE16: der Deck-Weg treibt die Türen — Demo, Zustand anlegen
    /// und tilgen, Uebergang und Wirkung, Blackboard, Taktlauf, Sichern,
    /// Laden melden ihren Tür-Namen in die Konsole; die Datei überlebt.
    #[test]
    fn behavior_deck_treibt_die_tueren() {
        let (ctx, ordner) = meer_welt();
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Demo und Blackboard: das Dokument wird gesetzt, eine Variable
        // deklariert — beides geht immer.
        behavior_dok_ausfuehren(&ctx, &mut st, "behavior.demo");
        meldet(&st, "behavior.demo");
        st.behavior_felder.insert("bb_name".into(), "sicht".into());
        st.behavior_felder.insert("bb_wert".into(), "2".into());
        behavior_dok_ausfuehren(&ctx, &mut st, "behavior.var.set");
        meldet(&st, "behavior.var.set");
        // Zustand anlegen, Wirkung anhängen, Uebergang setzen und tilgen.
        st.behavior_dok_name = "spaeher".into();
        behavior_dok_ausfuehren(&ctx, &mut st, "behavior.state.add");
        meldet(&st, "behavior.state.add");
        st.behavior_wirkung = [
            "spaeher".into(),
            "emit".into(),
            "pfiff".into(),
            String::new(),
        ];
        behavior_dok_ausfuehren(&ctx, &mut st, "behavior.action.add");
        meldet(&st, "behavior.action.add");
        st.behavior_uebergang = [
            "ruhig".into(),
            "spaeher".into(),
            "sicht".into(),
            "gt".into(),
            "1".into(),
        ];
        behavior_dok_ausfuehren(&ctx, &mut st, "behavior.transition.add");
        meldet(&st, "behavior.transition.add");
        behavior_dok_ausfuehren(&ctx, &mut st, "behavior.transition.remove");
        meldet(&st, "behavior.transition.remove");
        behavior_dok_ausfuehren(&ctx, &mut st, "behavior.state.remove");
        meldet(&st, "behavior.state.remove");
        // Taktlauf und die Datei-Zeile über den Workspace.
        st.behavior_felder.insert("ticks".into(), "3".into());
        behavior_dok_ausfuehren(&ctx, &mut st, "behavior.run");
        meldet(&st, "behavior.run");
        st.behavior_felder
            .insert("pfad".into(), "verhalten.json".into());
        behavior_dok_ausfuehren(&ctx, &mut st, "behavior.save");
        meldet(&st, "behavior.save");
        assert!(ordner.join("verhalten.json").exists(), "die Datei fehlt");
        behavior_dok_ausfuehren(&ctx, &mut st, "behavior.load");
        meldet(&st, "behavior.load");
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE17: das System-Deck deckt genau die vierzehn System-Türen —
    /// zwölf davon stehen in jedem Bau im Register und nennt das
    /// System-Panel als seine eigenen; die zwei des nativen Laders leben
    /// nur mit dem Feature `dynamic`. Der Audit meldet das Panel grün.
    #[test]
    fn sys_deck_deeckt_die_sys_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(SYS_DOK_TUEREN.len(), 12, "genau zwölf System-Türen");
        assert_eq!(SYS_DYNAMIC_TUEREN.len(), 2, "genau zwei Lader-Türen");
        for tuer in SYS_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        #[cfg(feature = "dynamic")]
        for tuer in SYS_DYNAMIC_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"].as_array().unwrap().contains(&json!("sys")));
    }

    /// Marken echter Formfehler (Gestalt-Absagen der Systemtüren); die
    /// Absage der ungebauten Sandkiste und Domain-Absagen („ist nicht
    /// angemeldet", „ist nicht geladen") sind keine.
    fn sys_formfehler(e: &str) -> bool {
        if e.contains("nicht gebaut") {
            return false;
        }
        ["fehlt", "keine Zahl", "Pfade mit '..'"]
            .iter()
            .any(|marke| e.contains(marke))
    }

    /// Kiste UE17: mit vollen Gaben baut das Deck für jede System-Tür
    /// formfeste Argumente — keine Tür weist die Gestalt zurück.
    #[test]
    fn sys_gaben_sind_formfest() {
        let (ctx, ordner) = meer_welt();
        let mut felder = std::collections::HashMap::new();
        felder.insert("panel".into(), "outliner".into());
        felder.insert("plugin_pfad".into(), "libre_plugin_hello.so".into());
        felder.insert("wasm_pfad".into(), "gast.wat".into());
        felder.insert("wasm_modul".into(), "echo-wasm".into());
        felder.insert("wasm_funktion".into(), "echo".into());
        felder.insert("wasm_argument".into(), "3.5".into());
        let st = PanelState {
            sys_camera: [
                "1".into(),
                "2".into(),
                "3".into(),
                "90".into(),
                "-0.5".into(),
            ],
            sys_felder: felder,
            ..Default::default()
        };
        for tuer in SYS_DOK_TUEREN.iter().chain(SYS_DYNAMIC_TUEREN) {
            let arg = sys_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg) {
                assert!(!sys_formfehler(&e), "{tuer}: Formfehler {e}");
            }
        }
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE17: der Deck-Weg treibt die Türen — Kamera holen und
    /// setzen, Verlauf, Rück und Vor, Flächen-Kompass und die Sicht-
    /// Wünsche melden in die Konsole; eine unbekannte Fläche und eine
    /// ungebraute Sandkiste sagen ehrlich ab. Mit Feature `wasm` treibt
    /// der Weg die Sandkiste durch eine echte Gast-Datei.
    #[test]
    fn sys_deck_treibt_die_tueren() {
        let (ctx, ordner) = meer_welt();
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        let gemeldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(tuer)),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Kamera: setzen und holen — die Position überlebt den Roundtrip.
        st.sys_camera = [
            "4".into(),
            "5".into(),
            "6".into(),
            String::new(),
            String::new(),
        ];
        sys_dok_ausfuehren(&ctx, &mut st, "editor.camera.set");
        meldet(&st, "editor.camera.set");
        sys_dok_ausfuehren(&ctx, &mut st, "editor.camera.get");
        meldet(&st, "editor.camera.get");
        let kam = ctx.call("editor.camera.get", json!({})).unwrap();
        assert_eq!(kam["position"]["x"], json!(4.0));
        // Historie: der Verlauf meldet stets; Rück und Vor antworten
        // ehrlich — ohne ausgeführten Befehl ist schlicht nichts da.
        sys_dok_ausfuehren(&ctx, &mut st, "editor.history");
        meldet(&st, "editor.history");
        sys_dok_ausfuehren(&ctx, &mut st, "editor.undo");
        sys_dok_ausfuehren(&ctx, &mut st, "editor.redo");
        gemeldet(&st, "editor.undo");
        gemeldet(&st, "editor.redo");
        // Dock: Kompass lesen, eine bekannte Fläche zeigen, umschalten —
        // und eine unbekannte ehrlich abgewiesen bekommen.
        sys_dok_ausfuehren(&ctx, &mut st, "editor.panels");
        meldet(&st, "editor.panels");
        st.sys_felder.insert("panel".into(), "outliner".into());
        sys_sicht_klick(&ctx, &mut st, true);
        assert!(
            st.log
                .iter()
                .any(|l| l.starts_with("editor.panels.sicht zeigen →")),
            "Sicht-Wunsch: {:?}",
            st.log
        );
        sys_dok_ausfuehren(&ctx, &mut st, "editor.panels.sicht");
        meldet(&st, "editor.panels.sicht");
        st.sys_felder.insert("panel".into(), "irgendwas".into());
        sys_sicht_klick(&ctx, &mut st, true);
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("editor.panels.sicht zeigen FEHLER") && l.contains("irgendwas")),
            "unbekannte Fläche: {:?}",
            st.log
        );
        // Sandkiste: Status und Meldeliste antworten in jedem Bau.
        sys_dok_ausfuehren(&ctx, &mut st, "plugin.wasm.status");
        meldet(&st, "plugin.wasm.status");
        sys_dok_ausfuehren(&ctx, &mut st, "plugin.wasm.list");
        meldet(&st, "plugin.wasm.list");
        // Gast-Zeile: ohne Feature `wasm` sagt die Kiste ehrlich ab,
        // mit ihm wandert der Gast durch Laden, Rufen und Entladen.
        st.sys_felder.insert("wasm_pfad".into(), "gast.wat".into());
        st.sys_felder
            .insert("wasm_modul".into(), "echo-wasm".into());
        st.sys_felder.insert("wasm_funktion".into(), "echo".into());
        st.sys_felder.insert("wasm_argument".into(), "ping".into());
        #[cfg(feature = "wasm")]
        {
            let quelle = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/ci/gast.wat");
            std::fs::copy(quelle, ordner.join("gast.wat")).expect("gast.wat kopieren");
        }
        sys_dok_ausfuehren(&ctx, &mut st, "plugin.wasm.load");
        sys_dok_ausfuehren(&ctx, &mut st, "plugin.wasm.call");
        sys_dok_ausfuehren(&ctx, &mut st, "plugin.wasm.unload");
        if cfg!(feature = "wasm") {
            meldet(&st, "plugin.wasm.load");
            meldet(&st, "plugin.wasm.unload");
            let liste = ctx.call("plugin.wasm.list", json!({})).unwrap();
            assert_eq!(
                liste["module"].as_array().unwrap().len(),
                0,
                "Gast entladen"
            );
        } else {
            gemeldet(&st, "plugin.wasm.load");
            gemeldet(&st, "plugin.wasm.call");
            gemeldet(&st, "plugin.wasm.unload");
            assert!(st.log.iter().any(|l| l.contains("nicht gebaut")));
        }
        // Native-Zeile (Feature `dynamic`): die Meldeliste antwortet
        // immer; der Lader wird nur treiben, wenn die Beispiel-Bibliothek
        // gebaut ist — sonst meldet er ehrlich, daß es sie nicht gibt.
        #[cfg(feature = "dynamic")]
        {
            sys_dok_ausfuehren(&ctx, &mut st, "plugin.list");
            meldet(&st, "plugin.list");
            let quelle = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../target/debug/libre_plugin_hello.so"
            );
            if std::fs::metadata(quelle).is_ok() {
                std::fs::copy(quelle, ordner.join("hello.so")).expect("hello.so kopieren");
                st.sys_felder
                    .insert("plugin_pfad".into(), "hello.so".into());
            } else {
                st.sys_felder
                    .insert("plugin_pfad".into(), "libre_plugin_hello.so".into());
            }
            sys_dok_ausfuehren(&ctx, &mut st, "plugin.load");
            gemeldet(&st, "plugin.load");
        }
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE18: das Material-Deck deckt genau die acht Dokument-Türen
    /// des Graphen — alle stehen in jedem Bau im Register, und das
    /// Material-Panel sitzt längst im Katalog. Der Audit meldet grün.
    #[test]
    fn mat_deck_deeckt_die_mat_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(MAT_DOK_TUEREN.len(), 8, "genau acht Dokument-Türen");
        for tuer in MAT_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Marken echter Formfehler (Gestalt-Absagen der Materialtüren und
    /// des Decks); Domain-Absagen („fehlt im Graph", „hat keinen
    /// Eingang", „wird noch referenziert") sind keine.
    fn mat_formfehler(e: &str) -> bool {
        [
            "Parameter 'knoten' fehlt",
            "'path' fehlt",
            "'quelle' muss",
            "(Feld '",
            "ist keine Zahl",
        ]
        .iter()
        .any(|marke| e.contains(marke))
    }

    /// Kiste UE18: mit vollen Gaben baut das Deck für jede Material-Tür
    /// formfeste Argumente — keine Tür weist die Gestalt zurück.
    #[test]
    fn mat_gaben_sind_formfest() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut felder = std::collections::HashMap::new();
        felder.insert("pfad".into(), "stoff.json".into());
        felder.insert("knoten".into(), "2".into());
        felder.insert("wert".into(), "0.25".into());
        felder.insert("eingang".into(), "a".into());
        felder.insert("quelle".into(), "1".into());
        felder.insert("out_kanal".into(), "basis".into());
        felder.insert("out_knoten".into(), "2".into());
        let st = PanelState {
            mat_felder: felder,
            ..Default::default()
        };
        for tuer in MAT_DOK_TUEREN {
            let arg = mat_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg) {
                assert!(!mat_formfehler(&e), "{tuer}: Formfehler {e}");
            }
        }
    }

    /// Kiste UE18: der Deck-Weg treibt die acht Türen durch einen echten
    /// Graphen — anlegen, verketten, umschreiben, entfernen, Ausgang
    /// setzen und lösen, kompilieren, sichern und laden; die letzte Tat
    /// holt den gesicherten Stand aus der Workspace-Datei zurück.
    #[test]
    fn mat_deck_treibt_die_tueren() {
        let (ctx, ordner) = meer_welt();
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Neu leert den Graphen; drei Knoten aus der bestehenden
        // Anlege-Tür geben dem Deck etwas zum Anfassen.
        mat_dok_ausfuehren(&ctx, &mut st, "material.new");
        meldet(&st, "material.new");
        assert_eq!(
            ctx.call("material.get", json!({})).unwrap()["knoten"]
                .as_array()
                .unwrap()
                .len(),
            0,
            "Graph ist leer"
        );
        let farbe = ctx
            .call("material.node.add", json!({ "art": "farbe" }))
            .unwrap()["knoten_id"]
            .as_u64()
            .unwrap();
        let zahl = ctx
            .call("material.node.add", json!({ "art": "zahl" }))
            .unwrap()["knoten_id"]
            .as_u64()
            .unwrap();
        let mischung = ctx
            .call("material.node.add", json!({ "art": "mischung" }))
            .unwrap()["knoten_id"]
            .as_u64()
            .unwrap();
        // Verkett-Zeile: Eingang „a" der Mischung auf die Farbe.
        st.mat_felder.insert("knoten".into(), mischung.to_string());
        st.mat_felder.insert("eingang".into(), "a".into());
        st.mat_felder.insert("quelle".into(), farbe.to_string());
        mat_dok_ausfuehren(&ctx, &mut st, "material.link");
        meldet(&st, "material.link");
        // Setz-Zeile: der Zahl-Knoten bekommt 0.25.
        st.mat_felder.insert("knoten".into(), zahl.to_string());
        st.mat_felder.insert("wert".into(), "0.25".into());
        mat_dok_ausfuehren(&ctx, &mut st, "material.node.set");
        meldet(&st, "material.node.set");
        // Knoten-Zeile: der unverkettete Zahl-Knoten geht wieder raus.
        mat_dok_ausfuehren(&ctx, &mut st, "material.node.remove");
        meldet(&st, "material.node.remove");
        // Ausgang-Zeile: Basis auf die Farbe, dann wieder gelöst.
        st.mat_felder.insert("out_kanal".into(), "basis".into());
        st.mat_felder.insert("out_knoten".into(), farbe.to_string());
        mat_dok_ausfuehren(&ctx, &mut st, "material.out");
        meldet(&st, "material.out");
        mat_out_loesen(&ctx, &mut st);
        assert!(
            st.log
                .iter()
                .any(|l| l.starts_with("material.out loesen →")),
            "Loesen: {:?}",
            st.log
        );
        // Kompilieren: der WGSL-Variant meldet (der Text wird in der
        // Konsole kürzt, das Kürzen ist des Rätners Art).
        mat_dok_ausfuehren(&ctx, &mut st, "material.compile");
        meldet(&st, "material.compile");
        // Datei-Zeile: sichern, von der Bildfläche löschen, aus der
        // Workspace-Datei zurückholen — der Stand überlebt.
        st.mat_felder.insert("pfad".into(), "stoff.json".into());
        mat_dok_ausfuehren(&ctx, &mut st, "material.save");
        meldet(&st, "material.save");
        assert!(ordner.join("stoff.json").is_file(), "Datei im Workspace");
        ctx.call("material.new", json!({})).unwrap();
        mat_dok_ausfuehren(&ctx, &mut st, "material.load");
        meldet(&st, "material.load");
        assert_eq!(
            ctx.call("material.get", json!({})).unwrap()["knoten"]
                .as_array()
                .unwrap()
                .len(),
            2,
            "Stand aus der Datei"
        );
        // Leere Pflichtgaben scheitern offen, nicht hohl.
        st.mat_felder.clear();
        mat_dok_ausfuehren(&ctx, &mut st, "material.node.remove");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("material.node.remove FEHLER") && l.contains("knoten")));
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE19: das Nav-Deck deckt genau die acht Dokument-Türen des
    /// Rasters — alle stehen in jedem Bau im Register, und das Nav-Panel
    /// sitzt längst im Katalog. Der Audit meldet grün.
    #[test]
    fn nav_deck_deeckt_die_nav_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(NAV_DOK_TUEREN.len(), 8, "genau acht Dokument-Türen");
        for tuer in NAV_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Marken echter Formfehler (Gestalt-Absagen der Nav-Türen und des
    /// Decks); Domain-Absagen („Volumen … fehlt", „kein solcher
    /// Sprunglink") sind keine.
    fn nav_formfehler(e: &str) -> bool {
        [
            "Parameter 'columns'",
            "Parameter 'rows'",
            "Parameter 'cell'",
            "Parameter 'min'",
            "Parameter 'max'",
            "Parameter 'name'",
            "Parameter 'von'",
            "Parameter 'nach'",
            "keine endliche Zahl",
            "'path' fehlt",
            "(Feld '",
            "ist keine Zahl",
            "ist kein",
            "muss positiv",
        ]
        .iter()
        .any(|marke| e.contains(marke))
    }

    /// Kiste UE19: mit vollen Gaben baut das Deck für jede Nav-Tür
    /// formfeste Argumente — keine Tür weist die Gestalt zurück.
    #[test]
    fn nav_gaben_sind_formfest() {
        let (ctx, ordner) = meer_welt();
        let mut felder = std::collections::HashMap::new();
        felder.insert("spalten".into(), "12".into());
        felder.insert("reihen".into(), "10".into());
        felder.insert("masche".into(), "1.0".into());
        felder.insert("min".into(), "2,2".into());
        felder.insert("max".into(), "4,4".into());
        felder.insert("name".into(), "Turm".into());
        felder.insert("von".into(), "1,1".into());
        felder.insert("nach".into(), "8,8".into());
        felder.insert("pfad".into(), "navi.json".into());
        let st = PanelState {
            nav_felder: felder,
            ..Default::default()
        };
        for tuer in NAV_DOK_TUEREN {
            let arg = nav_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg) {
                assert!(!nav_formfehler(&e), "{tuer}: Formfehler {e}");
            }
        }
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE19: der Deck-Weg treibt die acht Türen durch ein echtes
    /// Raster — anlegen, prüfen, blockieren und lösen, Volumen und Link
    /// entfernen, sichern und laden; die letzte Tat holt die Sperren aus
    /// der Workspace-Datei zurück.
    #[test]
    fn nav_deck_treibt_die_tueren() {
        let (ctx, ordner) = meer_welt();
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Raster-Zeile: ein frisches 8×8-Raster, dann die Prüfung.
        st.nav_felder.insert("spalten".into(), "8".into());
        st.nav_felder.insert("reihen".into(), "8".into());
        st.nav_felder.insert("masche".into(), "1.0".into());
        nav_dok_ausfuehren(&ctx, &mut st, "nav.new");
        meldet(&st, "nav.new");
        assert_eq!(ctx.call("nav.get", json!({})).unwrap()["columns"], json!(8));
        nav_dok_ausfuehren(&ctx, &mut st, "nav.validate");
        meldet(&st, "nav.validate");
        // Sperren-Zeile: ein Rechteck zu, dann wieder auf.
        st.nav_felder.insert("min".into(), "1,1".into());
        st.nav_felder.insert("max".into(), "3,3".into());
        nav_dok_ausfuehren(&ctx, &mut st, "nav.block.rect");
        meldet(&st, "nav.block.rect");
        assert!(
            ctx.call("nav.get", json!({})).unwrap()["blockierte_zellen"]
                .as_u64()
                .unwrap()
                > 0
        );
        nav_dok_ausfuehren(&ctx, &mut st, "nav.unblock.rect");
        meldet(&st, "nav.unblock.rect");
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["blockierte_zellen"],
            json!(0)
        );
        // Volumen-Zeile: der Turm aus der Anlage-Tür geht per Deck wieder raus.
        ctx.call(
            "nav.volume.add",
            json!({ "name": "Turm", "min": [1.0, 0.0, 1.0], "max": [2.0, 3.0, 2.0] }),
        )
        .unwrap();
        st.nav_felder.insert("name".into(), "Turm".into());
        nav_dok_ausfuehren(&ctx, &mut st, "nav.volume.remove");
        meldet(&st, "nav.volume.remove");
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["volumina"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        // Link-Zeile: Enden in beliebiger Reihenfolge — vertauscht tilgt.
        ctx.call(
            "nav.link.add",
            json!({ "von": [1.0, 1.0], "nach": [6.0, 6.0] }),
        )
        .unwrap();
        st.nav_felder.insert("von".into(), "6,6".into());
        st.nav_felder.insert("nach".into(), "1,1".into());
        nav_dok_ausfuehren(&ctx, &mut st, "nav.link.remove");
        meldet(&st, "nav.link.remove");
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["links"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        // Datei-Zeile: blockieren, sichern, von vorn anlegen, zurückholen.
        nav_dok_ausfuehren(&ctx, &mut st, "nav.block.rect");
        let vorher = ctx.call("nav.get", json!({})).unwrap()["blockierte_zellen"]
            .as_u64()
            .unwrap();
        st.nav_felder.insert("pfad".into(), "navi.json".into());
        nav_dok_ausfuehren(&ctx, &mut st, "nav.save");
        meldet(&st, "nav.save");
        assert!(ordner.join("navi.json").is_file(), "Datei im Workspace");
        nav_dok_ausfuehren(&ctx, &mut st, "nav.new");
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["blockierte_zellen"],
            json!(0)
        );
        nav_dok_ausfuehren(&ctx, &mut st, "nav.load");
        meldet(&st, "nav.load");
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["blockierte_zellen"]
                .as_u64()
                .unwrap(),
            vorher,
            "Sperren aus der Datei"
        );
        // Leere Pflichtgaben scheitern offen, nicht hohl.
        st.nav_felder.clear();
        nav_dok_ausfuehren(&ctx, &mut st, "nav.volume.remove");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("nav.volume.remove FEHLER") && l.contains("name")));
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE20: das Seq-Deck deckt genau die sieben Dokument-Türen
    /// der Sequenz — alle stehen in jedem Bau im Register, und das
    /// Seq-Panel sitzt längst im Katalog. Der Audit meldet grün.
    #[test]
    fn seq_deck_deeckt_die_seq_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(SEQ_DOK_TUEREN.len(), 7, "genau sieben Dokument-Türen");
        for tuer in SEQ_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Marken echter Formfehler (Gestalt-Absagen der Seq-Türen und des
    /// Decks); Domain-Absagen („Spur … existiert nicht", „ohne Fahrt
    /// kein Bild") sind keine.
    fn seq_formfehler(e: &str) -> bool {
        [
            "Parameter '",
            "'t' (oder",
            "muss eine Zahl >= 0",
            "braucht 'position'",
            "braucht 'translation'",
            "(Feld '",
            "ist keine Zahl",
            "ist keine Zeit",
            "ueber der Kappe",
            "Zahl erwartet",
        ]
        .iter()
        .any(|marke| e.contains(marke))
    }

    /// Kiste UE20: mit vollen Gaben baut das Deck für jede Seq-Tür
    /// formfeste Argumente — keine Tür weist die Gestalt zurück. Die
    /// Reihenfolge der Tabelle ist die Spielfolge: erst Spur anlegen
    /// und tilgen, dann Key-Türen (Domain-Absage: ohne Spur), dann die
    /// Rezeptur, die alles neu setzt, zuletzt der eine Bild-frame.
    #[test]
    fn seq_gaben_sind_formfest() {
        let (ctx, ordner) = meer_welt();
        let mut felder = std::collections::HashMap::new();
        felder.insert("spur".into(), "blick".into());
        felder.insert("art".into(), "camera".into());
        felder.insert("t".into(), "0.2".into());
        felder.insert("wert".into(), r#"{"position": [1, 2, 3]}"#.into());
        felder.insert(
            "rezept".into(),
            r"spur blick camera \n key blick 0 pos 0 2 6 yaw 0 pitch -0.05 \n key blick 0.4 pos 1 2 5 yaw 0.2 pitch -0.05"
                .into(),
        );
        felder.insert("aus".into(), "seqbilder".into());
        felder.insert("fps".into(), "2".into());
        let st = PanelState {
            seq_felder: felder,
            ..Default::default()
        };
        for tuer in SEQ_DOK_TUEREN {
            let arg = seq_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg.clone()) {
                assert!(!seq_formfehler(&e), "{tuer} wies die Form zurück: {e}");
            }
        }
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE20: der Treibtest — leere Pflichtgabe und krumme Zahl
    /// bleiben im Protokoll hängen, die übrigen Taten gehen durch die
    /// Türen und schreiben die Folgen in das Dokument.
    #[test]
    fn seq_deck_treibt_die_seq_tueren() {
        let (ctx, ordner) = meer_welt();
        let mut st = PanelState::default();
        let meldet = |st: &PanelState, tuer: &str| {
            assert!(
                st.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                st.log
            );
        };
        // Leere Pflichtgabe: das Deck schleift keine hohle Rede durch
        // die Tür — die Feldmarke bleibt im Protokoll.
        st.seq_felder.insert("spur".into(), "blick".into());
        seq_dok_ausfuehren(&ctx, &mut st, "seq.track.add");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("seq.track.add FEHLER") && l.contains("(Feld 'art') fehlt")));
        // Krumme Zeit: Formmarke, die Tür hört nie davon.
        st.seq_felder.insert("spur".into(), "blick".into());
        st.seq_felder.insert("t".into(), "krumm".into());
        seq_dok_ausfuehren(&ctx, &mut st, "seq.sample");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("seq.sample FEHLER") && l.contains("ist keine Zeit >= 0")));
        // Krumme Bildzahl: dieselbe Marke beim Backen.
        st.seq_felder.insert("aus".into(), "seqbilder".into());
        st.seq_felder.insert("fps".into(), "0".into());
        seq_dok_ausfuehren(&ctx, &mut st, "seq.bake");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("seq.bake FEHLER") && l.contains("ist keine Zahl >= 1")));
        // Der Weg: die Rezeptur setzt das Dokument (Zeilen als \n).
        st.seq_felder.insert(
            "rezept".into(),
            r"spur blick camera \n key blick 0 pos 0 2 6 yaw 0 pitch -0.05 \n key blick 0.5 pos 1 2 5 yaw 0.2 pitch -0.05"
                .into(),
        );
        seq_dok_ausfuehren(&ctx, &mut st, "seq.from_text");
        meldet(&st, "seq.from_text");
        assert_eq!(
            ctx.call("seq.get", json!({})).unwrap()["spuren"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        // Spuren-Zeile: eine fx-Spur dazu, gleich wieder weg.
        st.seq_felder.insert("spur".into(), "funkel".into());
        st.seq_felder.insert("art".into(), "fx".into());
        seq_dok_ausfuehren(&ctx, &mut st, "seq.track.add");
        meldet(&st, "seq.track.add");
        seq_dok_ausfuehren(&ctx, &mut st, "seq.track.remove");
        meldet(&st, "seq.track.remove");
        assert_eq!(
            ctx.call("seq.get", json!({})).unwrap()["spuren"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        // Keys-Zeile: setzen, messen, tilgen.
        st.seq_felder.insert("spur".into(), "blick".into());
        st.seq_felder.insert("t".into(), "0.25".into());
        st.seq_felder
            .insert("wert".into(), r#"{"position": [0.5, 2, 6]}"#.into());
        seq_dok_ausfuehren(&ctx, &mut st, "seq.key.set");
        meldet(&st, "seq.key.set");
        seq_dok_ausfuehren(&ctx, &mut st, "seq.sample");
        meldet(&st, "seq.sample");
        seq_dok_ausfuehren(&ctx, &mut st, "seq.key.remove");
        meldet(&st, "seq.key.remove");
        // Backen: ein Bild bei fps 1 über die halbe Sekunde Folge.
        st.seq_felder.insert("fps".into(), "1".into());
        seq_dok_ausfuehren(&ctx, &mut st, "seq.bake");
        meldet(&st, "seq.bake");
        assert!(ordner.join("seqbilder").join("frame_00000.png").exists());
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE21: das Rts-Deck deckt genau die sieben Dokument-Türen
    /// der Scheibe — alle stehen in jedem Bau im Register, und das
    /// Rts-Panel sitzt längst im Katalog. Der Audit meldet grün.
    #[test]
    fn rts_deck_deeckt_die_rts_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(RTS_DOK_TUEREN.len(), 7, "genau sieben Dokument-Türen");
        for tuer in RTS_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Marken echter Formfehler (Gestalt-Absagen der Rts-Türen und des
    /// Decks); Domain-Absagen („Einheit … existiert nicht", „niemand
    /// gewaehlt", „keine Uebergabe") sind keine.
    fn rts_formfehler(e: &str) -> bool {
        [
            "'ids' verlangt ganze Kennungen",
            "'rechteck' braucht",
            "'gruppe' muss 1..=9 sein",
            "'radius' muss in",
            "'folge' braucht",
            "Parameter 'ziel'",
            "Parameter 'dt'",
            "Parameter 'id'",
            "Feld '",
            "ist keine Zahl",
            "keine Wahlgabe",
        ]
        .iter()
        .any(|marke| e.contains(marke))
    }

    /// Kiste UE21: mit vollen Gaben baut das Deck für jede Rts-Tür
    /// formfeste Argumente — keine Tür weist die Gestalt zurück. Die
    /// Scheibe wird vorher aufgebaut: die Musterscheibe kennt keine
    /// Einheiten, bis `rts.aufbau` sie setzt.
    #[test]
    fn rts_gaben_sind_formfest() {
        let ctx = EditorContext::new(Vec3::ZERO);
        ctx.call("rts.aufbau", json!({})).unwrap();
        let mut felder = std::collections::HashMap::new();
        felder.insert("einheiten".into(), "0".into());
        felder.insert("punkt".into(), "1,1".into());
        felder.insert("radius".into(), "3".into());
        felder.insert("rechteck".into(), "0,0,8,8".into());
        felder.insert("gruppe".into(), "1".into());
        felder.insert("ziel".into(), "4,4".into());
        felder.insert("folge".into(), "5,5;6,6".into());
        felder.insert("formation".into(), "ja".into());
        felder.insert("takt".into(), "0.5".into());
        felder.insert("einheit".into(), "0".into());
        let st = PanelState {
            rts_felder: felder,
            ..Default::default()
        };
        for tuer in RTS_DOK_TUEREN {
            let arg = rts_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg.clone()) {
                assert!(!rts_formfehler(&e), "{tuer}: Formfehler {e}");
            }
        }
    }

    /// Kiste UE21: der Deck-Weg treibt die sieben Türen durch eine
    /// echte Scheibe — auswählen, befehlen, takten, anhalten, in eine
    /// Einheit tauchen, den Faden spinnen und zum Überblick zurück;
    /// dazu die ehrlichen Absagen: leere Wahl, krummer Takt, krumme
    /// Einheit.
    #[test]
    fn rts_deck_treibt_die_rts_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        ctx.call("rts.aufbau", json!({})).unwrap();
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Wahl: zwei Einheiten der Musterscheibe.
        st.rts_felder.insert("einheiten".into(), "0,1".into());
        rts_dok_ausfuehren(&ctx, &mut st, "rts.waehle");
        meldet(&st, "rts.waehle");
        assert_eq!(
            ctx.call("rts.stand", json!({})).unwrap()["gewaehlt"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        // Befehl: ein Ziel weit draußen, zu Fuß in mehreren Takten.
        st.rts_felder.insert("ziel".into(), "30,30".into());
        st.rts_felder.insert("takt".into(), "0.5".into());
        rts_dok_ausfuehren(&ctx, &mut st, "rts.befehl");
        meldet(&st, "rts.befehl");
        rts_dok_ausfuehren(&ctx, &mut st, "rts.takt");
        meldet(&st, "rts.takt");
        assert!(ctx.call("rts.stand", json!({})).unwrap()["einheiten"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["unterwegs"].as_bool().unwrap_or(false)));
        rts_dok_ausfuehren(&ctx, &mut st, "rts.halt");
        meldet(&st, "rts.halt");
        assert!(ctx.call("rts.stand", json!({})).unwrap()["einheiten"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| !e["unterwegs"].as_bool().unwrap_or(false)));
        // Kamera-Ring: tauchen, spielen, zurueck — jede Blende sitzt
        // nach einem Takt durch rts.faden (das muster_skript der Schau
        // zeigt dasselbe Spiel: tauche, faden, ueberblick, faden).
        st.rts_felder.insert("einheit".into(), "0".into());
        rts_dok_ausfuehren(&ctx, &mut st, "rts.tauche");
        meldet(&st, "rts.tauche");
        assert_eq!(
            ctx.call("rts.stand", json!({})).unwrap()["ansicht"]["ansicht"]
                .as_str()
                .unwrap_or("?"),
            "ueberblendung"
        );
        st.rts_felder.insert("takt".into(), "1.2".into());
        rts_dok_ausfuehren(&ctx, &mut st, "rts.faden");
        meldet(&st, "rts.faden");
        assert_eq!(
            ctx.call("rts.stand", json!({})).unwrap()["ansicht"]["ansicht"]
                .as_str()
                .unwrap_or("?"),
            "ego"
        );
        rts_dok_ausfuehren(&ctx, &mut st, "rts.ueberblick");
        meldet(&st, "rts.ueberblick");
        rts_dok_ausfuehren(&ctx, &mut st, "rts.faden");
        meldet(&st, "rts.faden");
        assert_eq!(
            ctx.call("rts.stand", json!({})).unwrap()["ansicht"]["ansicht"]
                .as_str()
                .unwrap_or("?"),
            "ueberblick"
        );
        // Die ehrlichen Absagen: leere Wahl, krummer Takt, krumme
        // Einheit — das Deck scheitert vor der Tür, offen im Protokoll.
        st.log.clear();
        st.rts_felder.insert("einheiten".into(), " ".into());
        st.rts_felder.insert("punkt".into(), "".into());
        st.rts_felder.insert("rechteck".into(), "".into());
        st.rts_felder.insert("gruppe".into(), "".into());
        rts_dok_ausfuehren(&ctx, &mut st, "rts.waehle");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("rts.waehle FEHLER") && l.contains("keine Wahlgabe")));
        st.log.clear();
        st.rts_felder.insert("takt".into(), "3".into());
        rts_dok_ausfuehren(&ctx, &mut st, "rts.takt");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("rts.takt FEHLER") && l.contains("ist keine Zeit in 0..=2")));
        st.log.clear();
        st.rts_felder.insert("einheit".into(), "krumm".into());
        rts_dok_ausfuehren(&ctx, &mut st, "rts.tauche");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("rts.tauche FEHLER") && l.contains("ist keine Zahl")));
    }

    /// Kiste UE22: das Stimmen-Deck deckt genau die sieben türlosen
    /// `voice.*`-Türen der Schiene — alle stehen in jedem Bau im
    /// Register, das Audio-Panel sitzt längst im Katalog. Der Audit
    /// meldet grün.
    #[test]
    fn voice_deck_deeckt_die_voice_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(VOICE_DOK_TUEREN.len(), 7, "genau sieben Dokument-Türen");
        for tuer in VOICE_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Marken echter Formfehler (Gestalt-Absagen der Stimmen-Türen und
    /// des Decks); Domain-Absagen („kein aktiver Clip", „lesen …",
    /// „kein Provider konfiguriert") sind keine.
    fn voice_formfehler(e: &str) -> bool {
        [
            "Parameter '",
            "Feld '",
            "ist keine",
            "ist kein Ja/Nein",
            "keine Stimmen-Gabe",
            "keine Kurvenquelle",
            "kurve-Punkt",
            "leere kurve",
            "nur http-Endpunkte",
            "unzulässige Zeichen",
        ]
        .iter()
        .any(|marke| e.contains(marke))
    }

    /// Kiste UE22: mit vollen Gaben baut das Deck für jede Stimmen-Tür
    /// formfeste Argumente — keine Tür weist die Gestalt zurück. Die
    /// Basis bleibt leer (lokaler Kern), die Wellen-Datei darf fehlen:
    /// „lesen …" ist eine Domain-Absage, kein Formfehler.
    #[test]
    fn voice_gaben_sind_formfest() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut felder = std::collections::HashMap::new();
        felder.insert("basis".into(), "".into());
        felder.insert("modell".into(), "deck-modell".into());
        felder.insert("stimme".into(), "alt".into());
        felder.insert("text".into(), "hallo welt".into());
        felder.insert("spielen".into(), "nein".into());
        felder.insert("tempo".into(), "1".into());
        felder.insert("lautstaerke".into(), "0.5".into());
        felder.insert("pan".into(), "0".into());
        felder.insert("kurve".into(), "0,1;0.5,0.25".into());
        felder.insert("datei".into(), "stimmen/nix.wav".into());
        felder.insert("gelenk".into(), "kiefer".into());
        felder.insert("winkel".into(), "0.5".into());
        felder.insert("anweisung".into(), "Gruesse den Tag".into());
        felder.insert("max_zeichen".into(), "80".into());
        let st = PanelState {
            voice_felder: felder,
            ..Default::default()
        };
        for tuer in VOICE_DOK_TUEREN {
            let arg = voice_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg.clone()) {
                assert!(!voice_formfehler(&e), "{tuer}: Formfehler {e}");
            }
        }
    }

    /// Kiste UE22: der Deck-Weg treibt die sieben Türen durch die
    /// echte Schiene — Kern berichten, Stellung setzen, textsprechen,
    /// Kurve bachnen, in einen frischen Clip backen; dazu die ehrlichen
    /// Absagen: kein Provider für den Satz, fehlende Wellen-Datei,
    /// krummes Ja/Nein.
    #[test]
    fn voice_deck_treibt_die_voice_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Kern und Stellung: leer zurueck auf lokal, dann neue Stimme.
        voice_dok_ausfuehren(&ctx, &mut st, "voice.kernel");
        meldet(&st, "voice.kernel");
        st.voice_felder.insert("basis".into(), "".into());
        st.voice_felder.insert("stimme".into(), "fern".into());
        voice_dok_ausfuehren(&ctx, &mut st, "voice.config");
        meldet(&st, "voice.config");
        assert_eq!(
            ctx.call("voice.kernel", json!({})).unwrap()["stimme"].as_str(),
            Some("fern")
        );
        // Sprechtext ohne Wiedergabe — der Mischer bleibt still.
        st.voice_felder.insert("text".into(), "hallo".into());
        st.voice_felder.insert("spielen".into(), "nein".into());
        voice_dok_ausfuehren(&ctx, &mut st, "voice.say");
        meldet(&st, "voice.say");
        // Kurve bachnen und in einen frischen Clip backen.
        st.voice_felder
            .insert("kurve".into(), "0,1;0.5,0.25".into());
        voice_dok_ausfuehren(&ctx, &mut st, "voice.lipsync");
        meldet(&st, "voice.lipsync");
        ctx.call("anim.clip.add", json!({ "name": "sprech" }))
            .unwrap();
        voice_dok_ausfuehren(&ctx, &mut st, "voice.bake");
        meldet(&st, "voice.bake");
        // Ehrliche Absagen: kein Provider, keine Wellen, krummes Wort.
        st.log.clear();
        st.voice_felder
            .insert("anweisung".into(), "Gruesse den Tag".into());
        voice_dok_ausfuehren(&ctx, &mut st, "voice.dialogue");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("voice.dialogue FEHLER") && l.contains("kein Provider")));
        st.log.clear();
        st.voice_felder.insert("datei".into(), "".into());
        voice_dok_ausfuehren(&ctx, &mut st, "voice.convert");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("voice.convert FEHLER") && l.contains("(Feld 'datei') fehlt")));
        st.log.clear();
        st.voice_felder
            .insert("spielen".into(), "vielleicht".into());
        voice_dok_ausfuehren(&ctx, &mut st, "voice.say");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("voice.say FEHLER") && l.contains("ist kein Ja/Nein")));
    }

    /// Kiste UE23: das Gischt-Deck deckt genau die fünf türlosen
    /// `gischt.*`-Türen der Nässe-Speisung — alle stehen in jedem Bau im
    /// Register, das Meer-Panel sitzt längst im Katalog. Der Audit
    /// meldet grün.
    #[test]
    fn gischt_deck_deeckt_die_gischt_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(GISCHT_DOK_TUEREN.len(), 5, "genau fünf Dokument-Türen");
        for tuer in GISCHT_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Marken echter Formfehler (Gestalt-Absagen der Gischt-Türen und
    /// des Decks). Domain-Absagen aus dem Kern („gischt.schaum: …”)
    /// sind keine.
    fn gischt_formfehler(e: &str) -> bool {
        [
            "Parameter '",
            "Feld '",
            "ist keine",
            "uebersteigen die Kappe",
            "muss zwischen",
            "ausserhalb",
            "unbekannte Deck-Tür",
        ]
        .iter()
        .any(|marke| e.contains(marke))
    }

    /// Kiste UE23: mit vollen Gaben baut das Deck für jede Gischt-Tür
    /// formfeste Argumente — keine Tür weist die Gestalt zurück, jede
    /// meldet ihren Buch-Wert als Objekt.
    #[test]
    fn gischt_gaben_sind_formfest() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut felder = std::collections::HashMap::new();
        felder.insert("kanten".into(), "32".into());
        felder.insert("masche".into(), "2.0".into());
        felder.insert("tiefe_see".into(), "8.0".into());
        felder.insert("anlauf".into(), "400.0".into());
        felder.insert("masse".into(), "200.0".into());
        felder.insert("radius".into(), "0.4".into());
        felder.insert("hoehe".into(), "5.0".into());
        felder.insert("quell_x".into(), "16".into());
        felder.insert("quell_z".into(), "24".into());
        felder.insert("schritte".into(), "300".into());
        felder.insert("spreizung".into(), "0.9".into());
        felder.insert("takte".into(), "12".into());
        felder.insert("dt".into(), "0.016666".into());
        felder.insert("laenge".into(), "128".into());
        felder.insert("staerke".into(), "1.0".into());
        felder.insert("schub".into(), "5".into());
        felder.insert("zeit".into(), "3".into());
        felder.insert("x".into(), "4".into());
        felder.insert("z".into(), "6".into());
        felder.insert("korne".into(), "100".into());
        let st = PanelState {
            gischt_felder: felder,
            ..Default::default()
        };
        for tuer in GISCHT_DOK_TUEREN {
            let arg = gischt_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg.clone()) {
                assert!(!gischt_formfehler(&e), "{tuer}: Formfehler {e}");
            }
        }
    }

    /// Kiste UE23: der Deck-Weg treibt die fünf Türen durch die echte
    /// Speisung — Buch lesen, Spritzer abgeben, altern lassen, Nässe
    /// und Schaum rufen; dazu die ehrliche Absage einer krummen Zahl.
    #[test]
    fn gischt_deck_treibt_die_gischt_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Frisches Buch: noch kein Stoß.
        gischt_dok_ausfuehren(&ctx, &mut st, "gischt.stand");
        meldet(&st, "gischt.stand");
        assert_eq!(
            ctx.call("gischt.stand", json!({})).unwrap()["stoesse"],
            json!(0)
        );
        // Der Aufschlag gibt sein Spritzwasser ab — leere Felder lassen
        // der Tür ihre Vorgaben, der Default-Stoß liegt über dem Cap.
        gischt_dok_ausfuehren(&ctx, &mut st, "gischt.stoss");
        meldet(&st, "gischt.stoss");
        // Takte altern lassen, dann das Buch erneut lesen: ein Stoß drin.
        st.gischt_felder.insert("takte".into(), "60".into());
        gischt_dok_ausfuehren(&ctx, &mut st, "gischt.rollt");
        meldet(&st, "gischt.rollt");
        gischt_dok_ausfuehren(&ctx, &mut st, "gischt.stand");
        assert_eq!(
            ctx.call("gischt.stand", json!({})).unwrap()["stoesse"],
            json!(1)
        );
        // Nässe aufs Kleid und Schaum zu Körnern — volle Vorgabe reicht.
        gischt_dok_ausfuehren(&ctx, &mut st, "gischt.wirkung");
        meldet(&st, "gischt.wirkung");
        gischt_dok_ausfuehren(&ctx, &mut st, "gischt.schaum");
        meldet(&st, "gischt.schaum");
        // Ehrliche Absage: eine krumme Zahl im Feld, nie an die Tür.
        st.log.clear();
        st.gischt_felder.insert("masse".into(), "krumm".into());
        gischt_dok_ausfuehren(&ctx, &mut st, "gischt.stoss");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("gischt.stoss FEHLER") && l.contains("Feld 'masse' ist keine")));
    }

    /// Kiste UE24: das Partitur-Deck deckt genau die fünf türlosen
    /// `partitur.*`-Türen der M28-Partitur — alle stehen in jedem Bau im
    /// Register, das Klang-Panel sitzt längst im Katalog. Der Audit
    /// meldet grün.
    #[test]
    fn partitur_deck_deeckt_die_partitur_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(PARTITUR_DOK_TUEREN.len(), 5, "genau fünf Dokument-Türen");
        for tuer in PARTITUR_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Marken echter Formfehler (Gestalt-Absagen der Partitur-Türen und
    /// des Decks). Domain-Absagen („keine Partitur gesetzt", „kein
    /// Projekt geladen", „braucht das Ereignis …") sind keine.
    fn partitur_formfehler(e: &str) -> bool {
        [
            "Parameter '",
            "Feld '",
            "ist keine",
            "ist kein Ja/Nein",
            "erwartet name=wert",
            "ist unbekannt",
            "erwartet eine Liste",
            "ohne 'name'",
            "ohne 'ereignis'",
            "unbekannte Deck-Tür",
        ]
        .iter()
        .any(|marke| e.contains(marke))
    }

    /// Kiste UE24: mit vollen Gaben baut das Deck für jede Partitur-Tür
    /// formfeste Argumente — keine Tür weist die Gestalt zurück. Ohne
    /// gesetzte Partitur und ohne Projekt sind die Absagen Domain,
    /// keine Formfehler.
    #[test]
    fn partitur_gaben_sind_formfest() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut felder = std::collections::HashMap::new();
        felder.insert(
            "schichten".into(),
            "name=ruhe,ereignis=ruhe,gewinn=0.5,signal=kai,blende=2;name=alarm,ereignis=alarm,gewinn=0.8,signal=sturm"
                .into(),
        );
        felder.insert("anfang".into(), "ruhe".into());
        felder.insert("schicht".into(), "alarm".into());
        felder.insert("sanft".into(), "ja".into());
        felder.insert("signal".into(), "sturm".into());
        let st = PanelState {
            partitur_felder: felder,
            ..Default::default()
        };
        for tuer in PARTITUR_DOK_TUEREN {
            let arg = partitur_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg.clone()) {
                assert!(!partitur_formfehler(&e), "{tuer}: Formfehler {e}");
            }
        }
    }

    /// Kiste UE24: der Deck-Weg treibt die fünf Türen durch die echte
    /// Partitur — zwei Ereignisse ins Audio-Dokument, die Schichten
    /// aufstellen, die sanfte Stimme anwerfen, über das Signal um-
    /// schlagen, den Stand lesen und das Blatt ins geladene Projekt
    /// schreiben; dazu die ehrlichen Absagen: leere Pflichtliste,
    /// krumme Zahl, krummes Ja/Nein.
    #[test]
    fn partitur_deck_treibt_die_partitur_tueren() {
        let ordner = std::env::temp_dir().join(format!("re-ue24-partitur-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        let ctx = EditorContext::new_gebootet_mit_workspace(
            Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        );
        for (name, art, freq, dauer) in [
            ("ruhe", "sinus", 110.0, 4.0),
            ("alarm", "saegezahn", 440.0, 2.0),
        ] {
            ctx.call(
                "audio.event.add",
                json!({"name": name, "art": art, "freq": freq, "dauer": dauer, "gain": 0.2}),
            )
            .unwrap();
        }
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        st.partitur_felder.insert(
            "schichten".into(),
            "name=ruhe,ereignis=ruhe,gewinn=0.5,signal=kai,blende=2;name=alarm,ereignis=alarm,gewinn=0.8,signal=sturm"
                .into(),
        );
        st.partitur_felder.insert("anfang".into(), "ruhe".into());
        partitur_dok_ausfuehren(&ctx, &mut st, "partitur.setze");
        meldet(&st, "partitur.setze");
        st.partitur_felder.insert("sanft".into(), "nein".into());
        partitur_dok_ausfuehren(&ctx, &mut st, "partitur.start");
        meldet(&st, "partitur.start");
        st.partitur_felder.insert("signal".into(), "sturm".into());
        partitur_dok_ausfuehren(&ctx, &mut st, "partitur.signal");
        meldet(&st, "partitur.signal");
        partitur_dok_ausfuehren(&ctx, &mut st, "partitur.stand");
        meldet(&st, "partitur.stand");
        assert!(st.log.iter().any(|l| l.contains("alarm")));
        // Das Blatt braucht ein geladenes Projekt — erst project.new.
        st.log.clear();
        partitur_dok_ausfuehren(&ctx, &mut st, "partitur.blatt");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("partitur.blatt FEHLER") && l.contains("kein Projekt")));
        ctx.call("project.new", json!({ "name": "klang" })).unwrap();
        partitur_dok_ausfuehren(&ctx, &mut st, "partitur.blatt");
        meldet(&st, "partitur.blatt");
        // Ehrliche Absagen: leere Pflichtliste, krumme Zahl, krummes Wort.
        st.log.clear();
        st.partitur_felder.insert("schichten".into(), "".into());
        partitur_dok_ausfuehren(&ctx, &mut st, "partitur.setze");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("partitur.setze FEHLER") && l.contains("erwartet eine Liste")));
        st.log.clear();
        st.partitur_felder.insert(
            "schichten".into(),
            "name=panne,ereignis=x,gewinn=krumm".into(),
        );
        partitur_dok_ausfuehren(&ctx, &mut st, "partitur.setze");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("partitur.setze FEHLER") && l.contains("Feld 'gewinn' ist keine")));
        st.log.clear();
        st.partitur_felder
            .insert("sanft".into(), "vielleicht".into());
        partitur_dok_ausfuehren(&ctx, &mut st, "partitur.start");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("partitur.start FEHLER") && l.contains("ist kein Ja/Nein")));
        let _ = std::fs::remove_dir_all(&ordner);
    }

    /// Kiste UE25: das Welt-Strom-Deck deckt genau die zwölf `world.*`-
    /// Türen der Agent-Streaming-Welt — sie stehen seit dieser Kiste im
    /// Register jedes Bootes (crate::welt_strom meldet sie über die
    /// bestehende Anmeldung an, keine Tür ist neu erfunden). Der Audit
    /// meldet grün.
    #[test]
    fn welt_deck_deeckt_die_world_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(WELT_DOK_TUEREN.len(), 12, "genau zwölf Dokument-Türen");
        for tuer in WELT_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Marken echter Formfehler (Gestalt-Absagen der Welt-Türen und des
    /// Decks). Domain-Absagen („keine Instanz mit id …") sind keine.
    fn welt_formfehler(e: &str) -> bool {
        [
            "Parameter '",
            "Feld '",
            "ist keine",
            "ist kein Ja/Nein",
            "muessen endliche",
            "muss eine endliche",
            "unbekannte Deck-Tür",
        ]
        .iter()
        .any(|marke| e.contains(marke))
    }

    /// Kiste UE25: mit vollen Gaben baut das Deck für jede Welt-Tür
    /// formfeste Argumente — keine Tür weist die Gestalt zurück. Eine
    /// adrett gesetzte Zell-Adresse ist als `none` antwortend Domain,
    /// kein Formfehler; Instanz-Nummern aus fremden Sitzungen likewise.
    #[test]
    fn welt_gaben_sind_formfest() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut felder = std::collections::HashMap::new();
        felder.insert("x".into(), "120.0".into());
        felder.insert("z".into(), "-80.0".into());
        felder.insert("dt".into(), "0.016".into());
        felder.insert("ebene".into(), "0".into());
        felder.insert("zx".into(), "1".into());
        felder.insert("zz".into(), "-1".into());
        felder.insert("sichtbar".into(), "ja".into());
        felder.insert("id".into(), "0".into());
        let st = PanelState {
            welt_felder: felder,
            ..Default::default()
        };
        for tuer in WELT_DOK_TUEREN {
            let arg = welt_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg.clone()) {
                assert!(!welt_formfehler(&e), "{tuer}: Formfehler {e}");
            }
        }
    }

    /// Kiste UE25: der Deck-Weg treibt die zwölf Türen durch die echte
    /// Welt — Kamera setzen, Ticks laden Zellen, Höhe und Zelle lesen,
    /// Residentes und Zell-Zustand auflisten, die HLOD-Ferne ehrlich
    /// melden, eine Instanz gebären, wandern und sterben lassen; dazu
    /// die ehrlichen Absagen: fehlende Gabe vor der Tür, krumme Zahl,
    /// negativer Takt.
    #[test]
    fn welt_deck_treibt_die_world_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Leere Pflichtgaben scheitern offen, bevor die Tür etwas tut.
        welt_dok_ausfuehren(&ctx, &mut st, "world.camera.set");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("world.camera.set FEHLER") && l.contains("Parameter 'x' fehlt")));
        st.log.clear();
        st.welt_felder.insert("x".into(), "krumm".into());
        st.welt_felder.insert("z".into(), "0".into());
        welt_dok_ausfuehren(&ctx, &mut st, "world.camera.set");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("world.camera.set FEHLER") && l.contains("Feld 'x' ist keine")));
        st.log.clear();
        // Kamera auf 400/0 führen, dann zwei Takte: starten, landen.
        st.welt_felder.insert("x".into(), "400".into());
        welt_dok_ausfuehren(&ctx, &mut st, "world.camera.set");
        meldet(&st, "world.camera.set");
        st.welt_felder.insert("dt".into(), "0.25".into());
        welt_dok_ausfuehren(&ctx, &mut st, "world.tick");
        meldet(&st, "world.tick");
        st.log.clear();
        welt_dok_ausfuehren(&ctx, &mut st, "world.tick");
        let zweiter = st
            .log
            .iter()
            .rev()
            .find(|l| l.starts_with("world.tick →"))
            .unwrap()
            .clone();
        assert!(zweiter.contains("geladen"), "{zweiter}");
        // Boden und Zelle am Punkt.
        st.welt_felder.insert("x".into(), "120".into());
        st.welt_felder.insert("z".into(), "-80".into());
        welt_dok_ausfuehren(&ctx, &mut st, "world.height");
        meldet(&st, "world.height");
        welt_dok_ausfuehren(&ctx, &mut st, "world.cell.at");
        meldet(&st, "world.cell.at");
        // Was resident ist und in welchem Zustand eine adrette Zelle steht.
        st.welt_felder.insert("ebene".into(), "0".into());
        welt_dok_ausfuehren(&ctx, &mut st, "world.cells.resident");
        meldet(&st, "world.cells.resident");
        let resident = ctx.call("world.cells.resident", json!({})).unwrap();
        assert!(resident["anzahl"].as_u64().unwrap() > 0, "{resident}");
        let zelle = resident["zellen"][0].clone();
        let mut f = st.welt_felder.clone();
        f.insert("zx".into(), zelle["x"].to_string());
        f.insert("zz".into(), zelle["z"].to_string());
        let zustand = ctx
            .call(
                "world.cell.state",
                json!({ "ebene": 0, "x": zelle["x"], "z": zelle["z"] }),
            )
            .unwrap();
        assert_eq!(zustand["zustand"], json!("ready"), "{zustand}");
        st.welt_felder.insert("zx".into(), "1".into());
        st.welt_felder.insert("zz".into(), "1".into());
        welt_dok_ausfuehren(&ctx, &mut st, "world.cell.state");
        meldet(&st, "world.cell.state");
        // Die Ferne: ohne gebackene Cluster meldet die Liste ehrlich null.
        st.welt_felder.insert("sichtbar".into(), "nein".into());
        welt_dok_ausfuehren(&ctx, &mut st, "world.hlod.list");
        meldet(&st, "world.hlod.list");
        // Instanzen: gebären, Listen, wandern, sterben.
        welt_dok_ausfuehren(&ctx, &mut st, "world.instance.spawn");
        let spawn = st
            .log
            .iter()
            .rev()
            .find(|l| l.starts_with("world.instance.spawn →"))
            .unwrap()
            .clone();
        assert!(spawn.contains("id"), "{spawn}");
        st.welt_felder.insert("id".into(), "0".into());
        welt_dok_ausfuehren(&ctx, &mut st, "world.instance.move");
        meldet(&st, "world.instance.move");
        welt_dok_ausfuehren(&ctx, &mut st, "world.instances.list");
        meldet(&st, "world.instances.list");
        let liste = ctx.call("world.instances.list", json!({})).unwrap();
        assert_eq!(liste["instanzen"][0]["x"], json!(120.0), "{liste}");
        welt_dok_ausfuehren(&ctx, &mut st, "world.instance.remove");
        meldet(&st, "world.instance.remove");
        assert_eq!(
            ctx.call("world.instances.list", json!({})).unwrap()["anzahl"],
            json!(0)
        );
        welt_dok_ausfuehren(&ctx, &mut st, "world.stats");
        meldet(&st, "world.stats");
        // Krummer Takt: negativ ist keine Weltzeit.
        st.log.clear();
        st.welt_felder.insert("dt".into(), "-1".into());
        welt_dok_ausfuehren(&ctx, &mut st, "world.tick");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("world.tick FEHLER") && l.contains("muss eine endliche")));
        // Krumme Zell-Adresse: das Deck fängt sie, bevor die Tür sie sähe.
        st.log.clear();
        st.welt_felder.insert("ebene".into(), "halbe".into());
        welt_dok_ausfuehren(&ctx, &mut st, "world.cells.resident");
        assert!(st
            .log
            .iter()
            .any(|l| l.contains("world.cells.resident FEHLER") && l.contains("Feld 'ebene' ist")));
    }

    /// Kiste UE26: das Draht-Deck deckt genau die acht `draht.*`-Türen des
    /// Netcode-Leitungsvertrags — allesamt Rechentüren der Kiste G, keine
    /// ist neu erfunden. Der Audit meldet grün.
    #[test]
    fn draht_deck_deeckt_die_leitungstueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(DRAHT_DOK_TUEREN.len(), 8, "genau acht Dokument-Türen");
        for tuer in DRAHT_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Kiste UE26: mit leeren Feldern schickt das Deck jeder Tür ein
    /// formfestes Argument — nur das Varint mahnt sein `wert` ehrlich als
    /// Tür-Pflicht an. Mit vollen Gaben (eigene Listen, Zahlen, Opern)
    /// antworten ebenso alle Türen formfest.
    #[test]
    fn draht_gaben_sind_formfest() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let leer = PanelState::default();
        for tuer in DRAHT_DOK_TUEREN {
            match ctx.call(*tuer, draht_dok_argumente(&leer, tuer).unwrap()) {
                Ok(_) => {}
                Err(e) => {
                    assert_eq!(*tuer, "draht.varint", "{tuer}: {e}");
                    assert!(e.contains("wert"), "{e}");
                }
            }
        }
        let mut felder = std::collections::HashMap::new();
        felder.insert("wert".into(), "300".into());
        felder.insert("takt".into(), "9".into());
        felder.insert(
            "einheiten".into(),
            "[{\"id\":3,\"kind\":1,\"team\":0,\"layer\":1,\"pos\":[0.0,0.0,0.0]}]".into(),
        );
        felder.insert("op_rahmen".into(), "teile".into());
        felder.insert("art".into(), "4".into());
        felder.insert("koerper".into(), "FF00".into());
        felder.insert("pos".into(), "[1.0, 0.0, 2.0]".into());
        felder.insert("weite".into(), "10".into());
        felder.insert("team_sicht".into(), "ja".into());
        felder.insert("op_rolle".into(), "zwilling".into());
        felder.insert(
            "eingaben".into(),
            "[{\"spieler\":1,\"takt\":1,\"bits\":\"07\"}]".into(),
        );
        felder.insert("spiel".into(), "hallig".into());
        felder.insert("rate".into(), "30".into());
        felder.insert("op_stimme".into(), "empfang".into());
        felder.insert(
            "stimme".into(),
            "[{\"folge\":1,\"tone\":[0,64]},{\"folge\":2}]".into(),
        );
        felder.insert("befehle".into(), "[{\"op\":\"lobby_list\"}]".into());
        let st = PanelState {
            draht_felder: felder,
            ..Default::default()
        };
        for tuer in DRAHT_DOK_TUEREN {
            let arg = draht_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg) {
                panic!("{tuer}: volle Gabe abgewiesen: {e}");
            }
        }
    }

    /// Kiste UE26: der Deck-Weg treibt die acht Türen durch die echte
    /// Registry — Schreib-Opern melden ihren Hex ins bytes-Feld, die
    /// Lese-Knöpfe geben ihn derselben Tür zurück; ehrliche Absagen sind
    /// die fehlende Gabe (Tür-Pflicht) sowie krumme Zahl und krummes
    /// JSON (Deck-Sache).
    #[test]
    fn draht_deck_treibt_die_leitung() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Kodex: Saat ohne Gabe, dann den gemeldeten Block zurücklesen.
        draht_dok_ausfuehren(&ctx, &mut st, "draht.kodex");
        meldet(&st, "draht.kodex");
        assert_eq!(
            &st.draht_felder["bytes"][..8],
            "57424E31",
            "WBN1 ins bytes-Feld"
        );
        st.draht_felder
            .insert("op_kodex".into(), "knoten_lesen".into());
        let zurueck = ctx
            .call(
                "draht.kodex",
                draht_dok_argumente(&st, "draht.kodex").unwrap(),
            )
            .unwrap();
        assert_eq!(zurueck["anzahl"], json!(2), "{zurueck}");
        // Varint: fehlender Wert mahnt offen die Tür, Krummes das Deck.
        st.log.clear();
        draht_dok_ausfuehren(&ctx, &mut st, "draht.varint");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("draht.varint FEHLER") && l.contains("fehlt")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.draht_felder.insert("wert".into(), "1.5".into());
        draht_dok_ausfuehren(&ctx, &mut st, "draht.varint");
        assert!(
            st.log.iter().any(|l| l.contains("draht.varint FEHLER")
                && l.contains("Feld 'wert' ist keine ganze Zahl")),
            "{:?}",
            st.log
        );
        st.draht_felder.insert("wert".into(), "300".into());
        draht_dok_ausfuehren(&ctx, &mut st, "draht.varint");
        meldet(&st, "draht.varint");
        assert_eq!(st.draht_felder["bytes"], "AC02", "300 kodiert AC02");
        st.draht_felder.insert("op_varint".into(), "lies".into());
        let wert = ctx
            .call(
                "draht.varint",
                draht_dok_argumente(&st, "draht.varint").unwrap(),
            )
            .unwrap();
        assert_eq!(wert["wert"], json!("300"), "{wert}");
        // Rahmen: schreiben, zurücklesen, der Assembler fährt den Strom.
        st.draht_felder.insert("op_rahmen".into(), "schreib".into());
        st.draht_felder.insert("koerper".into(), "FF00".into());
        draht_dok_ausfuehren(&ctx, &mut st, "draht.rahmen");
        meldet(&st, "draht.rahmen");
        st.draht_felder.insert("op_rahmen".into(), "lies".into());
        let rahmen = ctx
            .call(
                "draht.rahmen",
                draht_dok_argumente(&st, "draht.rahmen").unwrap(),
            )
            .unwrap();
        assert_eq!(rahmen["koerper"], json!("FF00"), "{rahmen}");
        st.draht_felder.insert("op_rahmen".into(), "setze".into());
        draht_dok_ausfuehren(&ctx, &mut st, "draht.rahmen");
        meldet(&st, "draht.rahmen");
        // Interest: die Vorlage-Saat liegt in der Weite des Beobachters.
        let sicht = ctx
            .call(
                "draht.sicht",
                draht_dok_argumente(&st, "draht.sicht").unwrap(),
            )
            .unwrap();
        assert_eq!(sicht["anzahl"], json!(2), "{sicht}");
        // Rolle: Vorhersage-Lauf und der Doktrin-Beweis des Zwillings.
        draht_dok_ausfuehren(&ctx, &mut st, "draht.rolle");
        meldet(&st, "draht.rolle");
        st.draht_felder.insert("op_rolle".into(), "zwilling".into());
        let zwilling = ctx
            .call(
                "draht.rolle",
                draht_dok_argumente(&st, "draht.rolle").unwrap(),
            )
            .unwrap();
        assert_eq!(zwilling["gleich"], json!(true), "{zwilling}");
        // Nachspiel: backen, dann den RPL1-Strom der Tür zurückgeben.
        st.draht_felder.insert("op_nach".into(), "backen".into());
        draht_dok_ausfuehren(&ctx, &mut st, "draht.nachspiel");
        meldet(&st, "draht.nachspiel");
        assert!(
            st.draht_felder["bytes"].starts_with("52504C31"),
            "RPL1-Marke: {}",
            st.draht_felder["bytes"]
        );
        st.draht_felder.insert("op_nach".into(), "lies".into());
        let protokoll = ctx
            .call(
                "draht.nachspiel",
                draht_dok_argumente(&st, "draht.nachspiel").unwrap(),
            )
            .unwrap();
        assert_eq!(protokoll["spiel"], json!("inseln"), "{protokoll}");
        // Wartezimmer: vier Befehle, eine ehrliche Abweisung im Antwortstrom.
        let zimmer = ctx
            .call(
                "draht.wartezimmer",
                draht_dok_argumente(&st, "draht.wartezimmer").unwrap(),
            )
            .unwrap();
        assert_eq!(zimmer["antworten"].as_array().unwrap().len(), 4, "{zimmer}");
        assert_eq!(
            zimmer["antworten"][0]["antwort"]["ereignis"],
            json!("lobby_created"),
            "{zimmer}"
        );
        assert_eq!(
            zimmer["antworten"][2]["antwort"]["ereignis"],
            json!("error"),
            "ohne Schlüssel muss der Beitritt abweisen: {zimmer}"
        );
        // Stimme: Rahmen bauen, dann den gemeldeten Strom zurücklesen.
        draht_dok_ausfuehren(&ctx, &mut st, "draht.stimme");
        meldet(&st, "draht.stimme");
        st.draht_felder.insert("op_stimme".into(), "lies".into());
        let stimme = ctx
            .call(
                "draht.stimme",
                draht_dok_argumente(&st, "draht.stimme").unwrap(),
            )
            .unwrap();
        assert_eq!(stimme["anzahl"], json!(4), "{stimme}");
        // Krummes JSON scheitert offen im Deck, bevor die Tür etwas hört.
        st.log.clear();
        st.draht_felder.insert("einheiten".into(), "quatsch".into());
        draht_dok_ausfuehren(&ctx, &mut st, "draht.kodex");
        assert!(
            st.log.iter().any(|l| l.contains("draht.kodex FEHLER")
                && l.contains("Feld 'einheiten' ist krummes JSON")),
            "{:?}",
            st.log
        );
        // Eine fremde Deck-Tür erfindet das Deck nicht.
        assert!(matches!(
            draht_dok_argumente(&st, "draht.fremd"),
            Err(e) if e.contains("unbekannte Deck-Tür")
        ));
    }

    /// Kiste UE27: das Belag-Deck deckt genau die sechs `belag.*`-Türen
    /// des Decal-Kästchens (M18, Kiste 7) — zustandslose Rechentüren,
    /// keine ist neu erfunden. Der Audit meldet grün.
    #[test]
    fn belag_deck_deeckt_die_belag_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(BELAG_DOK_TUEREN.len(), 6, "genau sechs Dokument-Türen");
        for tuer in BELAG_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Kiste UE27: jede Belag-Tür hat eine Vorgabe für jede Gabe — mit
    /// leeren Feldern antworten darum alle sechs formfest. Mit vollen
    /// Gaben (eigene Art, Zahlen, Maße) antworten ebenso alle formfest.
    #[test]
    fn belag_gaben_sind_formfest() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let leer = PanelState::default();
        for tuer in BELAG_DOK_TUEREN {
            ctx.call(*tuer, belag_dok_argumente(&leer, tuer).unwrap())
                .unwrap_or_else(|e| panic!("{tuer}: {e}"));
        }
        let mut felder = std::collections::HashMap::new();
        felder.insert("browser".into(), "1".into());
        felder.insert("art".into(), "spray".into());
        felder.insert("saat".into(), "42".into());
        felder.insert("rand".into(), "20".into());
        felder.insert("tiefe".into(), "0.25".into());
        felder.insert("teilung".into(), "3".into());
        felder.insert("staeke".into(), "0.5".into());
        felder.insert("zeit".into(), "15".into());
        felder.insert("lebensdauer".into(), "30".into());
        felder.insert("x".into(), "10".into());
        felder.insert("y".into(), "8".into());
        felder.insert("radius".into(), "5".into());
        let st = PanelState {
            belag_felder: felder,
            ..Default::default()
        };
        for tuer in BELAG_DOK_TUEREN {
            let arg = belag_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg) {
                panic!("{tuer}: volle Gabe abgewiesen: {e}");
            }
        }
    }

    /// Kiste UE27: der Deck-Weg treibt die sechs Türen durch die echte
    /// Registry — zustandslos heißt: zweimal gleiche Parameter, derselbe
    /// Stempel im gemeinsamen Feld. Die Kernversprechen bleiben heilig:
    /// keine Deckung außerhalb der Wurf-Box, Stärke 0 rubert kein Wort,
    /// vergangen heißt verschwunden, der Heilkreis nimmt fünf und lässt
    /// vier Ecken heilig. Ehrliche Absagen: krumme Ganzzahl, fremde Art
    /// und Bereichssprung melden die Türen, nicht-numerischer Text das
    /// Deck, bevor eine Tür etwas hört.
    #[test]
    fn belag_deck_treibt_die_wand() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Treppe: derselbe Knopf, zweimal gedrückt, derselbe Stempel.
        belag_dok_ausfuehren(&ctx, &mut st, "belag.stufe");
        meldet(&st, "belag.stufe");
        let erster = st.belag_felder["stempel"].clone();
        assert!(!erster.is_empty(), "Stempel gemeldet");
        belag_dok_ausfuehren(&ctx, &mut st, "belag.stufe");
        assert_eq!(st.belag_felder["stempel"], erster, "zustandslos");
        // Kanne: Lokalitätsbeweis — kein Texel außerhalb der Box rubert.
        let kanne = ctx
            .call(
                "belag.kanne",
                belag_dok_argumente(&st, "belag.kanne").unwrap(),
            )
            .unwrap();
        assert_eq!(kanne["sickert"], json!(0), "{kanne}");
        assert!(kanne["treffende"].as_u64().unwrap() > 0, "{kanne}");
        belag_dok_ausfuehren(&ctx, &mut st, "belag.kanne");
        meldet(&st, "belag.kanne");
        // Abdruck: bei Stärke 0 rubert kein Wort — alle Texel heilig.
        st.belag_felder.insert("staeke".into(), "0".into());
        let still = ctx
            .call(
                "belag.abdruck",
                belag_dok_argumente(&st, "belag.abdruck").unwrap(),
            )
            .unwrap();
        assert_eq!(still["verdunkelt"], json!(0), "{still}");
        assert_eq!(still["heller"], json!(0), "{still}");
        assert_eq!(still["heilig"], json!(1536), "{still}");
        st.belag_felder.insert("staeke".into(), "1".into());
        belag_dok_ausfuehren(&ctx, &mut st, "belag.abdruck");
        meldet(&st, "belag.abdruck");
        // Muster: drei Arten treffen verschieden viel.
        st.belag_felder.insert("art".into(), "spray".into());
        let muster = ctx
            .call(
                "belag.muster",
                belag_dok_argumente(&st, "belag.muster").unwrap(),
            )
            .unwrap();
        assert_ne!(
            muster["blut_treffende"], muster["spray_treffende"],
            "{muster}"
        );
        belag_dok_ausfuehren(&ctx, &mut st, "belag.muster");
        meldet(&st, "belag.muster");
        // Alter: vergangen heißt verschwunden — ohne jedes Raten.
        st.belag_felder.insert("zeit".into(), "60".into());
        st.belag_felder.insert("lebensdauer".into(), "60".into());
        let alt = ctx
            .call(
                "belag.alter",
                belag_dok_argumente(&st, "belag.alter").unwrap(),
            )
            .unwrap();
        assert_eq!(alt["verschwunden"], json!(true), "{alt}");
        belag_dok_ausfuehren(&ctx, &mut st, "belag.alter");
        meldet(&st, "belag.alter");
        // Heilen: der Kreis nimmt Mitte und Kanten, die Ecken bleiben.
        belag_dok_ausfuehren(&ctx, &mut st, "belag.heilen");
        meldet(&st, "belag.heilen");
        let heil = ctx
            .call(
                "belag.heilen",
                belag_dok_argumente(&st, "belag.heilen").unwrap(),
            )
            .unwrap();
        assert_eq!(heil["entfernte"], json!(5), "{heil}");
        assert_eq!(heil["ueberlebende"], json!(4), "{heil}");
        // Ehrliche Absagen: krumme Ganzzahl und Bereichssprung mahnt
        // die Tür offen, nicht-numerischen Text fängt das Deck ab.
        st.log.clear();
        st.belag_felder.insert("browser".into(), "0.5".into());
        belag_dok_ausfuehren(&ctx, &mut st, "belag.stufe");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("belag.stufe FEHLER") && l.contains("ganze Zahl")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.belag_felder.insert("browser".into(), "1".into());
        st.belag_felder.insert("x".into(), "99".into());
        belag_dok_ausfuehren(&ctx, &mut st, "belag.heilen");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("belag.heilen FEHLER") && l.contains("ganze Zahl")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.belag_felder.insert("x".into(), "".into());
        st.belag_felder.insert("tiefe".into(), "abc".into());
        belag_dok_ausfuehren(&ctx, &mut st, "belag.kanne");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("belag.kanne FEHLER")
                    && l.contains("Feld 'tiefe' ist keine Zahl")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.belag_felder.insert("tiefe".into(), "".into());
        st.belag_felder.insert("art".into(), "quatsch".into());
        belag_dok_ausfuehren(&ctx, &mut st, "belag.muster");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("belag.muster FEHLER") && l.contains("'art'")),
            "{:?}",
            st.log
        );
        // Eine fremde Deck-Tür erfindet das Deck nicht.
        assert!(matches!(
            belag_dok_argumente(&st, "belag.fremd"),
            Err(e) if e.contains("unbekannte Deck-Tür")
        ));
    }

    /// Kiste UE28: das Film-Deck deckt genau die sechs `film.*`-Türen
    /// des Nach-Kästchens (M18, Kiste 6) — zustandslose Rechentüren,
    /// keine ist neu erfunden. Der Audit meldet grün.
    #[test]
    fn film_deck_deckt_die_film_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(FILM_DOK_TUEREN.len(), 6, "genau sechs Dokument-Türen");
        for tuer in FILM_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Kiste UE28: jede Film-Tür hat eine Vorgabe für jede Gabe — mit
    /// leeren Feldern antworten darum alle sechs formfest. Mit vollen
    /// Gaben (Stufen, Blendwerte, Maße, Saat) antworten ebenso alle.
    #[test]
    fn film_gaben_sind_formfest() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let leer = PanelState::default();
        for tuer in FILM_DOK_TUEREN {
            ctx.call(*tuer, film_dok_argumente(&leer, tuer).unwrap())
                .unwrap_or_else(|e| panic!("{tuer}: {e}"));
        }
        let mut felder = std::collections::HashMap::new();
        felder.insert("browser".into(), "1".into());
        felder.insert("schwelle".into(), "2".into());
        felder.insert("rand".into(), "3".into());
        felder.insert("staeke".into(), "1".into());
        felder.insert("fokus".into(), "0.5".into());
        felder.insert("skala".into(), "8".into());
        felder.insert("max".into(), "2".into());
        felder.insert("schritte".into(), "6".into());
        felder.insert("staerke".into(), "2".into());
        felder.insert("stoerung".into(), "0.5".into());
        felder.insert("koernung".into(), "0.1".into());
        felder.insert("saat".into(), "42".into());
        felder.insert("aberration".into(), "0.3".into());
        let st = PanelState {
            film_felder: felder,
            ..Default::default()
        };
        for tuer in FILM_DOK_TUEREN {
            let arg = film_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg) {
                panic!("{tuer}: volle Gabe abgewiesen: {e}");
            }
        }
    }

    /// Kiste UE28: der Deck-Weg treibt die sechs Türen durch die echte
    /// Registry über dem Nachtgrund — zustandslos heißt: zweimal gleiche
    /// Parameter, derselbe Stempel. Die Kernversprechen bleiben heilig:
    /// die Treppe teilt denselben Kernel, Stärke 0 rubert kein Wort,
    /// max 0 rundet keins, ohne Störung bleibt jeder Ton, und der Zug
    /// muss an der Scherungsachse messbar mindern. Ehrliche Absagen:
    /// krumme Ganzzahl und Bereichssprung melden die Türen, nicht-
    /// numerischer Text das Deck, bevor eine Tür etwas hört.
    #[test]
    fn film_deck_treibt_den_nachtgrund() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Treppe: Desktop fährt das volle Kästchen ohne FXAA — und der
        // gleiche Knopf, zweimal gedrückt, denselben Stempel.
        let desktop = ctx.call("film.stufe", json!({})).unwrap();
        assert_eq!(desktop["geteilt"], json!(true), "{desktop}");
        assert_eq!(desktop["fxaa_an"], json!(false), "{desktop}");
        assert_eq!(desktop["schaerfe_an"], json!(true), "{desktop}");
        film_dok_ausfuehren(&ctx, &mut st, "film.stufe");
        meldet(&st, "film.stufe");
        let erster = st.film_felder["stempel"].clone();
        assert!(!erster.is_empty(), "Stempel gemeldet");
        film_dok_ausfuehren(&ctx, &mut st, "film.stufe");
        assert_eq!(st.film_felder["stempel"], erster, "zustandslos");
        // Browser-Stufe: derselbe Kernel, redlich gestuft — anderer
        // Wert, eigener Stempel.
        st.film_felder.insert("browser".into(), "1".into());
        let web = ctx
            .call("film.stufe", film_dok_argumente(&st, "film.stufe").unwrap())
            .unwrap();
        assert_eq!(web["fxaa_an"], json!(true), "{web}");
        assert_eq!(web["schaerfe_an"], json!(false), "{web}");
        assert_eq!(web["bloom_rand"], json!(3), "{web}");
        assert_ne!(web["stempel"], erster, "andere Stufe, anderer Stempel");
        st.film_felder.insert("browser".into(), "".into());
        // Blüte: der Leuchtpaß wächst nur — gewachsene und heilige
        // Texel machen die Wand voll. Bei Stärke 0 rubert kein Wort.
        let leucht = ctx.call("film.bloom", json!({})).unwrap();
        assert!(
            leucht["energie_nach"].as_f64().unwrap() > leucht["energie_vor"].as_f64().unwrap(),
            "{leucht}"
        );
        let (gew, heil, tex) = (
            leucht["gewachsene"].as_u64().unwrap(),
            leucht["heilig"].as_u64().unwrap(),
            leucht["texel"].as_u64().unwrap(),
        );
        assert!(gew > 0, "{leucht}");
        assert_eq!(gew + heil, tex, "additiv: gewachsen oder heilig");
        film_dok_ausfuehren(&ctx, &mut st, "film.bloom");
        meldet(&st, "film.bloom");
        st.film_felder.insert("staeke".into(), "0".into());
        let still = ctx
            .call("film.bloom", film_dok_argumente(&st, "film.bloom").unwrap())
            .unwrap();
        assert_eq!(still["gewachsene"], json!(0), "{still}");
        assert_eq!(still["heilig"], still["texel"], "{still}");
        st.film_felder.insert("staeke".into(), "".into());
        // Schärfe: max 0 heißt Scheibe zu — kein Texel wird gerundet.
        st.film_felder.insert("max".into(), "0".into());
        let scharf = ctx
            .call(
                "film.schaerfe",
                film_dok_argumente(&st, "film.schaerfe").unwrap(),
            )
            .unwrap();
        assert_eq!(scharf["gerundet"], json!(0), "{scharf}");
        assert_eq!(scharf["heilig"], scharf["texel"], "{scharf}");
        st.film_felder.insert("max".into(), "".into());
        film_dok_ausfuehren(&ctx, &mut st, "film.schaerfe");
        meldet(&st, "film.schaerfe");
        // Zug: an der Scherungsachse muss der Pass messbar mindern;
        // bei Stärke 0 steht die Ruhelage-Zeile still — alles heilig.
        let der_zug = ctx.call("film.zug", json!({})).unwrap();
        assert!(
            der_zug["kante_x_nach"].as_u64().unwrap() < der_zug["kante_x_vor"].as_u64().unwrap(),
            "{der_zug}"
        );
        film_dok_ausfuehren(&ctx, &mut st, "film.zug");
        meldet(&st, "film.zug");
        st.film_felder.insert("staerke".into(), "0".into());
        let ruh = ctx
            .call("film.zug", film_dok_argumente(&st, "film.zug").unwrap())
            .unwrap();
        assert_eq!(ruh["kantig_nach"], ruh["kantig_vor"], "{ruh}");
        assert_eq!(ruh["kante_x_nach"], ruh["kante_x_vor"], "{ruh}");
        st.film_felder.insert("staerke".into(), "".into());
        // Korn: ohne Störung, Körnung und Aberration bleibt jeder Ton
        // — kein Texel wird heller. Dieselbe Saat, zweimal gemeldet,
        // dasselbe Kornwort.
        st.film_felder.insert("stoerung".into(), "0".into());
        st.film_felder.insert("koernung".into(), "0".into());
        st.film_felder.insert("aberration".into(), "0".into());
        let glatt = ctx
            .call("film.korn", film_dok_argumente(&st, "film.korn").unwrap())
            .unwrap();
        assert_eq!(glatt["heller"], json!(0), "{glatt}");
        assert!(glatt["dunkler"].as_u64().unwrap() > 0, "{glatt}");
        assert_eq!(glatt["eckenfaktor"].as_f64().unwrap(), 1.0, "{glatt}");
        let saat = ctx
            .call("film.korn", film_dok_argumente(&st, "film.korn").unwrap())
            .unwrap();
        assert_eq!(
            saat["korn_0_0"], glatt["korn_0_0"],
            "zustandslos: gleiche Saat, gleiches Kornwort"
        );
        st.film_felder.insert("stoerung".into(), "".into());
        st.film_felder.insert("koernung".into(), "".into());
        st.film_felder.insert("aberration".into(), "".into());
        film_dok_ausfuehren(&ctx, &mut st, "film.korn");
        meldet(&st, "film.korn");
        // Boden: in glatten Flächen bitgleicher Durchgriff — der
        // Treppe-Bild hat weiße Blöcke, die bleiben, wie sie sind.
        let boden = ctx.call("film.fxaa", json!({})).unwrap();
        assert!(boden["heilig"].as_u64().unwrap() > 0, "{boden}");
        let zweiter = ctx.call("film.fxaa", json!({})).unwrap();
        assert_eq!(boden["stempel"], zweiter["stempel"], "zustandslos");
        film_dok_ausfuehren(&ctx, &mut st, "film.fxaa");
        meldet(&st, "film.fxaa");
        assert_eq!(
            st.film_felder["stempel"],
            zweiter["stempel"].as_str().unwrap()
        );
        // Ehrliche Absagen: krumme und sprungige Ganzzahl mahnen die
        // Türen offen; nicht-numerischen Text fängt das Deck ab.
        st.log.clear();
        st.film_felder.insert("browser".into(), "0.5".into());
        film_dok_ausfuehren(&ctx, &mut st, "film.stufe");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("film.stufe FEHLER") && l.contains("ganze Zahl")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.film_felder.insert("browser".into(), "".into());
        st.film_felder.insert("max".into(), "9".into());
        film_dok_ausfuehren(&ctx, &mut st, "film.schaerfe");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("film.schaerfe FEHLER") && l.contains("ganze Zahl")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.film_felder.insert("max".into(), "".into());
        st.film_felder.insert("schwelle".into(), "0.01".into());
        film_dok_ausfuehren(&ctx, &mut st, "film.bloom");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("film.bloom FEHLER") && l.contains("muss zwischen")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.film_felder.insert("schwelle".into(), "".into());
        st.film_felder.insert("rand".into(), "abc".into());
        film_dok_ausfuehren(&ctx, &mut st, "film.bloom");
        assert!(
            st.log.iter().any(
                |l| l.contains("film.bloom FEHLER") && l.contains("Feld 'rand' ist keine Zahl")
            ),
            "{:?}",
            st.log
        );
        // Eine fremde Deck-Tür erfindet das Deck nicht.
        assert!(matches!(
            film_dok_argumente(&st, "film.fremd"),
            Err(e) if e.contains("unbekannte Deck-Tür")
        ));
    }

    /// Kiste UE29: das Cluster-Deck deckt genau die fünf `cluster.*`-
    /// Türen des Beleuchtungs-Kästchens (M18, Kiste 4) — zustandslose
    /// Rechentüren, keine ist neu erfunden. Der Audit meldet grün.
    #[test]
    fn cluster_deck_deeckt_die_cluster_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(CLUSTER_DOK_TUEREN.len(), 5, "genau fünf Dokument-Türen");
        for tuer in CLUSTER_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Kiste UE29: jede Cluster-Tür hat eine Vorgabe für jede Gabe —
    /// mit leeren Feldern antworten darum alle fünf formfest. Mit vollen
    /// Gaben (Browser-Schalter, Schirm, Anker, Lichterzahl, Pixelmaß)
    /// antworten ebenso alle.
    #[test]
    fn cluster_gaben_sind_formfest() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let leer = PanelState::default();
        for tuer in CLUSTER_DOK_TUEREN {
            ctx.call(*tuer, cluster_dok_argumente(&leer, tuer).unwrap())
                .unwrap_or_else(|e| panic!("{tuer}: {e}"));
        }
        let mut felder = std::collections::HashMap::new();
        felder.insert("browser".into(), "ja".into());
        felder.insert("breit".into(), "640".into());
        felder.insert("hoch".into(), "360".into());
        felder.insert("nah".into(), "0.5".into());
        felder.insert("fern".into(), "1000".into());
        felder.insert("anzahl".into(), "300".into());
        felder.insert("x".into(), "100".into());
        felder.insert("y".into(), "50".into());
        felder.insert("scheibe".into(), "1".into());
        let st = PanelState {
            cluster_felder: felder,
            ..Default::default()
        };
        for tuer in CLUSTER_DOK_TUEREN {
            let arg = cluster_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            if let Err(e) = ctx.call(tuer, arg) {
                panic!("{tuer}: volle Gabe abgewiesen: {e}");
            }
        }
    }

    /// Kiste UE29: der Deck-Weg treibt die fünf Türen durch die echte
    /// Registry — zustandslos heißt: zweimal gleiche Parameter,
    /// derselbe Stempel. Die Kernversprechen bleiben heilig: die Treppe
    /// teilt denselben Kernel (beide Stufen melden gleichen Stempel,
    /// nur der Name wechselt), die Druse in der Mitte drückt über die
    /// Kappe, die Kappe behält höchstens sieben je Cluster, der
    /// Überlauf legt offen, was er verwirft, und am Mittel-Pixel stutzt
    /// die Kappe sichtbar. Ehrliche Absagen: krumme und sprungige
    /// Zahlen melden die Türen, Nicht-Ja/Nein und nicht-numerischer
    /// Text fängt das Deck ab.
    #[test]
    fn cluster_deck_treibt_den_schwarm() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let mut st = PanelState::default();
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Treppe: ein Kernel, geteilt statt verschwiegen — beide Baustufen
        // melden denselben Stempel, nur der Name wechselt.
        let voll = ctx.call("cluster.stufe", json!({})).unwrap();
        assert_eq!(voll["stufe"], json!("voll"), "{voll}");
        assert_eq!(voll["geteilt"], json!(true), "{voll}");
        let mut felder = std::collections::HashMap::new();
        felder.insert("browser".into(), "ja".into());
        let halb_st = PanelState {
            cluster_felder: felder,
            ..Default::default()
        };
        let halb = ctx
            .call(
                "cluster.stufe",
                cluster_dok_argumente(&halb_st, "cluster.stufe").unwrap(),
            )
            .unwrap();
        assert_eq!(halb["stufe"], json!("halb"), "{halb}");
        assert_eq!(
            halb["stempel"], voll["stempel"],
            "geteilter Kernel: derselbe Stempel"
        );
        cluster_dok_ausfuehren(&ctx, &mut st, "cluster.stufe");
        meldet(&st, "cluster.stufe");
        let erster = st.cluster_felder["stempel"].clone();
        assert!(!erster.is_empty(), "Stempel gemeldet");
        cluster_dok_ausfuehren(&ctx, &mut st, "cluster.stufe");
        assert_eq!(st.cluster_felder["stempel"], erster, "zustandslos");
        // Schwarm: die Druse in der Mitte drückt über die Kappe — hier
        // greift sie, das ist der Ort des Übels wie des Beweises.
        let schwarm = ctx.call("cluster.schwarm", json!({})).unwrap();
        assert_eq!(schwarm["anzahl"], json!(200), "{schwarm}");
        assert!(schwarm["mitte"].as_u64().unwrap() > 7, "{schwarm}");
        let zweiter = ctx.call("cluster.schwarm", json!({})).unwrap();
        assert_eq!(schwarm["stempel"], zweiter["stempel"], "zustandslos");
        cluster_dok_ausfuehren(&ctx, &mut st, "cluster.schwarm");
        meldet(&st, "cluster.schwarm");
        // Aufnahme: die Belegungsdichte — höchstens listet nie mehr als
        // die Kappe, und Belegtes liegt im Raster.
        let aufnahme = ctx.call("cluster.aufnahme", json!({})).unwrap();
        assert!(aufnahme["belegte"].as_u64().unwrap() > 0, "{aufnahme}");
        assert!(
            aufnahme["belegte"].as_u64().unwrap() <= aufnahme["cluster"].as_u64().unwrap(),
            "{aufnahme}"
        );
        assert!(aufnahme["hoechste"].as_u64().unwrap() <= 7, "{aufnahme}");
        cluster_dok_ausfuehren(&ctx, &mut st, "cluster.aufnahme");
        meldet(&st, "cluster.aufnahme");
        // Überlauf: offen gelegt statt verschluckt — die Kappe kostet
        // gekappte Cluster und verworfene Lichter, und die größte
        // Rohliste war nie kleiner als die Kappe.
        let ueber = ctx.call("cluster.ueberlauf", json!({})).unwrap();
        assert_eq!(ueber["kappe"], json!(7), "{ueber}");
        assert!(ueber["gekappte"].as_u64().unwrap() > 0, "{ueber}");
        assert!(ueber["verworfene"].as_u64().unwrap() > 0, "{ueber}");
        assert!(ueber["groesste_rohliste"].as_u64().unwrap() > 7, "{ueber}");
        cluster_dok_ausfuehren(&ctx, &mut st, "cluster.ueberlauf");
        meldet(&st, "cluster.ueberlauf");
        // Pixel: die Kappe behält höchstens sieben, und am Mittel-Pixel
        // stutzt sie sichtbar — Bedeckung liegt über dem Behaltenen.
        let pixel = ctx.call("cluster.pixel", json!({})).unwrap();
        assert!(pixel["anzahl"].as_u64().unwrap() <= 7, "{pixel}");
        assert!(
            pixel["bedeckung"].as_u64().unwrap() > pixel["anzahl"].as_u64().unwrap(),
            "{pixel}"
        );
        assert!(pixel["gestutzt"].as_u64().unwrap() > 0, "{pixel}");
        cluster_dok_ausfuehren(&ctx, &mut st, "cluster.pixel");
        meldet(&st, "cluster.pixel");
        // Ehrliche Absagen: Nicht-Ja/Nein und Text fängt das Deck ab,
        // Bereich und Ganzzahl melden die Türen offen.
        st.log.clear();
        st.cluster_felder
            .insert("browser".into(), "vielleicht".into());
        cluster_dok_ausfuehren(&ctx, &mut st, "cluster.stufe");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("cluster.stufe FEHLER") && l.contains("kein Ja/Nein")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.cluster_felder.insert("browser".into(), "".into());
        st.cluster_felder.insert("breit".into(), "16".into());
        cluster_dok_ausfuehren(&ctx, &mut st, "cluster.aufnahme");
        assert!(
            st.log.iter().any(
                |l| l.contains("cluster.aufnahme FEHLER") && l.contains("zwischen 32 und 4096")
            ),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.cluster_felder.insert("breit".into(), "".into());
        st.cluster_felder.insert("anzahl".into(), "1.5".into());
        cluster_dok_ausfuehren(&ctx, &mut st, "cluster.schwarm");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("cluster.schwarm FEHLER") && l.contains("ganze Zahl")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.cluster_felder.insert("anzahl".into(), "".into());
        st.cluster_felder.insert("scheibe".into(), "9".into());
        cluster_dok_ausfuehren(&ctx, &mut st, "cluster.pixel");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("cluster.pixel FEHLER") && l.contains("ganze Zahl")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.cluster_felder.insert("scheibe".into(), "".into());
        st.cluster_felder.insert("x".into(), "abc".into());
        cluster_dok_ausfuehren(&ctx, &mut st, "cluster.pixel");
        assert!(
            st.log.iter().any(
                |l| l.contains("cluster.pixel FEHLER") && l.contains("Feld 'x' ist keine Zahl")
            ),
            "{:?}",
            st.log
        );
        // Eine fremde Deck-Tür erfindet das Deck nicht.
        assert!(matches!(
            cluster_dok_argumente(&st, "cluster.fremd"),
            Err(e) if e.contains("unbekannte Deck-Tür")
        ));
    }

    /// Kiste UE30: das Feld-Deck deckt genau die fünf `feld.*`-Türen des
    /// Strömungsfeld-Kerns (M17, Kiste A) — zustandslose Rechentüren,
    /// keine ist neu erfunden. Der Audit meldet grün.
    #[test]
    fn feld_deck_deeckt_die_feld_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(FELD_DOK_TUEREN.len(), 5, "genau fünf Dokument-Türen");
        for tuer in FELD_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Kiste UE30: mit leeren Feldern bleiben die Gaben bei der Tür — der
    /// Stapel und die Parität antworten formfest, Wirbel, Schub und
    /// Abfrage sagen offen ab, dass ihnen die Pflichtliste fehlt. Mit
    /// vollen Gaben (Zahlen, Paare, Tupellisten) antworten alle fünf.
    #[test]
    fn feld_gaben_sind_formfest() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let leer = PanelState::default();
        for tuer in ["feld.stapel", "feld.paritaet"] {
            let arg = feld_dok_argumente(&leer, tuer).unwrap();
            ctx.call(tuer, arg)
                .unwrap_or_else(|e| panic!("{tuer}: {e}"));
        }
        for (tuer, erwartet) in [
            ("feld.wirbel", "keine Wirbel gegeben"),
            ("feld.schub", "keine Schuebe gegeben"),
            ("feld.abfrage", "keine Punkte gegeben"),
        ] {
            let arg = feld_dok_argumente(&leer, tuer).unwrap();
            let e = ctx.call(tuer, arg).unwrap_err();
            assert!(e.contains(erwartet), "{tuer}: {e}");
        }
        let mut felder = std::collections::HashMap::new();
        for (name, wert) in [
            ("ebenen", "2"),
            ("kante", "16"),
            ("zellenweite", "0.5"),
            ("taktdauer", "0.0333333"),
            ("wind", "2,0"),
            ("turbulenz", "0.1"),
            ("wirbelkraft", "1.5"),
            ("laeufe", "16"),
            ("samen", "7"),
            ("schritte", "2"),
            ("wirbel_liste", "0,0,3"),
            ("schuebe", "4,4,1,0"),
            ("punkte", "0,0;12,4"),
            ("kamera", "0,0"),
            ("hindernisse", "-1,-1,1,1"),
        ] {
            felder.insert(name.into(), wert.into());
        }
        let st = PanelState {
            feld_felder: felder,
            ..Default::default()
        };
        for tuer in FELD_DOK_TUEREN {
            let arg = feld_dok_argumente(&st, tuer).unwrap_or_else(|e| panic!("{tuer}: {e}"));
            ctx.call(tuer, arg)
                .unwrap_or_else(|e| panic!("{tuer}: volle Gabe abgewiesen: {e}"));
        }
    }

    /// Kiste UE30: der Deck-Weg treibt die fünf Türen durch die echte
    /// Registry — zustandslos heißt: zweimal gleiche Parameter, derselbe
    /// Stempel. Die Kernversprechen bleiben heilig: die Parität hält
    /// seriell wie über den Pool und liefert Spur und Stempel wie der
    /// Stapel (ein Kernel, geteilt statt verschwiegen), ein Wirbel dreht
    /// die Spur und bläst nicht auf, ein Schub bläst auf (die Divergenz
    /// steigt messbar), die Abfrage liest den Grundwind und ein
    /// Hindernis macht fest. Ehrliche Absagen: krumme und sprungige
    /// Zahlen melden die Türen offen, unpaarige Listen und
    /// nicht-numerischer Text fängt das Deck ab, bevor eine Tür hört.
    #[test]
    fn feld_deck_treibt_die_stroemung() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let meldet = |pst: &PanelState, tuer: &str| {
            assert!(
                pst.log.iter().any(|l| l.starts_with(&format!("{tuer} →"))),
                "{tuer}: {:?}",
                pst.log
            );
        };
        // Leere Gaben: der Stapel tritt mit seinen Vorgaben an, und die
        // Parität nimmt dieselben Vorgaben — Spur und Stempel gleich.
        let leer = ctx.call("feld.stapel", json!({})).unwrap();
        assert_eq!(leer["kennzahlen"]["ebenen"], json!(3), "{leer}");
        assert_eq!(leer["kennzahlen"]["kante"], json!(48), "{leer}");
        let pare = ctx.call("feld.paritaet", json!({})).unwrap();
        assert_eq!(pare["gleich_serien"], json!(true), "{pare}");
        assert_eq!(pare["gleich_parallell"], json!(true), "{pare}");
        assert_eq!(pare["spur"], leer["spur"], "leer = dieselben Vorgaben");
        assert_eq!(pare["stempel"], leer["stempel"], "derselbe Stempel");
        // Volle Gaben auf kleinem Raster (2 Ebenen, Kante 16): Wirbel,
        // Schub, Hindernis und zwei Takte.
        let mut felder = std::collections::HashMap::new();
        for (name, wert) in [
            ("ebenen", "2"),
            ("kante", "16"),
            ("wirbel_liste", "0,0,3"),
            ("schuebe", "4,4,1,0"),
            ("punkte", "0,0"),
            ("hindernisse", "-1,-1,1,1"),
            ("schritte", "2"),
        ] {
            felder.insert(name.into(), wert.into());
        }
        let st_alle = PanelState {
            feld_felder: felder,
            ..Default::default()
        };
        let arg = |tuer: &str| feld_dok_argumente(&st_alle, tuer).unwrap();
        // Stapel: ein Wirbel, ein Schub, ein Hindernis — die Zahl der
        // Gaben wird redlich gezählt.
        let stapel = ctx.call("feld.stapel", arg("feld.stapel")).unwrap();
        assert_eq!(stapel["wirbel"], json!(1), "{stapel}");
        assert_eq!(stapel["schuebe"], json!(1), "{stapel}");
        assert_eq!(stapel["hindernisse"], json!(1), "{stapel}");
        assert_eq!(stapel["schritte"], json!(2), "{stapel}");
        assert_eq!(stapel["kennzahlen"]["getaktet"], json!(2), "{stapel}");
        // Die Parität nimmt dieselben Gaben und liefert Spur und Stempel
        // wie der Stapel — ein Kernel, geteilt statt verschwiegen.
        let pare = ctx.call("feld.paritaet", arg("feld.paritaet")).unwrap();
        assert_eq!(pare["gleich_serien"], json!(true), "{pare}");
        assert_eq!(pare["gleich_parallell"], json!(true), "{pare}");
        assert_eq!(pare["spur"], stapel["spur"], "derselbe Kernel");
        // Wirbel: die Spur dreht sich (vor und gesetzt verschieden), und
        // die Divergenz bläst nicht auf — sie fällt statt zu steigen.
        let wirbel = ctx.call("feld.wirbel", arg("feld.wirbel")).unwrap();
        assert_eq!(wirbel["art"], json!("wirbel"), "{wirbel}");
        assert_eq!(wirbel["wirkung"], json!(1), "{wirbel}");
        assert_eq!(wirbel["geaendert"], json!(true), "{wirbel}");
        assert_ne!(wirbel["spur_vor"], wirbel["spur_gesetzt"], "{wirbel}");
        assert!(
            wirbel["divergenzen_gesetzt"].as_f64().unwrap()
                <= wirbel["divergenzen"].as_f64().unwrap(),
            "der Wirbel bläst nicht auf: {wirbel}"
        );
        // Schub: die Spur ändert sich, und die Divergenz steigt messbar —
        // ein Schub bläst auf.
        let schub = ctx.call("feld.schub", arg("feld.schub")).unwrap();
        assert_eq!(schub["art"], json!("schub"), "{schub}");
        assert_eq!(schub["wirkung"], json!(1), "{schub}");
        assert_eq!(schub["geaendert"], json!(true), "{schub}");
        assert!(
            schub["divergenzen_gesetzt"].as_f64().unwrap() > schub["divergenzen"].as_f64().unwrap(),
            "der Schub bläst auf: {schub}"
        );
        // Abfrage: im Hindernis steht das Feld still — der Punkt ist fest.
        let abfrage = ctx.call("feld.abfrage", arg("feld.abfrage")).unwrap();
        assert_eq!(abfrage["punkte"][0]["fest"], json!(true), "{abfrage}");
        assert_eq!(
            abfrage["punkte"][0]["geschwindigkeit"],
            json!([0.0, 0.0]),
            "{abfrage}"
        );
        // Wind weht: die Abfrage liest den Grundwind an der Kamerastelle.
        let mut felder = std::collections::HashMap::new();
        for (name, wert) in [
            ("ebenen", "2"),
            ("kante", "16"),
            ("wind", "2,0"),
            ("punkte", "0,0"),
            ("schritte", "4"),
        ] {
            felder.insert(name.into(), wert.into());
        }
        let st_wind = PanelState {
            feld_felder: felder,
            ..Default::default()
        };
        let abfrage = ctx
            .call(
                "feld.abfrage",
                feld_dok_argumente(&st_wind, "feld.abfrage").unwrap(),
            )
            .unwrap();
        assert!(
            abfrage["punkte"][0]["geschwindigkeit"][0].as_f64().unwrap() > 0.0,
            "{abfrage}"
        );
        assert_eq!(abfrage["punkte"][0]["fest"], json!(false), "{abfrage}");
        // Deck-Weg: ein Klick auf den Wirbel meldet in die Konsole und
        // legt den Stempel ins gemeinsame Feld — zweimal derselbe.
        let mut st = PanelState {
            feld_felder: st_alle.feld_felder.clone(),
            ..Default::default()
        };
        feld_dok_ausfuehren(&ctx, &mut st, "feld.wirbel");
        meldet(&st, "feld.wirbel");
        let erster = st.feld_felder["stempel"].clone();
        assert_eq!(erster.len(), 16, "Stempel hex16: {erster}");
        assert_eq!(
            erster,
            wirbel["stempel"].as_str().unwrap(),
            "Deck und direkter Weg tragen denselben Stempel"
        );
        feld_dok_ausfuehren(&ctx, &mut st, "feld.wirbel");
        assert_eq!(st.feld_felder["stempel"], erster, "zustandslos");
        for tuer in ["feld.stapel", "feld.schub", "feld.abfrage", "feld.paritaet"] {
            feld_dok_ausfuehren(&ctx, &mut st, tuer);
            meldet(&st, tuer);
        }
        // Ehrliche Absagen: krumme und sprungige Zahlen melden die Türen
        // offen, unpaarige Listen und Text fängt das Deck ab.
        st.log.clear();
        st.feld_felder.insert("ebenen".into(), "1.5".into());
        feld_dok_ausfuehren(&ctx, &mut st, "feld.stapel");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("feld.stapel FEHLER")
                    && l.contains("ganze Zahl zwischen 1 und 8")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.feld_felder.insert("ebenen".into(), "".into());
        st.feld_felder.insert("zellenweite".into(), "0".into());
        feld_dok_ausfuehren(&ctx, &mut st, "feld.stapel");
        assert!(
            st.log.iter().any(
                |l| l.contains("feld.stapel FEHLER") && l.contains("Zahl zwischen 0.01 und 64")
            ),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.feld_felder.insert("zellenweite".into(), "".into());
        st.feld_felder.insert("wind".into(), "1".into());
        feld_dok_ausfuehren(&ctx, &mut st, "feld.stapel");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("Feld 'wind' ist kein Zahlenpaar x,z: 1")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.feld_felder.insert("wind".into(), "".into());
        st.feld_felder.insert("wirbel_liste".into(), "1,2".into());
        feld_dok_ausfuehren(&ctx, &mut st, "feld.wirbel");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("Feld 'wirbel_liste': '1,2' hat 2 Zahlen statt 3")),
            "{:?}",
            st.log
        );
        st.log.clear();
        st.feld_felder.insert("wirbel_liste".into(), "1,x,3".into());
        feld_dok_ausfuehren(&ctx, &mut st, "feld.wirbel");
        assert!(
            st.log
                .iter()
                .any(|l| l.contains("Feld 'wirbel_liste' ist keine Zahl: x")),
            "{:?}",
            st.log
        );
        // Eine fremde Deck-Tür erfindet das Deck nicht.
        assert!(matches!(
            feld_dok_argumente(&st, "feld.fremd"),
            Err(e) if e.contains("unbekannte Deck-Tür")
        ));
    }

    /// Kiste UE31: das Gewässer-Deck deckt genau die fünf `wasser.*`-Türen
    /// des Gewässer-Kästchens (M14) — Kurve, Tief, Zellen, Band und Carve.
    /// Keine ist erfunden, der Audit meldet grün.
    #[test]
    fn wasser_deck_deeckt_die_wasser_tueren() {
        let ctx = EditorContext::new(Vec3::ZERO);
        assert_eq!(WASSER_DOK_TUEREN.len(), 5, "genau fünf Dokument-Türen");
        for tuer in WASSER_DOK_TUEREN {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    /// Kiste UE31: ohne Name baut das Deck nichts — keine Tür hört etwas
    /// Schiefes. Halbe Autorschaft (Kern ohne Ganzes, Zierrat ohne Kern)
    /// und krumme Zeilen (Text in Zahlenfeldern, unpaarige Punkte)
    /// scheitern offen, bevor eine Tür etwas hört; die Relief-Tür wehrt
    /// ohne Relief, eine erfundene Deck-Tür kennt das Deck nicht.
    #[test]
    fn wasser_gaben_sind_formfest() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let felder = |liste: &[(&str, &str)]| {
            let mut f = std::collections::HashMap::new();
            for (k, v) in liste {
                f.insert((*k).to_string(), (*v).to_string());
            }
            PanelState {
                wasser_felder: f,
                ..Default::default()
            }
        };
        let leer = PanelState::default();
        for tuer in WASSER_DOK_TUEREN {
            let e = wasser_dok_argumente(&leer, tuer).unwrap_err();
            assert!(e.contains("Feld 'name' fehlt"), "{tuer}: {e}");
        }
        // Der Name allein ist noch kein Gewässer: die Tür meldet offen,
        // dass ihr das Dokument den Eintrag schuldig bleibt.
        let st = felder(&[("name", "bach")]);
        let arg = wasser_dok_argumente(&st, "wasser.kurve").unwrap();
        let e = ctx.call("wasser.kurve", arg).unwrap_err();
        assert!(e.contains("fehlt im Dokument"), "{e}");
        // Und die Carve-Tur wehrt ohne Relief, ehe sie nach Kurven sucht.
        let e = ctx
            .call(
                "wasser.carve",
                wasser_dok_argumente(&st, "wasser.carve").unwrap(),
            )
            .unwrap_err();
        assert!(e.contains("kein Relief"), "{e}");
        // Halbe Autorschaft ist keine: Kern ohne Breite und Tiefe bleibt
        // unvollständig, Zierrat ohne Kern ist leerer Prunk.
        let st = felder(&[("name", "bach"), ("punkte", "0,0;0,400")]);
        let e = wasser_dok_argumente(&st, "wasser.kurve").unwrap_err();
        assert!(e.contains("zum Authorn fehlen"), "{e}");
        let st = felder(&[("name", "bach"), ("fliessen", "1.5")]);
        let e = wasser_dok_argumente(&st, "wasser.band").unwrap_err();
        assert!(e.contains("ganze Beschreibung"), "{e}");
        // Die Tief-Tür will ihren Punkt — genau zwei Zahlen, x und z.
        let st = felder(&[("name", "bach")]);
        let e = wasser_dok_argumente(&st, "wasser.tief").unwrap_err();
        assert!(e.contains("Feld 'position' fehlt"), "{e}");
        for (text, erwartet) in [
            ("1", "ist kein Zahlenpaar"),
            ("1,2,3", "ist kein Zahlenpaar"),
            ("x,1", "ist keine Zahl"),
        ] {
            let st = felder(&[("name", "bach"), ("position", text)]);
            let e = wasser_dok_argumente(&st, "wasser.tief").unwrap_err();
            assert!(e.contains(erwartet), "{text}: {e}");
        }
        // Dasselbe Maß liegt an den Stützpunkten — zwei Zahlen je Zeile.
        for (text, erwartet) in [
            ("1,2;3", "hat 1 Zahlen statt 2"),
            ("1,2,3;4,5", "hat 3 Zahlen statt 2"),
            ("1,2;a,4", "ist keine Zahl"),
        ] {
            let st = felder(&[
                ("name", "bach"),
                ("punkte", text),
                ("breite", "8"),
                ("tiefe", "2"),
            ]);
            let e = wasser_dok_argumente(&st, "wasser.kurve").unwrap_err();
            assert!(e.contains(erwartet), "{text}: {e}");
        }
        // Text in Zahlenfeldern ist dem Deck zu krumm — es prüft selbst,
        // ehe eine Tür Verdächtiges hört.
        let st = felder(&[
            ("name", "bach"),
            ("punkte", "0,0;0,400"),
            ("breite", "nass"),
            ("tiefe", "2"),
        ]);
        let e = wasser_dok_argumente(&st, "wasser.kurve").unwrap_err();
        assert!(e.contains("ist keine Zahl"), "breite: {e}");
        let st = felder(&[
            ("name", "bach"),
            ("punkte", "0,0;0,400"),
            ("breite", "8"),
            ("tiefe", "nass"),
        ]);
        let e = wasser_dok_argumente(&st, "wasser.kurve").unwrap_err();
        assert!(e.contains("ist keine Zahl"), "tiefe: {e}");
        let st = felder(&[("name", "bach"), ("schritt", "nass")]);
        let e = wasser_dok_argumente(&st, "wasser.kurve").unwrap_err();
        assert!(e.contains("ist keine Zahl"), "schritt: {e}");
        let st = felder(&[
            ("name", "bach"),
            ("punkte", "0,0;0,400"),
            ("breite", "8"),
            ("tiefe", "2"),
            ("fliessen", "nass"),
        ]);
        let e = wasser_dok_argumente(&st, "wasser.band").unwrap_err();
        assert!(e.contains("ist keine Zahl"), "fliessen: {e}");
        // Die Schalter bauen Gaben, wo die Tür sie erwartet.
        let st = felder(&[("name", "bach"), ("mit_punkte", "an")]);
        let arg = wasser_dok_argumente(&st, "wasser.kurve").unwrap();
        assert_eq!(arg["mit_punkte"], json!(true), "{arg}");
        let st = felder(&[("name", "bach"), ("entfernen", "an")]);
        let arg = wasser_dok_argumente(&st, "wasser.kurve").unwrap();
        assert_eq!(arg["wirkung"], json!("entfernen"), "{arg}");
        // Eine erfundene Deck-Tür erfindet das Deck nicht.
        let e = wasser_dok_argumente(&leer, "wasser.fremd").unwrap_err();
        assert!(e.contains("unbekannte Deck-Tür"), "{e}");
    }

    /// Kiste UE31: der Antriebslauf durchs Terrain-Panel — die Kurve
    /// authored aus den Deck-Feldern und meldet Länge und Proben, die
    /// Tief-Tür misst die exakte Distanz zur Polyline (Mitte naß, Rand
    /// trocken), die Zellen indexieren die nasse Clipmap, das Band legt
    /// die Schienen mit dem Goldstempel, und der Carve senkt dasselbe
    /// live Relief durch dieselbe Historie wie der Pinsel des Panels:
    /// zweimal gestochen gräbt tiefer, zwei Rück gleichen wieder aus.
    /// Was die Tür an Stempel meldet, steht im gemeinsamen Feld.
    #[test]
    fn wasser_deck_treibt_durchs_pult() {
        let ctx = EditorContext::new(Vec3::ZERO);
        ctx.call("terrain.demo", json!({})).unwrap();
        let mut st = PanelState::default();
        for (k, v) in [
            ("name", "bach"),
            ("punkte", "0,0;0,400"),
            ("breite", "8"),
            ("tiefe", "2"),
            ("schritt", "10"),
            ("position", "0,200"),
            ("kante", "64"),
        ] {
            st.wasser_felder.insert(k.into(), v.into());
        }
        // Die Kurve authored: 41 Proben, 400 m Viertel-Millimeter-Quants,
        // und die Wiederholung meldet denselben Stempel.
        wasser_dok_ausfuehren(&ctx, &mut st, "wasser.kurve");
        assert!(
            st.log.iter().any(|l| l.starts_with("wasser.kurve →")),
            "{:?}",
            st.log
        );
        assert_eq!(
            st.wasser_felder.get("stempel").map(|s| s.as_str()),
            Some("bae9a945655dc46a")
        );
        let kurve = ctx
            .call(
                "wasser.kurve",
                wasser_dok_argumente(&st, "wasser.kurve").unwrap(),
            )
            .unwrap();
        assert_eq!(kurve["proben"], json!(41));
        assert_eq!(kurve["laenge_quant"], json!(1_638_400), "400 m zu 4096/m");
        assert_eq!(kurve["wiederholung_gleich"], json!(true));
        // Die Rinne unter dem Punkt: mittig naß auf voller Sohle…
        let tief = ctx
            .call(
                "wasser.tief",
                wasser_dok_argumente(&st, "wasser.tief").unwrap(),
            )
            .unwrap();
        assert_eq!(tief["nass"], json!(true));
        assert_eq!(tief["aetzend_quant"], json!(8192));
        // …und am Rand, 5 m vom Mittellauf, bleibt sie trocken.
        st.wasser_felder.insert("position".into(), "5,200".into());
        let rand = ctx
            .call(
                "wasser.tief",
                wasser_dok_argumente(&st, "wasser.tief").unwrap(),
            )
            .unwrap();
        assert_eq!(rand["nass"], json!(false));
        assert_eq!(rand["abstand_quant"], json!(20480));
        assert_eq!(rand["aetzend_quant"], json!(0));
        // Die Clipmap-Kante indexiert die nassen Zellen der Kurve.
        let zellen = ctx
            .call(
                "wasser.zellen",
                wasser_dok_argumente(&st, "wasser.zellen").unwrap(),
            )
            .unwrap();
        assert_eq!(zellen["anzahl"], json!(27));
        assert_eq!(zellen["wiederholung_gleich"], json!(true));
        // Das Band als Geometrie — Schienen in Uferbreite, Goldstempel.
        let band = ctx
            .call(
                "wasser.band",
                wasser_dok_argumente(&st, "wasser.band").unwrap(),
            )
            .unwrap();
        assert_eq!(band["stempel"], json!("55696a713ea5e377"));
        assert_eq!(band["scheitel"], json!(82));
        assert_eq!(band["dreiecke"], json!(80));
        wasser_dok_ausfuehren(&ctx, &mut st, "wasser.band");
        assert_eq!(
            st.wasser_felder.get("stempel").map(|s| s.as_str()),
            Some("55696a713ea5e377"),
            "das gemeinsame Feld folgt der letzten Tür"
        );
        // Der Stich ins live Relief: derselbe Weg wie der Pinsel. Der
        // Deck-Stich gräbt die erste Rinne, ein zweiter Stich tiefer —
        // und zwei Rück durch dieselbe Historie gleichen wieder aus.
        wasser_dok_ausfuehren(&ctx, &mut st, "wasser.carve");
        assert!(
            st.log.iter().any(|l| l.starts_with("wasser.carve →")),
            "{:?}",
            st.log
        );
        assert_eq!(
            st.wasser_felder.get("stempel").map(|s| s.as_str()),
            Some("bae9a945655dc46a")
        );
        let carve_arg = wasser_dok_argumente(&st, "wasser.carve").unwrap();
        let zweiter = ctx.call("wasser.carve", carve_arg.clone()).unwrap();
        assert_eq!(zweiter["geaendert"], json!(true));
        assert_eq!(zweiter["beruehrte_punkte"], json!(128));
        let einst = -6.994740962982178_f64;
        assert!(
            zweiter["min"].as_f64().unwrap() < einst,
            "zweiter Stich hebt? {}",
            zweiter["min"]
        );
        for _ in 0..2 {
            let ruck = ctx.call("editor.undo", json!({})).unwrap();
            assert_eq!(ruck["ok"], json!(true), "{ruck}");
        }
        let dritter = ctx.call("wasser.carve", carve_arg).unwrap();
        assert_eq!(
            dritter["min"], einst,
            "nach zwei Rück sticht die Kurve wieder ins unversehrte Relief"
        );
    }
}
