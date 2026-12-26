# Crates — die Workspace-Karte

[English](crates.md) | [Deutsch](crates.de.md)

Im Rust-Workspace unter `crates/` liegt eine Engine. Die Tabelle
gruppiert die Crates nach Schicht; die Abhängigkeiten zeigen von
unten nach oben — `re-core` zuunterst, der Editor zuoberst. Der
Zustand steht ehrlich da: *fertig* heißt, der Crate liefert seinen
Vertrag und ist testgedeckt, nicht, dass er nie wieder ein Feature
bekommt.

## Daten & assets

| Crate | Was es trägt | Zustand |
|---|---|---|
| `re-core` | Das Datenmodell: Szene, Mesh, Material, Animation & Skelett, Terrain, Projekt; dazu der Pose-Kern | fertig |
| `re-io` | Import/Export: glTF 2.0, OBJ, FBX, USD; Texturen PNG/JPEG/TGA/BMP/QOI/DDS/KTX2/EXR — Dekoder gegen lügende Köpfe gehärtet (Maße werden gegen die Datei geprüft, ehe irgendwas alloziert) | fertig |

## Laufzeit-Welt

| Crate | Was es trägt | Zustand |
|---|---|---|
| `re-ecs` | Entity-Component-System: Welt, Sparse-Set-Speicher, Schedule | fertig |
| `re-world` | World-Partition: Rasterzellen, Clipmap-Streaming, Quality-Tiers, HLOD, Ego-Übergabe | fertig |
| `re-physics` | Starre Körper: Zwei-Pass-Löser, Schlaf — bitgenaues Replay; Gelenke und Stepper landen mit M22 | in Arbeit |
| `re-fields` | Deterministische Simulationsfelder (M17): Euler-Windgitter mit Wirbelstärke-Einschnürung — ein gemeinsames Feld für Vegetation, VFX, Wasserwirbel und Audio | in Arbeit |
| `re-tasks` | Deterministisches Task-Modell (M20): Arbeit teilt sich über Kerne, Ergebnisse verschmelzen in fester Join-Reihenfolge — keine Fließkomma-Umgruppierung, maschinenunabhängig durch Zwillingsläufe und Bytevergleich; Bake-Farm, Feldlöser und KTX2-Streaming-Dekompression laufen darauf | in Arbeit |
| `re-audio` | Dependency-freier Runtime-Mischer: Busse, Sidechain, Hall, 3D-Pan, WAV/FLAC, räumliche Layouts (Stereo → 5.1/FOA), KI-Stimmen-Streaming-Schiene; cpal-Geräteausgabe hinter Feature `device` | in Arbeit |
| `re-vfx` | Deterministische Teilchen-Simulation & Effekt-Graph-Dokumente — CPU-Kern + pixelgenauer GPU-Spiegel | fertig (Kern) |
| `re-script` | Lua-Skript-Ebene (ADR-0008): vendored Lua 5.4 hinter einer Naht-Tür | fertig |

## Rendering

| Crate | Was es trägt | Zustand |
|---|---|---|
| `re-render` | Backend-neutrale Render-Schicht: CPU-Referenz der Deferred-Pipeline, Render-Graph, UI-Toolkit, GI-Kerne, der deterministische Ozean-Kern (Spektral-Kacheln, Schaum-Sampler, Flachwasser-Löser), die Nebel- und Lichtschacht-Kerne (Foxel-Raster, Screen-Space-God-Rays), die Screen-Space-Glanz-Kerne (Reflexion, Ein-Abstrahlung-SSGI, weiche Umgebungsverdeckung), Offline-Stills | in Arbeit |
| `re-wgpu` | wgpu-Backend (Vulkan/Metal/WebGPU), pixelgleich gegen die CPU-Referenz; das Geräte-Spiegelmeer (`MeerGpu`); liefert `re-demo`, `stream-demo`, `web-demo` | in Arbeit |
| `re-native` | Natives Vulkan-Backend (ash): Hardware-Raytracing als optionaler Qualitätsschalter; geplant: DLSS-Upscaler | in Arbeit |

