//! Immediate-Mode-Widgets auf der Draw-List (P1, Block 2).
//!
//! Widgets sind zwischen Frames zustandslos: Jeder wird pro Frame mit
//! ID und Rechteck aufgerufen, liest die Eingabe aus [`UiInput`] und
//! schreibt Ereignisse als Rückgabe. [`UiState`] hält ausschließlich,
//! was Frames überdauern muss (aktive Taste, Fokus, Scroll-Offset,
//! offene Bäume) — niemals einen Widget-Baum.
//!
//! Doktrin:
//! - **Pixel-Rasterung**: Jedes Widget rastet sein Rechteck auf
//!   ganzzahlige Pixelkanten ein ([`snap`]) — die Konvention des
//!   UI-Kerns, damit CPU-Referenz und Hardware-Rasterizer
//!   nie divergieren.
//! - **Theme allein**: Farben, Abstände, Schriften kommen aus dem
//!   [`Theme`]; Widgets kennen keinen hartcodierten Look
//!   (ADR-0001).
//! - **Kein Engine-Aufruf**: Widgets liefern Ereignisse
//!   (clicked/edited/toggled); die Editor-Schicht bindet sie an
//!   Capabilities (`EditorContext::call`), nie umgekehrt.

use std::collections::BTreeMap;

use super::{DrawList, FontAtlas, Rect, Rgba, Theme};

/// Rechteck auf ganzzahlige Pixelkanten einrasten (x/y floor,
/// rechte/untere Kante ceil) — Kanten treffen nie Pixelzentren.
pub fn snap(r: Rect) -> Rect {
    let x = r.x.floor();
    let y = r.y.floor();
    let right = r.right().ceil();
    let bottom = r.bottom().ceil();
    Rect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
}

/// Ergebnis eines Wert-Scrubbing-Vorgangs (`Ui::scrub`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scrub {
    /// Griff hält gerade und hat die Schwelle überschritten.
    pub dragging: bool,
    /// Feuert genau einmal im Loslass-Frame nach echtem Scrubben.
    pub ended: bool,
    /// Wertänderung dieses Frames (Zeigerweg mal Schrittweite).
    pub delta: f32,
}

/// Weg in Pixeln, bevor ein Scrub-Griff statt eines Klicks greift.
pub const SCRUB_THRESHOLD_PX: f32 = 4.0;

/// Tempo-Faktor bei gedrückter Shift-Taste (beschleunigt — wie im
/// UE5-Referenz-Editor).
pub const SCRUB_SHIFT_SPEED: f32 = 10.0;

/// Tempo-Faktor bei gedrückter Strg-Taste (feine Justage — UE5).
pub const SCRUB_CTRL_SPEED: f32 = 0.1;

/// Ergebnis eines Mausgriffs (`Ui::drag`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DragInfo {
    /// Diese ID hält die Maus (vom Druck- bis zum Loslass-Frame).
    pub claimed: bool,
    /// Seit dem Druck mindestens `min_px` Weg zurückgelegt.
    pub moved: bool,
    /// Feuert genau einmal im Loslass-Frame.
    pub ended: bool,
    /// Zeiger-Weg dieses Frames in x/y (0 im Claim-Frame).
    pub dx: f32,
    pub dy: f32,
}

/// Eingabe-Lage eines Frames. Der Editor mappt Plattform-Events
/// (`re-platform`) hierher; die Widgets kennen keine Plattform.
#[derive(Clone, Debug, Default)]
pub struct UiInput {
    /// Zeigerposition in Fenster-Pixeln; `None` = außerhalb.
    pub pointer: Option<[f32; 2]>,
    /// Hält der Nutzer gerade Shift (Scrubbing läuft ×10 schneller)?
    pub shift: bool,
    /// Hält der Nutzer gerade Strg (Scrubbing läuft ×10 feiner)?
    pub ctrl: bool,
    /// Linke Maustaste in diesem Frame gedrückt worden.
    pub pressed: bool,
    /// Linke Maustaste in diesem Frame losgelassen worden.
    pub released: bool,
    /// Rechte Maustaste in diesem Frame gedrückt worden (öffnet
    /// Kontext-Menüs, Kiste UE10; löst keine Beanspruchung aus).
    pub right: bool,
    /// Tab-Taste in diesem Frame gedrückt worden (Fokus-Ringern,
    /// M17-B4 Tritt 3; `shift` kehrt die Richtung um).
    pub tab: bool,
    /// Leertaste in diesem Frame gedrückt worden — aktiviert die
    /// fokusierte Tuer wie ein Klick (Enter tut das ebenfalls).
    pub space: bool,
    /// Scroll-Rad in Pixeln (positiv = Inhalt nach unten schieben).
    pub scroll: f32,
    /// Getippte Zeichen dieses Frames (bereits decoded).
    pub chars: String,
    pub backspace: bool,
    pub enter: bool,
}

/// Interaktions-Zustand über Frames — ein Exemplar pro Fenster.
#[derive(Clone, Debug, Default)]
pub struct UiState {
    active: Option<u64>,
    focus: Option<u64>,
    scroll: BTreeMap<u64, f32>,
    open: BTreeMap<u64, bool>,
    /// Druckpunkt des laufenden Zieh-Vorgangs (für Weg-Strecke).
    drag_origin: Option<[f32; 2]>,
    /// Zeigerpunkt des letzten Frames im laufenden Zieh-Vorgang
    /// (für Frame-zu-Frame-Delta).
    drag_last: Option<[f32; 2]>,
    /// Rechteck des fokusierten Eingabefelds — Griffe außerhalb
    /// dürfen es entlassen, Griffe innerhalb nicht.
    focus_rect: Option<Rect>,
    /// Tastatur-Fokus (M17-B4 Tritt 3): die per Tab-ringern ausgewählte
    /// Tuer — getrennt vom textfeld-getriebenen `focus`, damit ein
    /// Tastatur-Fokus auf einem Knopf die Maus-Interaktion nicht blockiert.
    kbd_focus: Option<u64>,
    /// Reihenfolge der fokussierbaren Tueren des vorigen Frames
    /// (Tab-Ring). Wird waehrend des Zeichnens neu aufgebaut und am
    /// Frame-Ende aus dem Ui hierher uebernommen; naechsten Frame
    /// ringert Tab darin.
    tab_ring: Vec<u64>,
    /// Von extern angeforderte Aktion (Lesegeraet-Druck): die Hash-Id
    /// der Tuer, die naechsten Frame einmal zindet (M17-B4 Tritt 3).
    pending_action: Option<u64>,
}

impl UiState {
    /// Hält gerade ein Widget den Tastatur-Fokus (z. B. ein Textfeld)?
    /// Der App-Code nutzt das, um Tastatureingaben umzuleiten.
    pub fn has_focus(&self) -> bool {
        self.focus.is_some()
    }

    /// Traegt gerade eine Tuer den Tastatur-Fokus (Tab-Ring, M17-B4
    /// Tritt 3)? App-Code leitet dann Aktivierungs-Tasten an die UI.
    pub fn has_kbd_focus(&self) -> bool {
        self.kbd_focus.is_some()
    }

    /// Hält gerade ein Widget die Maus (laufender Klick/Zug)? App-Code
    /// prüft das nach dem Frame, um Viewport-Klicks hinter Widgets
    /// (Tabs, Scrollbalken, Popups) verhungern zu lassen.
    pub fn claimed(&self) -> bool {
        self.active.is_some()
    }

    /// Setzt den Tastatur-Fokus auf eine benannte Tuer (Tab-Anker oder
    /// Zugriffen vom Lesegeraet, M17-B4 Tritt 3).
    pub fn focus_named(&mut self, id: &str) {
        self.kbd_focus = Some(hash_id(id));
    }

    /// Traegt die benannte Tuer gerade den Tastatur-Fokus?
    pub fn holds_kbd_focus(&self, id: &str) -> bool {
        self.kbd_focus == Some(hash_id(id))
    }

    /// Verlangt eine Aktion von extern (Lesegeraet drueckt die Tuer):
    /// naechsten Frame zindet sie einmal und uebernimmt den Fokus.
    pub fn request_action(&mut self, id: &str) {
        let hid = hash_id(id);
        self.pending_action = Some(hid);
        self.kbd_focus = Some(hid);
    }
}

