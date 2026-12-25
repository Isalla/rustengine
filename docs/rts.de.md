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
rts.waehle    → auswählen: Kennungen, Punkt+Radius oder Rechteck
rts.befehl    → befehlen: der Nav-A* plant jedem Ausgewählten einen Pfad
rts.takt      → die Welt fortschreiten: Pfade laufen ab, Ankünfte melden
rts.tauche    → eintauchen: die Kamera gleitet von der Übersicht zur Einheit
rts.faden     → die Blende weiterspinnen: liefert `angesetzt`/`entlassen`
rts.ueberblick→ entlassen: die Kamera gleitet zurück zum freien Anker
rts.stand     → der ganze Stand: Raster, Roster, Auswahl, Ansicht, Protokoll
```

Das Ansichts-Wort ist der Rundlauf sichtbar gemacht: `ueberblick` →
`ueberblendung` → `ego` → `ueberblendung` → `ueberblick`, und mit ihm,
wem in diesem Takt die Eingaben gehören (`kamera` oder `einheit`) —
genau das, was `ControlMode` und `InputOwner` aus `re_world::ego`
sagen. Ein Neubau der Welt passiert nirgends: dieselben Einheiten
marschieren weiter, während die Kamera eintaucht und zurückgleitet.

## Determinismus

Der Roster läuft in Kennungsreihenfolge, der A* plant in
Roster-Reihenfolge, der Ereignis-Ring ist ein fester 32er-FIFO —
dieselbe `dt`-Folge läuft bytegleich nach (`zwei_laeufe_sind_bytegleich`
nagelt das fest). Wie `behavior.*` und `prof.*` ist der Kern Laufzeit:
er schreibt niemals Historie, und ein Test hält das ebenfalls fest.

## Was bewusst nicht hier ist

- **Maus im Viewport** — Klick-Picking und Zieh-Rechtecke brauchen
  die Eingabe-Routine der GUI-Schicht; bis dahin ist `rts.waehle`
  die Tür, die das Panel rufen wird. Das ist die ehrlich offene
  Hälfte.
- **Ein Demo-Programm** — die Schleife oben läuft über die Türen als
  Skript; ein spielbarer Schaukasten-Modus ist die nächste Kiste.
- **Kampf, Wirtschaft, Nebel** — die Vertikale übt den *Rundlauf*,
  nicht die Genres-Balance. Die Geschwindigkeit ist eine gemeinsame
  Konstante.
- **Ross-Spiele** — dieser Kern lebt im Editor-Crate; ihn in
  `.rex`-Spiele zu bringen ist der Ross-Anbindungspfad, nicht hier.

## Türen

| Tür | Vertrag |
|---|---|
| `rts.aufbau` {raster, einheiten} | die Scheibe neu legen (Standard: 64×64, 3 Einheiten) |
| `rts.stand` {} | Raster, Roster, Auswahl, Ansicht, letzte 32 Ereignisse |
| `rts.waehle` {ids \| punkt+radius \| rechteck} | die Auswahl ersetzen |
| `rts.befehl` {ziel} | A*-Marschbefehl an alle Ausgewählten |
| `rts.takt` {dt} | ein Takt: Pfade laufen, Ankünfte melden |
| `rts.tauche` {id} | die Ego-Kamera an eine Einheit hängen (Blende startet) |
| `rts.faden` {dt} | die Blende fortsetzen; meldet `angesetzt`/`entlassen` |
| `rts.ueberblick` {} | zurück zur freien Strategiekamera |
