# RE — Rust Engine

[English](README.md) | Deutsch

![RE — Rust Engine](media/hero.webp)

Open-Source-Spiel-Engine: Engine-Laufzeit und Editor in Rust, Dienste
und Werkzeuge (Server, Buildfarmen, Launcher) in Go. Eine Codebasis für
PC und Web, Konsolen-Backends andockbar. Rendering über wgpu aus einer
einzigen Shader-Quelle (WGSL); Engine-Funktionen sind als typisierte
Capabilities exponiert und können von Skripten, Editoren und KI-Agenten
direkt aufgerufen werden.

RE ist aus einem Worldbuilder genannten Level-Editor hervorgegangen und
hat dessen Datenmodell übernommen: Szenengraf, Meshes, Materialien mit
Texturen, Animationen/Skelette, Terrain und Tilesets, glTF-2.0-Pipeline.

**Leitfeature der Architektur:** nahtloses Wechseln zwischen
Perspektiven und Genres — die Kamera steigt ohne Ladebildschirm und
ohne Schnitt aus der Strategie-Übersicht in die Ego-Perspektive einer
Einheit und übergibt dabei die Steuerung; auch wieder zurück. Die
Engine hält Weltdaten, Streaming und Quality-Tiers während des
Wechsels durchgängig in Bewegung, nichts lädt mitten im Flug neu. Der
Runtime selbst wohnen keine Spielregeln inne — nur deshalb bedient
derselbe Stapel Strategie, Shooter und MMO. Das erste Projekt, das sie
damit prüft, ist ein Strategiespiel; Shooter und MMO sind als weitere
Testfelder geplant. Details: [docs/architecture.de.md](docs/architecture.de.md).

**Status:** Phase 2 — die Inhalts-Ära (M16–M29) — läuft. M16, der
Startkasten, ist durch: Vorlagen-Kasten, Welt-Start, Import-Türen,
Szenen-Eingänge, Terrain-Splattierung, die Material-Bibliothek,
anisotropes Bodenfiltern, der Prop-Kasten und der Quickstart-Pfad
sind alle gelandet; M17 ist durch — das deterministische
Strömungsfeld mit bitgleichem WGSL-Spiegel, die Radiance Cascades und
die vier Kopplungs-Verbraucher. M18 ist ebenfalls durch — die
Weltuhr, die Froxel-Lichtschächte, der Screen-Space-Glanz, das
gekappte Cluster-Forward+ über Hundertschaften, die virtuelle
Schattenkarte, die Sondenvolumina, das Film-Kästchen und die
Beläge. M19 ist ebenfalls durch — die Meshlet-Pipeline, die
Sichtpuffer-Stufe, die Zwei-Pfad-Parität, die GPU-Zeitstempel
im Profiler und das seitenweise Textur-Streaming. M20 ist
ebenfalls durch — der deterministische Task-Kern mit fester
Join-Reihenfolge und seine ersten drei Abnehmer: die
Bake-Farm, die Feldlöser und die KTX2-Streaming-Dekompression,
jeder bytegleich zu seinem sequentiellen Weg. Als nächstes
folgt M21, der Spiel-Kreislauf-Kasten. Die maschinelle Prüfung steht auf **362 Registry-Tools / 19 Panels /
null Probleme** — derselbe Bericht, den die CI als Tor nimmt. Die
vorige Ära schloss als **v0.3.0** (2026-12-13); ihre volle
Geschichte — jeder Meilenstein, die Sicherheits-Phase, der
zurückgezogene M13 — steht in der [Roadmap](docs/roadmap.de.md),
nicht auf dieser Seite.

**Privatsphäre:** keine Telemetrie, kein Phone-Home, keine
Update-Checks. Engine-Binaries kontaktieren ausschließlich Endpunkte,
die ein Mensch ausdrücklich gesetzt hat; wo in diesem Repo „Telemetrie"
steht, sind lokale Leistungszähler gemeint
([ADR-0004](docs/adr/0004-no-telemetry-no-phone-home.de.md)).

