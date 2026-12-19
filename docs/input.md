# Input model and action seam (M21)

`re-platform::input` is the device-neutral event model; `re-platform::actions`
is the **action seam** games actually touch. Rule of the house: gameplay code
names actions (`jump`, `forward`), never devices. Backends translate; the
seam routes.

## The event model (`input`)

One enum, [`InputEvent`](../crates/re-platform/src/input.rs), fed by every
backend and accumulated into `InputState` once per tick:

| Event | Source | Notes |
|---|---|---|
| `Key { key, pressed, repeat }` | keyboard | `Key` is *layout-independent* (physical, AT scancode / winit `KeyCode`); typed text arrives separately as `Char` |
| `Char(c)` | keyboard | layout/shift applied, for text fields only |
| `MouseMove`, `MouseButton`, `Wheel` | mouse | window pixels, deltas normalized |
| `PadButton { pad, button, pressed }` | gamepad | `GamepadButton` uses compass names (`South/East/North/West` — no console-brand marketing) |
| `PadAxis { pad, axis, value }` | gamepad | pre-normalized: sticks −1..=1, triggers 0..=1 |
| `PadLost { pad }` | gamepad | unplugged: all state for that pad is dropped, nothing stays "held" |
| `Touch { id, phase, x, y }` | touch screen | phases `Started/Moved/Ended/Canceled`, like the web's |

`InputState` keeps the held keys/buttons, the pad table (`pads`), live finger
positions (`touches`) and per-frame mouse deltas.

## The action seam (`actions`)

An `ActionMap` binds named actions to a set of `Atom`s — the smallest
assignable units:

* `Atom::Key(..)`, `Atom::Mouse(..)` — digital,
* `Atom::Pad { pad, .. }` — digital; `pad: None` means **any pad** (device
  free), `Some(n)` one player's pad,
* `Atom::Axis { pad, axis, pole }` — analog half of a stick (`Pole::Pos/Neg`)
  with a per-axis deadzone (`STICK_DEADZONE`, trigger cutoff `TRIGGER_CUTOFF`),
* `Atom::AnyTouch` — any finger down.

Multiple atoms on one action are an OR: `jump = Space | South | AnyTouch`.
A held stick yields an analog `value` (0..=1); digital atoms report `1.0`.

`Seam::poll(&InputState)` runs once per tick; afterwards ask `down(name)`,
`value(name)` and the edges `pressed(name)` / `released(name)`. Remapping at
runtime is just `seam.map_mut().set(...)` — the options menu (M21) writes the
same documents saves use.

### Binding text format

For settings and save documents the map serializes to one line per action:

```ini
# comment
forward=key:W;axis:left_y-
back=key:S;axis:left_y+
jump=pad@0:South;touch
pause=key:Escape;pad:Start
```

Atoms: `key:<Name>` (names match the `Key` enum), `mouse:Left|…|Other(n)`,
`pad:<Button>` or `pad@<n>:<Button>` (without `@n`: any pad),
`axis:<axis>+|-` or `axis@<n>:<axis>+|-`
(`left_x left_y right_x right_y l_trigger r_trigger`), `touch`.
Names are `[A-Za-z0-9_]+`; parse errors carry the line number.

## Backends

* **Desktop (`window`)** — winit drives keyboard, mouse and **touch**
  (`WindowEvent::Touch`).
* **Gamepad, Linux** — `gpads` reads **evdev** directly (no gilrs: the frozen
  toolchain forbids new dependencies). Detection is pure sysfs (capability
  bitmasks), one blocking reader thread per pad, hot-plug via a 500 ms
  rescan; axis ranges come from sysfs, hats (D-pads on old pads) synthesize
  button edges. Everything lands as `PlatformEvent::Input` — the same door as
  the mouse.
* **Web / consoles** — feed the same `InputEvent`s once their SDKs speak;
  the seam already accepts them.

## Haptics (`haptics`)

The reading side of input has a speaking-back side. Games hold a
`Box<dyn Haptics>` (trait in `re-platform::haptics`): `rumble(pad, strong,
weak, ms)` for the two rumble motors (normalised 0..=1), `stop(pad)` to cut
a shake short, `supported(pad)` to ask whether anything would feel it at
all. The desktop driver hands the handle through `App::attach_haptics`
before `Created`; everywhere the door is never crossed the game keeps the
silent `NullHaptics` — no rumble, never a `true`. Repeated calls replace
the previous shake (last call wins), `ms == 0` runs until stopped.

* **Linux** — `gpads` drives evdev force feedback on the very device nodes
  the reader threads use: the pad's `ff` sysfs mask decides `supported`,
  `EVIOCSFF` uploads one reusable `FF_RUMBLE` effect per pad, an `EV_FF`
  play record starts it (`id 0` hushes it), and the kernel stops it after
  `length` on its own. The ioctls go through a raw `syscall` shim — no
  `libc`, the frozen toolchain stays untouched. A dedicated controller
  thread owns the write handles; when the game drops, every pad is hushed
  and its effect slot released.
* **Adaptive triggers and HD haptics** are driver dialects beyond plain
  rumble; they surface as richer `Haptics` implementations once a backend
  speaks them — games keep calling the same three methods.

## Testability

Every layer is pure data in CI: synthetic `InputEvent`s fill `InputState`,
the `Seam` answers, the `PadDecoder` consumes hand-built 24-byte evdev
records, and sysfs masks are parsed from strings. The `ff_effect` struct
layout and the ioctl numbers are pinned by assertions, and the assembled
`ioctl` shim is probed against a closed fd (must answer `-EBADF`).
No hardware required.
