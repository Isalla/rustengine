# Erfolge & Statistiken (M21)

Das Buchführungsblatt der Zertifizierungs-Nachbarn (M10):
`re-platform::achievements`. Reine Schreibstube — kein Konsolen-SDK,
kein Display, keine Uhr. Konsolen-Backends lesen später dieses Blatt
und schieben es in ihre Trophy-Systeme; die Engine nutzt denselben
Freigabe-Moment schon heute für Toast, HUD und Haptik.

## `Stats`

Benannte Zahlen-Zellen (`add`/`set`/`get`, fehlt ⇒ `0.0`). Eine BTreeMap
hält alles in Namensordnung ⇒ kanonische Bytes; nicht-endliche Werte
werden auf `0.0` geradgebogen, Namen gehen durch eine Schranke (≤ 128
Bytes, keine Steuerzeichen).

## `Achievements`

Die Definitionen kommen aus dem Spiele-Code (`Definition::schalter` für
einen Kippschalter, `Definition::balken` für einen Balken mit Ziel,
`.versteckt(true)` für Überraschungen). Der Zustand reist getrennt:

* `erreiche(id)` / `setze(id, wert)` / `mehre(id, menge)` antworten mit
  einem `Aenderung { bekannt, entsperrt, neu }` — `neu` feuert **genau
  einmal**, in dem Takt, in dem der Balken die Schwelle überschreitet.
  Das ist das Signal für Toast, Haptik und Konsolen-Pop.
* Trophäen schließen nie wieder zu: einmal frei, bleibt frei, auch bei
  niedrigerem Wert (Konsolen-Doktrin). `zuruecksetzen()` ist für
  New Game+.
* `speise_aus(&stats)` speist jeden Balken aus der Stats-Zelle gleichen
  Namens — die Brücke, die Statistiken Erfolge antreiben läßt.
* `abholen()` leert die Warteschlange der eben freigeschalteten ids für
  pollende Adapter (Overlays, Konsole); `prozent(id)` und
  `fortschritts_grad()` antworten 0..=1 für Balken und den Gesamt-Gamerscore.

## Persistenz

`encode()`/`decode()` speichern **nur den Zustand** (Fortschritts-Werte
und Freigabe-Flaggen, strenge Little-Endian-Blöcke `RACH`/`RSTA`) —
Definitionen sind Code. Unbekannte ids überleben das Lesen unverändert,
damit ein Spielstand vor den Definitionen geladen werden kann und die
Werte beim Boot den Definitionen entgegenlaufen. Beide Blätter sind
byte-deterministische Zwillinge: gleicher Zustand ⇒ gleiche Bytes, und
der Payload reitet vergnügt in einem Spielstands-Platz `RSAV1` (Kiste 3).