## Plattform & Oberfläche

| Crate | Was es trägt | Zustand |
|---|---|---|
| `re-platform` | Fenster, Eingabe (Tastatur/Maus/Gamepad/Touch → Aktions-Naht), Event-Loop, Zeit (winit + Linux-evdev; headless für Tests) | fertig |
| `re-agent` | Capability-Registry + KI-Provider-Anbindung über Std-only-HTTP (Ollama, llama.cpp, OpenAI-kompatibel) + Assistenten-Schleife + Budget | in Arbeit |
| `re-plugin` | Plug-in-Naht (ADR-0007): Stufen-1-Plug-ins; dynamisches Laden hinter Feature `dynamic` (Beispiel: `re-plugin-hello`); Fremd-Sandkiste Wasm hinter Feature `wasm` | fertig (alle drei Stufen) |
| `re-editor` | Der Editor: alle Panels (Level, Sequenzer, Audio, Verhalten, Nav, Terrain, Profiler, Material, Stimmen, die RTS-Schau …), die Wasser-Türen (`wasser.*`, `meer.*`, `schwimmen.*`), die Weltuhr-Türen (`weltuhr.*`), die Nebel-Türen (`nebel.*`), die Screen-Space-Glanz-Türen (`glanz.*`), die Cluster-Licht-Türen (`cluster.*`), die Türen der virtuellen Schattenkarte (`vsm.*`), die Sonden-Türen (`sonde.*`), die Film-Kästchen-Türen (`film.*`), die Belag-Türen (`belag.*`), die Zwischensequenz- und Signal-Türen, die Absturz-Spur-Türen (`absturz.*`), die Türen der RTS-Vertikalen (`rts.*`), die API-Katalog-Türen (`api.*`) mit ihrem Browser-Panel, deterministischer Rahmen-Back — geprüft 361 Tools / 19 Panels (`re-editor --registry-audit`); die feindliche Türen-Fuzz-Batterie (`tueren_fuzz`) hält jede Tür zum Antworten oder Ablehnen, nie zum Paniken | fertig (M4); Breite wächst |

## Online & Auslieferung

| Crate | Was es trägt | Zustand |
|---|---|---|
| `re-net` | Netcode-Spiegel von `services/netd`: byte-identisch über sprachübergreifende Golden-Tests; liefert den kopflosen dedizierten Server (`re-dedicated`) | fertig (M9) |
| `re-pack` | Paket-Dateisystem `RPAK1` (Seek-Tabelle, zstd je Block, Patch-Overlays) + gesiegelte Releases & Zertifizierungs-Helfer; der Leser spiegelt die Regeln des Schreibers (Namenssperren, Mengen-Gatter) | fertig (M10) |

## Binaries auf einen Blick

| Binary | Crate | Zweck |
|---|---|---|
| `re-demo`, `stream-demo`, `web-demo` | `re-wgpu` | Offscreen-Szene, Streaming-Rundflug, Browser-Bau |
| `re-editor` | `re-editor` | der Editor; `--registry-audit` prüft die ganze Tür-Auslage |
| `re-offline` | `re-editor` | CPU-Referenz: `still`, `bake`, `frames` (byte-deterministisch) |
| `re-dedicated` | `re-net` | kopfloser dedizierter Server (Operatorschnittstelle) |
| `re-pack` | `re-pack` | Archiv-Werkzeug: `create`, `list`, `extract`, `verify`, `patch` |

## Die Go-Seite

Unter `services/` (M9): `netd`, der Netcode-Dienst — `re-net`
spiegelt seinen Vertrag über eine echte UDP-Leitung — und
`buildkit`, Buildfarm- & Launcher-Werkzeuge mit bytegleichen
Manifesten. Das `web`-Feature baut den Browser-Demo (WebGPU,
ehrlicher WebGL2-Fallback), dessen Malen in der CI per Pixel
bewiesen wird ([Netcode](netcode.de.md) ·
[Buildfarm](buildfarm.de.md) · [Web](web.de.md)).

Hintergrund, wie die Schichten zusammenpassen:
[Architektur](architecture.de.md).
