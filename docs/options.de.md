# Optionen im Spiel (M21)

Die Optionen-Tür des Spiel-Kreislauf-Kastens: `re-platform::options`.
Das Menü eines Spiels liest und schreibt **genau das Einstellungs-
Dokument, das auch der Editor editiert** — `rustengine/engine.json`,
dieselbe Pfadregel, dasselbe Dateiformat, dieselbe Schlüssel-Schranke.
Keine zweite Wahrheitsquelle.

## Das Dokument

```json
{
  "felder":   { "audio.master": 0.4, … },
  "provider": { … }
}
```

`felder` ist das flache Schlüssel/Wert-Blatt (Schlüssel ≤ 64 Zeichen,
keine Steuerzeichen — die eine Schranke des Editors für alle
Schreibwege); `provider` ist der reservierte Block der Agentin.
`OptionsDoc` hält den ganzen Baum als JSON-Wertmodell, darum überlebt
**alles, was das Menü nicht kennt, jede Speicher-Runde unverändert** —
die Doktrin der erhaltenen Reste.

Das Modul trägt einen eigenen strengen JSON-Leser und kanonischen
Schreiber (keine serde in der Naht-Schicht): pretty, zwei Leerzeichen,
sortierte Schlüssel — dieselbe Byte-Form, die serde_json erzeugt, damit
Editor und Spiel sich im Schreiben abwechseln können, ohne dass die
Datei flackert.

## Die typed Ansicht

`doc.options()` antwortet mit einem `Options`-Struct: `gfx` (VSync,
Vollbild, Auflösungs-Skala 0,25..=1, max fps), `audio`
(Master/Musik/Sound 0..=1), `controls` (Deadzone, invert-y und der
Belegungs-Text der M21-1-`ActionMap` — die Belegungs-Naht wohnt im
selben Blatt). Fehlende und wilde Werte werden zu geklemmten Defaults:
ein kaputter Regler kann den Boot nicht zerbrechen.

Zurückgeschrieben wird mit `doc.set_options(&opts)` — das biegt **nur
eigene Schlüssel** zurecht, und auch die nur, wenn sie schon dastanden
oder vom Default abweichen: Ein Spiel, das sein Menü nie öffnete,
verschmutzt das gemeinsame Dokument nie.

## Die Datei-Tür

* `standard_pfad()` — `$RE_ENGINE_SETTINGS` (leer = aus) schlägt
  `$XDG_CONFIG_HOME` bzw. `$HOME/.config`, darunter
  `rustengine/engine.json`; ohne alles bleibt die Persistenz ehrlich
  aus (`None`).
* `laden(pfad)` — fehlende Datei: leerer Boot ohne Alarm; kaputte Datei:
  leerer Boot **mit der Flagge `kaputt`** (toleranter Boot, wie beim
  Editor).
* `speichern(pfad, doc)` — atomar über Temp + Umbenennen, Elternordner
  werden angelegt.

## Testbarkeit

Alles außer den beiden Datei-Aufrufen ist rein: JSON-Rundwege, Escape-
und Surrogat-Behandlung, strenge Ablehnung (Schweif, Hängekomma, fremde
Wurzel), Klemmen, das Überleben fremder Reste (eine echte Editor-Datei
mit Provider-Block wandert byte-treu durch), Default-Stummheit,
Belegungs-Rundweg und Zwillingsspeichern auf Byte-Gleichheit.