/// Antwort einer Baumzeile.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TreeResponse {
    pub clicked: bool,
    pub toggled: bool,
}

// ── Semantic-Pass (M17-B4) ───────────────────────────────────────────

/// Rolle in der a11y-Sprache des UI-Rahmens. Wie [`UiInput`] kennt das
/// Widget keine Plattform: der Editor mappt diese Liste pro Frame auf
/// `re_platform::AccessNode`, der Desktop-Treiber auf AccessKit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemRole {
    Group,
    Label,
    Button,
    CheckBox,
    RadioButton,
    TextInput,
    Slider,
    Tab,
    ScrollArea,
    ListItem,
}

/// Ein Knoten des Semantic-Passes: was ein Lesegerät über diese Tür
/// wissen muss — Rolle, sprechender Name, Zustand, Rechteck, Fokus.
#[derive(Clone, Debug, PartialEq)]
pub struct SemNode {
    /// Widget-Id (`""` bei Id-losen Türen wie Labels).
    pub id: String,
    pub role: SemRole,
    pub name: String,
    /// Textinhalt (TextInput) — `None` ohne Text.
    pub text: Option<String>,
    /// Zahlenwert (Slider) — `None` ohne Wert.
    pub value: Option<f64>,
    /// Ausgewählt/gedrückt (Checkbox, Tab, Zeile, Kopf).
    pub checked: Option<bool>,
    pub rect: Rect,
    /// Traegt diese Tür gerade den Tastaturfokus?
    pub focused: bool,
}

/// FNV-1a über die Widget-ID — stabil über Frames und Prozesse.
fn hash_id(key: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Kürzt Text mit `...`, wenn er in `max_w` nicht passt (Atlas-Messung).
pub fn fit(atlas: &FontAtlas, font: usize, text: &str, max_w: f32) -> String {
    if atlas.measure(font, text, 0.0)[0] <= max_w {
        return text.to_string();
    }
    let mut best = String::new();
    for ch in text.chars() {
        best.push(ch);
        if atlas.measure(font, &format!("{best}..."), 0.0)[0] > max_w {
            best.pop();
            break;
        }
    }
    best.push_str("...");
    best
}

/// Ein Zeichen-Durchgang über eine Fläche (Fenster oder Panel). Der
/// Fluss (`row`) stapelt vertikal; alle Widgets nehmen explizite
/// Rechtecke und rasten sie selbst ein.
pub struct Ui<'a> {
    pub draw: DrawList,
    pub theme: &'a Theme,
    atlas: &'a FontAtlas,
    /// Optional kleineres Atlas für Kleinsttext (Tabs, Fußzeilen);
    /// ohne es fallen kleine Texte auf das normale Atlas zurück.
    small: Option<&'a FontAtlas>,
    state: &'a mut UiState,
    input: &'a UiInput,
    x: f32,
    y: f32,
    w: f32,
    indent: f32,
    /// Semantic-Pass (M17-B4): `None` = zu (kein Lesegeraet — die
    /// Tueren schieben nichts an), `Some` = Knotenliste dieses Frames.
    sem: Option<Vec<SemNode>>,
    /// Tab-Ring dieses Frames: von den fokussierbaren Tueren in
    /// Zeichenreihenfolge gefuellt, am Frame-Ende in den Zustand
    /// uebernommen.
    ring: Vec<u64>,
}

impl<'a> Ui<'a> {
    pub fn new(
        area: Rect,
        theme: &'a Theme,
        atlas: &'a FontAtlas,
        small: Option<&'a FontAtlas>,
        state: &'a mut UiState,
        input: &'a UiInput,
    ) -> Self {
        let mut ui = Self {
            draw: DrawList::new(area),
            theme,
            atlas,
            small,
            state,
            input,
            x: area.x,
            y: area.y,
            w: area.w,
            indent: 0.0,
            sem: None,
            ring: Vec::new(),
        };
        // Tab (M17-B4 Tritt 3): der Ring kommt aus dem Vorframe —
        // Zeichnen kann ihn erst spaeter fuellen, also vorab ringern.
        if input.tab {
            ui.advance_kbd_focus(input.shift);
        }
        ui
    }

    /// Frame beenden: Loslassen gibt die aktive Taste frei; der
    /// ausgefüllte Tab-Ring wandert in den Zustand (M17-B4 Tritt 3).
    pub fn end(&mut self) {
        if self.input.released {
            self.state.active = None;
            self.state.drag_origin = None;
            self.state.drag_last = None;
        }
        self.state.tab_ring = std::mem::take(&mut self.ring);
    }

    /// Tab-Ringern (M17-B4 Tritt 3): Vorwaerts/Rueckwaerts durch die
    /// Tueren des Vorframes; ohne Ring (erster Frame) bleibt allesruhig.
    fn advance_kbd_focus(&mut self, reverse: bool) {
        let n = self.state.tab_ring.len();
        if n == 0 {
            return;
        }
        let cur = self.state.kbd_focus;
        let idx = cur.and_then(|c| self.state.tab_ring.iter().position(|&h| h == c));
        let next = match idx {
            None => {
                if reverse {
                    n - 1
                } else {
                    0
                }
            }
            Some(i) => {
                if reverse {
                    (i + n - 1) % n
                } else {
                    (i + 1) % n
                }
            }
        };
        let hid = self.state.tab_ring[next];
        self.state.kbd_focus = Some(hid);
        self.state.focus_rect = None;
    }

    /// Meldet eine fokussierbare Tuer im Tab-Ring und sagt, ob sie
    /// gerade den Tastatur-Fokus traegt.
    fn focusable(&mut self, id: &str) -> bool {
        let hid = hash_id(id);
        if !self.ring.contains(&hid) {
            self.ring.push(hid);
        }
        self.state.kbd_focus == Some(hid)
    }

    /// Zindet diese Tuer gerade per Tastatur (fokusiert + Enter/Space)
    /// oder auf Zuruf von extern (Lesegeraet-Aktion, M17-B4 Tritt 3)?
    fn kbd_fire(&mut self, id: &str) -> bool {
        let hid = hash_id(id);
        let tastatur = self.state.kbd_focus == Some(hid) && (self.input.enter || self.input.space);
        if self.state.pending_action == Some(hid) {
            self.state.pending_action = None;
            return true;
        }
        tastatur
    }

    // ── Semantic-Pass (M17-B4) ───────────────────────────────────────

    /// Sammelt ab jetzt einen [`SemNode`] je Widget-Tuer — nur scharf
    /// stellen, wenn ein Lesegeraet am Fenster haengt; sonst bleibt
    /// der Pfad ein einziger Sprung ins Leere (Nichtstun-Doktrin).
    pub fn track_semantics(&mut self, on: bool) {
        if on {
            self.sem.get_or_insert_with(Vec::new);
        } else {
            self.sem = None;
        }
    }

    /// Die gesammelten Knoten abholen (und dem Frame entreißen).
    pub fn take_semantics(&mut self) -> Vec<SemNode> {
        self.sem.take().unwrap_or_default()
    }

    /// Eine Tuer melden; bleibt folgenlos, solange der Pass zu ist.
    fn sem(&mut self, role: SemRole, id: &str, name: &str, r: Rect) {
        let Some(list) = &mut self.sem else {
            return;
        };
        list.push(SemNode {
            id: id.to_string(),
            role,
            name: name.to_string(),
            text: None,
            value: None,
            checked: None,
            rect: r,
            focused: self.state.focus == Some(hash_id(id))
                || self.state.kbd_focus == Some(hash_id(id)),
        });
    }

    /// Letzten gemeldeten Knoten mit Zustand/a11y-Text/Zahlenwert
    /// nachruesten (die Tuer weiß sie spaetestens nach der Interaktion).
    fn sem_last<F: FnOnce(&mut SemNode)>(&mut self, f: F) {
        if let Some(n) = self.sem.as_mut().and_then(|v| v.last_mut()) {
            f(n);
        }
    }

    /// Tuer meldet sich als Zahlen-Slider mit Wert — die Skalen-Widgets
    /// (`scrub`) kennen ihren Wert selbst nicht, ihre Aufrufer schon.
    pub fn sem_slider(&mut self, id: &str, r: Rect, name: &str, value: f64) {
        self.sem(SemRole::Slider, id, name, snap(r));
        self.sem_last(|n| n.value = Some(value));
    }

