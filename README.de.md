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

**Status:** frühe Entwicklung. Kern-Datenmodell, Import/Export, erstes
Backend, Fenster-Layer, ECS und der World-Streaming-Kern sind
funktionsfähig — inklusive asynchroner Datei-IO, GPU-Handoff,
Fernfeld-HLOD, IO-Telemetrie und der Steuerungs-Übergabe Strategie↔Ego
mitten im Flug, demonstriert vom `stream-demo`-Rundflug. Der Editor
(M4) ist fertig: dockbare Panels, Live-Inspektor, Import-Pipelines und
eine Capability-Konsole, headless bis aufs Pixel testbar. Die
Render-Pipeline V2 (M5) ist komplett: Deferred HDR, Schatten 2.0,
Upscaling bis zum temporalen Pfad und GPU-getriebene Draws. Dynamische
GI und Reflexionen (M6) sind komplett: ein Lumen-artiger
Software-Raytracing-Pfad mit Welt-Distanzfeld und Surface-Cache, plus
Hardware-Raytracing als optionaler Qualitätsschalter. Path-Tracing
(M7) ist komplett: der progressive Path-Tracer, die Ray-Reconstruction
zum Entrauschen sowie die Offline- und Bake-Modi
(CPU-Referenzkerne plus Zug-für-Zug-WGSL-Spiegel, CLI `re-offline`).
Der Medien-Stack (M8: Audio, VFX, Physik, Animation), die Online-Seite
(M9: der Go-Netcode-Dienst und sein Rust-Spiegel über eine echte
UDP-Leitung, der kopflose dedizierte Server, die Buildfarm und der
WebGPU-Web-Build mit Browser-Pixelbeweis in der CI) und die
Versand-Werkzeuge (M10: Paket-Dateisystem, gesiegelte
Release-Auslage, Zertifizierungs-Helfer) sind gelandet. Der
KI-native Editor (M11) ist fast durch: Editor-Flächen-Panels laufen
als Tier-1-Plug-ins hinter einer einzigen Capability-Registry —
aktuell 208 Registry-Tools und 17 Panels, maschinell geprüft, damit
Maus und Agentin stets durch dieselbe Tür gehen
(`re-editor --registry-audit`) — dazu ein Assistenten-Panel mit drei
Betriebsarten (Passiv, Live, Chat) und eine Lua-Skript-Ebene auf
derselben Naht (`re-script`: vendored Lua 5.4, eine Tür `editor.call`,
Lauf mit Budget); natives dynamisches Plug-in-Laden ist als
Opt-in-Stufe 2 der Naht gelandet (Feature `dynamic`, Türen
`plugin.load`/`plugin.list`), und KI-Stimmen laufen als
`re-voice-editor` (offline Referenzkern, opt-in TTS-Endpunkt, Dialog
hinter JSON-Vertrag, Lipsync direkt in Animations-Clips gebacken);
offene Kästen sind die Wasm-Sandkiste für Fremd-Plugins und die
Sprachsteuerung. Zwischensequenzen und Intros (M15) sind durch:
Sequenz-Bibliothek, Laufzeit-Spieler auf eigener Uhr mit
taktgekoppelten Cues, eine Intro-Sequenz beim Booten, eine
Assistenten-Tür, die aus einem Satz eine geprüfte, undo-sicher
eingesetzte Folge macht, die Aktions- & Signal-Spur (überquerte Keys
erreichen das Gameplay über eine Signal-Kasse, `signal.poll`) und
das deterministische Frame-Backen (`seq.bake`,
`re-offline frames`) sind geliefert. M12 (prozedurale Welten) hat mit
seinem Keim-Ableitungs- und Generator-Kern (`pcg.*`) begonnen: Welten als
Content-Adressen, Ströme je Schicht, gezählte Variationen und eine
deterministische Kapitel-Erzeugung mit Inhaltsstempel — die Beschreibung
wandert, nicht die Geometrie; der Anschluss an den Streamer und die
Steuer-Bitmap-Masken stehen noch aus. M14 (Wasser) ist
geplant, aber noch nicht begonnen; M13 (Geräte-Profile)
beschließt die Roadmap; dahinter steht ein Ehrenkasten: eine
Demo-Tour, die nach den Meilensteinen die ganze Engine vorführt
(siehe die Roadmap). Siehe die Meilenstein-Liste unten. Die
NDA-pflichtigen Konsolen-SDK-Backends bleiben in privaten Repos
(Konsolen).

