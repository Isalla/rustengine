# Geteilte Fläche (M21)

Die letzte Tür des Spiel-Kreislauf-Kastens: zwei Spieler, eine
Maschine. Sie wächst in zwei Nähten — der reinen Kamera-Mathematik in
`re-render::camera` (die bleibt, wie immer, GPU-API-frei) und dem
Frame-Umlauf in `re-wgpu` (wo Viewports wirklich malen).

## Die Mathe-Naht

`Viewport { x, y, width, height }` ist ein Pixelrechteck auf dem Ziel,
Ursprung oben links, Y nach unten — dieselbe Konvention wie
Bildpuffer und wgpu. `split_views(n, w, h)` kachelt die Fläche:
1 = ganz; 2 = linke und rechte Hälfte; 3 = ganze linke Hälfte plus
eine rechts in oben/unten geteilte Spalte; 4 = Viertel in
Lesereihenfolge. Die Naht sitzt so, dass der niedriger nummerierte
Teil bei ungeradem Maß das Extra-Pixel bekommt — layouts laufen auf
jeder Plattform exakt gleich. Die Teile kacheln lückenlos und ohne
Überlappung (bei einer 1-Pixel-Achse darf ein Teil leer werden —
ehrlicher als ein halber Pixel).

Jeder Teil meldet seinen eigenen `aspect()` — in
`Camera::perspective` gegeben sieht jeder Spieler proportionale
Geometrie, kein zusammengequetschtes Weitwinkel. `view_at(views, x,
y)` ist die Eingabe-Tür: ein Cursor, ein Klick oder eine Berührung
gehört dem Spieler, in dessen Rechteck der Punkt liegt (`None`
außerhalb aller).

## Die GPU-Naht

`WgpuBackend::render_splits(&[SplitView])` malt jede `SplitView`
(Viewport, Kamera, Batches) in ihr eigenes Rechteck desselben Ziels,
in einem Submit. Ansicht 0 klart das Farbziel; jede folgende lädt es
und klart nur die Tiefe — ein Pass-Clear deckt das ganze Attachment
ab, nicht nur die Schere, also die ehrliche Regel: Löcher, die eine
Ansicht nicht ausmalt, zeigen die Klar-Farbe der *ersten* Ansicht.

Warum braucht jede Ansicht ihre eigene Kamera-Uniform? Alle
Uniform-Schreibungen reiten *vor* dem Submit, und ein einzelner
Puffer behält nur die letzte — also zeichnen die Ansichten 1..4 aus
frisch gebauten Kamera-Slots (`Inner::cam_slot`), Spiegelung der
Kamera-Bindung mit eigenem Puffer an binding 0. Ansicht 0 behält den
klassischen `cam_bind` unangetastet, und der Einkamera-Weg
(`render`, `render_with_ui`) zeichnet weiter exakt denselben
Befehlsstrom wie vor der Naht — die Bild-Pins bemerken nichts.

Je Ansicht setzt der Pass Viewport und Schere (nur bei mehr als
einer Ansicht) und läuft dann die gewöhnliche Batch-Schleife — zuerst
opak, dann gemischt, Terrain- und Graph-Programme eingeschlossen. Die
GPU-Uhr stempelt den Szenen-Pass von Ansicht 0; das UI-Overlay reitet
nachher über die ganze Fläche, HUD-Panels spielen über Spielern wie
sonst. Eine leere Ansichtenliste wird redlich abgelehnt.

```rust
let vp = split_views(2, size.0, size.1);
let ansichten = [
    SplitView { viewport: vp[0], camera: cam_p1(vp[0].aspect()), batches: &b1 },
    SplitView { viewport: vp[1], camera: cam_p2(vp[1].aspect()), batches: &b2 },
];
be.render_splits(&ansichten)?;
let spieler = view_at(&vp, Maus.x, Maus.y); // wer bekam den Klick?
```

## Ehrliche Ränder

Die Fläche teilt sich auf der Vorwärtsstufe — die Verzögerungs-Kette
bleibt eine Kamera über den ganzen Rahmen (ihr G-Buffer und die
Licht-Pässe brauchten Scher-Disziplin je Ansicht, ein späterer
Kasten). Die Ansichtenzahl endet bei vier, der Konvention des
Zusammenspiels. Die Tiefen-Clars je Ansicht sind global, was trägt,
weil die Ansichten der Reihe nach zeichnen. Und zwei Spieler an
einer Maschine brauchen nun, was die Naht nie hatte: Eingaben je
Spieler verteilen (`view_at` oben) und Speicherstände je Spieler —
beides wohnt oberhalb dieser Tür, im Spiel.