    /// Tuer meldet sich als benannter Bereich mit Id — fuer Karten,
    /// Miniaturnetze und Namensspalten, die keine Standard-Steuerklasse
    /// haben, aber per `clickable` Trefferflaechen besitzen.
    pub fn sem_region(&mut self, id: &str, r: Rect, name: &str) {
        self.sem(SemRole::Group, id, name, snap(r));
    }

    // ── Fluss ────────────────────────────────────────────────────────

    /// Nächste Fluss-Zeile über die volle Breite (eingeschnappt).
    pub fn row(&mut self, h: f32) -> Rect {
        let r = snap(Rect::new(
            self.x + self.indent,
            self.y,
            (self.w - self.indent).max(0.0),
            h,
        ));
        self.y = r.bottom();
        r
    }

    /// Fluss um `h` Pixel nach unten schieben.
    pub fn space(&mut self, h: f32) {
        self.y += h;
    }

    /// Einrückung für folgende Fluss-Zeilen (Baumtiefe).
    pub fn push_indent(&mut self, px: f32) {
        self.indent += px;
    }

    pub fn pop_indent(&mut self, px: f32) {
        self.indent = (self.indent - px).max(0.0);
    }

    // ── Eingabe ──────────────────────────────────────────────────────

    /// Treffer-Test eines Frames: (überstrichen, geklickt). Klick =
    /// Loslassen über dem Rechteck, während es die aktive Taste hält.
    /// Wer die Taste schon hält (laufender Zieh-Vorgang), lässt sich
    /// nicht bestehlen — Ansprüche prüfen deshalb `active.is_none()`.
    fn interact(&mut self, id: &str, r: Rect) -> (bool, bool) {
        let hid = hash_id(id);
        let under = self.input.pointer.is_some_and(|p| r.contains(p[0], p[1]));
        if under && self.input.pressed && self.state.active.is_none() && self.state.focus.is_none()
        {
            self.state.active = Some(hid);
        }
        let clicked = self.input.released && self.state.active == Some(hid) && under;
        let hovered = under || self.state.active == Some(hid);
        (hovered, clicked)
    }

    fn is_active(&self, id: &str) -> bool {
        self.state.active == Some(hash_id(id))
    }

    // ── Ziehen ───────────────────────────────────────────────────────

    /// Zeigerposition dieses Frames (Fenster-Pixel; `None` = außerhalb).
    pub fn pointer(&self) -> Option<[f32; 2]> {
        self.input.pointer
    }

    /// Rechte Maustaste in diesem Frame innerhalb der Fläche (Kiste
    /// UE10): öffnet Kontext-Menüs — ohne Beanspruchung, ohne Zustand.
    pub fn rechts_klick(&self, r: Rect) -> bool {
        self.input.right && self.input.pointer.is_some_and(|p| r.contains(p[0], p[1]))
    }

    /// Der geteilte UI-Zustand (Fokus, aktive Halterung …) zum Prüfen.
    pub fn state(&self) -> &UiState {
        self.state
    }

    /// Hält diese ID gerade die Maus (laufender Klick- oder Zieh-Vorgang)?
    pub fn is_held(&self, id: &str) -> bool {
        self.state.active == Some(hash_id(id))
    }

    /// Mausgriff: Druck in `grab` beansprucht die Maus bis zum Loslassen.
    /// `moved` meldet zurückgelegte Wege ab `min_px` (Manhattan-Distanz)
    /// — dasselbe Rechteck kann so Klick-Ziel UND Zieh-Griff sein.
    /// `ended` feuert genau einmal im Loslass-Frame (Zeiger egal wo);
    /// `dx`/`dy` sind die Zeiger-Deltas des Frames (0 im Claim-Frame).
    ///
    /// Anders als `Ui::interact` lässt der Griff ein normales
    /// Eingabefeld gelten: ein Druck außerhalb des fokussierten Feldes
    /// entlässt es und greift trotzdem.
    pub fn drag(&mut self, id: &str, grab: Rect, min_px: f32) -> DragInfo {
        let hid = hash_id(id);
        let p = self.input.pointer;
        if self.state.active == Some(hid) {
            let total = self
                .state
                .drag_origin
                .and_then(|o| p.map(|c| (c[0] - o[0]).abs() + (c[1] - o[1]).abs()))
                .unwrap_or(0.0);
            let (dx, dy) = match (self.state.drag_last, p) {
                (Some(a), Some(b)) => (b[0] - a[0], b[1] - a[1]),
                _ => (0.0, 0.0),
            };
            self.state.drag_last = p;
            DragInfo {
                claimed: true,
                moved: total >= min_px.max(0.0),
                ended: self.input.released,
                dx,
                dy,
            }
        } else {
            let under = p.is_some_and(|c| grab.contains(c[0], c[1]));
            let claim = under && self.input.pressed && self.state.active.is_none();
            if claim {
                if self.state.focus.is_some()
                    && !self
                        .state
                        .focus_rect
                        .is_some_and(|r| p.is_some_and(|c| r.contains(c[0], c[1])))
                {
                    self.state.focus = None;
                    self.state.focus_rect = None;
                }
                self.state.active = Some(hid);
                self.state.drag_origin = p;
                self.state.drag_last = p;
                DragInfo {
                    claimed: true,
                    moved: min_px <= 0.0,
                    ended: self.input.released,
                    dx: 0.0,
                    dy: 0.0,
                }
            } else {
                DragInfo::default()
            }
        }
    }

    /// WertScrubbing: Ziehen an `grab` ändert einen Zahlenwert.
    ///
    /// Erst ab `SCRUB_THRESHOLD_PX` Weg wird geschrubbt, damit ein
    /// normales Klicken (etwa zum Editieren) nicht verbiegt. `delta`
    /// ist die Wertänderung dieses Frames — nur der horizontale
    /// Zeigerweg zählt (Waage-Gesten wie im UE5-Referenz-Editor);
    /// Shift beschleunigt auf zehnfaches Tempo, Strg verfeinert auf
    /// ein Zehntel.
    pub fn scrub(&mut self, id: &str, grab: Rect, step_per_px: f32) -> Scrub {
        let d = self.drag(id, grab, SCRUB_THRESHOLD_PX);
        if !d.claimed || !d.moved {
            return Scrub::default();
        }
        let speed = if self.input.ctrl {
            SCRUB_CTRL_SPEED
        } else if self.input.shift {
            SCRUB_SHIFT_SPEED
        } else {
            1.0
        };
        Scrub {
            dragging: !d.ended,
            ended: d.ended,
            delta: d.dx * step_per_px * speed,
        }
    }

    // ── Text ─────────────────────────────────────────────────────────

    fn pick(&self, small: bool, bold: bool) -> (&'a FontAtlas, usize) {
        let atlas = if small {
            self.small.unwrap_or(self.atlas)
        } else {
            self.atlas
        };
        let font = if bold && atlas.font_count() > 1 { 1 } else { 0 };
        (atlas, font)
    }

    /// Text mittig im Rechteck (schneidet nicht ab — zentrierte Texte
    /// sind kurz und kommen aus dem Label-Set).
    fn text_centered(&mut self, r: Rect, text: &str, color: Rgba, small: bool, bold: bool) {
        let (atlas, font) = self.pick(small, bold);
        let line_h = atlas.measure(font, "Ag", 0.0)[1];
        let [tw, th] = atlas.measure(font, text, line_h);
        let x = r.x + ((r.w - tw) * 0.5).max(0.0);
        let y = r.y + ((r.h - th) * 0.5).max(0.0);
        self.draw.text(atlas, font, text, x, y, line_h, color);
    }

    /// Text linksbündig, vertikal mittig, bei Bedarf mit `...` gekürzt.
    fn text_left(&mut self, r: Rect, text: &str, color: Rgba, small: bool, bold: bool) {
        let (atlas, font) = self.pick(small, bold);
        let line_h = atlas.measure(font, "Ag", 0.0)[1];
        let shown = fit(atlas, font, text, r.w);
        let th = atlas.measure(font, &shown, line_h)[1];
        let y = r.y + ((r.h - th) * 0.5).max(0.0);
        self.draw.text(atlas, font, &shown, r.x, y, line_h, color);
    }

