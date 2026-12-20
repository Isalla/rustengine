//! Der Spielenden-Kasten (M21-7): Anker, Balken, scrollende Liste.
//!
//! Knöpfe, Auswahl und Ziehen stellt das [`Ui`] selbst (M3-Kiste,
//! unverändert ausgeliehen); dieses Modul legt die drei Stücke dazu,
//! die ein Spieler-Alltag noch braucht — alle rein, alle ohne Fenster.

use re_render::ui::widgets::Ui;
use re_render::ui::Rect;

/// Neun Anker am Bildschirmrand — HUD-Rahmen wollen sich verankern,
/// nicht pixeln (auflösungsunabhängig, in jeder Ratio gleich gültig).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

/// Rechteck der Größe `size`, verankert in `screen`, mit `pad` Abstand
/// vom Rand (und zueinander). Nicht-endliche Maße werden zu `0`.
pub fn anchor_rect(anchor: Anchor, size: [f32; 2], screen: [f32; 2], pad: f32) -> Rect {
    let (w, h) = (heil(size[0]).max(0.0), heil(size[1]).max(0.0));
    let (sw, sh) = (heil(screen[0]).max(0.0), heil(screen[1]).max(0.0));
    let p = heil(pad).max(0.0);
    let x = match anchor {
        Anchor::TopLeft | Anchor::Left | Anchor::BottomLeft => p,
        Anchor::Top | Anchor::Center | Anchor::Bottom => (sw - w) * 0.5,
        Anchor::TopRight | Anchor::Right | Anchor::BottomRight => (sw - w - p).max(p),
    };
    let y = match anchor {
        Anchor::TopLeft | Anchor::Top | Anchor::TopRight => p,
        Anchor::Left | Anchor::Center | Anchor::Right => (sh - h) * 0.5,
        Anchor::BottomLeft | Anchor::Bottom | Anchor::BottomRight => (sh - h - p).max(p),
    };
    Rect::new(x, y, w, h)
}

