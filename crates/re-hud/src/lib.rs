//! # re-hud — der Widget-Kasten für Spielende (M21-7)
//!
//! Das Werkzeugkastenteil des Editors (M3, `re-render::ui`) ist völlig
//! plattform-frei — aber ein Spiel will nicht selbst Mauskanten sammeln.
//! Diese Crate ist die verkleinerte, greifbare Fassung davon:
//!
//! * [`feed`] — [`HudFeed`] gießt [`InputEvent`](re_platform::InputEvent)
//!   (Maus, Tastatur, Touch **und Gamepad**) in ein [`UiInput`]-Frame;
//!   das Pausen-Menü öffnet sich damit mit denselben Fingern wie die
//!   Kartei des Editors — Knüpfpel und Stick blättern durch den
//!   Tab-Ring, Süd zündet die fokussierte Tür.
//! * [`kit`] — die Spielenden-Stücke obendrauf: Bildschirms-Anker
//!   ([`anchor_rect`]), Fortschritts-Balken ([`bar`]) und die
//!   scrollende Liste ([`list`]) — Knöpfe, Auswahl und Ziehen stellt
//!   das `Ui` selbst.
//! * [`Hud`] — die griffige Hülle: ein Exemplar pro Fenster,
//!   `apply` frisst Ereignisse, `frame` öffnet das `Ui`.
//!
//! Architektur-Regel: diese Crate kennt kein Fenster und keine GPU.
//! Sie malt in eine [`DrawList`], die der Treiber
//! (z. B. `WgpuBackend::render_with_ui`) über dasselbe Farbziel legt
//! wie der Editor — dieselbe Tür, kleinere Stube.

pub mod feed;
pub mod kit;

pub use feed::HudFeed;
pub use kit::{anchor_rect, bar, list, Anchor};
pub use re_render::ui::widgets::{Ui, UiInput, UiState};
pub use re_render::ui::{DrawList, FontAtlas, Rect, Theme};

/// Die griffige Hülle: Eingabe-Korb plus UI-Zustand in einem Ding.
///
/// ```text
/// // pro Tick:
/// for ev in inputs { hud.apply(ev); }
/// let mut ui = hud.frame(Rect::new(0.0, 0.0, w, h), &theme, &atlas, None);
/// if kit::list(&mut ui, "menue", panel, 24.0, &items, selected).is_some() { … }
/// ui.end();
/// backend.render_with_ui(&camera, &batches, Some((&ui.draw, &atlas)))?;
/// ```
#[derive(Debug, Default)]
pub struct Hud {
    pub state: UiState,
    pub feed: HudFeed,
    input: UiInput,
}

impl Hud {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ein Plattform-Ereignis dieses Frames.
    pub fn apply(&mut self, ev: &re_platform::InputEvent) {
        self.feed.apply(ev);
    }

    /// Frame aufmachen: sammelt die Kanten in ein [`UiInput`] und
    /// baut das `Ui` darüber. Vor dem Rendern `ui.end()` nicht
    /// vergessen (gibt Halter und Tab-Ring frei).
    pub fn frame<'a>(
        &'a mut self,
        area: Rect,
        theme: &'a Theme,
        atlas: &'a FontAtlas,
        small: Option<&'a FontAtlas>,
    ) -> Ui<'a> {
        let neu = self.feed.input(&self.state);
        self.input = neu;
        Ui::new(area, theme, atlas, small, &mut self.state, &self.input)
    }
}
