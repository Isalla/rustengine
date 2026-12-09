# ADR-0005: Zielplattform primär — aktueller Desktop-PC

[English](0005-primary-target-desktop.md) | Deutsch

- **Status:** Angenommen — Nachtrag vom 2026-12-09 (am Ende)
- **Datum:** 2026-12-01
- **Entscheider:** Waldemar Friesen (Produkt), RE-Engine-Team
- **Bezug:** [architecture.md](../architecture.md),
  [rendering.md](../rendering.md), [roadmap.md](../roadmap.md) (M13),
  [vram.md](../vram.md), [ADR-0004](0004-no-telemetry-no-phone-home.md)

## Kontext

Die Engine tritt gegen moderne Unreal-artige Engines an, und Unreals
Systemanforderungen definieren den Markt: aktuelle Desktop-GPUs mit
**8–16 GB VRAM**. Die Roadmap trug bisher „der MMO-Client muss auch auf
Raspberry-Pi-Hardware laufen" als Produkt-Testfall, und Werkzeuge wie
Tore sind gewachsen, indem sie den Pi als gleichwertiges Ziel hielten
(Downlevel-Limits, knappe Storage-Budgets, Software-Adapter-CI). Der
Produkt-Eigner ordnet jetzt ausdrücklich: Die Engine wird für aktuelle
PC-Hardware gebaut; der Pi ist eine Randerscheinung — ein nützlicher
Beweis der Herunterskalierung und ein günstiger Tore-Läufer, nicht das
Ziel.

## Entscheidung

1. **Primäres Ziel: Desktop-PC mit 8–16 GB VRAM** — NVIDIA Ampere oder
   neuer, AMD RDNA2 oder neuer, Intel Arc oder neuer, über Vulkan;
   Linux ist Entwicklungsplattform, Windows gleichwertige
   Client-Plattform. Qualitätsentscheidungen (GI, Raytracing,
   VRAM-Budgets, Texturformate BC7/BC6H, Upscaling der Klasse
   FSR2/3/DLSS) werden hier zuerst gedacht.
2. **Hardware-RT ist ein Primär-Tier-Merkmal, kein Experiment.** Der
   Ray-Query-Pfad in `re-native` ist die Flaggschiff-Route für GI und
   Reflexionen; die Software-Pfade (SDF, Mesh-DF) bleiben Fallback-Tier
   *und* CPU-Paritätsreferenz.
3. **Downlevel, Browser und Pi bleiben Fallback-Tiers, keine
   Design-Eingänge** (M13-Regel: richtig bauen, dann herunterskalieren).
   Zwei bindende Regeln: kein *Merkmal* wird vom schwächsten Gerät her
   gedacht; und der Downlevel-Pfad muss baubar und tor-grün bleiben
   (die CI beweist das) — wo aber ein Downlevel-Zwang dem Primär-Tier
   sichtbar Leistung kostet (Binding-Budgets, Sampler-Präzision,
   Indexbreiten), gewinnt das Primär-Tier und das schwache Tier erhält
   ein ehrliches Downgrade, keinen Entwurf auf dem kleinsten
   gemeinsamen Nenner.
4. **Vendor-Hardware ist primäre Testplattform.** Der RTX-Bank-PC ist
   ein gleichwertiger Läufer, kein Add-on: NVIDIA-exklusive Funde
   (BUG-002, BUG-003) stehen ganz oben in der Queue, weil sie auf der
   Zielhardware sitzen. Der Pi behält seine Rolle als deterministischer
   Tore-Läufer und als Beweis ehrlicher Skips.

## Konsequenzen

* VRAM-Budgetierung ([vram.md](../vram.md)) plant in 8–16-GB-Größenordnungen;
  ETC2/Basis und das Pi-Profil sind die Geschichte des schwachen Tiers,
  nicht der Standard.
* Compute-Treiber dürfen für Primär-Tier-Pipelines nicht-downlevel
  Limits verlangen, wo es nutzt; die Paritätstore laufen weiter auf
  Software-Adaptern und bleiben grün.
* Die Geräte-Profile in M13 beschreiben nun, wie weit die Engine *von
  der Primärstufe* herunterskaliert; das oberste Profil ist der
  Entwurfsfall.
* Ältere Pi-erste-Unterbringungen (gepackte Ein-Puffer-Feldlayouts,
  Downlevel-Samplerwahl) bleiben erhalten, sind aber als
  Fallback-Tier-Zwänge umgestuft — ein späterer Audit darf sie für
  Desktop-Pipelines aufheben.

## Nachtrag (2026-12-09): Das Pi-Ziel ist zurückgezogen

Der Produkteigner hat die letzten Pi-Verpflichtungen aus dem Projekt
genommen: Die Engine entwirft, prüft und liefert jetzt nur noch fürs
Desktop-Tier. Im Einzelnen:

* M13 (Geräte-Profile, Downgrade-Kette, Pi-Beweisschleife) ist
  zurückgezogen — siehe Roadmap-Kasten. Schwache Hardware ist kein
  Tier mehr, auf das diese Engine herunterskaliert.
* Der Pi bleibt, was er physikalisch in der Entwicklung immer war: ein
  billiger deterministischer Tore-Läufer. Protokolle und Kommentare,
  die ihn als Hardware nennen, sind Geschichte und bleiben stehen.
* Vorhandene Fallback-Bausteine (FSR1, die ETC2/ASTC/Basis-Decoder,
  der Downlevel-Pfad) bleiben als Web/Mobile-Fallback an Bord — sie
  galten dem WebGPU-Bau und der Software-Adapter-CI, nie dem Pi als
  Versprechen.
* Sollte je wieder Pi-Hardware beliefert werden, geschieht das als
  eigenes Produkt — nicht als Tier dieser Engine.

Der Text oben bleibt die Entscheidung vom 2026-12-01; dieser Nachtrag
ersetzt nur die Pi-als-Ziel-Teile (Entscheidung 3 und die Pi-Klausel
aus Entscheidung 4, Folgerung 1 und 3).
