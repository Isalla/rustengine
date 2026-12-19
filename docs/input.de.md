# Eingabe-Modell und Aktions-Naht (M21)

`re-platform::input` ist das geräte-neutrale Ereignis-Modell;
`re-platform::actions` ist die **Aktions-Naht**, die Spiele wirklich
anfassen. Hausregel: Spielcode nennt Aktionen (`jump`, `forward`), nie
Geräte. Die Backends übersetzen; die Naht verteilt.

## Das Ereignis-Modell (`input`)

Ein Enum, [`InputEvent`](../crates/re-platform/src/input.rs), den jedes
Backend füttert und der einmal pro Takt in `InputState` fließt:

| Ereignis | Quelle | Notiz |
|---|---|---|
| `Key { key, pressed, repeat }` | Tastatur | `Key` ist *layout-unabhängig* (physisch, AT-Scancode / winit-`KeyCode`); getippter Text kommt separat als `Char` |
| `Char(c)` | Tastatur | Layout/Shift angewandt — nur für Textfelder |
| `MouseMove`, `MouseButton`, `Wheel` | Maus | Fenster-Pixel, Deltas genormt |
| `PadButton { pad, button, pressed }` | Gamepad | `GamepadButton` nennt Himmelsrichtungen (`South/East/North/West`) — kein Konsolen-Marketing |
| `PadAxis { pad, axis, value }` | Gamepad | vor-normiert: Sticks −1..=1, Trigger 0..=1 |
| `PadLost { pad }` | Gamepad | abgestöpselt: der ganze Zustand des Pads fällt, nichts bleibt „gedrückt" |
| `Touch { id, phase, x, y }` | Touch-Schirm | Phasen `Started/Moved/Ended/Canceled` wie im Web |

`InputState` hält die gedrückten Tasten/Knöpfe, die Pad-Tabelle (`pads`), die
Fingerpositionen (`touches`) und die Frame-Differenzen der Maus.

## Die Aktions-Naht (`actions`)

Eine `ActionMap` belegt benannte Aktionen mit `Atom`en — den kleinsten
belegbaren Einheiten:

* `Atom::Key(..)`, `Atom::Mouse(..)` — digital,
* `Atom::Pad { pad, .. }` — digital; `pad: None` heißt **jedes Pad**
  (geräte-frei), `Some(n)` das Pad eines Spielers,
* `Atom::Axis { pad, axis, pole }` — die analoge Hälfte eines Sticks
  (`Pole::Pos/Neg`) mit Achsen-Totzone (`STICK_DEADZONE`,
  Trigger-Abschnitt `TRIGGER_CUTOFF`),
* `Atom::AnyTouch` — irgendein Finger unten.

Mehrere Atome auf einer Aktion sind ein ODER: `jump = Space | South |
AnyTouch`. Ein gezogener Stick gibt analogen `wert` (0..=1); digitale Atome
zählen als `1.0`.

`Seam::poll(&InputState)` läuft einmal pro Takt; danach fragt man
`down(name)`, `value(name)` und die Flanken `pressed(name)` /
`released(name)`. Umbelegen zur Laufzeit ist einfach
`seam.map_mut().set(...)` — das Optionen-Menü (M21) schreibt dieselben
Dokumente wie die Spielstände.

## Das Belegungs-Textformat

Für Einstellungs- und Spielstand-Dokumente serialisiert die Karte zeilenweise:

```ini
# Kommentar
forward=key:W;axis:left_y-
back=key:S;axis:left_y+
jump=pad@0:South;touch
pause=key:Escape;pad:Start
```

Atome: `key:<Name>` (Namen = `Key`-Enum), `mouse:Left|…|Other(n)`,
`pad:<Knopf>` bzw. `pad@<n>:<Knopf>` (ohne `@n`: jedes Pad),
`axis:<Achse>+|-` bzw. `axis@<n>:<Achse>+|-`
(`left_x left_y right_x right_y l_trigger r_trigger`), `touch`.
Aktionsnamen: `[A-Za-z0-9_]+`; Fehler melden die Zeile.

## Backends

* **Desktop (`window`)** — winit liefert Tastatur, Maus und **Touch**
  (`WindowEvent::Touch`).
* **Gamepad, Linux** — `gpads` liest **evdev** direkt (kein gilrs: die
  eingefrorene Werkzeugkette verbietet neue Abhängigkeiten). Erkennung rein
  über sysfs (Capability-Masken), ein blockierender Leser-Faden je Pad,
  Warm-Anstecken über Nachscan alle 500 ms; Achsbereiche kommen aus sysfs,
  Hüte (D-Pads älterer Pads) werden zu Knopf-Flanken zerlegt. Alles landet
  als `PlatformEvent::Input` — dieselbe Tür wie die Maus.
* **Web / Konsolen** — speisen dieselben `InputEvent`s, sobald ihre SDKs
  sprechen; die Naht nimmt sie schon an.

## Testbarkeit

Jede Schicht ist in der CI reine Daten: synthetische `InputEvent`s füllen den
`InputState`, der `Seam` antwortet, der `PadDecoder` verzehrt handgebaute
24-Byte-evdev-Datensätze, und sysfs-Masken werden aus Strings gelesen. Keine
Hardware nötig.
