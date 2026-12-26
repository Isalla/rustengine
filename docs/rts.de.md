# RTS-Vertikale: der Rundlauf als spielbarer Kern

Die Signatur der Engine ist der nahtlose Blickwechsel:
Strategie-Übersicht und Ego-Sicht auf derselben Welt, ohne
Ladeschirm. Diese Vertikale ist das Erste, was dieses Versprechen
durchspielt — auswählen, befehligen, marschieren, in eine Einheit
eintauchen, zurückkehren — als reiner CPU-Kern hinter den `rts.`-
Türen (`re-editor`, Modul `rts`).

## Der Kern

Eine `Scheibe` hält ein Navigations-Raster (`re-editor::nav`), einen
Einheiten-Roster, eine Auswahl und die Übergabe selbst
(`re-world::ego`). Eine Tür je Schritt der klassischen Schleife:

```
rts.aufbau    → die Scheibe legen: Raster, Riegel, Roster
rts.waehle    → auswählen: Kennungen, Punkt+Radius, Rechteck oder Gruppe
rts.gruppe    → die Auswahl in Platz 1..=9 legen (die Zifferntasten)
rts.befehl    → befehlen: der Nav-A* plant jedem Ausgewählten einen Pfad —
                über eine Kette von Wegpunkten, optional in Formation
rts.halt      → halten: Ausgewählte legen ihre Pfade nieder
rts.takt      → die Welt fortschreiten: Pfade laufen ab, Ankünfte melden
rts.tauche    → eintauchen: die Kamera gleitet von der Übersicht zur Einheit
rts.faden     → die Blende weiterspinnen: liefert `angesetzt`/`entlassen`
rts.ueberblick→ entlassen: die Kamera gleitet zurück zum freien Anker
rts.schau     → Schau: ein Skript-Stück marschiert und taucht von selbst
rts.klick     → Maus: ein Viewport-Pixel (oder Zug-Kasten) pickt den Boden
rts.stand     → der ganze Stand: Raster, Roster, Auswahl, Ansicht, Protokoll
```

Das Ansichts-Wort ist der Rundlauf sichtbar gemacht: `ueberblick` →
`ueberblendung` → `ego` → `ueberblendung` → `ueberblick`, und mit ihm,
wem in diesem Takt die Eingaben gehören (`kamera` oder `einheit`) —
genau das, was `ControlMode` und `InputOwner` aus `re_world::ego`
sagen. Ein Neubau der Welt passiert nirgends: dieselben Einheiten
marschieren weiter, während die Kamera eintaucht und zurückgleitet.

Über der Schleife sitzt die Befehlstiefe: Auswahl-Gruppen auf Plätzen
1..=9, Wegpunkt-Ketten (`folge`), die mehrere Beine zu einem Pfad
nähen, und `formation: true`, das jeder Einheit ihren Abstand zum
Schwerpunkt der Auswahl hält — mit ehrlichem Rückfall auf den
nackten Wegpunkt, wenn ein Formations-Platz in einer Mauer landet.
Der Roster plant, der BTreeMap merkt: nirgends ein Münzwurf in der
Befehlskette.

Obenauf sitzt die Schau (`rts.schau`): ein Stück ist ein Skript aus
Tür-Aufrufen mit Zeitstempeln — `{zeit, tuer, argumente}` — gestartet
mit `start` (eine Liste, oder `true` für das eingebaute Musterstück
mit acht Schritten, das den ganzen Rundlauf spielt). Während ein
Stück läuft, pumpt die Editor-Schleife jeden Rahmen `rahmen`; der
Pump lässt die Welt in festem 1/60-Schritt laufen — Bildrate egal —
und tritt jeden reife gewordenen Schritt in Zeitordnung. Ein
fehlgeschlagener Schritt meldet ehrlich und das Stück spielt weiter
— die Choreographie ist Daten. Wenn der letzte Schritt getreten ist
und die Welt zur Ruhe kommt (kein Pfad offen, keine Blende offen),
fällt der Vorhang von selbst.

Die Maus erreicht die Scheibe durch `rts.klick`: die Tür nimmt die
Editor-Kamera und das Viewport-Maß, wirft einen Pixelstrahl mit
demselben Kern auf den Boden, den das Durchklick-Picking des Editors
benutzt, und wählt die nächste Einheit im Umkreis — oder, bei einem
Zug, alles im Boden-Rechteck des Kastens. Dasselbe Tor mit `modus:
"befehl"` ist der Rechtsklick: die Auswahl marschiert zum getroffenen
Punkt (oder zur getroffenen Einheit) und hält dabei die Formation.
Die Editor-Schleife leitet beide Tasten durch diese Tür, solange eine
Scheibe lebt — Links-Klick und Zug-Kasten wählen (der Mausblick hält
ruhig), Rechts-Klick befiehlt — und die Zifferntasten sind die
Gruppenplätze: mit Auswahl legen sie sie per `rts.gruppe` ab, ohne
Auswahl rufen sie den Platz (`rufen`). Solange ein Zug laeuft, sitzt
der Kasten als Gummiband ueber dem Viewport — cyan beim Waehlen, rot
beim Befehlen, aufs Feld geclippt, aus denselben Ecken wie das Pick
beim Loslassen. Maus und Tasten sagen der Welt haargenau dasselbe wie
die Agentin — durch dieselben Türen.

