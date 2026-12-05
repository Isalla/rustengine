# Architecture Decision Records (ADRs)

[English](README.md) | Deutsch

Kurze Aufzeichnungen der Grundentscheidungen, die die Engine formen. Eine
Datei pro Entscheidung, nummeriert als `NNNN-titel.md` (mit deutschem
Zwilling `NNNN-titel.de.md`). Ein ADR hält Kontext, Entscheidung und
Konsequenzen fest — das beständige „Warum“ neben dem „Wie“ im
[Architektur-Papier](../architecture.de.md).

| # | Titel | Status |
|---|---|---|
| [0001](0001-modular-editor-frontend.de.md) | Modulares, preset-gesteuertes Editor-Frontend | Angenommen |
| [0002](0002-authoring-surfaces-and-ai-assistant.de.md) | Autor-Oberflächen und das KI-Assistenten-Panel | Angenommen |
| [0003](0003-gbuffer-first-visibility-buffer.de.md) | G-Buffer zuerst, Visibility Buffer als zweite Oberflächenquelle | Angenommen |
| [0004](0004-no-telemetry-no-phone-home.de.md) | Keine Telemetrie, kein Phone-Home | Angenommen |
| [0005](0005-primary-target-desktop.de.md) | Primäre Zielplattform — aktueller Desktop-PC (8–16 GB VRAM) | Angenommen |
| [0006](0006-m9-netcode-transport-stdlib-only.de.md) | M9-Spieltransport — nur Standardbibliotheks-Sockets (ändert ADR-0004 Regel 5) | Angenommen |
| [0007](0007-plugin-architecture.de.md) | Plugin-Architektur — Engine- und Editor-Funktionen als Erweiterungen über einer beständigen Naht | Angenommen |
| [0008](0008-scripting-layer.de.md) | Skripting-Ebene — Lua auf der Capability-Naht, nie daneben | Angenommen |
