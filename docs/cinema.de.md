# Cinema-Editor — Zwischensequenzen im Spiel (Concept, M7)

[English](cinema.md) | Deutsch

Ein Editor-Modus, in dem Spieler:innen und die KI **cutscenes bauen**:
Kamera fliegt über die Karte, Einheiten spielen eine Szene, eine Tür
schließt sich, Musik setzt ein — alles innerhalb des Spiels/Editors,
ohne externes Videoschnittprogramm.

## Baustein: `Sequence` als Engine-Asset

Die vorhandene Animations-Schicht (`re-core::animation` mit
`Channel`, `KeyValue`, `Interpolation`, `Target::Node/Joint`) ist
bereits die halbe Timeline. Ein Cinema-Asset ist eine **Sammlung von
Tracks**, die auf dieselbe Scene-Mathematik schreiben:

| Track-Typ | Ziel | Beispiel |
|---|---|---|
| Transform | Node | Marine läuft zur Luke (Position+Rotation kurvig) |
| Camera | eigener Pfad | Spline mit Zielpunkt + FOV-Animation (Dolly/Crash-Zoom) |
| Property | Node/Material | Luke `open: 0→1` (nutzt Sockets aus dem Panzer-Fall!) |
| Visibility | Node | Einblendung von Trümmern, Fade-Out von UI |
| Audio | Mix | Sprachzeile + Musik-Swell zu Zeit X |
| FX | Emitter | Staubwolke beim Einschlag, Zeit-Signal an Gameplay |
| Dialogue | Overlay | Text/Spraakone mit Lippen-Trigger (später) |

Wichtig: **Auswertung ist eine reine Funktion** `eval(sequence, t) →
Scene-Zustand`. Dadurch ist alles scrubbar, rückspulbar und
deterministisch — Vorbedingung für Editor-Timeline UND für Offline-
Render der KI. Der Back hat dieses Versprechen eingelöst: `seq.bake`
(und `re-offline frames --dok`) gehen die Folge Bild für Bild über
den CPU-Referenzkern — gleiches Dokument, zeichengleiche Frames auf
jeder Maschine, ein ortsneutrales Manifest daneben.
Mit M28 schneidet der Back zum Film: `film` (Tür) oder `--video`
(CLI) fassen dieselben Rohbilder zu einem unkomprimierten RGB24-AVI
(`bake::schneiden`) — reine Byte-Arithmetik ohne Codec, darum ist
der Streifen bei jedem Lauf und auf jeder Maschine bitgleich, und
das Manifest nennt ihn unter `video`. Nur das Bild; der Ton folgt
mit der Partitur.

## Editor (M7)

Timeline-Panel unter dem 3D-Viewport (Viewport zeigt Live-Scrub):
Tracks als Liste, Keyframes als Dopesheet/Kurven, Camera-Track mit
Spline-Griffen — dieselben Auswahl-Werkzeuge wie im Mesh-Editor
(Panzer-Fall): was man anklicken kann, kann man keyen.
Playhead, Loop-Bereiche, Blend-Zonen zwischen Sequenzen.

## Kamera-Schicht (Signature-Kiste)

Die Kamera-Spur endet nicht mehr beim geraden `pos/yaw/pitch`-Pfad.
Eine mit `weich` erklärte Spur (`spur <name> camera weich`, oder
`seq.track.add` mit `weich: true`) fährt ihre Position als
gleichmäßige Catmull-Rom-Kurve durch die Keys — die Kurve trifft jeden Key
auf die Nachkommastelle, und eine Spur ohne den Schalter sampelt
zeichengleich wie der alte lineare Kern. Zwei Felder pro Key sind
Haltewerte, die nie gemischt werden: `blick x y z` richtet die Kamera
auf einen Punkt (leitet Gier/Nick mit derselben Mathematik wie
`EditorCamera::forward` ab) und `fov <radiant>` setzt den vertikalen
Öffnungswinkel — ohne Satz bleibt `FOV_EDITOR`, deshalb rendert jede
bestehende Szene unverändert. `seq.bake` und
`re-offline frames --dok` laufen über denselben Abtaster; alte
Dokumente bleiben baubedingt bytegleich (die kürzeste Drehung greift
erst jenseits von π).

