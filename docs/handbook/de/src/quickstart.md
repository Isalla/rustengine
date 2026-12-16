# Schnellstart — eine bespielbare Szene in fünf Minuten

Die Ersten Schritte bauen das Werkzeugregal. Diese Seite startet eine
Welt, durch die man fliegen kann — Relief, Meer, Props — und füllt sie
mit Stücken, die man vor Ort baut. Keine Assets, keine Modellier-
Werkzeuge, keine Downloads: alles läuft über die Capability-Türen,
die sich Maus und KI-Agenten teilen. Die Szene, die man klickt, und
die Szene, die die Agentin ruft, sind dieselbe Folge von Aufrufen.

**Die ehrliche Stoppuhr.** Das erste `cargo build --workspace` dauert,
wie jedes Rust-Projekt dieser Größe — einmalig, und zählt nicht zu den
fünf Minuten. Ab dem fertigen Bau sind alles unten sieben Tür-Rufe;
sie laufen in Sekunden, und der Beweis-Test, der die Ruf-Liste dieser
Seite nachspielt, läuft in Millisekunden.

## Der Mausweg

1. **Editor starten.**

   ```sh
   cargo run -p re-editor --bin re-editor
   ```

2. **Eine neue Welt.** Menü Datei → *Neu: desktop* (die anderen Ziele
   funktionieren genauso, sie starten nur ein kleineres Welt-Budget).
   Dieser Menüpunkt ist ein Tür-Ruf — `project.start` — und er startet
   die ganze Startwelt in einem Schwung: prozedurales Relief und Meer
   aus festem Samen, sechs kuratierte Grundformen, ins Gelände
   eingebacken, die Kamera rahmt das Ensemble vom Westrand. Ab hier
   ist die Szene bespielbar: WASD/QE fliegen, Maus ziehen schaut umher,
   das Rad regelt das Tempo.

3. **Eigene Props.** Das Fenster *Projekt-Einstellungen* öffnen (der
   Menüpunkt tut es über die Tür `settings.window`, wie alles hier).
   Seine Zeile **Grundformen** hält sieben kuratierte Formen — Würfel,
   Kugel, Walze, Kegel, Kapsel, Ring, Platte. Jeder Klick ruft
   `scene.grundform` und stellt das Stück am Ursprung auf das Relief.
   Hinfliegen und umsehen.

4. **Daraus macht man sich was.** Wiederholte Klicks bauen eine
   Skyline; die Übersicht listet jeden Knoten, der Inspektor editiert
   seinen Transform live. Zum Behalten speichert man: die Konsole
   (unten im Standard-Layout) nimmt Tür-Rufe als getippte Zeilen,
   Speichern ist also wörtlich

   ```text
   project.save {"path": "spielwiese.wbproj"}
   ```

   (der Menüpunkt *project.save* speichert erneut, sobald das Projekt
   einen Dateipfad hat — ein neues erklärt ihn mit diesem ersten Ruf).

## Der Agentenweg — dieselben Türen in JSON

Jeder Knopf oben ist ein Ruf unten. Die Agentin (oder die Konsole,
oder ein Skript über die RPC-Brücke) spielt genau diese Folge nach —
und der Beweis-Test des Handbuchs spielt sie ebenfalls nach, damit
diese Liste nie von der Wirklichkeit abdriften kann:

```jsonc
project.start   {"ziel": "desktop", "name": "Spielwiese", "samen": 7}
// → elemente: 6 kuratierte Grundformen, schon auf dem Relief

scene.grundform {"art": "capsule", "masse": 0.4, "masse_b": 1.8,
                 "ort": [-40.0, 0.0, 30.0], "auf_boden": true,
                 "name": "Sendemast"}
// → netz + knoten; „auf_boden" macht die Y-Angabe zum Abstand über
//   dem Relief — dieselbe Bodenregel, die die Maus-Zeile nutzt

scene.grundform {"art": "box",  "masse": 1.2, "masse_b": 0.6,
                 "ort": [-30.0, 0.0, -20.0], "auf_boden": true}   // Sockel
scene.grundform {"art": "cone", "masse": 0.5, "masse_b": 1.6}     // Spitze

netz.kompose    {"name": "Denkmal", "teile": [
                   {"netz": <Sockel-netz>},
                   {"netz": <Spitze-netz>, "ort": [0.0, 0.9, 0.0]}]}
// → ein neues Bibliotheks-Mesh: die Teil-Transforms in die Vertexen
//   gebacken und vereinigt — ein Prop, aus dem Kasten geschweißt,
//   kein External

scene.spawn     {"netz": <Denkmal-netz>, "ort": [-35.0, 0.0, -22.0],
                 "auf_boden": true}

project.save    {"path": "spielwiese.wbproj"}   // Workspace-feste Datei
```

Der Charakter einer Tür lohnt die Kenntnis: `scene.grundform` baut
*und* stellt immer — die beiden Denkmal-Teile stehen also als eigene
Props in der Welt, das zusammengesetzte Denkmal ist der zehnte Knoten,
und `project.info` sagt genau das. So verhält sich die Tür ehrlich,
das kaschiert nichts.

## Warum die beiden Wege nicht auseinanderdriften können

Die Doktrin dieser Engine: jeder Panel-Klick endet als Capability-Ruf
— die Grundformen-Zeile ruft `scene.grundform`, der Menüpunkt *Neu:
desktop* ruft `project.start`, nichts ist neben den Türen
handverdrahtet. Die Prüfung (`editor.registry.audit`) zählt 269 dieser
Türen, jede lebende Panel unter ihnen, und die CI nimmt genau diesen
Bericht als Tor. Die geklickte Fünf-Minuten-Szene ist darum dasselbe
Zehn-Knoten-Projekt, das die Agentin Tür für Tür nachbauen kann —
bytegleich, auf jeder Maschine, die dieselben Tore passiert.

## Was als Nächstes zu lesen ist

- [Der Editor](./editor.md) — die Panels, durch die dieser Kurs
  geklickt hat.
- [Capabilities & KI](./capabilities.md) — das Türregal, auch der
  Prop-Kasten (`scene.grundform`, `netz.kompose`) und die Startwelt
  (`project.start`).
- [Erste Schritte](./getting-started.md) — Bauen, Testen und der
  Streaming-Fly-over-Beweis.
