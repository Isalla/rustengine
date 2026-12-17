# Backlog — geparkte Ideen

Gewollte, aber nicht terminierte Ideen. Jeder Eintrag hält den Gedanken
frisch fest; die Terminierung erfolgt, wenn ein Meilenstein Platz hat.
Nichts hier ist ein Versprechen — geparkt heißt geparkt.

## B-1: Snappen, das die Form anpasst (Editor)

**Wunsch (Benutzer, 26.11.2026):** Wenn im Editor Assets aneinander
snappen, soll die Engine sie so weit verformen, dass sie tatsächlich
zusammenpassen — ohne dass eines der Assets hinterher von Hand
angepasst werden muss.

**Beispiele:**

- Ein Wandsegment dehnt/stutzt sein Ende, sodass es in jedem Winkel
  exakt an das nächste anschließt.
- Rohre, Kabel oder Schienen verbinden sich automatisch mit dem Port,
  an den sie snappen.
- Treppen treffen den Boden ohne Spalt; Terrain-Kacheln verlaufen an
  Nähten ineinander über.
- 2D-Äquivalent (unser MMO-Fall): Autotiling — ein Piece formt seine
  Ränder um, je nachdem welche Nachbarn vorhanden sind.

**Design-Zwänge (warum das zur Engine-Doktrin passt):**

- **Regel der doppelten Adressierbarkeit (M11):** Snap-und-Anpassen ist
  eine Registry-Werkzeug-Operation. Mensch und KI müssen exakt dieselbe
  Anpassung über dieselben Werkzeuge aufrufen können.
- **Zerstörungsfrei:** Die Anpassung ist ein berechneter Parameter
  (Snap-Bedingung + erzeugte Variante), niemals ein Eingriff ins
  Quell-Asset. Das Original-Mesh bleibt unversehrt, das Ergebnis ist
  reversibel.
- **Deterministisch:** Gleiche Eingaben (Asset, Nachbar, Snap-Punkt) →
  gleiches Ausgabe-Mesh — damit funktioniert es auch in prozeduralen
  Welten und in Replays.

**Bekannte Verwandte (für spätere Recherche):** 2D-Autotiling /
Wang-Kacheln, Mesh-Bridging/-Stitching, parametrische Assets
(Shape-Grammars, CityEngine-Art), UE-Snap-to-Surface plus prozedurale
Mesh-Komponenten.

**Status:** geparkt — Bau erst, wenn das Grundgerüst des Editors steht.

## B-2: Blackwell-Techdemo (Neural-Tier, Vendor-Sidecar)

**Wunsch (Benutzer, 26.11.2026):** Wenn die Engine fertig ist, eine
Techdemo aufsetzen, die die RTX-5000-Architektur (Blackwell) anspricht
— deren neue Niedrigpräzisions-Tensor-Formate (FP4/MX mit
Block-Skalierung, FP8; zur Einordnung: BF16 ist Ampere-Alter, int8
älter) — um zu testen, was die Engine im High-End kann und welche
wirklich coolen Gaming-Features diese Einheiten ermoeglichen.

**Ehrliche Grenze:** wgpu exponiert keine Tensor-Cores / FP4 /
Cooperative-Matrix-Extensionen. Die gibt es nur ueber rohes Vulkan
(`VK_NV_cooperative_vector`, `VK_KHR_cooperative_matrix`) oder D3D12 —
die Demo muss also ein **Vendor-Sidecar** sein (natives Modul oder
Inference-Runtime, das Texturen/Ergebnisse zurueck in die Pipeline
einspeist), niemals eine Voraussetzung. Ein kuenftiges
Geräte-Profile-Szenario koennte ein optionales *Neural-Tier*
bekommen; die portable Pipeline bleibt davon unberuehrt.

**Demo-Kandidaten (nach MMO-Nutzen sortiert):**

1. Neuronale Texturkompression — Dekodierung per FP4-Inferenz;
   mehrfach mehr Welt pro VRAM-Byte (passt zur
   Kompressions-Doktrin in rendering.md).
2. Radiance Caches — GI per Training backen, nahezu gratis abtasten.
3. Selbstgebauteres ML-Upscaling / Frame-Generation als
   Lernprojekt rund um DLSS-artige Pipelines.
4. Lokale NPC-Inferenz — kleine Modelle in FP4 direkt auf der Karte.

**Status:** geparkt — wenn der Engine-Kern funktionsvollstaendig ist
und eine Blackwell-Karte real auf dem Pruefstand liegt.

## B-3: Feld-Verbraucher auf dem Bildschirm (Rendering, M17-Folge)