## Das Spieler-Panel

Das RTS-Plugin meldet ein eigenes Panel an (`id: "rts"`, Titel
"RTS-Schau"), damit die Schau ein Gesicht für den Spieler am Editor
hat: **Start**, **Stopp** und **Neu** drücken genau die Türen, die auch
Skript und Maus drücken (`rts.schau` mit `{start}` oder `{stop}`,
`rts.aufbau` für eine frische Scheibe). Eine Statuszeile liest Takt,
Auswahl, belegte Gruppenplätze, die Schau-Uhr mit ihrer Schrittzahl
und die Ansicht der Kamera; der Roster listet jede Einheit mit Platz
und Weg — ein vorangestelltes `*` markiert die Auswahl — und darunter
stehen die letzten Zeilen des Ereignis-Rings. Jede Zeile ist Daten aus
`rts.stand`: das Panel hält keinen eigenen Zustand und öffnet keine
neue Tür, darum rührt es in der Prüfung nur eine Zahl, die
Panel-Zahl von 17 auf 18. Das `ue5`-Preset dockt es als Reiter an; das
`default`-Preset lässt es weg, der festgenagelte Idle-Rahmen blieb
unverändert. Ein Schönheitsfehler bleibt ehrlich genannt: die
Reiterleiste des `ue5`-Presets war mit elf Reitern schon voll, darum
laufen zwölf Labels dort ineinander — eine rollbare Reiterleiste ist
eine Preset-Aufgabe, nicht die dieser Kiste.

## Determinismus

Der Roster läuft in Kennungsreihenfolge, der A* plant in
Roster-Reihenfolge, der Ereignis-Ring ist ein fester 32er-FIFO —
dieselbe `dt`-Folge läuft bytegleich nach (`zwei_laeufe_sind_bytegleich`
nagelt das fest, `zwei_schau_laeufe_sind_bytegleich` die Schau unter
unebener Rahmenfolge). Wie `behavior.*` und `prof.*` ist der Kern
Laufzeit: er schreibt niemals Historie, und ein Test hält das
ebenfalls fest.

## Was bewusst nicht hier ist

- **Kampf, Wirtschaft, Nebel** — die Vertikale übt den *Rundlauf*,
  nicht die Genres-Balance. Die Geschwindigkeit ist eine gemeinsame
  Konstante.
- **Ross-Spiele** — dieser Kern lebt im Editor-Crate; ihn in
  `.rex`-Spiele zu bringen ist der Ross-Anbindungspfad, nicht hier.

## Türen

| Tür | Vertrag |
|---|---|
| `rts.aufbau` {raster, einheiten} | die Scheibe neu legen (Standard: 64×64, 3 Einheiten) |
| `rts.stand` {} | Raster, Roster, Auswahl, Gruppen, Ansicht, letzte 32 Ereignisse |
| `rts.waehle` {ids \| punkt+radius \| rechteck \| gruppe} | die Auswahl ersetzen |
| `rts.klick` {kamera, feld, pixel \| rechteck, radius?, modus?} | Maus-Picking auf dem Boden: nächste Einheit oder Kasten-Auswahl; `modus` `"befehl"` = Rechtsklick-Marsch |
| `rts.gruppe` {nr} / {nr, rufen} / {} | die Auswahl in Platz 1..=9 legen / einen Platz rufen / Plätze zeigen |
| `rts.befehl` {ziel, folge?, formation?} | A*-Marschbefehl an alle Ausgewählten |
| `rts.halt` {} | Ausgewählte legen ihre Pfade nieder |
| `rts.takt` {dt} | ein Takt: Pfade laufen, Ankünfte melden |
| `rts.tauche` {id} | die Ego-Kamera an eine Einheit hängen (Blende startet) |
| `rts.faden` {dt} | die Blende fortsetzen; meldet `angesetzt`/`entlassen` |
| `rts.ueberblick` {} | zurück zur freien Strategiekamera |
| `rts.schau` {start \| rahmen \| stop} | Skript-Schau: Stück starten, einen Rahmen weiterspinnen (fester 1/60-Weltschritt), Vorhang schließen; nacktes {} meldet Stand |