## Stabilität

Das Projekt hütet die Stabilität, während es Funktionen baut — jeder
Push fährt dieselben Tore:

- Die **Sicherheits- und Bug-Phase** (2026-12-11 → 12-13) schloss die
  erste Ära: 14 geführte Funde, 13 gefixt — jeder durch einen
  Regressionstest hinter der berührten Tür festgenagelt — und 1
  Wontfix außerhalb der unterstützten Matrix. Das volle
  Fahndungsprotokoll: [docs/security.de.md](docs/security.de.md) ·
  [docs/bugs.de.md](docs/bugs.de.md).
- **Feindliches Tür-Fuzz** (`tueren_fuzz`): Tausende feindliche
  Aufrufe pro Lauf halten jede Registry-Tür im Antworten oder
  Ablehnen — nie im Paniken.
- **Registry-Prüfung als CI-Tor** (`editor.registry.audit`): 361
  Tools / 19 Panels / null Probleme — jedes lebende Panel hat eine
  aufrufbare Tür, jedes Preset bindet nur vorhandene Fähigkeiten.
- **Absturz-Spur** (`absturz.*`): ein rollender Letzte-Rahmen-Kringel
  plus ein opt-in-Panic-Haken, der einen lesbaren Sturzbericht
  schreibt — die letzten Rahmen sagen, was der Prozess tat
  ([docs/crash.de.md](docs/crash.de.md)).
- **Profil-Matrix auf x86** (`profile-tests`, `registry-audits`): die
  fünf Merkmalsprofile und die acht Audit-Profile — inklusive des
  Wasm-Sandkasten-Gastes — laufen als parallele GitHub-Jobs gegen ein
  Sollbild, dieselben Tore, die früher 45-75 Minuten lokale
  Kettenzeit kosteten ([docs/ci.de.md](docs/ci.de.md)).
- **Lauf-Budgets** (`perf-budgets`): vier CPU-Laende — Rauschfeld,
  Relief, Nav-A*, Zwischensequenz-Interpreter — tragen ein
  kalibriertes Verhältnis-Budget in jeden CI-Lauf, damit eine
  Verlangsamung ein Tor reißt statt mitzulaufen
  ([docs/perf.de.md](docs/perf.de.md)).
- **RTS-Vertikale** (`rts.*`): der spielbare Kern der Signatur —
  auswählen, befehligen, marschieren, in eine Einheit eintauchen und
  zurück auf derselben Welt, bytegleiche Nachläufe, eine Skript-Schau
  (`rts.schau`), die den ganzen Rundlauf selbst spielt, und Maus wie
  Tastatur (`rts.klick` pickt mit Gummiband, Rechtsklick befiehlt,
  Ziffern rufen Gruppen) durch den Editor-Viewport
  ([docs/rts.de.md](docs/rts.de.md)).
- **Goldstempel:** vier Referenzbilder des Renderers und eine
  Konsolen-Matrix über neun Ziele müssen bei jeder bildfähigen
  Änderung bytegleich bleiben.
- **Scharfe Hygiene:** Clippy ohne Warnungen, Rustdoc mit
  `-D warnings`, die kompletten Workspace-Tests — bei jedem Push.

## Crates

Die Workspace-Karte steht auf einer eigenen Seite:
[docs/crates.de.md](docs/crates.de.md) — die 18 Rust-Crates unter
`crates/`, nach Schichten gruppiert mit ehrlichem Zustand je Crate,
die Binaries auf einen Blick und die Go-Dienste unter `services/`.

## Schnellstart

```sh
cargo build --workspace
cargo test --workspace
```

Headless-Builds ohne Fenster-Bibliotheken:
`cargo build -p re-wgpu --no-default-features`.

Eine bespielbare Szene in fünf Minuten? Das Kapitel Schnellstart des
Handbuchs geht den Weg — Welt starten, eigene Props stellen — durch
dieselben Türen, die Maus und Agentin teilen:
<https://isalla.github.io/rustengine/handbook/de/quickstart.html>.

