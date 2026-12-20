# Spieler-HUD & Widget-Kasten (M21)

Der Front-Baukasten des Editors (M3, `re-render::ui`) war schon immer
plattform-frei — aber ein Spiel soll nicht jeden Tick selbst
Mauskanten einsammeln. `re-hud` ist dieser Baukasten, verkleinert zu
einem Laufzeit-Kasten, den Spielende in der Hand halten: eine dünne
Crate, die Plattform-Ereignisse in Widget-Eingabe gießt, plus die
drei Stücke obendrauf, die der Spieler-Alltag noch braucht.

## Architektur-Regel

`re-hud` kennt kein Fenster und keine GPU. Es frisst `InputEvent`s aus
re-platforms `input`-Modul (reine Daten — auf nativ wie auf wasm
gleich) und malt in eine `DrawList`, die der Treiber (z. B.
`WgpuBackend::render_with_ui`) über dasselbe Farbziel legt wie der
Editor — dieselbe Tür, kleinere Stube.

## `HudFeed` — Ereignisse rein, `UiInput` raus

`apply(ev)` je Ereignis, `input(&state)` einmal pro Frame; jede Kante
wird genau einmal verzehrt (die Zeiger*position* bleibt, Druckkanten
nicht). Er überträgt:

* Maus Bewegung / linke Taste / Rad (±1 Raste → 24 px, der
  Editor-Faktor) / Shift & Strg fürs Scrubben,
* Tastatur: Tab (Shift kehrt um), Leertaste und Enter zünden nur,
  solange eine Widget-Tür den Tastatur-Fokus hält — das Springen
  bleibt dem Spiel,
* Touch: Beginn → Druck, Ende/Abbruch → Loslassen draußen,
* **Gamepad**: Kreuz und linker Stick schreiten den Tab-Ring ab
  (Stick-Kanten feuern einmal und schalten sich zur Mitte hin neu
  scharf — kein Scroll-Maschinengewehr an den Enden), Süd (A/Cross)
  zündet die fokussierte Tür wie die Leertaste, `PadLost` vergisst
  die Stick-Zonen.

## `kit` — Anker, Balken, Listen

* `anchor_rect(Anker, Größe, Schirm, Rand)` — neun Bildschirms-Anker,
  Ratio- gleich gültig; nicht-endliche Eingaben fallen flach statt
  zu stolpern.
* `bar(ui, rechteck, anteil)` — themierter Fortschritts-Balken,
  geklemmt (ein kaputter Zähler malt kein Bild übers Ziel).
* `list(ui, id, fläche, zeilen_h, items, gewählt)` — scrollbare Liste
  fester Zeilenhöhe; nur sichtbare Zeilen malen, die Ids
  (`<id>#<n>`) sind positionsfest, damit Hover/Ziehen/Fokus das
  Rollen überstehen. Jede Zeile ist ein `selectable`, also Tab-Ring-
  und Gamepad-befahrbar; gibt die getroffene Zeile zurück.

Knöpfe, Auswahl und Ziehen selbst sind die `Ui`-Widgets von M3 —
unverändert geliehen.

## `Hud` — die griffige Hülle

```text
// pro Tick:
for ev in events { hud.apply(ev); }
let mut ui = hud.frame(Rect::new(0.0, 0.0, w, h), &theme, &atlas, None);
if re_hud::kit::list(&mut ui, "pause", panel, 24.0, &items, sel).is_some() { /* … */ }
ui.end();
backend.render_with_ui(&camera, &batches, Some((&ui.draw, &atlas)))?;
```

Der Foto-Modus-HUD-Schalter (Kiste 6) stöpselt davor: solange
`Photo::hud_sichtbar()` falsch ist, einfach den Frame-Aufruf
überspringen.

## Bewiesen

Die Tests in `feed.rs` nageln Einmaligkeits-Halbjahr,
Wiederholungs-Filter, Stick-Nachschärfen und Touch-Übertragung fest;
die Tests in `kit.rs` nageln die neun Anker, Balken-Klemmen,
Treffer-Zeilen über Scroll-Grenzen hinweg und den ehrlichen
Durchgriff fest: Kreuz ringert den Fokus, Süd zündet die fokussierte
Zeile.