**Privatsphäre:** keine Telemetrie, kein Phone-Home, keine
Update-Checks. Engine-Binaries kontaktieren ausschließlich Endpunkte,
die ein Mensch ausdrücklich gesetzt hat; wo in diesem Repo „Telemetrie"
steht, sind lokale Leistungszähler gemeint
([ADR-0004](docs/adr/0004-no-telemetry-no-phone-home.de.md)).

## Crates

| Crate | Zweck | Status |
|---|---|---|
| `re-core` | Datenmodell: Szene, Mesh, Material, Animation & Skelett, Terrain & Tilesets, Worldbuilder-Projekt; dazu der Laufzeit-Pose-Kern (`anim`): Clip→Pose-Auswertung, Blends, maskierte Ebenen, feste-Schritt-Animator, CCD-IK | fertig |
| `re-io` | Import/Export: glTF 2.0, OBJ/MTL, FBX, USD (ASCII); Texturen PNG/JPEG/TGA/BMP/QOI/DDS/KTX2/EXR | fertig |
| `re-ecs` | Entity-Component-System: Welt, Sparse-Set-Speicher, Schedule | fertig |
| `re-world` | World-Partition: Rasterzellen, Clipmap-Streaming, Quality-Tiers T0..T4, Streaming-Budget, HLOD, IO-Telemetrie, Ego-Übergabe, ECS-Pose-System (`PoseRig`/`PoseSystem` → Bone-Matrizen mit stufen-geteilter Zustandsmaschine) | fertig |
| `re-render` | Backend-neutrale Render-Schicht (`GfxBackend`): Kamera, Billboards + CPU-Referenz der Deferred-Pipeline (G-Buffer, gebündelte Beleuchtung, Kaskaden-Schatten, HDR, FSR1), Render-Graph, UI-Toolkit, GI-Kerne (Radiance-Cascades, SDF, Mesh-DF, Clipmap + Surface-Cache) | in Arbeit |
| `re-wgpu` | wgpu-Backend: Vulkan/Metal/WebGPU (DirectX über wgpu); führt die Deferred-Kette auf der GPU aus, pixelgleich gegen die CPU-Referenz verifiziert; Linear-Blend-Skinning (JOINTS/WEIGHTS-Slots, 64-Bone-Blöcke) im Vorwärts- und im Deferred-Geometrie-/Schattenpfad; liefert `re-demo`, `stream-demo` und `web-demo` (Browser-Runtime auf wasm32 über das `web`-Feature, siehe `docs/web.de.md`) | in Arbeit |
| `re-native` | Natives Vulkan-Backend (ash, Laufzeit-Laden von `libvulkan`): Hardware-Raytracing als optionaler Qualitätsschalter — `VK_KHR_ray_query`-Compute-Kernel, BLAS/TLAS, Tore gegen `re_render::meshdf` (Feature `rt`, default aus) | in Arbeit (RT-Schalter gelandet, M6) |
| `re-platform` | Fenster, Eingabe, Event-Loop, Zeit (winit; headless für Tests) | fertig |
| `re-audio` | Rust-Runtime-Mixer (M8): Busse + Sends, Sidechain-Ducking, Schroeder-Hall-Zonen, 3D-Pan & Dämpfung, Sample-Wiedergabe, SFX-Events, WAV-Codec, räumliche Ausgangs-Layouts (Stereo, binaural ILD/ITD/Kopfschatten, 5.1-VBAP-Bett, 2D-FOA-Ambisonik), die KI-Stimmen-Streaming-Schiene (`VoiceStream`-Ring + `VoiceEngine`-Vertrag) und die Immersive-Nahtstelle (`ObjectTap`-Trockenmitschnitt, offenes REOF-Objektstrom-Format, `SinkCaps`/`EaxPreset`-Fähigkeitsweiche, BWF-Träger der REOF als `reof`-Chunk einbettet) — dependency-freier Kern mit stummem Backend; cpal-Geräteausgabe hinter Feature `device`, verlustfreie FLAC-Liefer-Schiene hinter Feature `flac` | in Arbeit (Mixer, SFX, WAV, räumlicher Ausgang, KI-Stimmen-Schiene, Immersive-Nahtstelle & Austausch-Träger gelandet, M8) |
| `re-physics` | Starre Körper-Physik (M8): Kugeln, Quader & Ebenen, Zwei-Pass-Sequenzimpuls-Löser (Warmlauf-Kontakte, Reibungskegel, Baumgarte-Positionspass), Schlaf — bitgenaues Replay auf gleichem Build (Abhängigkeit nur glam) | in Arbeit (Kern gelandet; ECS-Docking & Broadphase-Skalierung folgen) |
| `re-vfx` | Effekt-Ketten & Teilchen-Simulation (M8): deterministischer CPU-Kern — SoA-Pools pro Platz, Emittenten mit Rate/Burst & Streukegel, Schwerkraft/Dämpfung/Wirbel, Lebens-Gradienten, Splitmix64-Spawn-Zufall, hartes Teilchen-Budget; der Splat-Rasterkern spiegelt pixelgenau auf der GPU (`re_wgpu::fx`); Effekt-Graphen als Serde-Dokumente mit Ketten-Compiler, Kurven-Gradienten | CPU-Kern, GPU-Andockung, Graph-/Kurven-Dokumente & Editor-Panel gelandet (M8) |
| `re-agent` | Capability-Registry + KI-Provider-Anbindung über Std-only-HTTP-Transport (Ollama, llama.cpp, OpenAI-kompatibel) + Welt-Werkzeuge für Agenten + In-Process-Assistent `agent.run` plus Lauf-Buchhaltung (Kosten-/Latenz-Deckel, ehrliche Ablehnung) | in Arbeit |
| `re-editor` | Editor: Szenen-Ansicht, Undo/Redo, Outliner & Live-Inspector, Docking-Oberfläche, Import-Pipelines, Projekt-Loader, Capability-Konsole + RPC-Brücke, VFX-Graph-Panel (`vfx`-Preset), Animations-Timeline- & Kurven-Panel (`anim`-Preset), Szenen-Viewport mit Darstellung des geladenen Projekts (Meshes, Tilemaps) und glTF-Haut-Wiedergabe entlang der Timeline (`--scene`); die Breiten-Panels kommen als Stufen-1-Plugins (Level mit `PickBox`-Auswahl und Durchklick-Schiebe-/Dreh-/Skala-Gizmo, Sequenzer mit einer Sequenz-Bibliothek benannter Workspace-Dateien (`seq.lib.*`) und einem Laufzeit-Spieler auf eigener Uhr (`cutscene.*` — Play/Stop/Skip/Status; Kamera-Blenden, Eingabe-Übernahme und UI-Verstecken sind Pflicht des Players; pro Takt feuern überquerte Audio-, Effekt- und Signal-Keys genau einmal als taktgekoppelte Cues (Signal-Nachrichten landen in einer Kasse, die `signal.poll` fürs Gameplay meldet und leert); das Projektblatt kann unter `intro` eine Boot-Folge nennen, die beim Szenen-Lauf startet und per Esc durch dieselbe Tür übersprungen wird; die Assistenten-Tür `seq.ai.direct` macht aus einem Satz ein Storyboard plus Rezeptur, geprüft und undo-sicher auf demselben Weg wie `seq.from_text` eingesetzt), Audio auf `re-audio`, Verhaltensgraphen, Navgitter mit A*, 3D-Hinderungsvolumina und Sprunglinks, Terrain-Höhenfeld mit deterministischem Rausch-Kern, Landschafts-Farblayer und Saat-Regeln mit Seed, als Relief-Mesh mit Farbblatt im Viewport, Rolling-Profiler-Panel mit Framezeit- und GPU-Pass-Telemetrie, Material-Knotengraph mit CPU-Interpreter, deterministischer WGSL-Codegen, Viewport-Pipeline-Varianten und Textur-Eingängen), sowie zwei zentrale Einstell-Fenster — eines für die Engine (Engine-Datei plus die eine Provider-Einstellung), eines fürs Projekt (Felder, die im `.wbproj` mitwandern) — alles als Capabilities | fertig (M4); VFX- & Animations-Editor, Szenen-Viewport sowie die Level-/Sequenzer-/Audio-/Verhaltens-/Nav-/Terrain-/Profiler-/Material-Plugin-Panels gelandet (M8/M11) |
| `re-net` | Netcode-Spiegel von `services/netd` (M9): Varint, `WBN1`/`WBD1`-Leitungsformat, UDP-Frame-Ebene, Interest-Gesetz, Kunden-Ansicht und Hub-Gastgeber — nur Standardbibliothek, über sprachübergreifende Golden-Fixtures byte-identisch; liefert den kopflosen `re-dedicated`-Server | gelandet (M9) |
| `re-pack` | Paket-Dateisystem (M10): montierbare komprimierte Spieldaten-Archive (`RPAK1`, MPQE/.pak-Stil) — Seek-Tabelle mit SHA-256 je Datei, zstd je Block, Bereichslesungen die nur berührte Blöcke entpacken, Patches als Overlay-Archive; Zertifizierungs-Helfer: gesiegelte Pakete (Seitenwagen im buildkit-Vertrag), `release.toml`-Auslage mit Semver-Toren, `doctor`-Prüfung; liefert das Werkzeug `re-pack` | gelandet (M10) |