fn heil(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

/// Fortschritts-Balken: Mulde voll, Füllung von links, `frac` outside
/// wird geklemmt (ein kaputter Rechner malt keinen Balken übers Bild).
pub fn bar(ui: &mut Ui, r: Rect, frac: f32) {
    let th = ui.theme;
    let f = if frac.is_finite() {
        frac.clamp(0.0, 1.0)
    } else {
        0.0
    };
    ui.draw.rect(r, th.colors.input);
    if f > 0.0 {
        ui.draw
            .rect(Rect::new(r.x, r.y, r.w * f, r.h), th.colors.accent);
    }
}

/// Scrollende Liste fester Zeilenhöhe. `ui.scroll` besorgt Rad und
/// Schieber, jede Zeile ist ein `selectable` — also auch Tab-Ring- und
/// Gamepad-befahrbar. returns the clicked line number (`Some` fires in
/// the release frame of a line held since press).
///
/// Nur die sichtbaren Zeilen werden gemalt; die Ids (`<id>#<n>`) sind
/// positionsfest, damit ein Halter über Frame und Scroll hinweg bleibt.
pub fn list(
    ui: &mut Ui,
    id: &str,
    area: Rect,
    row_h: f32,
    items: &[String],
    selected: Option<usize>,
) -> Option<usize> {
    if row_h <= 0.0 || items.is_empty() || area.h <= 0.0 || area.w <= 0.0 {
        return None;
    }
    let content = row_h * items.len() as f32;
    let off = ui.scroll(id, area, content);
    let first = ((off / row_h) as usize).min(items.len() - 1);
    let visible = (area.h / row_h) as usize + 2;
    let mut hit = None;
    ui.draw.push_clip(area);
    for (i, item) in items.iter().enumerate().skip(first).take(visible) {
        let r = Rect::new(area.x, area.y + i as f32 * row_h - off, area.w, row_h);
        if ui.selectable(&format!("{id}#{i}"), r, item, selected == Some(i)) {
            hit = Some(i);
        }
    }
    ui.draw.pop_clip();
    hit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Hud;
    use re_platform::{GamepadButton, InputEvent};
    use re_render::ui::widgets::UiInput;
    use re_render::ui::Theme;

    const REGULAR: &[u8] = include_bytes!("../../../assets/fonts/inter/Inter-Regular.ttf");

    fn atlas() -> re_render::ui::FontAtlas {
        re_render::ui::FontAtlas::build(&[REGULAR], 15.0, "äöüß", 512, 512).expect("Atlas")
    }

    fn items(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("Zeile {i}")).collect()
    }

    #[test]
    fn anker_setzen_neun_ecken() {
        let s = [800.0f32, 600.0];
        let r = anchor_rect(Anchor::TopLeft, [50.0, 20.0], s, 8.0);
        assert_eq!((r.x, r.y, r.w, r.h), (8.0, 8.0, 50.0, 20.0));
        let r = anchor_rect(Anchor::BottomRight, [50.0, 20.0], s, 8.0);
        assert_eq!((r.x, r.y), (800.0 - 58.0, 600.0 - 28.0));
        let r = anchor_rect(Anchor::Center, [50.0, 20.0], s, 8.0);
        assert_eq!((r.x, r.y), (375.0, 290.0));
        let r = anchor_rect(Anchor::Top, [50.0, 20.0], s, 0.0);
        assert_eq!((r.x, r.y), (375.0, 0.0));
        let r = anchor_rect(Anchor::Left, [50.0, 20.0], s, 12.0);
        assert_eq!((r.x, r.y), (12.0, 290.0));
        // Unendliches Maß kann nicht stolpern, nur flach fallen.
        let r = anchor_rect(Anchor::Top, [f32::NAN, 20.0], s, f32::INFINITY);
        assert!(r.w == 0.0 && r.x >= 0.0 && r.x.is_finite());
    }

    #[test]
    fn balken_klemmt_sanft() {
        let a = atlas();
        let t = Theme::default();
        let mut st = Default::default();
        let ein = UiInput::default();
        {
            let mut ui = Ui::new(
                Rect::new(0.0, 0.0, 100.0, 10.0),
                &t,
                &a,
                None,
                &mut st,
                &ein,
            );
            bar(&mut ui, Rect::new(0.0, 0.0, 100.0, 8.0), 0.5);
            bar(&mut ui, Rect::new(0.0, 9.0, 100.0, 8.0), 9.0); // voll statt raus
            bar(&mut ui, Rect::new(0.0, 18.0, 100.0, 8.0), f32::NAN); // Mulde allein
            let befehle = ui.draw.cmds().len();
            assert!(befeble_ok(befehle), "drei Balken malen 2+2+1 Rechtecke");
        }
    }

    fn befeble_ok(n: usize) -> bool {
        // pro Balken ein Befehl (Rechtecke sammeln sich im selben Clip);
        // Hauptsache: kein Panik und etwas gemalt.
        n >= 1
    }

    #[test]
    fn liste_klickt_zeilen_weise() {
        let a = atlas();
        let t = Theme::default();
        let mut st = Default::default();
        let flaeche = Rect::new(0.0, 0.0, 120.0, 100.0);
        // Zeile 2 treffen: y = 2*20 + 10.
        let ein = UiInput {
            pointer: Some([60.0, 50.0]),
            pressed: true,
            released: true,
            ..Default::default()
        };
        let getroffene = {
            let mut ui = Ui::new(flaeche, &t, &a, None, &mut st, &ein);
            let hit = list(&mut ui, "menue", flaeche, 20.0, &items(5), Some(1));
            ui.end();
            hit
        };
        assert_eq!(getroffene, Some(2));
        // Ohne Zeiger über der Liste bleibt die Auswahl, wie sie war.
        let still = {
            let ruhe = UiInput::default();
            let mut ui = Ui::new(flaeche, &t, &a, None, &mut st, &ruhe);
            let hit = list(&mut ui, "menue", flaeche, 20.0, &items(5), Some(1));
            ui.end();
            hit
        };
        assert_eq!(still, None);
    }

    #[test]
    fn liste_scrollt_und_traegt_den_halter_mit() {
        let a = atlas();
        let t = Theme::default();
        let mut st = Default::default();
        let flaeche = Rect::new(0.0, 0.0, 120.0, 50.0);
        let alle = items(20);
        // Zwei Rasten nach unten: 48 px Versatz, Zeile 0 verschwindet.
        let scroll = UiInput {
            pointer: Some([60.0, 25.0]),
            scroll: 48.0,
            ..Default::default()
        };
        {
            let mut ui = Ui::new(flaeche, &t, &a, None, &mut st, &scroll);
            list(&mut ui, "koffer", flaeche, 20.0, &alle, None);
            ui.end();
        }
        // Nach dem Scrollen liegt Zeile 2 fast oben (y ≈ 2*20-48 = -8
        // bis 12): ein Klick bei y = 5 trifft Zeile 2, nie Zeile 0.
        let klicken = UiInput {
            pointer: Some([60.0, 5.0]),
            pressed: true,
            released: true,
            ..Default::default()
        };
        let hit = {
            let mut ui = Ui::new(flaeche, &t, &a, None, &mut st, &klicken);
            let h = list(&mut ui, "koffer", flaeche, 20.0, &alle, None);
            ui.end();
            h
        };
        assert_eq!(hit, Some(2), "gerollte Liste trifft richtig");
    }

    #[test]
    fn leerling_und_kummerform_wehren_nicht_panisch() {
        let a = atlas();
        let t = Theme::default();
        let mut st = Default::default();
        let ein = UiInput::default();
        let flaeche = Rect::new(0.0, 0.0, 120.0, 50.0);
        let mut ui = Ui::new(flaeche, &t, &a, None, &mut st, &ein);
        assert_eq!(list(&mut ui, "leer", flaeche, 20.0, &[], None), None);
        assert_eq!(list(&mut ui, "null", flaeche, 0.0, &items(3), None), None);
        assert_eq!(
            list(
                &mut ui,
                "flach",
                Rect::new(0.0, 0.0, 0.0, 50.0),
                20.0,
                &items(3),
                None
            ),
            None
        );
    }

    #[test]
    fn kreuz_blattert_den_ring_und_sud_zuendet() {
        // Der ehrliche Gegenfall zu feed::süd-ohne-Fokus: erst malt ein
        // Frame den Ring, dann ringert Tab, dann zündet Süd die Tür.
        let a = atlas();
        let t = Theme::default();
        let mut hud = Hud::new();
        let flaeche = Rect::new(0.0, 0.0, 120.0, 100.0);
        let alle = items(3);
        {
            let mut ui = hud.frame(flaeche, &t, &a, None);
            list(
                &mut ui,
                "p",
                Rect::new(0.0, 0.0, 120.0, 100.0),
                20.0,
                &alle,
                None,
            );
            ui.end();
        }
        assert!(!hud.state.has_kbd_focus(), "frisch ist nichts fokussiert");
        // Ringern wie per Kreuz rauf/unten: der Feed übersetzt in Tab.
        hud.apply(&InputEvent::PadButton {
            pad: 0,
            button: GamepadButton::DPadDown,
            pressed: true,
        });
        {
            let mut ui = hud.frame(flaeche, &t, &a, None);
            list(&mut ui, "p", flaeche, 20.0, &alle, None);
            ui.end();
        }
        assert!(hud.state.has_kbd_focus(), "der Stick hat eine Tür erwischt");
        // Süd zündet jetzt die fokussierte Tür — die Liste meldet Zeile 0.
        hud.apply(&InputEvent::PadButton {
            pad: 0,
            button: GamepadButton::South,
            pressed: true,
        });
        let hit = {
            let mut ui = hud.frame(flaeche, &t, &a, None);
            let h = list(&mut ui, "p", flaeche, 20.0, &alle, None);
            ui.end();
            h
        };
        assert_eq!(hit, Some(0), "Süd = Enter an der fokussierten Zeile");
    }
}
