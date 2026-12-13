# Port-Vertrag für Konsolen

[English](console-porting.md) | [Deutsch](console-porting.de.md)

Das Branchenmuster, dem dieses Projekt folgt (siehe den Konsolen-
Abschnitt der README und [ADR-0005](adr/0005-primary-target-desktop.de.md)):
**dieses Repo definiert die offenen Traits; die SDK-abhängigen
Implementierungen liegen im privaten Repo des jeweiligen NDA-Inhabers
und werden dagegen gebaut.** Dieses Dokument ist die Vertrags-Hälfte
dieses Schnitts — das vollständige Inventar der Nähte, an die ein
Vendor-Modul andockt, die Feature-Schalter, die verbotene Lader aus
einem Konsolen-Build fernhalten, und die Tor-Leiter, auf der ein Port
grün bleiben muss.

## 1. Die Nähte

| Naht | Was anzudocken ist | Wo sie wohnt | Referenz-Modul im Repo |
|---|---|---|---|
| Plattform | `re_platform::PlatformApi` — vier Aufrufe pro Frame: `pump_events`, `window_size`, `should_close`, `now_secs` — dazu `App::on_event` über `PlatformEvent`; das Fenster-Handle erreicht die App durch `App::attach_window` (`WindowHandleSource`) | `crates/re-platform` | `Headless` (kein Display, endliche Frames) und das winit-Modul hinter Feature `window` |
| Grafik | `re_render::backend::GfxBackend` — Lebenszyklus `name`/`init`/`resize`/`render`/`present` plus Textur-Upload; die CPU-Referenz in `re-render` bestimmt, was „korrekt" heißt — pixelgenau | `crates/re-render`, `crates/re-wgpu` | `re_wgpu::WgpuBackend` (Vulkan/Metal/WebGPU über wgpu; ein Vendor-Treiber mit proprietärem GL implementiert stattdessen `GfxBackend` direkt) |
| Audio | der Mischer-Kern ist dependency-frei; ein Backend speist ihn. Backends prüfen und zapfen nur Blöcke ab — der Mischer fasst nie ein Gerät an | `crates/re-audio` | `Silent` (deterministisch, headless, testfest) und `Device` (cpal) hinter Feature `device` — ein Vendor öffnet seinen eigenen Ausgabe-Ring und zapft in derselben Form ab |
| Speicher & Versand | `RPAK1`-Archive über die schlichte Datei-API mounten (Seek-Tabelle, zstd je Block, Overlay-Patches); Releases reiten die gesiegelte `.rpak` + das buildkit-konforme Seitenwagen-Manifest | `crates/re-pack` | die ganze Kette ist konstruktionsbedingt SDK-frei |
| Netz | der UDP-Vertrag von `re-net` — byte-identisch zu `services/netd`, bewiesen durch sprachübergreifende Golden-Tests | `crates/re-net` | jede Vendor-Socket-Schicht, die std-äquivalentes UDP liefert |

## 2. Feature-Schalter (was ein Konsolen-Build nicht enthält)

Jede Naht mit optionaler Host-Abhängigkeit ist opt-in **im Entwurf**,
ein Konsolen-Produkt baut sie schlicht nicht ein:

- `re-platform/window` — winit und der Fenster-Server bleiben aus
  headlosen oder vendor-gesteuerten Schleifen draußen;
- `re-plugin/dynamic` und `re-plugin/wasm` — Stufenleiter aus
  ADR-0007: Konsolen liefern die statische Stufe, das Produkt
  enthält keinen Lader;
- `re-audio/device` — cpal ist eine Backend-Wahl, keine Abhängigkeit.

## 3. Die Tor-Leiter (was auf dem Port grün bleiben muss)

1. **Kern-Suiten headless**: `cargo test --workspace` ist ohne
   jedes Fenstersystem bewiesen — derselbe Lauf muss auf dem Devkit
   bestehen.
2. **Registry-Audit**: `re-editor --registry-audit` hält die ganze
   Tür-Auslage (252 Tools / 17 Panels und alles, was danach wächst)
   maschinenprüfbar auf dem Port.
3. **Determinismus-Beweise**: bitgenaues Physik-Replay, bytegleicher
   Rahmen-Back (`re-offline frames`) — sie müssen je
   Vendor-Hardware gelten, gleicher Keim, gleiches Ergebnis.
4. **Bild-Beweis**: der Web-Bau ist das stehende Vorbild für „die
   Engine malt auf fremdem Grund" — feste Szene, headloser Browser,
   `tools/webproof` misst gemalte Geometrie in der CI. Ein
   Konsolen-Port übernimmt dieselbe Form: feste Szene, N Frames,
   Pixel-Tor gegen die CPU-Referenz.

## 4. Zuständigkeits-Schnitt

| Seite | Gehört | Zustand |
|---|---|---|
| Dieses Repo | Traits, Referenz-Module, dieser Vertrag, Tore, Release-Kette | fertig — die In-Repo-Hälfte von M10 |
| Privates Repo des NDA-Inhabers | Vendor-SDK-Aufrufe in einem Modul, das gegen diese Traits gebaut wird, TRC-Checklisten, Kit-Ablieferung | stehende External-Pflicht nach Branchenmuster — bewusst keine Check-Box dieses Meilensteins |
| Homebrew-Ziele | voll in diesem Repo geführt (README Konsolen) | warten auf Hardware, nicht auf den Vertrag |

Verwandt: [Architektur](architecture.de.md) · [Paket-Dateisystem](packagefs.de.md) ·
[Web](web.de.md) · [Netcode](netcode.de.md) ·
[ADR-0005](adr/0005-primary-target-desktop.de.md) ·
[ADR-0007](adr/0007-plugin-architecture.de.md)