    /// Gefülltes Dreieck aus achsenparallelen Scanlines (der
    /// Rasterizer kennt nur Rechtecke): `down` = ▾, sonst ▸. Alle
    /// Endpunkte werden gerundet — auch Scanlines halten die
    /// Pixelkanten-Konvention ein.
    fn triangle(&mut self, r: Rect, down: bool, color: Rgba) {
        let r = snap(r);
        if down {
            let n = (r.h as i32).max(1);
            for i in 0..n {
                // ▾: oben volle Breite, nach unten zur Spitze.
                let t = 1.0 - i as f32 / n as f32;
                let cx = (r.x + r.w * 0.5).round();
                let hw = (r.w * 0.5 * t).round();
                self.draw
                    .line(cx - hw, r.y + i as f32, cx + hw, r.y + i as f32, 1.0, color);
            }
        } else {
            let n = (r.w as i32).max(1);
            for i in 0..n {
                let t = 1.0 - i as f32 / n as f32;
                let cy = (r.y + r.h * 0.5).round();
                let hh = (r.h * t).round();
                let (y0, y1) = ((cy - hh * 0.5).round(), (cy + hh * 0.5).round());
                self.draw
                    .line(r.x + i as f32, y0, r.x + i as f32, y1, 1.0, color);
            }
        }
    }

    // ── Widgets ──────────────────────────────────────────────────────

    /// Statischer Text, linksbündig, gekürzt — keine Interaktion.
    pub fn label(&mut self, r: Rect, text: &str) {
        self.sem(SemRole::Label, "", text, snap(r));
        let p = self.theme.metrics.pad;
        let c = self.theme.colors.text;
        self.text_left(
            Rect::new(r.x + p, r.y, (r.w - p * 2.0).max(0.0), r.h),
            text,
            c,
            false,
            false,
        );
    }

    /// Knopf: Fläche, Rand, mittiger Text; `true` beim Klick.
    pub fn button(&mut self, id: &str, r: Rect, text: &str) -> bool {
        let r = snap(r);
        let (hovered, clicked) = self.interact(id, r);
        let focused = self.focusable(id);
        let clicked = clicked || self.kbd_fire(id);
        self.sem(SemRole::Button, id, text, r);
        let th = self.theme;
        let bg = if self.is_active(id) && hovered {
            th.colors.select
        } else if hovered {
            th.colors.hover
        } else {
            th.colors.header
        };
        self.draw.rect(r, bg);
        self.draw.stroke(r, 1.0, th.colors.border);
        if focused {
            // Tastatur-Fokus: Akzent-Rand, damit man ihn auch sieht.
            self.draw.stroke(r, 1.0, th.colors.accent);
        }
        self.text_centered(r, text, th.colors.text, false, false);
        clicked
    }

    /// Randlose Klickflaeche ohne Deko: liefert (ueberfahren, geklickt)
    /// mit denselben Beanspruchungs-Regeln wie `interact` — fuer
    /// Icon-Buttons in Zeilen (z. B. das Auge im Outliner).
    pub fn clickable(&mut self, id: &str, r: Rect) -> (bool, bool) {
        self.interact(id, r)
    }

    /// Listen-/Baumzeile mit Auswahlfarbe; `true` beim Klick.
    pub fn selectable(&mut self, id: &str, r: Rect, text: &str, selected: bool) -> bool {
        let r = snap(r);
        let (hovered, clicked) = self.interact(id, r);
        let focused = self.focusable(id);
        let clicked = clicked || self.kbd_fire(id);
        self.sem(SemRole::ListItem, id, text, r);
        self.sem_last(|n| n.checked = Some(selected));
        let th = self.theme;
        if selected {
            self.draw.rect(r, th.colors.select);
        } else if hovered {
            self.draw.rect(r, th.colors.hover);
        }
        if focused {
            self.draw.stroke(r, 1.0, th.colors.accent);
        }
        let p = th.metrics.pad;
        self.text_left(
            Rect::new(r.x + p, r.y, (r.w - p * 2.0).max(0.0), r.h),
            text,
            th.colors.text,
            false,
            false,
        );
        clicked
    }

    /// Baumzeile: Einrückung je Tiefe, Dreieck zum Auf-/Zuklappen
    /// (nur wenn `has_children`), Text. Der Klick aufs Dreieck zählt
    /// nicht als Zeilen-Klick (Reihenfolge: Zeile erst, Dreieck zuletzt).
    pub fn tree_row(
        &mut self,
        id: &str,
        r: Rect,
        text: &str,
        depth: usize,
        selected: bool,
        has_children: bool,
    ) -> TreeResponse {
        let r = snap(r);
        let th = self.theme;
        let step = th.metrics.pad * 2.0;
        let x0 = r.x + depth as f32 * step;
        // Dreieck ZUERST beanspruchen — sitz der Zeiger drauf, darf die
        // Zeile den Druck nicht mehr wegschnappen (interact claimt nur,
        // solange niemand die Taste hält).
        let mut toggled = false;
        let mut arrow: Option<(Rect, bool, bool)> = None;
        let mut row_x = x0;
        if has_children {
            let a = Rect::new(x0, r.y, step, r.h);
            let (ah, ac) = self.interact(&format!("{id}/pfeil"), a);
            toggled = ac;
            if ac {
                self.toggle(id, true);
            }
            arrow = Some((a, ah, self.is_open(id, true)));
            row_x = a.right();
        }
        let (hovered, clicked) =
            self.interact(id, Rect::new(row_x, r.y, (r.right() - row_x).max(0.0), r.h));
        let fokus = self.focusable(id);
        let clicked = clicked || self.kbd_fire(id);
        self.sem(SemRole::ListItem, id, text, r);
        self.sem_last(|n| n.checked = Some(selected));
        let mut tx = x0 + th.metrics.pad;
        if let Some((a, _, _)) = arrow {
            tx = a.right();
        }
        // Fläche zuerst, dann Dreieck, dann Text — sonst übermalt die
        // Auswahl-/Hover-Rechteck das eben erst gemalte Dreieck.
        if selected {
            self.draw.rect(r, th.colors.select);
        } else if hovered {
            self.draw.rect(r, th.colors.hover);
        }
        if fokus {
            self.draw.stroke(r, 1.0, th.colors.accent);
        }
        if let Some((a, ah, open)) = arrow {
            let color = if ah || hovered {
                th.colors.text
            } else {
                th.colors.text_dim
            };
            self.triangle(
                Rect::new(a.x + 3.0, a.y + a.h * 0.5 - 4.0, 8.0, 8.0),
                open,
                color,
            );
        }
        self.text_left(
            Rect::new(tx, r.y, (r.right() - tx - th.metrics.pad).max(0.0), r.h),
            text,
            th.colors.text,
            false,
            false,
        );
        TreeResponse { clicked, toggled }
    }

    /// Auf-/Zuklapp-Zustand (über Frames gemerkt).
    pub fn is_open(&mut self, id: &str, default: bool) -> bool {
        *self.state.open.entry(hash_id(id)).or_insert(default)
    }

    /// Zustand kippen (der Baum-Widget tut das selbst nach Klick).
    pub fn toggle(&mut self, id: &str, default: bool) {
        let cur = *self.state.open.get(&hash_id(id)).unwrap_or(&default);
        self.state.open.insert(hash_id(id), !cur);
    }

    /// Sektionskopf (fett, Dreieck, Kopfzeilenfläche): gibt den
    /// geöffneten Zustand zurück und kippt ihn beim Klick.
    pub fn header(&mut self, id: &str, r: Rect, text: &str) -> bool {
        let r = snap(r);
        let (hovered, clicked) = self.interact(id, r);
        let fokus = self.focusable(id);
        let clicked = clicked || self.kbd_fire(id);
        if clicked {
            self.toggle(id, true);
        }
        let th = self.theme;
        self.draw.rect(r, th.colors.header);
        if hovered {
            self.draw.rect(r, th.colors.hover);
        }
        if fokus {
            self.draw.stroke(r, 1.0, th.colors.accent);
        }
        let open = self.is_open(id, true);
        self.sem(SemRole::Button, id, text, r);
        self.sem_last(|n| n.checked = Some(open));
        self.triangle(
            Rect::new(r.x + th.metrics.pad, r.y + r.h * 0.5 - 4.0, 8.0, 8.0),
            open,
            th.colors.text_dim,
        );
        let tx = r.x + th.metrics.pad + 8.0 + th.metrics.pad * 0.5;
        self.text_left(
            Rect::new(tx, r.y, (r.right() - tx - th.metrics.pad).max(0.0), r.h),
            text,
            th.colors.text,
            false,
            true,
        );
        open
    }

