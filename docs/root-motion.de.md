# Wurzelbewegung & Zu-Schichten (M21)

Ein Clip kann mehr als mit den Armen wedeln: Er kann den *Körper
bewegen*, und ein zweiter Clip kann sich darüber lehnen — ein Zielen,
das dem Fadenkreuz folgt, ein Fuß, der auf eine Stufe gedrückt wird.
Beide Türen sitzen in `re-core::anim` neben der Pose-Pipeline, die sie
erweitern, und beide bleiben im Determinismus-Vertrag des Crates:
schritt-feste `dt`, reines `glam`, kein Transzendenter zur Laufzeit
(nur Ausrichtungs-Drehungen und nlerp), keine Uhr, keine
Speicher-Überraschungen.

## Wurzelbewegung

`root_delta(skel, anim, root, t0, t1)` antwortet, was der Clip seine
Bewegungswurzel zwischen zwei Abspielkopf-Zeiten getragen hat, als
`RootDelta`:

* `drift` — die Verschiebung, ausgedrückt im Rahmen, den die Wurzel
  **vor** dem Schritt hielt. Das Spiel wendet sie an als `entity.trans
  += entity.rot * drift`, damit ein einmal authoreder Clip korrekt
  läuft, egal wohin die Figur schaut.
* `turn` — die Drehänderung im_globalen_ Rahmen: `entity.rot = turn *
  entity.rot`. `RootDelta::flattened()` wirft alles außer dem Gieren
  weg (Läufer legen sich nicht schräg), der körperrelative Drift
  behält seinen Aufstieg — Schritte gehen weiter hinauf.

Folgende Schritte stapeln sich über `RootDelta::then`, und der Stapel
teleskopiert: einen Schritt irgendwo teilen und wieder zusammensetzen
ergibt exakt den ganzen Schritt (die Tests fegen gerade, drehende und
rückwärts laufende Clips an drei Teilungspunkten durch). Das macht das
Bild-für-Bild-Verfahren sicher: kleine Schritte nehmen, jeden anwenden,
nie vom Ganzen-Schritt-Ergebnis abweichen.

`RootTracker` ist die Tür mit Zustand für diese Schleife:
`take(anim, t)` gibt die Bewegung *seit dem letzten Aufruf*; der erste
Aufruf markiert nur. Nach `Animator::play`, das den Clip wechselt,
`reset()` — und die Überblendung teleportiert die Figur nie, sie
meldet nur noch die Bewegung des neuen Clips.

Laufende Clips werden Runde für Runde abgegangen, nicht bei `t %
duration` abgetastet: ein driftender Lauf-Zyklus liefert seinen Schritt
durch die Naht statt zurückzuschnappen, und ein Schritt über mehrere
Runden sammelt sie alle (64 Runden begrenzen die Arbeit).
`motion_root(skel)` findet den üblichen Verdächtigen (`Root`,
`MotionRoot`, `Hips`, …), notfalls Gelenk 0.

## Zu-Schichten

Eine Überschieb-Schicht (`Layer`) treibt maskierte Gelenk *zu* ihrem
Clip hin (Gewicht 1 = ganz). Eine `AdditiveLayer` steuert stattdessen
bei, was ihr Clip **als Unterschied zu einer Bezugsabtas** tung tut —
die Abweichung von des Clips eigener Bezugszeit (`reference`, meist
seine Ruhephase) oder von der Bind-Pose
(`AdditiveLayer::bind_relative`, für eine modellierte Ziel-Pose, die
*selbst* die Abweichung ist). Gewicht 0 adds nichts, Gewicht 1 adds die
ganze Abweichung; die Drehung schrumpft über den kurzen Bogen (nlerp),
und `Animator::additive` legt diese Schichten zuletzt obenauf, über
dem Basis-Clip und jeder Überschieb-Schicht.

```rust
an.additive.push(AdditiveLayer { weight: ziel_sterke, ..AdditiveLayer::new(ziel_clip) });
let d = tracker.take(skel, lauf_clip, an.t).flattened();
entity.trans += entity.rot * d.drift;
entity.rot = d.turn * entity.rot;
let mut p = an.pose(skel, &lib);
p.aim(skel, &rueckgrat_kette, fadenkreuz, 0.7);
p.plant(skel, &linkes_bein, geplanter_fusspunkt);
```

## Zielen & Fuß-Setzen obenauf

* `Pose::aim(kette, ziel, gewicht)` biegt eine zusammenhängende
  Gelenkkette, damit die Linie von ihrer Wurzel zur Spitze sich zum
  `ziel` neigt, die Korrektur über die Gelenke verteilt — ein
  deterministischer Durchgang, nur Ausrichtungs-Drehungen, gibt `1 -
  dot` zurück (0 = genau gezielt). Er läuft *nach* dem Animator, damit
  das prozedurale Zielen auf dem spielt, was gerade läuft.
* `Pose::plant(kette, ziel)` ist das Spielgesicht von `ik_ccd`: die
  schritt-festen Vorgaben (32 Runden, 1 mm), die die Zehe des Beins
  auf einen geprüften Bodenpunkt drücken.

## Ehrliche Ränder

`root_delta` meldet Endpunkt-Bewegung; die *Form* zwischen Abtastungen
lebt nur in der Abtastrate — für krumme Pfade Bild für Bild
integrieren. Rückwärtslauf über eine Laufnaht löst den langen Weg;
teile den Schritt. `aim` ist ein Durchgang (für härtere Ziele extern
wiederholen); `plant` erbt die CCD-Festpunkt-Restgröße. Und
Wurzelbewegung heißt nichts ohne driftende Clips — Startinhalte, die
auf der Stelle authored wurden, liefern einfach Null-Deltas, was die
richtige Antwort ist.