## Doku

Bei jedem Push aus diesem Repo veröffentlicht (GitHub Pages):

- **Nutzer-Handbuch:** <https://isalla.github.io/rustengine/handbook/de/> —
  [English](https://isalla.github.io/rustengine/handbook/en/)
- **API-Referenz (Rustdoc):** <https://isalla.github.io/rustengine/rustdoc/>
- **Startseite:** <https://isalla.github.io/rustengine/>

Quellen: Handbuch-Markdown in `docs/handbook/{en,de}`, API-Doku aus den
Crate-Kommentaren selbst (`cargo doc --workspace`).

## Architektur-Prinzipien

- **Desktop-Hardware-Tier.** Entworfen und getort für x86-64-Desktops
  mit dedizierter Grafikkarte — 8–16 GB VRAM, NVIDIA Ampere, AMD
  RDNA2 oder Intel Arc und neuer
  ([ADR-0005](docs/adr/0005-primary-target-desktop.de.md)). Der
  Web-Bau und die laderfreien Konsolen-Ports docken an denselben
  Traits an.

- **Eine Shader-Quelle.** Alle Pipeline-Varianten laufen auf WGSL über
  wgpu; Linux/Vulkan ist Erstziel, DirectX und WebGPU folgen dem Backend.
- **Eine Fähigkeitsschicht.** Editor-Werkzeuge, Konsolenbefehle und
  KI-Aufrufe teilen sich dieselbe Registry mit JSON-Schemata und
  Berechtigungs-Hook: [docs/ki-integration.de.md](docs/ki-integration.de.md).
  Auf dem OS RosS dockt die Engine an den System-KI-Dienst
  (`ai.inference`) als Standard-Provider `system` an — Capabilities
  statt Modellnamen, nur Inferenz:
  [docs/ross-docking.de.md](docs/ross-docking.de.md).
- **Ein Prozess, ein VRAM-Budget.** Inhaltsgenerierung läuft als
  Modul der Engine, nicht als zweites Programm, das um den
  Grafikspeicher konkurriert: [docs/vram.de.md](docs/vram.de.md).
- **Schnittstelle statt Gestrüpp.** Backends (Grafik, Plattform, Audio)
  implementieren öffentliche Traits; plattformspezifischer Code ist
  austauschbar angekoppelt.

## Meilensteine

Die lebende Checkliste mit jedem Unterpunkt: [docs/roadmap.de.md](docs/roadmap.de.md).
Systematische Fahndung — Bedrohungsmodell, Audit-Gänge und Fund-Log:
[docs/security.de.md](docs/security.de.md) · [docs/bugs.de.md](docs/bugs.de.md).

**Phase 1 — die Engine-Ära (M1–M15) — geschlossen ✅** und als
**v0.3.0** ausgeliefert (2026-12-13): Datenmodell, Rendering, Editor,
Simulation, Medien, Online-Seite, KI-native Türen, prozedurale Welten,
Wasser und Kino — gehärtet von der Sicherheits- und Bug-Phase. Die
Geschichte jedes Meilensteins steht in der
[Roadmap](docs/roadmap.de.md) unter *Phase 1*.

**Phase 2 — die Inhalts-Ära (M16–M29) — läuft** (🟡 im Gange;
Arbeitsreihenfolge nach Beschluss des Autoren vom 2026-12-13: eine
Karte nach der anderen in Zahlenreihenfolge, M16 → M28, keine Sprünge):

- **M16** — Startkasten ✅ — Inhalt, den ein Entwickler spürt
      (Vorlagen-Kasten, Welt-Start, Import-Türen, Szenen-Eingänge,
      Terrain-Splattierung, Material-Bibliothek, anisotropes
      Bodenfiltern, Prop-Kasten und Quickstart-Pfad sind gelandet)
- **M17** — Simulationsfelder ✅ — Wind, der Wirbel
      zieht, Licht, das weicht
- **M18** — Licht und Atmosphäre ✅ — die Welt hält Zeit
      (Weltuhr, Froxel-Schächte, Screen-Space-Glanz, Cluster-
      Forward+, virtuelle Schattenkarte, Sondenvolumina, das
      Film-Kästchen und die Beläge sind gelandet)
- **M19** — schwere Geometrie ✅ — Meshlets, GPU-gezeichnet (die
      Meshlet-Pipeline, die Sichtpuffer-Stufe mit Material-Platte,
      Palette-Array und Knotengraph-Abruf, der Zwei-Pfad-
      Paritätsbeweis, die Millisekunden je Pass und das
      seitenweise Textur-Streaming sind gelandet)
- **M20** — deterministische Fäden ✅ — das Task-Modell mit
      fester Join-Reihenfolge, keine Fließkomma-Umgruppierung
      (der re-tasks-Kern und seine ersten Abnehmer — die
      Bake-Farm, die Feldlöser und die KTX2-Streaming-
      Dekompression — sind alle gelandet, jeder bytegleich
      zu seinem sequentiellen Weg auf jeder Maschine)
- **M21** — Spiel-Kreislauf-Kasten ⬜ — Spiele, die man in der Hand hält
- **M22** — Physik-Stufe II ⬜ — Gelenke, Stepper, Räder
- **M23** — Wirklichkeiten ⬜ — VR und XR
- **M24** — Patch- und Update-Kette ⬜ — Spiele aktuell halten, ohne
      die Welt neu zu laden
- **M25** — Wasserwelt ⬜ — alles unter der Oberfläche
- **M26** — Zerstörung aller Art ⬜ — Dinge, die gut zerfallen
- **M27** — Langsam und zäh ⬜ — Flüssigkeiten, die nicht platschen
- **M28** — Finale: die Demo-Tour ⬜ — „Ein Tag im Hafen": eine
      interaktive Schau, die fast jedes System am Stück durchgeht;
      was die Maus sieht, baut die Agentin Tür für Tür nach. Entsteht
      erst, wenn die Engine durch ist — die Schau zum Schluss der
      Ära, keine Rohbau-Arbeit
- **M29** — Online-Ausbau ⬜ — Vorhersage und Rückspulung,
      Wartezimmer, Nachspiele, VoIP: was der kompetitive Betrieb auf
      M9s bewiesenem Draht noch braucht (kam am 2026-12-16 dazu)
- **M30+** — reserviert für die Riesen — geparkte Gedanken, die auf
      ihre Nummer warten ([Roadmap](docs/roadmap.de.md))

## Konsolen

Offene Homebrew-Ziele (Nintendo-Switch-Homebrew u. ä.) werden
vollständig in diesem Repo geführt. Für Devkit-Ziele gilt das in der
Branche übliche Muster: Dieses Repo definiert nur die Backend-Traits;
die SDK-abhängige Implementierung bleibt im privaten Repo des
jeweiligen NDA-Inhabers und wird dagegen gebaut — die Andockung
folgt dem [Port-Vertrag](docs/console-porting.de.md).

## Beitragen

Issues und Diskussionen gern vor größeren Änderungen. Commits klein
halten, `cargo test --workspace` muss grün sein.

## Lizenz

MIT — Copyright (c) 2026 Waldemar Friesen. Wer dieses Projekt oder Teile
davon weiterverbreitet (auch veränderte Fassungen) muss den Copyright-
Vermerk und den Lizenztext unverändert übernehmen; siehe [LICENSE](LICENSE).
Portierter Drittanbieter-Code und mitgelieferte Assets tragen eigene
Hinweise; siehe [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.de.md).

Eine freundliche Bitte — völlig freiwillig und keine Bedingung: Wenn ein
Spiel oder Werkzeug mit dieser Engine entsteht, würde ich mich über einen
Credit freuen („Powered by the RE Rust Engine“ im Abspann, ein Link auf
dieses Repository oder ein Stern darauf).
