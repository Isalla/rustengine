# Spielstände (M21)

Die Persistenz-Tür des Spiel-Kreislauf-Kastens: **Plätze**, **Auto-Rettung**
und eine **versionierte Hülle** — byte-dicht. Modul: `re-platform::saves`.

## Die Hülle (`RSAV1`)

```text
magic   8 B   "RSAV1\0\0\0"
version u32   Hüllen-Version (die der Engine; derzeit 1)
schema  u32   Payload-Version (die des Spiels; Migration ist seine Tür)
stamp   u64   gereichter Stempel (Ticks, Unix-Sekunden, was das Spiel
              vergleicht) — die Engine liest niemals selbst die Uhr
len     u64   Payload-Länge (gedeckelt bei 64 MiB)
payload n B   undurchsichtiger Spielzustand
sha     32 B  SHA-256 über alle Bytes davor
```

Durchweg little-endian, ein strenger Leser: falsche Magie, eine neuere
Hüllen-Version, Schweifbytes oder ein gekipptes Bit beantworten alles mit
einer ehrlichen Absage — der Leser rät nie (Haus-Idiom, wie bei `re-pack`).

Zwei Versionsebenen, sauber getrennt: die **Hüllen**-Version gehört der
Engine und wird nur zurückgewiesen, wenn unbekannt; die **Schema**-Version
wandert unbearbeitet mit, damit das Spiel seinen Payload selbst aufwärts
heben kann.

## Determinismus-Doktrin

Gleiche Eingaben ⇒ gleiche Bytes. Der Stempel wird gereicht, nie abgeholt;
der Auto-Retter läuft auf `dt`, das das Spiel eingießt. Zwillings-Läufe
stehen in der CI: dasselbe Dokument zweimal zu kodieren ergibt
byteidentische Dateien, und ein goldenes Byte-Fixtur nagelt das Format auf
jeder Maschine fest.

## Plätze (`Saves`)

Ein Platz ist eine Datei `<wurzel>/<slot>.rsav`. Platznamen bleiben
Escape-frei (`[A-Za-z0-9_-]`, 1..=48), damit Pfade, Menüs und Text nie
Quoting brauchen. Schreiben ist **atomar** (Temp-Datei + Umbenennen) — ein
Absturz mitten im Autosave lässt den alten Platz ganz. `list()` liefert die
Plätze nach Namen sortiert und überspringt still Unlesbares; `remove()`
zählt „war nicht da" als Erfolg.

`Saves::for_app` findet die Wurzel nach Haus-Art: `$RE_SAVES_ROOT`
(Test-Ausweichter) schlägt `$XDG_DATA_HOME/rustengine`, das schlägt
`$HOME/.local/share/rustengine`, darunter `<app>`. Ohne eine der Variablen
bleibt die Persistenz ehrlich aus (`None`). Web und Konsolen reichen später
ihre eigene Wurzel durch `Saves::at` ein — dieselbe Tür, anderes Backend.

## Auto-Rettung (`Autosave`)

Pure Logik, kein Dateisystem, keine Uhr: `tick(dt)` sammelt Zeit und gibt
alle `interval` Einheiten einen Platznamen aus — höchstens einen pro Ruf,
Nachholbedarf rätelt über die folgenden Takte ab. Die Namen kreisen durch
`autosave-0 .. autosave-(keep-1)`, sodass die letzten `keep` Retter
überleben, ohne dass der Platzordner je wächst.

Die Spiele-Schleife: `if let Some(slot) = autosave.tick(dt) {
saves.save(&slot, &doc)? }` — fertig.

## Dieselbe Tür wie Einstellungen

Der Belegungs-Text aus `re-platform::actions` (`name=atom;atom`) und
künftige Einstellungs-Dokumente sind für `Saves` bloß Bytes: Spiele schicken
sie als Payload oder legen sie neben die Plätze — wie sie mögen.

## Testbarkeit

Alles außer den Dateisystem-Aufrufen von `Saves` ist rein: SHA-256 gegen
seine Kanon-Vektoren, die goldene Hülle, Zwillings-Bytegleichheit, jede
Ablehnung (Magie, Version, Prüfsumme, Schweif, Größe), die
Platznamen-Gatter und der Auto-Retter-Ring — alles ohne Display, Pad oder
Platte (der Plattenlauf geht nur unter `TMPDIR`).
