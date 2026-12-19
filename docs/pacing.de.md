# Tempo (M21)

Die Pausen-Naht und Zeitlupe für Spielende: `re-platform::pace`. Reine
Arithmetik auf dem `dt`, das `PlatformEvent::Tick` liefert — der
schritt-feste Kern der Spiele-Simulation bleibt unberührt; die Naht biegt
nur, wie viel Weltzeit pro Wandertakt nachfließt.

## Vertrag

`Pace::tick(wall_dt)` antwortet mit einem `PaceTick`:

* **`game_dt`** — Weltzeit für die Simulation: mit dem aktuellen Faktor
  skaliert, `0` im Bildstill. Der Fixschritt-Akkumulator speist sich hier.
* **`wall_dt`** — rohe Wandzeit: Menüs atmen, HUD-Partikel laufen, die
  Pause-Einblendung animiert, während die Welt steht.
* **`scale`** — der lebende Faktor, für einen „0,25×"-Hinweis im Bild.

Regler: `set_paused` / `toggle_pause`, `set_scale` (Ziel, geklemmt auf
`0..=8`), `set_scale_now` (harter Schnitt), `set_ramp` (Sekunden pro
Faktor-Einheit — die filmische Gleitfahrt in die Zeitlupe) und `step` für
den Einzeltritt aus dem Pausen-Menü. `game_elapsed` zählt die Weltzeit seit
Geburt — beim neuen Spiel zurücksetzen, als Spielstand-Stempel speichern,
wenn das Spiel will.

## Doktrin

Die Engine sieht niemals die Uhr: `wall_dt` wird eingegossen, alles
andere ist Arithmetik. Gleiche Ruffolge ⇒ gleiche Zahlen auf jeder
Maschine — der Zwillingstest in der CI beweist es. Negative `dt` werden
geradegebogen, wilde Faktoren geklemmt; ein kaputter Options-Regler kann
die Welt nicht zerbrechen.