Geplant: DLSS-Upscaler in `re-native` (M7). Gelandet unter `services/`
(M9): `netd`, der Go-Netcode-Dienst — serverseitiges Interest-Gesetz,
Schnappschuss-/Delta-Leitungsformat, JSONL-Steuerung und eine
UDP-Frame-Ebene (Hello/Schnappschuss/Delta), rein mit
Standardbibliothek (ADR-0006, docs/netcode.de.md). `crates/re-net`
spiegelt diesen Vertrag auf der Rust-Seite; End-zu-End-Tore beweisen,
dass beide Hälften ihn über eine echte UDP-Leitung sprechen.
`services/buildkit` liefert die Buildfarm- und Launcher-Werkzeuge (M9):
deterministische Manifest/Plan/Prüf/Diff-JSONL — gleicher Baum,
gleiche Bytes, offline (docs/buildfarm.de.md). Die Runtime läuft zudem
im Browser: das `web`-Feature baut `web-demo` auf
wasm32-unknown-unknown mit WEBGPU und ehrlichem WebGL2-Fallback, und
der CI-Job `web-pixel-proof` beweist, dass ein Headless-Browser die
Szene wirklich malt (docs/web.de.md). `crates/re-pack`
ist das Paket-Dateisystem (M10): montierbare komprimierte
Spieldaten-Archive (`RPAK1`) mit Seek-Tabelle, Block-zu-Block-zstd
und Patch-Overlays — Zufallslesungen ohne Entpacken
(docs/packagefs.de.md).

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