Der Spieler hat die beiden Schnittplatz-Bequemlichkeiten bekommen:
`cutscene.play` nimmt `bis` — das Ende der Abspiel-Range, sodass die
Schleife mit `schleife` innerhalb von `[von, bis]` läuft statt über
die ganze Folge — und `blende` deckt jetzt auch den Sprung in die
Mitte einer Folge ab, wenn `schwebe: true` das verlangt. Ohne den
Schalter bleibt der Sprung ein bewusster Schnitt wie zuvor.
`cutscene.status` und `cutscene.tick` melden die wirksame `range`,
und `seq.get` nennt für Kamera-Spuren ihr `weich`.

## Dopesheet-Zug (Timeline-Panel)

Das `timeline`-Panel des Animations-Presets lässt sich mit der Maus
bearbeiten: Jede Zeile nennt einen Kanal des aktiven Clips, seine
Tasten stehen als Kästchen auf der Zeitskala. Ein Druck auf ein
Kästchen wählt den Kanal, stellt den Spielkopf darauf und greift die
Taste. Während des Ziehens folgt sie dem Zeiger — das Panel ruft Zug
um Zug `anim.key.move` mit der alten und der neuen Zeit, der Wert der
Taste wandert mit, und der Spielkopf zieht nach. Stößt die Taste gegen
eine Nachbar-Taste, sagt die Tür ab, und die Taste hält ehrlich
stehen, statt darüberzuspringen. Loslassen beendet den Zug. Die
Kurven-Lane darunter sampelt weiterhin den Kern: Das Panel speichert
keine eigenen Zwischenwerte, nur Türen — der Zug ist ein reiner Blick
auf dasselbe Dokument, das auch die Agentin über die Registry
bearbeitet. Offen bleiben die Kurvengriffe (Tangenten-Bearbeitung),
das Key-Erzeugen durch Ziehen im Viewport und die Blend-Zonen zwischen
Folgen.

## Im Spiel

`re-cinema`-Player: Spiel pausiert Logik, Player übergibt Kontrolle,
Sequence läuft, Signals an Gameplay (Dialog-Optionen, Spawn-Events).
Cutscene-Rig (Briefing-Kamera) und In-Engine-Cutscene sind derselbe
Code — kein „gebackenes Video“ nötig.

Die Signal-Hälfte ist in Betrieb: Keys einer `signal`-Spur
(`sende <name>` in der Rezeptur-Grammatik, optionaler `daten`-
Anhang) landen beim Überqueren in einer Signal-Kasse — `signal.poll`
meldet und leert sie fürs Gameplay, `signal.peek` zählt ohne zu
verbrauchen. Scrub und Skip bleiben Niveau; Kanten feuern nur beim
Takt.

## KI-Bedienung (Capabilities, ab M6)

* `cinema.create(name)` / `cinema.add_camera(keys)` /
  `cinema.key(node, prop, t, value)`
* `cinema.from_script("Der Marine erreicht die Luke und schließt sie")`
  — die KI nutzt Szenenwissen (`SceneDigest`) + Sockets + Animationen
  und baut die Tracks selbst; Korrektur von Hand im Editor jederzeit.
* `cinema.preview(seq, t)` → Offscreen-Frames (re-wgpu kann das
  schon) zurück ins KI-Gespräch: die KI **sieht** ihre Cutscene.

## Die Tour über die Registry (M28)

Die Demo-Tour ist Tür für Tür adressierbar — was die Maus zeigt, baut
die Agentin über die Registry nach, ohne Maus: `tour.bauen` malt den
Hafen aus einem Samen (der Kiste-2-Kern, Stempel im Bericht),
`tour.blatt` exportiert Hafen und aktive Folge ins Projekt-Blatt
(`tour.hafen`, `tour.folge`), und `tour.reise` baut die ganze Tour
allein aus dem Blatt nach — bitgleich, oder ehrliche Absage.
Die Tour hat auch ein Ohr: die `partitur.*`-Türen stapeln
Stimmungs-Schichten aus Loop-Ereignissen über den Live-Mischer und
spielen sie auf Gameplay-Signale um — die Rampen malt der Mischer,
und `partitur.blatt` trägt die Partitur in dasselbe Projekt-Blatt.
