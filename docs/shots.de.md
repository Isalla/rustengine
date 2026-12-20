# Bild-Aufnahme & Foto-Modus (M21)

Die Standbild-Tür des Spiel-Kreislauf-Kastens: `re-platform::photo`
(Plan) plus `WgpuBackend::shoot_png` (Pixel). Die Naht entscheidet
**wann** geknipst wird und **wie die Datei heißt**; der Renderer, der
die Pixel besitzt, greift sie.

## Foto-Modus (`Photo`)

Eine reine Zustandsmaschine, die das Spiel fährt:

* `toggle()` / `set_active` — solang der Modus lebt, wird
  `hud_sichtbar()` falsch: Menü und HUD bleiben aus dem Bild.
* `freeze()` — was dem `Pace::set_paused` (Kiste 4) gereicht wird: per
  Default steht die Welt beim Knipsen; `set_freeze(false)` für Live-Modus.
* `press()` bewaffnet einen Auftrag (F12 geht auch außerhalb des Modus);
  `take_request()` benennt ihn — `shot-0001`, `shot-0002`, … (platz-
  sichere Namen, mono-ton Zähler, über `set_zaehler` aus dem Spielstand
  hebbar).
* `meldet(&shot, ok)` — die Rückmeldung des Renderers; `letzter()` füttert
  die HUD-Einblendung, und mit `set_one_shot(true)` verlässt ein gelungener
  Schuss den Modus selbst.

Die Engine sieht niemals die Uhr: die Namen zählen hoch, und einen
Zeitstempel im Dateinamen hängt das Spiel selbst an, wenn es will.

## Aufnahme (`WgpuBackend`)

`backend.shoot_png(pfad)` bewaffnet den nächsten wirklich gemalten
Frame; knapp vor dem Present wird das Farbziel (Swapchain-Stück oder
Offscreen-Ziel) ausgelesen, nötigenfalls BGRA-getauscht und über
`re-io` als PNG geschrieben. `take_shot_report()` antwortet einmalig mit
`Ok(pfad)`/`Err(Grund)`. Frames, die der Compositor schluckt (verdecktes
Fenster, veraltete Swapchain), kosten den Auftrag nicht: er bleibt
bewaffnet, bis wirklich gemalt wird.

## Auf dem GPU bewiesen

`crates/re-wgpu/tests/schuss.rs` malt durch den Software-Adapter, schießt
ein echtes PNG, prüft Signatur, Maße und einen roten Kernpixel und stellt
fest, dass der Bericht einmalig ist — derselbe Adapter, der die Bild-Pins
erzeugt. Headless-Spiele und die Pins nutzen dieselbe Idee direkt über
`readback_rgba` + `re_io::png::write_png_rgba8`.