- **M0** — Repo, Workspace, Kern-Datenmodell und glTF-Pipeline ✅
- **M1** — `re-render` + `re-wgpu`: Szenen mit glTF-Texturen rendern (Offscreen) ✅
- **M2** — `re-platform`: Fenster, Eingabe, Delta-Time, Surface-Rendering ✅
- **M3** — ECS + Welt-Streaming ✅ (`re-ecs` + `re-world`: Raster, Clipmap, Tiers, asynchrone IO-Pipeline, GPU-Handoff, HLOD, IO-Telemetrie, Ego-Übergabe, Welt-Werkzeuge für Agenten)
- **Wiki** — Doku in drei Stufen 🟡: Rustdoc auf GitHub Pages ✅, Nutzer-Handbuch EN/DE als mdBook ✅, API-Browser im Editor (offen)
- **M4** — Editor ✅: Szenen-View, Outliner & Live-Inspector, Docking-Oberfläche, Import-Pipelines (glTF/OBJ/FBX/USD), Undo/Redo, Projekt-Loader, Capability-Konsole + RPC-Brücke, optionales `ue5`-Preset
- **M5** — Render-Pipeline V2 ✅: Deferred HDR ✅, Schatten 2.0 kaskadiert ✅, Punktlicht-Schatten (geclustert) ✅, Upscaling FSR1 ✅, temporaler Upscaler (eigen, FSR2-Art) ✅, GPU-getriebene Draws ✅ ([docs/rendering.de.md](docs/rendering.de.md))
- **M6** — Dynamische GI und Reflexionen ✅: Lumen-artiger Software-Raytracing-Pfad (analytische SDFs, gebackene Mesh-Distanzfelder, Radiance-Cascades, Welt-Clipmap + Surface-Cache), Hardware-RT als optionaler Qualitätsschalter
- **M7** — Path-Tracing und Ray-Reconstruction ✅: progressiver Path-Tracer, À-Trous-Ray-Reconstruction sowie Offline- und Bake-Modi (CPU-Referenzkerne + Zug-für-Zug-WGSL-Spiegel über dem geteilten SDF-Kern, deterministisches CLI `re-offline`)
- **M8** — Medien-Stack ✅: Audio (räumliche Ausgabe, KI-Stimmen-Schiene, Immersive-Nahtstelle & Austausch-Träger BWF/FLAC), VFX (GPU-Partikel, Effekt-Graph-Dokumente + Panel), Physik, Animation (Pose-Kern, GPU-Skinning inkl. häuteter Schatten, Timeline- & Kurven-Panel, Szenen-Viewport-Wiedergabe)
- **M9** — Online, die Go-Seite ✅: Netcode-Dienst `netd` + Rust-Spiegel `re-net` über eine echte UDP-Leitung, kopfloser dedizierter Server, Buildfarm- & Launcher-Werkzeuge, WebGPU-Web-Build mit Browser-Pixelbeweis in der CI ([docs/netcode.de.md](docs/netcode.de.md), [docs/buildfarm.de.md](docs/buildfarm.de.md), [docs/web.de.md](docs/web.de.md))
- **M10** — Konsolen & Versand 🟡: Paket-Dateisystem `RPAK1` ✅, gesiegelte Releases + Zertifizierungs-Helfer ✅ (Seitenwagen, die `buildkit verify` akzeptiert, [docs/packagefs.de.md](docs/packagefs.de.md)); die NDA-pflichtigen Konsolen-SDK-Backends bleiben per Design in privaten Repos (Konsolen)
- **M11** — KI-nativer Editor 🟡: ein Assistenten-Panel (Passiv/Live/Chat) ✅, jede Editor-Fähigkeit ein Registry-Tool für Menschen und Agenten gleichermaßen ✅ — maschinell geprüft durch die Audit-Tür (208 Tools, 17 Panels, Stand Dezember 2026); die Lua-Skript-Ebene (ADR-0008) läuft als `re-script` ✅ — vendored Lua 5.4 über die Naht mit `script.run`, `script.run_file` und dem Panel `script`; natives dynamisches Plug-in-Laden (ADR-0007 Stufe 2) läuft hinter dem Opt-in-Feature `dynamic` ✅ — Lader mit Versions-Handshake, Stufen-Wache und den Türen `plugin.load`/`plugin.list` (`--plugin` im Audit-Kanal, Beispiel-`cdylib` `re-plugin-hello`); KI-Stimmen laufen als `re-voice-editor` ✅ — `voice.say` strömt durch die M8-`VoiceStream`-Schiene, `voice.dialogue` lässt das Modell den Satz hinter einem JSON-Vertrag schreiben (Budget, Steuerzeichenfilter), `voice.lipsync`/`voice.bake` backen die Mundkurve direkt in Animations-Clips ([docs/ki-integration.de.md](docs/ki-integration.de.md), ADR-0002); der Ton-Kasten bringt echtes Hören hinter dem Opt-in-Feature `sound` ✅ — die Türen `audio.geraet.an`/`audio.geraet.aus` legen den geteilten Mischer aufs Gerät (cpal), der Apparat lebt auf einem eigenen Tonfaden, damit jede Tür `Send` bleibt; offen: Wasm-Sandkiste für Fremd-Plugins, Sprachsteuerung (Mikrofon — die Aufnahme-zu-Aufnahme-Wandlung dockt an dieselbe Kern-Naht an)
- **M12** — Prozedurale Welten 🟡: der Keim-Ableitungs-Kern ist gelandet
      (`re_editor::pcg`) — Welten als Content-Adressen (FNV-1a über den
      kanonischen, schlüssel-sortierten Parameter-Text), jede Schicht
      würfelt ihren Strom aus ihrem eigenen Text (wer eine Sektion
      editiert, würfelt nur diese Schicht neu), Variationen sind
      gezählte Endungen („noch zehn davon“), der Strom ist SplitMix64
      (gleicher Keim, gleiche Folge, auf jeder Maschine); darauf sitzt
      der deterministische Generator-Kern — `pcg.feld` sampelt das
      geteilte Terrain-Rauschfeld an Weltkoordinaten auf dem
      abgeleiteten Schicht-Keim, `pcg.chip` wertet Dichte-Regeln als
      Ablehnungsprobe mit festem Budget zu einer auf Viertelmillimeter
      gequantelten Punktliste plus Inhaltsstempel (gleiche Beschreibung,
      gleicher Stempel auf jeder Maschine — ein goldener Stempel testet
      das plattformübergreifend fest), sodass der Multiplayer die
      Beschreibung statt der Geometrie schickt; fünf Registry-Türen
      (`pcg.describe`, `pcg.strom`, `pcg.variation`, `pcg.feld`,
      `pcg.chip`) prüfen Form und Kappen vor jeder Arbeit;
      offen: Kapitel-Erzeugung am `CellSource` des Streamers,
      Steuer-Bitmaps als Inpainting-Masken, PCG-Graphen als
      ECS-Schedules, Erzeugen → Nachbearbeiten