    /// Dock-Tab (Rechteck aus `dock_layout`): `true` beim Klick. Das
    /// aktive Tab hebt sich mit Panelfläche + Akzentlinie ab.
    pub fn tab(&mut self, id: &str, r: Rect, text: &str, active: bool) -> bool {
        let r = snap(r);
        let (hovered, clicked) = self.interact(id, r);
        let fokus = self.focusable(id);
        let clicked = clicked || self.kbd_fire(id);
        self.sem(SemRole::Tab, id, text, r);
        self.sem_last(|n| n.checked = Some(active));
        let th = self.theme;
        self.draw.rect(
            r,
            if active {
                th.colors.panel
            } else {
                th.colors.background
            },
        );
        if (hovered || fokus) && !active {
            self.draw.rect(r, th.colors.hover);
        }
        if active {
            self.draw
                .rect(Rect::new(r.x, r.bottom() - 2.0, r.w, 2.0), th.colors.accent);
        }
        self.text_centered(
            r,
            text,
            if active {
                th.colors.text
            } else {
                th.colors.text_dim
            },
            true,
            active,
        );
        clicked
    }

    /// Dock-Tab als Klick-ZIEL **und** Zieh-Griff: gibt
    /// (geklickt, drag) zurück. Klick = Loslassen ohne vorherige Weg-
    /// strecke ab `min_px` → Tab aktivieren. Weiterer Weg → Umlager-
    /// Drag; dann bleibt `clicked` false und der Aufrufer hält die
    /// Drag-Info in den Händen.
    pub fn tab_drag(
        &mut self,
        id: &str,
        r: Rect,
        text: &str,
        active: bool,
        min_px: f32,
    ) -> (bool, DragInfo) {
        let r = snap(r);
        let d = self.drag(id, r, min_px);
        let under = self.input.pointer.is_some_and(|p| r.contains(p[0], p[1]));
        let fokus = self.focusable(id);
        let fired = self.kbd_fire(id);
        let clicked = (d.claimed && d.ended && !d.moved && under) || fired;
        self.sem(SemRole::Tab, id, text, r);
        self.sem_last(|n| n.checked = Some(active));
        let th = self.theme;
        self.draw.rect(
            r,
            if active {
                th.colors.panel
            } else {
                th.colors.background
            },
        );
        if (under || fokus) && !d.moved && !active {
            self.draw.rect(r, th.colors.hover);
        }
        if active {
            self.draw
                .rect(Rect::new(r.x, r.bottom() - 2.0, r.w, 2.0), th.colors.accent);
        }
        self.text_centered(
            r,
            text,
            if active {
                th.colors.text
            } else {
                th.colors.text_dim
            },
            true,
            active,
        );
        (clicked, d)
    }

    /// Checkbox mit Text; `true` beim Umschalten. Das Häkchen ist ein
    /// gefüllter Akzent-Block (der Rasterizer kennt keine Diagonalen).
    pub fn checkbox(&mut self, id: &str, r: Rect, checked: bool, text: &str) -> bool {
        let r = snap(r);
        let (hovered, clicked) = self.interact(id, r);
        let fokus = self.focusable(id);
        let clicked = clicked || self.kbd_fire(id);
        self.sem(SemRole::CheckBox, id, text, r);
        self.sem_last(|n| n.checked = Some(checked));
        let th = self.theme;
        if hovered {
            self.draw.rect(r, th.colors.hover);
        }
        let s = th.metrics.icon_px.min(r.h - 4.0).max(4.0);
        let bx = snap(Rect::new(r.x + th.metrics.pad, r.y + (r.h - s) * 0.5, s, s));
        self.draw.rect(bx, th.colors.input);
        self.draw.stroke(bx, 1.0, th.colors.border);
        if fokus {
            self.draw.stroke(r, 1.0, th.colors.accent);
        }
        if checked {
            self.draw.rect(
                Rect::new(
                    bx.x + 2.0,
                    bx.y + 2.0,
                    (bx.w - 4.0).max(1.0),
                    (bx.h - 4.0).max(1.0),
                ),
                th.colors.accent,
            );
        }
        let tx = bx.right() + th.metrics.pad * 0.5;
        self.text_left(
            Rect::new(tx, r.y, (r.right() - tx - th.metrics.pad).max(0.0), r.h),
            text,
            th.colors.text,
            false,
            false,
        );
        clicked
    }

    /// Textfeld: Klick setzt Fokus, Zeichen landen in `value`,
    /// Backspace löscht, Enter verliert den Fokus. `true` bei Änderung.
    pub fn text_field(&mut self, id: &str, r: Rect, value: &mut String) -> bool {
        let r = snap(r);
        let hid = hash_id(id);
        let under = self.input.pointer.is_some_and(|p| r.contains(p[0], p[1]));
        if under && self.input.pressed {
            self.state.focus = Some(hid);
            self.state.focus_rect = Some(r);
        } else if self.input.pressed && self.state.focus == Some(hid) {
            self.state.focus = None;
            self.state.focus_rect = None;
            if self.state.kbd_focus == Some(hid) {
                // Klick weg vom Feld: auch der Tastatur-Fokus geht.
                self.state.kbd_focus = None;
            }
        }
        // M17-B4 Tritt 3: hat der Tab-Ring die Tastatur auf dieses Feld
        // gestellt, uebernimmt es die Texteingabe wie per Klick.
        let hergerickt = self.focusable(id);
        if hergerickt && self.state.focus != Some(hid) {
            self.state.focus = Some(hid);
            self.state.focus_rect = Some(r);
        }
        let focused = self.state.focus == Some(hid);
        if focused {
            self.state.focus_rect = Some(r);
        }
        let mut edited = false;
        if focused {
            if self.input.backspace && !value.is_empty() {
                value.pop();
                edited = true;
            }
            for ch in self.input.chars.chars() {
                if !ch.is_control() {
                    value.push(ch);
                    edited = true;
                }
            }
            if self.input.enter {
                self.state.focus = None;
                self.state.focus_rect = None;
                if self.state.kbd_focus == Some(hid) {
                    self.state.kbd_focus = None;
                }
            }
        }
        self.sem(SemRole::TextInput, id, "", r);
        self.sem_last(|n| n.text = Some(value.clone()));
        let th = self.theme;
        self.draw.rect(r, th.colors.input);
        self.draw.stroke(
            r,
            1.0,
            if focused {
                th.colors.accent
            } else {
                th.colors.border
            },
        );
        let p = th.metrics.pad;
        let inner = Rect::new(r.x + p, r.y, (r.w - p * 2.0).max(0.0), r.h);
        let (atlas, font) = self.pick(false, false);
        let shown = fit(atlas, font, value, inner.w);
        let line_h = atlas.measure(font, "Ag", 0.0)[1];
        let ty = r.y + ((r.h - line_h) * 0.5).max(0.0);
        self.draw
            .text(atlas, font, &shown, inner.x, ty, line_h, th.colors.text);
        if focused {
            let w = atlas.measure(font, &shown, line_h)[0];
            let cx = (inner.x + w + 1.0).round();
            self.draw.rect(
                Rect::new(cx, r.y + 3.0, 1.0, (r.h - 6.0).max(1.0)),
                th.colors.text,
            );
        }
        edited
    }

    /// Scroll-Fläche: das Scroll-Rad über `r` verschiebt den gemerkten
    /// Offset (geklemmt auf `0..=content_h - r.h`); bei Überlauf zeichnet
    /// sie einen dünnen Scrollbalken. Der Aufrufer clippt den Inhalt
    /// selbst (`draw.push_clip`) und schiebt ihn um `-Offset` nach oben.
    pub fn scroll(&mut self, id: &str, r: Rect, content_h: f32) -> f32 {
        let hid = hash_id(id);
        let th = self.theme;
        let max = (content_h - r.h).max(0.0);
        let under = self.input.pointer.is_some_and(|p| r.contains(p[0], p[1]));
        let off = self.state.scroll.entry(hid).or_insert(0.0);
        if under {
            *off = (*off + self.input.scroll).clamp(0.0, max);
        } else {
            *off = off.clamp(0.0, max);
        }
        if max > 0.0 {
            let hh = (r.h * r.h / content_h).max(20.0);
            let ty = r.y + (r.h - hh) * (*off / max);
            self.draw.rect(
                snap(Rect::new(r.right() - 5.0, ty, 4.0, hh)),
                th.colors.border,
            );
        }
        *off
    }

