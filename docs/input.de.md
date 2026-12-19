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

## Haptik (`haptics`)

Die lesende Seite der Eingabe hat eine zurücksprechende. Spiele halten ein
`Box<dyn Haptics>` (Trait in `re-platform::haptics`): `rumble(pad, strong,
weak, ms)` für die beiden Unruh-Motoren (normiert 0..=1), `stop(pad)`, um
ein Beben abzuschneiden, und `supported(pad)`, um zu fragen, ob überhaupt
jemand etwas spüren würde. Der Desktop-Treiber reicht den Griff durch
`App::attach_haptics` vor `Created` durch; wo die Tür nie durchschritten
wird, bleibt das Spiel beim lautlosen `NullHaptics` — kein Beben, nie ein
`true`. Wiederholte Rufe ersetzen das vorige Beben (letzter Ruf gewinnt),
`ms == 0` läuft bis zum Abstellen.

* **Linux** — `gpads` treibt evdev-Force-Feedback über genau die
  Geräteknoten, die auch die Leser-Fäden nutzen: die sysfs-`ff`-Maske des
  Pads entscheidet über `supported`, `EVIOCSFF` lädt je Pad eine
  wiederverwendbare `FF_RUMBLE`-Wirkung hoch, ein `EV_FF`-Spiel-Datensatz
  stößt sie an (`id 0` stellt still), und der Kernel stoppt sie nach
  `length` von selbst. Die ioctls laufen über einen rohen `syscall`-Steg —
  kein `libc`, die eingefrorene Werkzeugkette bleibt unangetastet. Ein
  eigener Regler-Faden hält die Schreib-Griffe; wirft das Spiel fort, wird
  jedes Pad stillgelegt und sein Wirkungs-Slot freigegeben.
* **Adaptive Trigger und HD-Haptik** sind Treiber-Dialekte jenseits des
  einfachen Ruckelns; sie auftauchen als reichere `Haptics`-Umsetzungen,
  sobald ein Backend sie spricht — Spiele rufen weiter dieselben drei
  Methoden auf.

## Testbarkeit

Jede Schicht ist in der CI reine Daten: synthetische `InputEvent`s füllen den
`InputState`, der `Seam` antwortet, der `PadDecoder` verzehrt handgebaute
24-Byte-evdev-Datensätze, und sysfs-Masken werden aus Strings gelesen. Das
`ff_effect`-Layout und die ioctls-Nummern sind durch Zusagen festgenagelt,
und der assemblierte `syscall`-Steg wird an einem geschlossenen Finger
erprobt (muss `-EBADF` antworten). Keine Hardware nötig.