**Wunsch (Benutzergespräch, 16.12.2026):** die Kopplungs-Module aus
M17 Kiste 3 rechnen echten Zustand — die Feuchte-Matte aus
`felsfeuchte`, das Schaumfeld aus `duenst` — aber nichts auf dem
Schirm liest sie bisher. Das Originalbild war der M16-Materialknoten
`schicht`: Regen schreibt ein Feuchte-Blatt, der Knoten legt wo
feucht eine Wasser-Ebene über die Basis, und der Feldwind trocknet
sie zurück. `SzenenWind::wirbel`/`schub` plus `sample` beweisen
Windschatten und Wirbelschlepp schon heute.

**Form, wenn eingeplant:**

- Die Feuchte-Matte zapfen wie das Reliefblatt: ein Szenen-Eingang
  `Feuchte`, CPU-Vorlage und WGSL-Spiegel nach derselben
  Integer-Regel (nächster Texel, klemmend); der Viewport lädt die
  Matte als Float-Blatt hoch.
- Hang-Entwässerung: Feuchte fließt den Reliefgradienten hinab, statt
  nur zu trocknen — wenige exakte Schritte auf demselben Raster.
- Schaum-Lesung an der Brandung: das Schaumfeld aus `duenst` als
  Masken-Quelle für denselben `schicht`-Knoten.

**Warum geparkt:** alle in M17 genannten Kopplungs-Türen sind
geliefert und getort; das hier ist die Anzeige-Seite und greift in
die GPU-Bindungs-Kette — ein eigener verifizierbarer Tritt.

**Status: erledigt (17.12.2026)** — in drei Tritten nach
Benutzerauftrag gebaut: 85aa2f3 GPU-Plumbing (feuchte/schaum-Uniforms,
R32Float-Blätter, gemeinsamer nächster Tastwert), d097851 die
Szenen-Eingänge `feuchte` und `schaum` mit `Wertblatt` — CPU-Tastung
und GPU-Tap bitgleich, getort in `tests/material_feuchte_gpu.rs` —
und b13777e `felsfeuchte::entwaessern` (kopfgetriebener
Vier-Nachbarn-Abfluss, Delta-Puffer, träge im Nichtstun,
massetreu). Verbraucher sind nun die Szenen-Eingänge selbst:
`band` + `mischung` (oder eine künftige `schicht`-Variante) lesen
Feuchte und Schaum direkt aus dem Graphen, der Viewport lädt die
Matten über `bind_feuchte`/`bind_schaum` hoch.

## B-4: AccessKit-a11y-Baum (Plattform, Beschluss 16.12.2026)

**Wunsch (Benutzer, 16.12.2026):** ist der Widget-Baum einmal über
AccessKit veröffentlicht, liest Orca den Editor unter Linux „gratis" —
und derselbe Baum speist Ross' a11y-Bus (Spec §21). Einmal tippen,
zwei Systeme ernten.

**Form, wenn eingeplant (drei Tritte):**

1. Plumbing: `accesskit` + `accesskit_winit` hinter dem
   `window`-Feature von re-platform (~60–100 Zeilen im
   ApplicationHandler); Headless und CI bleiben unberührt. Vor dem
   Holen der Kisten aus der Registry steht die ausdrückliche
   Erlaubnis des Benutzers.
2. Semantic-Pass: die Widget-Türen in `re-render::ui::widgets` tragen
   id, Text, Rechteck und Fokus schon — `Ui` sammelt pro Frame eine
   Knotenliste (Rolle/Name/Wert/Rechteck) und veröffentlicht sie als
   AccessKit-Baum. Von hier an liest Orca.
3. Tastatur-Traversierung: Fokus ist heute mausgetrieben;
   Tabordnung und Fokus-Ereignisse sind ein eigener Nachtritt.

**Warum geparkt:** der Benutzer wollte zuerst M17 landen
(16.12.2026); danach beginnt das als eigener Meilenstein-Kasten.

**Status: erledigt (17.12.2026)** — in drei Tritten nach
Benutzerauftrag gebaut: a79bc30 das Plumbing (`accesskit` 0.25 +
`accesskit_winit` 0.34 hinter dem `window`-Feature, Adapter am
Fenster, `TreeUpdate` pro Frame, Headless und CI unberührt),
e3bdfc6 der Semantic-Pass (`Ui` sammelt `SemNode` an den
Widget-Türen — Knöpfe, Kästen, Reiter, Zeilen, Köpfe, Eingabefelder;
ohne Lesegerät bleibt der Pass zu, ein Sprung ins Leere) und 875f843
die Tastatur-Traversierung (Tab/Shift-Tab ringern den Fokus durch
den Frame-Ring, Enter/Leertaste zindet die fokusierte Tür, und
Aktionen des Lesegeräts landen über die Knotenliste auf genau der
Tür, die sie vorliest). Von hier an liest Orca den Editor — und
derselbe Baum steht Ross' a11y-Bus offen.