    /// 1px-Trennlinie (Endpunkte gerundet, von `line()` pixelgesnapst).
    pub fn separator(&mut self, r: Rect) {
        let c = self.theme.colors.border;
        let y = (r.y + r.h * 0.5).floor();
        self.draw.line(r.x.floor(), y, r.right().ceil(), y, 1.0, c);
    }
}

// ── Tests ────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    const REGULAR: &[u8] = include_bytes!("../../../../assets/fonts/inter/Inter-Regular.ttf");
    const BOLD: &[u8] = include_bytes!("../../../../assets/fonts/inter/Inter-Bold.ttf");

    fn atlas() -> FontAtlas {
        FontAtlas::build(&[REGULAR, BOLD], 15.0, "äöüß", 512, 512).expect("Atlas")
    }

    fn inp(pointer: Option<[f32; 2]>, pressed: bool, released: bool) -> UiInput {
        UiInput {
            pointer,
            pressed,
            released,
            ..Default::default()
        }
    }

    fn area() -> Rect {
        Rect::new(0.0, 0.0, 200.0, 120.0)
    }

    #[test]
    fn button_klickt_erst_beim_release_innerhalb() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let r = Rect::new(0.0, 0.0, 50.0, 20.0);
        {
            let i = inp(Some([10.0, 10.0]), true, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert!(!ui.button("ok", r, "OK"), "Press allein klickt nicht");
            ui.end();
        }
        {
            let i = inp(Some([10.0, 10.0]), false, true);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert!(ui.button("ok", r, "OK"), "Release innerhalb klickt");
            ui.end();
        }
        {
            // Nochmal: Press innen, Release außen → kein Klick.
            let i = inp(Some([10.0, 10.0]), true, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.button("ok", r, "OK");
            ui.end();
            let i = inp(Some([150.0, 100.0]), false, true);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert!(!ui.button("ok", r, "OK"), "Release außerhalb bricht ab");
            ui.end();
        }
    }

    #[test]
    fn tab_drag_klick_ohne_weg_aktiviert_mit_weg_dragt() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let r = Rect::new(0.0, 0.0, 90.0, 24.0);
        // Klick: Druck und Release ohne Wegstrecke → aktivieren, kein Drag.
        {
            let i = inp(Some([10.0, 10.0]), true, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            let (clicked, d) = ui.tab_drag("tab/x", r, "X", false, 6.0);
            assert!(
                d.claimed && !d.moved && !d.ended && !clicked,
                "Press allein noch nicht"
            );
            ui.end();
        }
        {
            let i = inp(Some([12.0, 11.0]), false, true);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            let (clicked, d) = ui.tab_drag("tab/x", r, "X", false, 6.0);
            assert!(d.ended && !d.moved && clicked, "Klick mit Mini-Wackeln");
            ui.end();
        }
        // Drag: press, ≥ 6 px ziehen, anderswo loslassen → kein Klick.
        {
            let i = inp(Some([10.0, 10.0]), true, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.tab_drag("tab/y", r, "Y", false, 6.0);
            ui.end();
        }
        {
            let i = inp(Some([90.0, 60.0]), false, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            let (clicked, d) = ui.tab_drag("tab/y", r, "Y", false, 6.0);
            assert!(d.claimed && d.moved && !d.ended && !clicked, "Drag läuft");
            ui.end();
        }
        {
            let i = inp(Some([90.0, 60.0]), false, true);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            let (clicked, d) = ui.tab_drag("tab/y", r, "Y", false, 6.0);
            assert!(d.ended && d.moved && !clicked, "Drag endet ohne Klick");
            ui.end();
        }
    }

    #[test]
    fn laufender_drag_wehrt_andere_widgets_am_klick_ab() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let grab = Rect::new(0.0, 0.0, 6.0, 100.0);
        let btn = Rect::new(100.0, 0.0, 60.0, 24.0);
        {
            let i = inp(Some([2.0, 50.0]), true, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert!(ui.drag("split", grab, 0.0).claimed, "Splitter greift");
            assert!(!ui.button("ok", btn, "OK"));
            ui.end();
        }
        {
            // Release über einem Button: der darf nicht durch den Drag
            // hindurch klicken.
            let i = inp(Some([120.0, 10.0]), false, true);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            let d = ui.drag("split", grab, 0.0);
            assert!(d.claimed && d.moved && d.ended);
            assert!(!ui.button("ok", btn, "OK"), "Release klickt nicht durch");
            ui.end();
        }
    }

    #[test]
    fn auswahl_und_hover_malen_theme_farben() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let i = inp(Some([10.0, 30.0]), false, false);
        let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
        ui.selectable("z", Rect::new(0.0, 0.0, 100.0, 24.0), "Zeile", true);
        ui.selectable("x", Rect::new(0.0, 24.0, 100.0, 24.0), "Andere", false);
        let farben: Vec<Rgba> = ui
            .draw
            .cmds()
            .iter()
            .filter(|c| !c.textured)
            .flat_map(|c| c.vertices.iter())
            .map(|v| v.color)
            .collect();
        assert!(
            farben.contains(&t.colors.select),
            "Auswahl nutzt select-Farbe"
        );
        assert!(farben.contains(&t.colors.hover), "Hover nutzt hover-Farbe");
    }

    #[test]
    fn baum_pfeil_klappt_um_ohne_zeilenklick() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let r = Rect::new(0.0, 0.0, 150.0, 24.0);
        // Press ins Dreieck (x < pad*2) kippt noch nicht …
        {
            let i = inp(Some([6.0, 12.0]), true, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            let ant = ui.tree_row("ordner", r, "Content", 0, false, true);
            assert!(!ant.toggled, "Press allein kippt nicht");
            ui.end();
        }
        // … der Release darüber kippt, ohne die Zeile zu klicken.
        let ant = {
            let i = inp(Some([6.0, 12.0]), false, true);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            let ant = ui.tree_row("ordner", r, "Content", 0, false, true);
            ui.end();
            ant
        };
        assert!(ant.toggled && !ant.clicked, "Dreieck kippt nur");
        assert!(!st.open[&hash_id("ordner")], "offen → zu");
        // Klick auf den Text: Zeile klickt, Zustand bleibt.
        {
            let i = inp(Some([80.0, 12.0]), true, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.tree_row("ordner", r, "Content", 0, false, true);
            ui.end();
        }
        let ant = {
            let i = inp(Some([80.0, 12.0]), false, true);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            let ant = ui.tree_row("ordner", r, "Content", 0, false, true);
            ui.end();
            ant
        };
        assert!(ant.clicked && !ant.toggled, "Zeile klickt nur");
        assert!(!st.open[&hash_id("ordner")], "Zustand bleibt");
    }

    #[test]
    fn scroll_klemmt_und_reagiert_nur_unter_der_flaeche() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let r = Rect::new(0.0, 0.0, 100.0, 100.0);
        {
            // Rad über der Fläche: 350 nach, geklemmt auf 300.
            let mut i = inp(Some([50.0, 50.0]), false, false);
            i.scroll = 350.0;
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert_eq!(ui.scroll("liste", r, 400.0), 300.0);
            ui.end();
        }
        {
            // Rad daneben (Zeiger außerhalb): keine Änderung.
            let mut i = inp(Some([150.0, 110.0]), false, false);
            i.scroll = -100.0;
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert_eq!(ui.scroll("liste", r, 400.0), 300.0);
            ui.end();
        }
        {
            // Über der Fläche zurück: unter 0 geklemmt.
            let mut i = inp(Some([50.0, 50.0]), false, false);
            i.scroll = -500.0;
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert_eq!(ui.scroll("liste", r, 400.0), 0.0);
            ui.end();
        }
    }

    #[test]
    fn textfeld_fokus_eingabe_enter() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let mut wert = String::new();
        let r = Rect::new(0.0, 0.0, 120.0, 24.0);
        {
            let i = inp(Some([10.0, 10.0]), true, true);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.text_field("pfad", r, &mut wert);
            ui.end();
        }
        {
            let mut i = inp(Some([10.0, 10.0]), false, false);
            i.chars = "hi".into();
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert!(ui.text_field("pfad", r, &mut wert));
            ui.end();
        }
        assert_eq!(wert, "hi");
        {
            let mut i = inp(Some([10.0, 10.0]), false, false);
            i.backspace = true;
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert!(ui.text_field("pfad", r, &mut wert));
            ui.end();
        }
        assert_eq!(wert, "h");
        {
            let mut i = inp(Some([10.0, 10.0]), false, false);
            i.enter = true;
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.text_field("pfad", r, &mut wert);
            ui.end();
        }
        assert_eq!(wert, "h");
        assert_eq!(st.focus, None, "Enter verliert den Fokus");
        {
            // Ohne Fokus landen Zeichen nicht mehr im Wert.
            let mut i = inp(Some([10.0, 10.0]), false, false);
            i.chars = "x".into();
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert!(!ui.text_field("pfad", r, &mut wert));
            ui.end();
        }
        assert_eq!(wert, "h", "fokussloses Tippen ändert nichts");
    }

    #[test]
    fn fit_kuerzt_mit_drei_punkten() {
        let a = atlas();
        let lang = "Ein sehr langer Panelname fuer die Kuerzung";
        let kurz = fit(&a, 0, lang, 60.0);
        assert!(kurz.ends_with("..."), "KI: {kurz}");
        assert!(a.measure(0, &kurz, 0.0)[0] <= 60.0, "muss in 60 px passen");
        assert_eq!(fit(&a, 0, "kurz", 60.0), "kurz");
    }

    #[test]
    fn alle_widget_kanten_rasten_auf_pixel() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let mut wert = String::from("Test");
        let i = inp(Some([7.3, 9.7]), false, false);
        let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
        // Absichtlich fraktionale Rechtecke — die Widgets müssen snappen.
        ui.header("k", Rect::new(0.4, 0.2, 199.1, 23.7), "Kategorie");
        ui.button("b", Rect::new(10.5, 30.1, 44.3, 19.8), "OK");
        ui.tab("t", Rect::new(60.9, 0.5, 50.2, 25.4), "Tab", true);
        ui.checkbox("c", Rect::new(10.2, 55.6, 90.4, 22.3), true, "Aktiv");
        ui.text_field("f", Rect::new(10.8, 80.9, 100.1, 23.2), &mut wert);
        ui.scroll("s", Rect::new(0.0, 0.0, 100.0, 50.0), 400.0);
        ui.separator(Rect::new(0.3, 110.7, 199.4, 0.0));
        for cmd in ui.draw.cmds() {
            if cmd.textured {
                continue; // Glyphen snappt der Atlas selbst.
            }
            for v in &cmd.vertices {
                assert_eq!(
                    v.pos[0].fract(),
                    0.0,
                    "x-Kante {} nicht pixelgesnapst",
                    v.pos[0]
                );
                assert_eq!(
                    v.pos[1].fract(),
                    0.0,
                    "y-Kante {} nicht pixelgesnapst",
                    v.pos[1]
                );
            }
        }
    }

    #[test]
    fn frame_mit_widgets_rasterisiert_sichtbar() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let i = inp(Some([30.0, 34.0]), false, false);
        let (w, h) = (320u32, 200u32);
        let mut ui = Ui::new(
            Rect::new(0.0, 0.0, w as f32, h as f32),
            &t,
            &a,
            None,
            &mut st,
            &i,
        );
        let kopf = ui.row(24.0);
        ui.header("k", kopf, "Outliner");
        let z1 = ui.row(24.0);
        ui.tree_row("a", z1, "Welt", 0, false, true);
        let z2 = ui.row(24.0);
        ui.tree_row("b", z2, "Licht", 1, true, false);
        let z3 = ui.row(24.0);
        ui.tree_row("c", z3, "Ein sehr langer Szenenobjektname", 1, false, false);
        let tab = ui.row(26.0);
        ui.tab("t", Rect::new(0.0, tab.y, 90.0, tab.h), "Details", true);
        ui.tab("t2", Rect::new(90.0, tab.y, 90.0, tab.h), "Konsole", false);
        let mut wert = String::from("r.ScreenPercentage 50");
        ui.text_field("f", Rect::new(6.0, 140.0, 150.0, 24.0), &mut wert);
        ui.button("ok", Rect::new(162.0, 140.0, 60.0, 24.0), "Ausführen");
        ui.separator(Rect::new(0.0, 175.0, w as f32, 1.0));
        let px = |c: Rgba| {
            [
                (c[0] * 255.0).round() as u8,
                (c[1] * 255.0).round() as u8,
                (c[2] * 255.0).round() as u8,
                255,
            ]
        };
        let bild = super::super::rasterize(&ui.draw, Some(&a), w, h, t.colors.background);
        let hat = |c: Rgba| bild.chunks_exact(4).any(|p| p == px(c));
        assert!(hat(t.colors.header), "Kopfzeile gemalt");
        assert!(hat(t.colors.select), "Auswahl gemalt");
        assert!(hat(t.colors.text), "Text gemalt");
        assert!(hat(t.colors.accent), "Tab-Akzent gemalt");
        if let Ok(p) = std::env::var("RE_WIDGETS_PNG") {
            use image::RgbaImage;
            RgbaImage::from_raw(w, h, bild)
                .expect("puffer")
                .save(&p)
                .expect("png");
        }
    }

    #[test]
    fn scrubbt_erst_ab_der_schwelle_zaehlt_deltas() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let grab = Rect::new(4.0, 4.0, 100.0, 24.0);
        let scrub_frame = |pointer: Option<[f32; 2]>,
                           pressed: bool,
                           released: bool,
                           shift: bool,
                           ctrl: bool,
                           st: &mut UiState| {
            let i = UiInput {
                pointer,
                pressed,
                released,
                shift,
                ctrl,
                ..Default::default()
            };
            let mut ui = Ui::new(area(), &t, &a, None, st, &i);
            let s = ui.scrub("wert", grab, 0.1);
            ui.end();
            s
        };
        let s = scrub_frame(Some([10.0, 10.0]), true, false, false, false, &mut st);
        assert!(!s.dragging && s.delta == 0.0, "Press allein scrubbt nicht");
        let s = scrub_frame(Some([12.0, 10.0]), false, false, false, false, &mut st);
        assert!(!s.dragging && s.delta == 0.0, "2 px unter der Schwelle");
        let s = scrub_frame(Some([16.0, 10.0]), false, false, false, false, &mut st);
        assert!(s.dragging, "ab 4 px Weg wird geschrubbt");
        assert!(
            (s.delta - 0.4).abs() < 1e-6,
            "4 px x 0.1 = 0.4, war {}",
            s.delta
        );
        // Senkrechter Weg allein bewegt den Wert nicht (nur horizontal).
        let s = scrub_frame(Some([16.0, 40.0]), false, false, false, false, &mut st);
        assert!(
            s.dragging && s.delta == 0.0,
            "senkrechter Weg ist null, war {}",
            s.delta
        );
        let s = scrub_frame(Some([16.0, 10.0]), false, true, false, false, &mut st);
        assert!(
            s.ended && !s.dragging && s.delta == 0.0,
            "Loslass-Frame ohne Bewegung meldet ende"
        );
        // Neuer Griff, diesmal mit Shift: zehnfaches Tempo.
        scrub_frame(Some([10.0, 10.0]), true, false, true, false, &mut st);
        let s = scrub_frame(Some([20.0, 10.0]), false, false, true, false, &mut st);
        assert!(
            s.dragging && (s.delta - 10.0).abs() < 1e-5,
            "shift beschleunigt, war {}",
            s.delta
        );
        // Neuer Griff mit Strg: ein Zehntel Tempo.
        scrub_frame(Some([10.0, 10.0]), true, false, false, true, &mut st);
        let s = scrub_frame(Some([20.0, 10.0]), false, false, false, true, &mut st);
        assert!(
            s.dragging && (s.delta - 0.1).abs() < 1e-6,
            "strg verfeinert, war {}",
            s.delta
        );
    }

    #[test]
    fn scrub_drueckgabe_entlaesst_fokus_ausserhalb() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let feld = Rect::new(6.0, 40.0, 120.0, 24.0);
        let griff = Rect::new(6.0, 8.0, 120.0, 24.0);
        {
            let i = inp(Some([10.0, 50.0]), true, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            let mut text = String::from("1");
            ui.text_field("feld", feld, &mut text);
            ui.end();
        }
        assert!(st.has_focus(), "Feld hat Fokus");
        {
            // Druck auf den Zieh-Namen außerhalb des Feldes: der Griff
            // greift und entlässt das Eingabefeld.
            let i = inp(Some([10.0, 16.0]), true, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            let mut text = String::from("1");
            ui.text_field("feld", feld, &mut text);
            let s = ui.scrub("wert", griff, 0.1);
            ui.end();
            assert!(ui.is_held("wert"), "Zieh-Fläche hält trotz Feld-Fokus");
            assert!(!ui.state().has_focus(), "Feld verliert den Fokus");
            assert!(!s.dragging, "ohne Weg wird nicht geschrubbt");
        }
    }

    #[test]
    fn semantic_pass_zu_sammelt_nichts() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let i = inp(None, false, false);
        let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
        ui.button("ok", Rect::new(0.0, 0.0, 50.0, 20.0), "OK");
        ui.label(Rect::new(0.0, 20.0, 50.0, 20.0), "Text");
        assert!(
            ui.take_semantics().is_empty(),
            "ohne Lesegeraet null Aufbau"
        );
    }

    #[test]
    fn semantic_pass_meldet_tueren_mit_zustand_und_rechteck() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let i = inp(None, false, false);
        let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
        ui.track_semantics(true);
        ui.button("ok", Rect::new(0.0, 0.0, 50.0, 20.0), "Speichern");
        ui.checkbox("raster", Rect::new(0.0, 24.0, 60.0, 20.0), true, "Raster");
        ui.tab("datei", Rect::new(0.0, 48.0, 40.0, 20.0), "Datei", true);
        ui.selectable(
            "entitaet/3",
            Rect::new(0.0, 72.0, 90.0, 18.0),
            "Entity 3",
            true,
        );
        ui.label(Rect::new(0.0, 92.0, 40.0, 16.0), "Hinweis");
        ui.sem_slider(
            "blende",
            Rect::new(0.0, 108.0, 80.0, 12.0),
            "Blendung",
            0.25,
        );
        let knoten = ui.take_semantics();
        assert_eq!(knoten.len(), 6);
        assert_eq!(knoten[0].role, SemRole::Button);
        assert_eq!(knoten[0].name, "Speichern");
        assert_eq!(knoten[0].rect, Rect::new(0.0, 0.0, 50.0, 20.0));
        assert_eq!(knoten[1].role, SemRole::CheckBox);
        assert_eq!(knoten[1].checked, Some(true));
        assert_eq!(knoten[2].role, SemRole::Tab);
        assert_eq!(knoten[2].checked, Some(true));
        assert_eq!(knoten[3].role, SemRole::ListItem);
        assert_eq!(knoten[3].checked, Some(true));
        assert_eq!(knoten[4].role, SemRole::Label);
        assert_eq!(knoten[4].id, "");
        assert_eq!(knoten[5].role, SemRole::Slider);
        assert_eq!(knoten[5].value, Some(0.25));
        // Der take entreißt die Liste — der naechste Frame beginnt leer.
        assert!(ui.take_semantics().is_empty());
    }

    #[test]
    fn semantic_pass_traegt_fokus_mit_dem_eingabefeld() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let feld = Rect::new(10.0, 10.0, 100.0, 20.0);
        {
            let i = inp(Some([20.0, 20.0]), true, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.track_semantics(true);
            let mut text = String::from("hallo");
            ui.text_field("name", feld, &mut text);
            let knoten = ui.take_semantics();
            assert_eq!(knoten.len(), 1);
            assert_eq!(knoten[0].role, SemRole::TextInput);
            assert_eq!(knoten[0].text.as_deref(), Some("hallo"));
            assert!(knoten[0].focused, "Klick ins Feld setzt das Fokus-Siegel");
        }
        {
            // Fokus gehalten: naechster Frame meldet wieder fokussiert.
            let i = inp(Some([20.0, 20.0]), false, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.track_semantics(true);
            let mut text = String::from("hallo");
            ui.text_field("name", feld, &mut text);
            ui.button("ok", Rect::new(0.0, 40.0, 40.0, 20.0), "OK");
            let knoten = ui.take_semantics();
            assert!(knoten[0].focused);
            assert!(!knoten[1].focused, "der Knopf teilt den Fokus nicht");
        }
    }

    #[test]
    fn tab_ringert_fokus_durch_die_tueren() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let kn = Rect::new(0.0, 0.0, 40.0, 18.0);
        let kz = Rect::new(0.0, 20.0, 40.0, 18.0);
        // Frame 1: baut den Tab-Ring (zwei Knopfe), noch kein Fokus.
        {
            let i = inp(None, false, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.button("eins", kn, "Eins");
            ui.button("zwei", kz, "Zwei");
            ui.end();
        }
        assert!(!st.holds_kbd_focus("eins"), "ohne Tab kein Fokus");
        // Frame 2: Tab — der Fokus wandert auf die erste Tuer im Ring.
        {
            let mut i = inp(None, false, false);
            i.tab = true;
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.button("eins", kn, "Eins");
            ui.button("zwei", kz, "Zwei");
            ui.end();
        }
        assert!(st.holds_kbd_focus("eins"), "Tab setzt Fokus auf erste Tuer");
        // Frame 3: abermals Tab — weiter zur zweiten.
        {
            let mut i = inp(None, false, false);
            i.tab = true;
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.button("eins", kn, "Eins");
            ui.button("zwei", kz, "Zwei");
            ui.end();
        }
        assert!(st.holds_kbd_focus("zwei"), "zweiter Tab rueckt weiter");
        // Frame 4: Shift+Tab — zurueck.
        {
            let mut i = inp(None, false, false);
            i.tab = true;
            i.shift = true;
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.button("eins", kn, "Eins");
            ui.button("zwei", kz, "Zwei");
            ui.end();
        }
        assert!(st.holds_kbd_focus("eins"), "Shift+Tab ringert rueckwaerts");
    }

    #[test]
    fn enter_und_leertaste_zuenden_die_fokusierte_tuer() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let kn = Rect::new(0.0, 0.0, 40.0, 18.0);
        // Vorrahmen baut den Ring, dann Tab auf "eins".
        {
            let i = inp(None, false, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.button("eins", kn, "Eins");
            ui.end();
        }
        {
            let mut i = inp(None, false, false);
            i.tab = true;
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            ui.button("eins", kn, "Eins");
            ui.end();
        }
        // Enter feuert die fokusierte Tuer — ohne jeden Mausklick.
        {
            let mut i = inp(None, false, false);
            i.enter = true;
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert!(
                ui.button("eins", kn, "Eins"),
                "Enter zindet fokusierte Tuer"
            );
            ui.end();
        }
        // Leertaste ebenfalls.
        {
            let mut i = inp(None, false, false);
            i.space = true;
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert!(
                ui.button("eins", kn, "Eins"),
                "Leertaste zindet fokusierte Tuer"
            );
            ui.end();
        }
    }

    #[test]
    fn lesegeraet_aktion_zuendet_einmal_und_setzt_fokus() {
        let a = atlas();
        let t = Theme::default();
        let mut st = UiState::default();
        let kn = Rect::new(0.0, 0.0, 40.0, 18.0);
        st.request_action("eins");
        {
            let i = inp(None, false, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert!(
                ui.button("eins", kn, "Eins"),
                "externe Aktion zindet die Tuer"
            );
            ui.end();
        }
        assert!(st.holds_kbd_focus("eins"), "Aktion uebernimmt den Fokus");
        // Dieselbe Aktion zindet nicht zweimal — sie ist verbraucht.
        {
            let i = inp(None, false, false);
            let mut ui = Ui::new(area(), &t, &a, None, &mut st, &i);
            assert!(!ui.button("eins", kn, "Eins"), "Aktion brennt nur einmal");
            ui.end();
        }
    }
}
