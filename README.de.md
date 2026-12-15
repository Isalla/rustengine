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

**Status:** Phase 1 — die Engine-Ära — ist geschlossen und als
**v0.3.0** ausgeliefert (2026-12-13): das Werkzeugregal läuft am
Stück — Kern-Datenmodell, Import/Export, Render-Pipeline V2,
dynamische GI und Path-Tracing, der Medien-Stack, die Online-Seite,
Versand-Werkzeuge samt Port-Vertrag für Konsolen-Backends, der
KI-native Editor (259 Registry-Tools / 17 Panels, maschinell
geprüft), prozedurale Welten, Wasser (Flusssplines, deterministisches
FFT-Meer, Brandung, schwimmende Körper, Wetterbrücke) und
Zwischensequenzen — und eine vollständige Sicherheits- und Bug-Phase
hat alles gehärtet: 14 geführte Funde, jeder Fix durch einen
Regressionstest festgenagelt, und eine feindliche Fuzz-Batterie hält
alle Registry-Türen im Antworten oder Ablehnen, nie im Paniken.
M13 (Geräte-Profile) ist mit dem Pi-Ziel zurückgezogen (2026-12-09,
[ADR-0005](docs/adr/0005-primary-target-desktop.de.md)); die
NDA-pflichtigen Konsolen-SDK-Backends bleiben in privaten Repos und
docken nach [Port-Vertrag](docs/console-porting.de.md) an (siehe
Konsolen). **Phase 2 — die Inhalts-Ära (M16–M30)** beginnt mit dem
Startkasten und schließt mit der Demo-Tour als Finale (M28).

**Privatsphäre:** keine Telemetrie, kein Phone-Home, keine
Update-Checks. Engine-Binaries kontaktieren ausschließlich Endpunkte,
die ein Mensch ausdrücklich gesetzt hat; wo in diesem Repo „Telemetrie"
steht, sind lokale Leistungszähler gemeint
([ADR-0004](docs/adr/0004-no-telemetry-no-phone-home.de.md)).

## Crates

Die Workspace-Karte steht auf einer eigenen Seite:
[docs/crates.de.md](docs/crates.de.md) — die 17 Rust-Crates unter
`crates/`, nach Schichten gruppiert mit ehrlichem Zustand je Crate,
die Binaries auf einen Blick und die Go-Dienste unter `services/`.

## Schnellstart

```sh
cargo build --workspace
cargo test --workspace
```

Headless-Builds ohne Fenster-Bibliotheken:
`cargo build -p re-wgpu --no-default-features`.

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

**Phase 1 — die Engine-Ära (M1–M15) — geschlossen ✅.**
Datenmodell, Rendering, Editor, Simulation, Medien, Online-Seite,
KI-native Türen, prozedurale Welten, Wasser und Kino — gehärtet von
der Sicherheits- und Bug-Phase (2026-12-13) und als **v0.3.0**
ausgeliefert. Die volle Geschichte jedes Meilensteins steht in der
[Roadmap](docs/roadmap.de.md) unter *Phase 1*.

**Phase 2 — die Inhalts-Ära (M16–M30) — läuft** (🟡 im Gange;
Arbeitsreihenfolge nach Beschluss des Autoren vom 2026-12-13: eine
Karte nach der anderen in Zahlenreihenfolge, M16 → M28, keine Sprünge):

- **M16** — Startkasten 🟡 *läuft* — Inhalt, den ein Entwickler spürt
      (Vorlagen-Kasten, Welt-Start, Import-Türen, Szenen-Eingänge,
      Terrain-Splattierung und Material-Bibliothek sind gelandet)
- **M17** — Simulationsfelder ⬜ — Wind, der Wirbel zieht, Licht, das weicht
- **M18** — Licht und Atmosphäre ⬜ — die Welt hält Zeit
- **M19** — schwere Geometrie ⬜ — Meshlets, GPU-gezeichnet
- **M20** — deterministische Fäden ⬜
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
- **M29+** — reserviert für die Riesen — geparkte Gedanken, die auf
      ihre Nummer warten ([Roadmap](docs/roadmap.de.md))

## Konsolen

Offene Homebrew-Ziele (Nintendo-Switch-Homebrew u. ä.) werden
vollständig in diesem Repo geführt. Für Devkit-Ziele gilt das in der
Branche übliche Muster: Dieses Repo definiert nur die Backend-Traits;
die SDK-abhängige Implementierung bleibt im privaten Repo des
jeweiligen NDA-Inhabers und wird dagegen gebaut.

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