- **M14** — Wasser ⬜ (noch nicht begonnen): Flüsse als fließende Splines (Kurve, nicht Zellpfad), FFT-Meer mit Sturm und brechenden Kämmen (Weiße Hauben + Brandung), Physik-Kopplung in zwei Stufen (Schiffs-Nachlauf bricht am Ufer, ein Watender macht nur Kreise) ([docs/rendering.de.md](docs/rendering.de.md) §7) — landet vor M13, damit die Engine früh anfassbar wird
- **M15** — Zwischensequenzen & Intros ✅: Sequenz-Bibliothek auf der Platte (`sequenzen/*.seq.json`, `seq.lib.*`) ✅, Verwaltungs-Panel ✅, Laufzeit-Spieler auf der Uhr der Sequenz (`cutscene.*` — Kamera-Blends, Eingabe-Übernahme, UI ausblenden; überquerte Audio-/Effekt-Keys feuern genau einmal als Cues) ✅, Projekt-Intro, das beim Start spielt und mit Esc über dieselbe Tür übersprungen wird ✅, Text → Cutscene (`seq.ai.direct`: aus einem Satz Storyboard plus Rezeptur, geprüft und undo-sicher eingesetzt; die Regie-Zeile des Panels klickt dieselbe Tür) ✅, Aktions- & Signal-Spur (`signal`-Keys, `sende <name>` in der Rezeptur-Grammatik, optionaler `daten`-Anhang; Kanten feuern nur im Takt, Scrub und Skip bleiben Niveau) ✅, Frame-Backen (`re_editor::bake::frames` als der eine Kernel hinter der Tür `seq.bake` und dem Befehl `re-offline frames --dok` — CPU-Referenzkern, zeichengliche Wiederholungen, ortsneutrales Manifest) ✅ ([docs/cinema.de.md](docs/cinema.de.md))
- **M13** — Geräte-Profile & Auto-Downgrade ⬜ (noch nicht begonnen, zuletzt): Profile als Daten (Pi 3/4/5 → Desktop), Profil-Prüfer, rückholbare Downgrade-Werkzeugkette (Mip-Kappung, LODs, Sprite-Backen, Vorwärts-Fallback) ([docs/roadmap.de.md](docs/roadmap.de.md)) — der letzte Punkt, gemessen am vollständigen Funktionsstand
- **Leitfeature** — Strategie↔Ego: Kameraflug in die Einheit ohne Ladebildschirm; die Steuerungs-Übergabe selbst funktioniert bereits mitten im Flug (M3e), die volle Flug-Choreografie folgt mit [docs/cinema.de.md](docs/cinema.de.md)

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
