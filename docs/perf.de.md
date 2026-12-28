# Lauf-Budgets: eine Verlangsamung, die ein Tor reißt

Performance-Tore sind schnell geschrieben und schwer ehrlich zu
halten: Ein Budget in Wandmillisekunden scheitert auf einem vollen
Runner, wird stummgeschaltet und stirbt. Das Tor der Engine macht
deshalb drei Dinge anders.

## Was gemessen wird

`perflauf` (ein Bin von `re-editor`) läuft vier CPU-Simulations-Laende
— dieselben deterministischen Kerne, auf die die Demo-Szenen sich
stützen, ohne GPU und ohne Platte:

| Laend | Was es geht |
|---|---|
| `pcg-feld` | das PCG-Rauschfeld: 160 000 Abtastungen über drei Okaven |
| `relief` | Relief-Höhe: 160 000 Auswertungen des Welt-Reliefs |
| `nav-ast` | Navigations-A*: 60 Pfade über ein zugemauertes 256×256-Raster |
| `seq-spur` | der Zwischensequenz-Interpreter: 4000 Abtastungen einer Kameraspur |

Jeder Laend meldet auch eine Prüfsumme seines Ergebnisses — die Arbeit
ist festgelegt, ihr Ergebnis auch; die Prüfsumme sagt, dass der Laend
misst, was er zu messen vorgibt.

## Wie es auf jeder Maschine ehrlich bleibt

- **Verhältnis, nicht Millisekunden.** Neben jedem Laend läuft ein
  fester Kalibrierungs-Zirkel (eine 20-Millionen-Schritte-F64-Kette).
  Das Budget vergleicht *Laend-Zeit / Zirkel-Zeit*. Das Verhältnis
  gleicht das Roh-Tempo aus, ist aber nicht baukasten-fest: Der Zirkel
  ist ALU-geprägt, die Laenden sind speichergebunden, und je nach
  CPU-Familie wandern die Verhältnisse um Faktoren — bei denselben
  Millisekunden. Darum gehören die Grenzen auf die Maschine, auf der
  das Tor läuft. Auf einer Maschine wiederholen sich die gemessenen
  Verhältnisse Lauf für Lauf auf Zehntelprozent.
- **Bestes von fünf.** Jeder Laend läuft fünf Runden, die beste zählt;
  ein Nachbarprozess, der eine Runde klaut, kann das Tor nicht reißen.
- **Dreifache Grenzen.** Die stehenden Grenzen
  (`scripts/ci/lauf-sollbild.txt`) sitzen bewusst beim Dreifachen des
  Gemessenen. Dies ist eine Reissleine: eine Verdopplung echter
  Arbeit reißt sie. Ein 5-%-Wackeln ist nicht das, was dieses Tor zu
  sehen verspricht — Tore, die mehr versprechen, als das Rauschen
  erlaubt, werden abgeschaltet.

`perflauf` allein berichtet (`BERICHT`-Zeilen); mit
`--sollbild scripts/ci/lauf-sollbild.txt` urteilt es (`SOLLBILD` /
`ABWEICHUNG`, Exit 1 bei Riss). Der CI-Job `perf-budgets` läuft die
urteilende Form.

## Was bewusst draußen bleibt

Bildpfad-Budgets (Rahmenzeiten der gerenderten Demo-Szenen) hängen am
Treiber und gehören in die lokale Kette zu Idle-md5- und Pin-Beweisen —
die Laufzeiten des Software-Rasterierers sind keine Zahl, auf die ein
geteilter Runner ein Tor setzen sollte. Seit 2026-12-26 ist die
Bildhälfte darum doch nicht unbeobachtet: das lokale Tor
`scripts/ci/bild-tore.sh` misst die vier Goldschüsse (bestes von drei)
gegen denselben Kalibrierungs-Zirkel, mit stehenden Budgets in
`scripts/ci/bild-sollbild.txt` beim Dreifachen des Gemessenen — und
prüft zuerst den Stempel, denn ein bewegtes Bild bei unverändertem
Code ist ein Befund, keine nachzuziehende Zahl. Dieses CI-Tor deckt
die CPU-Hälfte ab, wo „langsam“ heißt „der Algorithmus wurde
langsamer“, nicht „der Treiber hatte einen Tag“.
