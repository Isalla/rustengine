# Meilenstein-Roadmap

[English](roadmap.md) | [Deutsch](roadmap.de.md)

Die komplette Checkliste zwischen „Repo klonen“ und „Spiel veröffentlichen“ —
mit ehrlichem Haken-Stand. ✅ fertig und testabgedeckt · 🟡 teilweise gebaut ·
⬜ noch nicht begonnen · 🚫 zurückgezogen. Hintergrund zu jedem Block:
[architecture.de](architecture.de.md) · [cinema.de](cinema.de.md) ·
[rendering.de](rendering.de.md) · [vram.de](vram.de.md) ·
[ki-integration.de](ki-integration.de.md) · [ross-docking.de](ross-docking.de.md).

## Was heute schon läuft

* glTF-Szenen laden und offscreen rendern (`re-demo`, `re-wgpu`)
* Fenster + Eingabe + Event-Loop (`re-platform`, headless getestet)
* ECS mit generationsgeprüften Handles (`re-ecs`)
* World-Partition: Clipmap-Streaming, Quality-Tiers T0..T4, Byte-Budget,
  Pooling — ohne GPU deterministisch testbar (`re-world`, inkl.
  asynchronem IO-Thread-Pool, der Zelldateien von der Platte lädt)
* Zellen wandern asynchron in den VRAM und werden verzögert wieder
  freigegeben — Überflug-Demo `stream-demo` zeigt die ganze Kette
  (`re-world::handoff`, `re-wgpu`)
* Deferred-Render-Pipeline V2: G-Buffer → gebündelte Beleuchtung →
  HDR + Tone Map → Kaskaden-Schatten → FSR1, gesteuert durch einen
  deklarierten Render-Graph; jede Stufe pixelgleich gegen die
  CPU-Referenz verifiziert (`re-render`, `re-wgpu/tests/deferred.rs`)
* GPU-getriebene Draws: Compute-Culling (Frustum + Hi-Z) füllt die
  Indirect-Argumente auf der GPU, ein Multi-Draw pro Mesh-Batch — der
  Kern `re_render::gdr` ist der verifizierte Spiegel
  (`re-wgpu/tests/gdr.rs`)
* Editor-Frontend mit dockbaren Panels, Live-Inspektor und
  Wert-Scrubbing über die ECS, Projekt laden/speichern, glTF-/OBJ-/
  USD-Import — im Fenster und als Headless-`--ui-png`-CPU-Bild
  (`re-editor`)

## Phase 1 — die Engine-Ära: M1–M15 ✅

*Die erste Ära baute das Werkzeugregal: Datenmodell, Rendering,
Editor, Simulation, Medien, Online-Seite, KI-native Türen,
prozedurale Welten und Kino — geschlossen von der Sicherheits- und
Bug-Phase (2026-12-13) und als **v0.3.0** ausgeliefert, bei 259
geprüften Registry-Tools / 17 Panels; die Zahl läuft in den
Phase-2-Abschnitten unten weiter (348, soweit diese Zeile
schreibt). Die Detailgeschichte jedes Kastens bleibt in
den Meilenstein-Abschnitten unten; M0 (Repo-Grundstein) gehört auch
zu dieser Phase.*

- **M0** — Repo, Workspace, Kern-Datenmodell, glTF-Pipeline ✅
- **M1** — Offscreen-Rendering von glTF-Szenen (`re-render` + `re-wgpu`) ✅
- **M2** — Plattform-Layer: Fenster, Eingabe, Delta-Time (`re-platform`) ✅
- **M3** — ECS & Welt-Streaming ✅ — Raster, Clipmap, Tiers,
  asynchrone IO, GPU-Handoff, HLOD, Ego-Übergabe im Flug
- **M4** — Editor ✅ — dockbare Panels, Live-Inspector,
  Import-Pipelines, Undo/Redo, Capability-Konsole + RPC-Brücke
- **M5** — Render-Pipeline V2 ✅ — Deferred HDR, kaskadierte
  Schatten, temporales Upscaling, GPU-getriebene Draws
  ([rendering](rendering.de.md))
- **M6** — dynamische GI & Reflexionen ✅ — Lumen-artiger
  Software-Raytracing-Pfad, Hardware-RT als optionaler
  Qualitätsschalter
- **M7** — Path-Tracing & Ray-Reconstruction ✅ — progressiver
  Tracer, Denoiser, Offline- und Bake-Modi (`re-offline`)
- **M8** — Medien-Stack ✅ — Audio (räumliche Ausgabe,
  KI-Stimmen-Schiene), VFX, Physik, Animation
- **M9** — Online-Seite ✅ — Go-Netcode `netd` + Rust-Spiegel
  `re-net` über eine echte UDP-Leitung, dedizierter Server,
  Buildfarm, WebGPU-Web-Build mit Pixelbeweis in der CI
  ([Netcode](netcode.de.md) · [Web](web.de.md))
- **M10** — Konsolen & Versand ✅ — Paket-Dateisystem `RPAK1`,
  gesiegelte Releases + Zertifizierung und der Port-Vertrag, der
  jede Naht benennt, an die ein Konsolen-SDK andockt
  ([Paket-Dateisystem](packagefs.de.md) ·
  [Port-Vertrag](console-porting.de.md))
- **M11** — KI-nativer Editor ✅ — Assistenten-Panel
  (Passiv/Live/Chat), jede Fähigkeit eine Registry-Tür für Maus und
  Agentin gleich, geprüft mit 252 Tools / 17 Panels; Lua-Skripte,
  dynamische Plug-ins, KI-Stimmen, Geräte-Ton, Mikrofon-Aufnahme und
  Hören, Wasm-Sandkiste ([KI-Integration](ki-integration.de.md))
- **M12** — prozedurale Welten ✅ — `pcg.*`:
  beschreibungszuerst-Generierung, Biom-Karten mit
  Inpainting-Versprechen, Laufzeit-Chunk-Streaming durch die
  `CellSource`-Naht, PCG-Graph-Schedules und der
  Erzeugen→Nachbearbeiten/Backen-Fluss — je Zelle bewiesen:
  gebacken == gestreamt
- **M13** — Geräte-Profile & Auto-Downgrade 🚫 zurückgezogen —
  Pi-Ziel am 2026-12-09 kassiert; die Engine liefert fürs
  Desktop-Tier ([ADR-0005](adr/0005-primary-target-desktop.de.md))
- **M14** — Wasser ✅ — Flusssplines mit live Carven (`wasser.*`),
  das deterministische FFT-Meer mit Geräte-Spiegel,
  Jacobian-Hauben, Flachwasser-Löser mit Küstenmaske und
  Brandungs-Buch (`meer.*`), Physik-Kopplung in zwei Stufen
  (`schwimmen.*`) und die gesäte Wetterbrücke (`meer.wetter*`);
  Folge-Boxen stehen am Ende des M14-Abschnitts
  ([rendering](rendering.de.md) §7)
- **M15** — Zwischensequenzen & Intros ✅ — Sequenz-Bibliothek,
  Laufzeit-Spieler, Boot-Intro, Text → Cutscene, Signal-Spur,
  deterministischer Rahmen-Back ([Kino](cinema.de.md))
- **Wiki** — Doku in drei Stufen 🟡 — Rustdoc ✅, Nutzer-Handbuch
  EN/DE ✅, API-Browser im Editor gelandet — der letzte gelbe Punkt
  der Phase bleibt es, bis der Artefakt-Job des Auswurfs einen Push
  reitet
- **Leitfeature** — Strategie↔Ego 🟡 — die Übergabe selbst
  funktioniert schon im Flug ([Kino](cinema.de.md))

## M0 — Repo & Kern-Datenmodell ✅

- [x] MIT-lizenziertes Workspace, Crate-Aufbau, zweisprachige Doku
- [x] Szenengraf, Meshes, Materialien + Texturen (`re-core`)
- [x] Animationen & Skelette, Terrain & Tilesets (`re-core`)
- [x] glTF-2.0-Import/Export inkl. Textur-Einbettung (`re-io`)

## M1 — Erste Pixel ✅

- [x] Backend-neutrale Render-Schicht: `GfxBackend`, Kamera, Billboard-
      Batches (`re-render`)
- [x] wgpu-Backend: Vulkan/Metal/WebGPU, DirectX über wgpu; Offscreen
      und Fenster (`re-wgpu`)
- [x] Demo-Binary rendert glTF-Szene mit Texturen (`re-demo`)

## M2 — Plattform-Layer ✅

- [x] Fenster, Eingabe, Event-Loop, Delta-Zeit (`re-platform`/winit)
- [x] Headless-Modus — jede Schicht ohne Display testbar

## M3 — ECS & Welt-Streaming ✅

- [x] **M3a** Entity-Component-System: Generations-Handles, Sparse-Set-
      Speicher, System-Schedule (`re-ecs`)
- [x] **M3b** Raster & Clipmap: anker-quantisierter aktiver Zellbestand,
      lochfreie Abdeckung, ≤2-fache Überlappung an Bandgrenzen
      (`re-world::grid/clipmap`)
- [x] **M3b** Quality-Tiers T0..T4 mit Hysterese und Verweilzeit — vom
      Minimap-Punkt zur Kino-Mesh als durchgehende Funktion
      (`re-world::tier`)
- [x] **M3b** Streamer: Byte-Budget, deterministische Priorität,
      Verdrängung grob-vor-fein dann LRU, Pooling statt Entladen
      (`re-world::stream`)
- [x] **M3c** Asynchrone IO-Pipeline: Worker-Thread-Pool hinter
      `CellSource`, Datei-Blockstore, abbruchfest, blockiert den
      Aufrufer nie (`re-world::io`)
- [x] **M3c** GPU-Handoff: Triple-gepufferter `CellHandoff` mit
      Byte-Kontingent pro Frame, Schonfrist beim Retire, verzögerter
      Freigabe; `upload_cell`/`release_cell` in den Backend-Traits,
      Zell-Residenz in `re-wgpu` — demonstriert von `stream-demo`
      (Überflug einer Formel-Welt durch die echte GPU-Pipeline)
- [x] **M3d** HLOD: vorgebackene Fernfeld-Meshes am Clipmap-Rand
      (`re-world::hlod` — Cluster-Registrierung, Übernahmezone mit
      Hysterese, Fade-out; demonstriert von `stream-demo`)
- [x] **M3e** Ego-Übergabe: Steuerungsübergabe mitten im Flug ohne
      Szenen-Neuaufbau (`re-world::ego` — geglättete Kamera-Überblendung,
      Eingabe-Besitz, Welt-Streaming unberührt; demonstriert von
      `stream-demo`)
- [x] IO-Telemetrie: gemessene Lade-Latenz und Durchsatz treiben
      Tier-Hysterese und Verweilzeit adaptiv (langsame Platte →
      frühere Abwertung)
- [x] MCP-Werkzeuge: Agenten-Zugriff auf Streaming und Szenen-Abfragen
      (`re-agent::world` — Welt-/Zell-/Instanz-Werkzeuge auf der geteilten
      `WorldPartition`, dieselbe Registry wie der Editor)

## M4 — Editor ✅

- [x] Szenen-Ansicht mit live Kamera in die streamende Welt
      (`re-editor` — frei fliegende Kamera, streamende Welt folgt dem
      Blickpunkt; Fenster- + Headless-Smoke-Pfad)
- [x] Outliner & Inspector über der ECS (`re-editor::outliner` — `ComponentRegistry` mit typgelöschtem JSON-Zugriff, `Outliner`, `ecs.entities/entity.components/entity.get/entity.set`-Capabilities; `re-ecs`-`World` auf `Send` gestellt)
- [x] Import-Pipeline um `re-io` (`re-editor::import` — `import_gltf`, `import.preview`/`import.gltf`-Capabilities, Roundtrip-Test)
- [x] Undo/Redo als umkehrbare Systeme (`re-editor::undo` — `Command<T>`-Trait, `CommandStack` mit Cursor, Built-in-Commands für Kamera/Selektion/Ansichtsmodus, `editor.undo/redo/history`-Capabilities)
- [x] Worldbuilder-Projekt-Loader (`re-editor::project` — `ProjectDoc` mit Pfad/Dirty, `project.new/load/save/close/info`-Capabilities, Roundtrip-Test)
- [x] Editor-Frontend P1: Widget-Toolkit (Draw-List, Text-Atlas,
      Input-Routing, Docking-Manifest, Theme) + das `default`-Preset mit
      eigener Identität der Engine (`re-render::ui`-Widgets,
      `re-editor::layout`-Manifest + `presets/default`-Daten,
      `re-editor::panels` über `EditorContext::call`; Fenster-Overlay via
      `render_with_ui` + `--ui-png`-CPU-Beweis; datengetrieben nach
      ADR-0001
- [x] Das `ue5`-Preset (P2) — der optionale Unreal-Look als reine
      Daten: zehn deutsche Menütitel, UE5-Dock und gemessene
      Slate-Farben (nahe-schwarze kühle Grays, Blau-Akzent) in
      `presets/ue5`, wählbar über `--preset ue5` (`--ui-png` beweist
      ihn CPU-seitig wie das default-Preset); Menütitel werden jetzt
      nach ihrem sichtbaren Label bemessen, was die Slotbreiten der
      default-Leiste auf ihre echten Maße bringt (Idle-PNG-Baseline
      mit diesem Fix erneuert)
- [x] Docking-Interaktion im default-Layout (Splitter greifen und
      Panels umskalieren, Tabs greifen und mit Rand-/Mittelzonen
      umlagern — `dock_splitters`/`dock_set_ratio`/`dock_take`/
      `dock_put` in `re-render::ui`, `drop_zones` + Drag-Geist in
      `re-editor::panels`; OS-eigene Schwebefenster zurückgestellt)
- [x] Direkt editierbare Werte im Inspektor (Zahlenfeld klicken und
      tippen, am Eigenschaftsnamen scrubben — nur horizontal, Shift
      ×10 schnell, Strg ×10 fein, live-Wert im Kästchen unter der
      eingefrorenen Zelle wie im UE5-Vorbild;
      `Ui::drag`/`Ui::scrub` in `re-render::ui`, editierbare
      Zahlenblätter in `re-editor::panels`; jeder Schreibzug bleibt auf
      dem `ecs.entity.set`-Capability-Weg)
- [x] Mehr Dateiformate (Breite statt Einzel-Tool-Migration):
      OBJ-Leser/-Schreiber (+MTL) zusätzlich zum bestehenden
      glTF-Pfad, Endungs-Dispatch in `re_io::import/export`;
      zentraler Textur-Lader (`re_io::tex`) für PNG/JPEG/TGA/BMP/QOI
      plus natives DDS — unkomprimiert nach Bitmasken, BC1–BC5
      (DXT1/3/5/ATI1/ATI2) und BC7 (eigener Decoder, bitgenau nach
      Spezifikation), inklusive DX10-Kopf. KTX2-Container liest es
      ebenfalls nativ (unkomprimiert und BC-Payloads, bitgleich zu
      DDS). Mip-Ketten kommen mit der Datei (DDS/KTX2) oder rechnet
      `build_mip_chain`; `re-wgpu` lädt die volle Kette und sampelt
      trilinear. OpenEXR liest das reine Rust-Crate `exr` (linearer
      Fließkomma wird geklemmt und sRGB-kodiert als RGBA8). ETC2/EAC —
      das Mobile-Zielformat — decodiert ebenfalls nativ (RGB8, RGB8A1,
      RGBA8, EAC R11/RG11 über eigenen CPU-Decoder); signierte
      EAC-Formate melden klar zurück. ASTC decodiert ebenfalls nativ:
      alle 14 2D-Blockgrößen, UNORM und SRGB, inklusive Void-Extent und
      Dual-Plane; die Blockausgabe ist fuzzvalidiert bitgenau gegen zwei
      unabhängige Referenzdekompresser (Details in
      `THIRD_PARTY_NOTICES.de.md`).
      Binär-FBX ab 7.4 importiert Meshes, Materialien, Skins und
      Animations-Takes über das reine Rust-Crate `fbxcel` (nur Import;
      ASCII, vor-7.4 und voll komprimiertes FBX melden sauber zurück).
      Nur offene Standards;
      Inhalte aus anderen Engines kommen über deren offizielle Exporter
      (UE/Unity exportieren selbst FBX/USD/glTF).
- [x] Format-Nachzug: USD (ASCII-Teilmenge) als weiterer Importierer —
      `.usda`/`.usd` über eigenen Leser: Prim-Baum, Xform-Ops, Meshes
      (Polygon-Fächer, Händigkeit korrigiert), UsdShade-Vorschau-
      Materialien mit vererbten Bindungen, Z-up-Korrekturknoten;
      Referenzen, Varianten und binäres `.usdc` melden sauber zurück.
      proprietäre Szenenformate
      (`.uasset`/`.umap`, `.unity`) bleiben unsupported — als Idee
      geparkt, bis die Hersteller offene Formate veröffentlichen;
      Spiel-Code wandert ohnehin nie mit
- [x] Textur-Nachzug, offener Rest: ETC1S in KTX2 decodiert jetzt
      ebenfalls — das eigene `etc1s`-Modul entfaltet die Huffman-
      Tabellen und die Endpunkt-/Selektor-Codebücher, baut aus den
      Scheiben-Bitströmen die EAC-A8- plus ETC1-Blockvektoren, und der
      fuzz-geprüfte `etc2`-Pfad rechnet die Pixel; gegen Binomials
      Referenz-Transcoder auf acht Beispieldateien bytegenau verifiziert
      (darunter RGBA mit einer 11-stufigen Mip-Kette). UASTC und
      Zstd-superkomprimierte Stufen (`ruzstd`, reines Rust) funktionier-
      ten schon — die Decoder-Breite für den Streaming-Pfad ist fertig

## M5 — Render-Pipeline V2 ✅

- [x] Deferred-Pipeline: MRT-G-Buffer (`deferred_v1`) + Lighting-Pass über
      die abstrakte `surface_at`-Schnittstelle — GPU-Ausgabe per Pixel-Diff
      gegen die CPU-Referenz verifiziert (ADR-0003, `re-wgpu/tests/deferred.rs`)
- [x] HDR-Float-Ziele + Tone Mapping: der Lighting-Pass schreibt ein
      RGBA32F-Ziel (Werte > 1,0 ueberleben), ein Tone-Mapping-Pass
      spiegelt die Kurven aus `re-render::hdr` in WGSL (ACES/Reinhard;
      AgX noch offen) — Pixel-Diff-verifiziert gegen `HdrPipeline::process()`
- [x] Geclusterte Punktlichter im Deferred-Lighting-Pass: der Shader
      findet den Cluster jedes Pixels (Kachel x logarithmische
      Tiefenscheibe, Tiefe aus dem Depth-Buffer rekonstruiert) und
      summiert dessen Lichter — Pixel-Diff gegen die CPU-Referenz durch
      das HDR-Ziel und das tone-gemappte Ergebnis verifiziert
- [x] GPU-Compute-Licht-Culling: ein Compute-Pass spiegelt
      `cluster_view_aabb` + `sphere_intersects_aabb` und schreibt die
      Licht-Listen je Cluster — Index-fuer-Index gegen `cull_lights()`
      auf der CPU verifiziert, ueber alle Cluster (der CPU-Kern bleibt
      die Referenz im Test)
- [x] Shadow 2.0 kaskadiert: der GPU-Tiefen-Pass spiegelt
      `re-render::shadow` Zug-fuer-Zug — eine Depth-Schicht je Kaskade
      in einer 2D-Array-Map, Kugel-Fit mit Texel-Snapping (rechnet der
      CPU-Kern pro Frame), 3x3-PCF durch Hardware-Compare-Sampler;
      Map-Sonden und jeder Bodenpixel gegen die CPU-Referenz auf der
      Readback-Map verifiziert
- [x] Shadow 2.0 geclustert: schattenwerfende Punktlichter rendern sechs
      Gesichter in eine `Depth32Float`-Depth-Array-Atlas-Map (Schicht =
      Slot · 6 + Gesicht, bis zu vier Lichter); `re-render::pointshadow`
      spiegelt Gesichtswahl, 90°-Projektion, Neigungs-Bias und 3x3-PCF
      Zug-fuer-Zug, und der Cluster-Pass multipliziert jeden Licht-
      Beitrag mit dessen Atlas-Sichtbarkeit — Atlas-Sonden und jeder
      Bodenpixel gegen die CPU-Referenz auf der Readback-Map verifiziert
- [x] Upscaling-Adapter FSR1 (EASU + RCAS) hinter dem Tone-Mapping der
      Deferred-Kette — der Weg der schwachen Stufe: intern mit
      1/Skala rendern,
      aufs Display hochskalieren. Die WGSL spiegelt `re_render::fsr`
      (Port von AMD `ffx_fsr1.h`, MIT) Zug-fuer-Zug, Pixel-Diff-
      verifiziert, und das Qualitaetstor beweist: FSR1 schlaegt Bilinear
      gegen den nativen Frame
- [x] Desktop-Tier-Upscaling: temporaler Upscaler in Eigenbau
      (FSR2-Art) — jittertes internes HDR akkumuliert in einer
      display-grossen unjitterten RGBA32F-History zwischen Lighting und
      Tone-Mapping, YCoCg-Varianzbox-Klemme, Reprojektion nur ueber
      Velocity; die WGSL spiegelt den CPU-Kern `re_render::tupscale`
      Frame fuer Frame, und das Qualitaetstor zeigt die
      Phasen-Mittelung vor Bilinear gegen den nativen Frame.
      Hersteller-Slots (FSR2/3 · XeSS · DLSS) bleiben ehrliche
      `available()==false`-Adapter, bis eine SDK-Anbindung landet
      ([rendering.de](rendering.de.md))
- [x] Render-Graph: die Deferred-Kette (Cull → G-Buffer → Lighting →
      Post → FSR1) ist einmal als Daten deklariert (`re_render::graph`);
      der Executor in `re-wgpu` folgt dem kompilierten Plan — die
      Ausführungs-Spur beweist die Reihenfolge, die Pixel bleiben
      dieselben (alle Pixel-Diff-Tore weiter grün). Die Übergänge
      liegen dem Plan bei (auf wgpu implizit, als Daten für spätere
      explizite Backends); Textur-Aliasing folgt mit einem Target-Pool —
      die Lebensspannen sind schon berechnet
- [x] GPU-getriebener Draw-Pfad: Compute-Culling (Gribb/Hartmann-Frustum
      + Hi-Z-Okklusion) schreibt Instanz-Listen und Indirect-Draw-
      Argumente je Mesh; ein Multi-Draw arbeitet sie ab. Geplant waren
      Bindless-Arrays — wgpu 30 hat keine, darum kommt die portable
      Speichertabelle je Instanz (dokumentierte Abweichung in
      `docs/rendering.de.md`); die Hi-Z-Pyramide entsteht am Frame-Ende
      (Okklusion eine Frame spät, nie falsch verdeckt). Das
      Integrations-Gate spiegelt `re_render::gdr::cull` Zug um Zug:
      gecullte Listen und Argumente stimmen je Schublade mit dem
      CPU-Referenzbild überein, und der Getrieben-G-Buffer gleicht dem
      klassischen Kanal für Kanal (`re-wgpu/tests/gdr.rs`)

## M6 — Dynamische GI & Reflexionen ✅

- [x] Lumen-artiger Software-Raytracing-Pfad — *Kern gelandet:*
      `re_render::sdf` (analytische Distanzprimitive, Sphere-Tracing mit
      Gradientennormalen, Ein-Streuungs-Hemisphärensammlung) mit dem
      WGSL-Spiegel `sdf.wgsl` (`re_wgpu::SdfGpu`), Tap für Tap geprüft
      (`re-wgpu/tests/sdf.rs`); *live in der Deferred-Kette:* der
      genähte gemeinsame Kern (`sdf_common.wgsl`) sammelt als Pass
      `d-sdfgi` vor `d-light` (`re-wgpu/tests/sdfgi.rs`); *Backen
      gelandet:* `re_render::meshdf` backt eine Dreieckssuppe in einen
      KD-Ziegel mit konservativen Knoten-Untergrenzen (Hüllen- und
      Mittenbandschranke), darauf exakte Punkt-Dreiecks-Distanz
      (Ericsson) und beidseitige Möller–Trumbore-Treffer — der
      WGSL-Spiegel `meshdf.wgsl` (`re_wgpu::MeshDfGpu`, ein gepackter
      Feldpuffer im Downlevel-Storage-Budget) wird Tap für Tap geprüft
      (`re-wgpu/tests/meshdf.rs`) und ist auch die CPU-Referenz, gegen
      die der Hardware-RT-Zweig parität; *Weltfeld und Surface-Cache
      gelandet:* `re_render::clipmap` komponiert das globale toroidale
      Clipmap (verdoppelte Voxelkante je Level, Anker auf das feinste
      Voxel quantisiert, jeder Index durch `gi::qidx`) aus gebackenen
      Maschenquellen als konservatives Minimum je Texturel mit
      Quellennummern-Gleichstand; der Surface-Cache sammelt
      Level-0-Oberflächensonden — Richtungsbindel aus `sdf::hemi_dir`
      kommen als Datum herein, der Marsch ist Kugelverfolgung mit
      Ein-Streuungs-Emission plus Himmel; der WGSL-Spiegel
      `clipmap.wgsl` (`re_wgpu::ClipGpu`, Suchmathematik aus
      `meshdf_common.wgsl` genäht — einzige Quelle mit dem Mesh-DF-Pfad)
      wird feldweise und Zug für Zug geprüft (`re-wgpu/tests/clipmap.rs`)
- [x] Hardware-RT als optionaler Qualitätsschalter — *gelandet (M6):*
      die Crate `re-native` sammelt per `VK_KHR_ray_query` im
      Compute-Shader über ash (libvulkan zur Laufzeit geladen), mit
      vorgebauten SPIR-V-Kernen, BLAS/TLAS aus Dreieckssuppen und
      Raster-Upload per CPU-Staging in die Deferred-Kette (`d-rthw`,
      Feature `rthw`, opt-in-Tore auf RT-Adaptern, sonst *skip*); ohne
      RT-Adapter oder ohne bestellte Stufe bleiben alte Bilder bitgenau
      identisch. Siehe `docs/rendering.de.md` §3.
- [x] `re-native`-Backend für Hersteller-RT-Stacks — *gelandet (M6):*
      ash + `VK_KHR_acceleration_structure`/`VK_KHR_ray_query` hinter
      Feature `rt` (Standard aus — die CI baut ganz ohne
      Vulkan-Abhängigkeit); Sonden-, Spiegel- und Sammel-Kern leben
      dort und tragen eigene Tore (Spike + Parität gegen
      `re_render::meshdf`).
- [x] Volumetrischer Nebel & Lichtschächte (Foxel-Raster, pro Cluster per
      Compute injiziert; Niedrigauflösungs-Stufe läuft auf WebGPU) —
      *live in der Deferred-Kette:* der CPU-Kern `re_render::froxel`
      (quadratische Tiefenscheiben, Höhen-Falloff-Dichte, HG-Phase
      entlang der Kamerastrahl-Richtung) wird vom Pass `d-froxel`
      injiziert und von `d-light` Zug für Zug durchmarschiert
      (`re-wgpu/tests/froxel.rs`); Kegel-Produzenten für Lichtschächte
      injizieren auf demselben Pass (`FogSpot`, Smoothstep-Blende,
      Frame D des Tors), und ein temporaler Accumulator mischt jeden
      Frame in den Vorframe auf einem Ping-Pong-Raster
      (`accumulate`, Frames E–G — hartes Übernehmen beim Reset,
      Schacht-Geist beim Ausklingen);
      Nebel und Wolken teilen sich einen Volumetrics-Kern
      (Dichte-Injektion, ein Ray-Integrator, der temporale Accumulator),
      die Produzenten unterscheiden sich je Merkmal
- [x] Wolken als begehbares Volumen auf dem geteilten Kern (globale
      Hülle, getastete Basis + Fractal-Detail, Vorwärtsstreuung,
      Stream über `re-world`-Zellen) — keine Skybox-Bemalung, der
      Perspektivenwechsel verlangt Wolken, in die man einfliegen kann —
      *live:* `re_render::clouds` (`CloudLayer`, bitgenauer
      Gitter-Hash, Value-Noise-FBM, Bewölkungsblende) injiziert über
      `FroxelGrid::inject_with_clouds`, `cs_froxel` spiegelt Zug für
      Zug, Tor `re-wgpu/tests/clouds.rs` (Raster, Marsch,
      Himmelsaufhellung, ruhender Zweig)
- [x] Radiance Cascades als günstige GI-Stufe (Compute-only, weiche
      GI/Schatten ohne Hardware-RT, browserfähig) — 2D-Referenzkern
      `re_render::gi` (Li & Eisemann 2023): Level-Raster mit verdoppelter
      Schrittweite, Suchstrahlen enden im groben Lookup (Extinktion +
      Winkel-Mix), Update grob→fein; der WGSL-Compute-Spiegel `rc.wgsl`
      (`re_wgpu::RcGpu`) liefert dasselbe Kaskadenfeld Tap für Tap über
      Level, Richtungen und Kanäle (`re-wgpu/tests/gi.rs`). 3D-Welt-GI
      deckt der Lumen-Pfad oben ab

## M7 — Path-Tracing ✅

- [x] Progressiver Path-Tracer — CPU-Referenzkern `re_render::pt`
      (lowbias32-Ganzzahlstrom, trigonometriefreie Malley-Richtungen,
      diffuse SDF-Streuung mit Albedo-Paralleltabelle und Himmel,
      laufendes Mittel je Pass) und WGSL-Spiegel `pt.wgsl`
      (`re_wgpu::PtGpu`, näht denselben SDF-Kern wie der GI-Pfad und
      akkumuliert im Storage-Feld) — Zug für Zug über dem Tor
      `re-wgpu/tests/pt.rs` (Serien 1/3/10 Pässe, in Tiefe 1–6
      gehärtet, Szenen-Asserts für Treffer- und Streulicht; fand
      BUG-007)
- [x] Ray-Reconstruction / Entrauschen — CPU-Referenzkern `re_render::rr`
      (À-Trous-Wavelet-Kette im Bilddatenraum: fünf Stufen
      verdichteter 3×3-Kerne mit kantenvermeidenden Gewichten aus
      einem Führungs-Feld des Ersttreffers — Ort, Normale,
      Ebenabstand, Albedo — alle Gewichte rational, keine
      Transzendenten, Schwelle mit `1/sqrt(Pass)` skaliert; die
      Führung zieht ihren Jitter aus demselben Strom wie der
      Tracer-Pass, also sitzt sie exakt auf dem Bild, das sie
      entrauscht) und WGSL-Spiegel `rr.wgsl` (`re_wgpu::RrGpu`,
      Führungs- plus Stufen-Kernel mit Doppel-Puffer in zwei
      Hälften, an denselben SDF-Kern genäht) — Zug für Zug über dem
      Tor `re-wgpu/tests/rr.rs` (echter 8-Pass-Fortschritt und harte
      Zwei-Flächen-Kante; RMSE-Gewinn gegen den Langlauf in den
      Unit-Toren)
- [x] Offline- und Bake-Modi — CPU-Backofen `re_render::bake`
      (einfallende Bestrahlungsstärke auf virtuellen ebenen Feldern:
      cosine-gewichtete Primärstrahlen aus demselben
      lowbias32/Malley-Strom, Ersttreffer-Emission sonst Himmel,
      unverzerrter Schätzer `π · Mittel(L)` — zuerst direktes
      Licht) und WGSL-Spiegel `bake.wgsl` (`re_wgpu::BakeGpu`, an
      denselben SDF-Kern genäht) — Tor `re-wgpu/tests/bake.rs`; die
      Standbild-Schiene `re_render::offline`
      (Tracer-Fortschritt → optional entrauschen mit Box 2 →
      HDR-Kodierung auf dem Host) setzt die gelandeten Spiegel als
      `re_wgpu::OfflineGpu` zusammen — Tor `re-wgpu/tests/offline.rs`;
      das CLI `re-offline` schreibt deterministische Standbilder
      (PNG) und Bakes (little-endian-f32-Tripel aus dem CPU-Kern,
      plattformübergreifend bitgleich)

## M8 — Medien-Stack ✅

- [x] Audio: SFX-Event-System (`re-audio`) — Mixer-Kern: Busse,
      Sidechaining, Hall-Zonen, 3D-Räumlichkeit, Sample-Wiedergabe
      (Box A: dependency-freier DSP-Kern + stummer Backend;
      Box B: SFX-Events, cpal-Geräte-Backend, WAV-Import über hound)
- [x] Räumlicher Ausgang (Sound Box A): Mixer-Layouts — Stereo
      (Default, bitgleich wie zuvor), binaurale Kopfhörer-Panung
      (ILD + ITD + Kopfschatten je Stimme), 5.1-Bett mit
      VBAP-Punktortung und 2D-FOA-Ambisonik (Kodierung + ein
      druck-anpassender Stereo-Decoder); alles reine deterministische
      CPU-Gesetze in `re-audio::out`, headless über den stummen
      Backend geprüft
- [x] Immersive/proprietäre Ausgabe Box A (Engine-Naht, `re-audio`):
      Objekt-Stimmen (`VoiceCmd.object`) rendern weiterhin bitgleich
      aufs Bett und zeichnen über den `ObjectTap` eine trockene
      Mono-Spur mit Positions-Metadaten mit (rahmen-budgetierter
      Ring, Überlauf mitgezählt — Doktrin wie `VoiceStream`); das
      offene, vollständig dokumentierte REOF-Objektstrom-Format ist
      der Vertrag, den private Atmos/DTS:X-Encoder (NDA, out-of-tree)
      konsumieren; `SinkCaps` + `route_reverb` sind die
      Fähigkeitsweiche — ein EAX-fähiges Sink bekommt das
      `EaxPreset` übergeben (Hardware-/Treiber-DSP), sonst leitet
      die offene Kette daraus `rt60` ab. Ein Tor beweist, dass das
      Bett bei laufendem Zapfhahn bitgleich bleibt
- [x] Immersive/proprietäre Ausgabe Box B (Austausch, in-tree):
      BWF-Träger (`re-audio::bwf`) bettet den REOF-Objektstrom als
      `reof`-Chunk ein — gewöhnliche WAV-Leser sehen trotzdem nur
      das Bett; dazu eine optionale verlustfreie FLAC-Liefer-Schiene
      hinter Feature `flac` (System-libFLAC über einen winzigen
      C-Helfer; standardmäßig aus, der Kern bleibt dependency-frei).
      Die OpenAL-Soft-EAX/EFX-Brücke bleibt Adapter out-of-tree nach
      dem privaten NDA-Backend-Muster
- [x] KI-Stimmen-Streaming-Quelle (Sound Box B): `VoiceStream` — ein
      erzeuger-gefütterter Mono-Ring mit monotoner Schreibkante
      (Überhang wird verworfen und gezählt, nie überholt er den
      Hörer), den der Mixer als Stimme abtastet; Unterläufe warten
      stumm statt zu sterben, und ein Satz endet, wenn der Erzeuger
      `end` signalisiert und der Leser die Kante abgearbeitet hat.
      Ein vorab gefütterter Strom rendert bitgleich zu denselben
      Daten als Sample, in jedem Layout. `VoiceEngine` ist der
      Provider-Vertrag (ADR-0004: der Engine-Kern wählt selbst
      keinen Endpunkt), `BufferEngine` eine deterministische lokale
      Referenz, `VoiceFeed` die Chunk→Ring-Pumpe; die M11-Stimmen-
      Box baut darauf
- [x] VFX-Effekt-Kern (`re-vfx`) — deterministische CPU-Teilchen-
      Simulation (SoA-Pool pro Platz, fester Schrittablauf),
      Effekt-Graphen, die zu Modul-Ketten kompilieren: Emittenten (Rate/Burst,
      Streukegel, Tempo- & Lebensbereiche), Schwerkraft, Dämpfung,
      Wirbel um die Weltachse, Lebens-Gradienten für Farbe & Größe,
      Splitmix64-Zufall beim Spawn, hartes Teilchen-Budget
      (Box A: CPU-Paritätskern gelandet; Box B: GPU-Andockung
      gelandet — der Splat-Kern `re-vfx::raster` ist die Wahrheit,
      `re_wgpu::fx::FxGpu` spiegelt die Billboard-Charge aus dem
      Instanz-Puffer pixelgenau, und die optionale hardware-blendende
      Overlay-Schnellstraße (`overlay_hw`: instanzierte Quads, additiv
      One/One auf `Rgba16Float`) verifiziert gegen dieselbe Referenz
      im weiteren Halbformat-Band; Box C im Kern gelandet —
      Effekt-Graph als Serde-Dokument mit Ketten-Compiler,
      Kurven-Gradienten bitgleich zwischen zwei Stützstellen; das
      Graph-Panel des Editors bleibt eine eigene Roadmap-Zeile)
- [x] Physik-Kern (`re-physics`) — starre Körper (Kugeln, Quader,
      Ebenen), Zwei-Pass-Sequenzimpuls-Löser (Geschwindigkeitspass
      mit Warmlauf-Impulsen und Reibungskegeln, Baumgarte-
      Positionspass auf Pseudo-Tempi), Schlaf/Wachen, bitgenaues
      Replay auf gleichem Build
      (Box A: ehrliche i<j-Broadphase; Box B: SAP/Gitter-Broadphase,
      ECS-Transform-Sync, kinematische Ragdoll-Charaktere,
      Fahrzeug-Raycast-Räder; Box C: Gelenke und Dämpfer)
- [x] Animation Box A (CPU-Pose-Kern, `re-core::anim`): Clip→Pose-
      Auswertung (absolute und bind-relative Kanäle, Schlaufen-
      Wicklung), Pose-Blends mit kürzbogen-normalisiertem Lerp,
      Override-Ebenen mit Gelenkmasken, ein feste-Schritt-`Animator`
      mit Querschritten und Inverse-Kinematik per CCD — ohne acos,
      nur Wurzeln und Kreuzprodukte; die Auswertung bleibt reine
      Funktion aus (Skelett, Clip-Bibliothek,
      Animator-Zustand) — die Scrub- und Offline-Render-Voraussetzung
      aus `cinema.de.md`
- [x] Animation Box B: ECS-Pose-System (`re-world::pose`) +
      GPU-Skinning: `PoseRig`-Komponenten (Skelett-Instanz,
      `Animator`, Qualitätsstufe) rechnet der `Schedule` Frame für
      Frame auf Bone-Space-Matrizen (`global · inverse(bind)`);
      `blend_bone` ist der CPU-Referenzkern, den der WGSL-
      Vorwärtsshader Zug um Zug spiegelt — JOINTS/WEIGHTS-
      Vertex-Slots, ein 64-Bone-Uniform-Block, und unhäutete
      Batches binden den Identitäts-Block mit `n = 0`, ihr Bild
      bleibt bitgleich wie zuvor. Stufen-Routing nach
      `rendering.de.md` §8: die Zustandsmaschine läuft in allen
      Stufen im gemeinsamen Takt, `T2`-Instanzen schreiben keine
      Bones mehr und zeichnen die Billboard-Route. llvmpipe-
      Paritätstore beweisen GPU-Pixel gegen den CPU-Kern
- [x] Animation-Box-B-Folge Deferred-Häutung: Der
      Deferred-Geometrie-Pass und beide Schattenpässe teilen sich
      einen `vs_geometry`, darum wirft gehäutete Geometrie jetzt
      auch gehäutete Schatten — dieselbe Zug-um-Zug-Spiegelung von
      `blend_bone` wie im Vorwärtspfad, JOINTS/WEIGHTS-Slots auf
      dem geteilten 56-Byte-Vertex, ein Batch-Bone-Uniform in einer
      eigenen Bind-Gruppe (`g2`), und unhäutete Batches binden
      denselben Identitäts-Block mit `n = 0`, ihr Bild bleibt
      bitgleich. Der getriebene Modus (GDR) fällt auf den
      klassischen Zeichenzweig zurück, sobald ein Batch Bones trägt
      — die Instanz-Tabelle hat noch keine Bone-Slots, also zeichnet
      eine Häutung ehrlich statt still die Bind-Pose zu halten.
      llvmpipe-Paritätstore: Depth-Buffer- und Schattenkarten-Sonden
      gegen den CPU-Kern, dazu Vorwärts-/Deferred-Übereinstimmung
      auf denselben Pixeln
- [x] Szenen-Viewport-Box & Editor-Häutung (Animation-Box-B-Folge):
      `re-editor::scene_view` traversiert das geladene Projekt —
      Mesh-Knoten, TileMap-Zellen, gehäutete Geometrie — zu
      Draw-Batches, die der Editor-Viewport neben Terrain und HLOD
      malt. `AnimDoc` bekam die Szenen-Bindung: Der Import einer
      Projekt-Animation kopiert Skelett und Clip ins Dokument und
      speist die Pose direkt in `DrawBatch.bones`, damit läuft
      glTF-importierte Haut zur Timeline-Zeit — derselbe
      `PoseSystem`-Weg wie in der ECS, und ein Tor vergleicht
      Registry-Bones Zug um Zug mit dem direkten Kernaufruf.
      llvmpipe-Viewport-Tore häuten ein Projekt-Viereck an den vom
      CPU-Kern vorausgerechneten Ort durch den echten Shader; das
      Timeline-Panel des `anim`-Presets zeigt eine Szenen-Zeile
      (Bindung per Klick, Lösen-Knopf), `anim.tick` taktet die
      Wiedergabe im Editor-Rahmen, und `--scene <Datei>` plus
      `--scene-time <t>` laden Projekt oder Modell beim Start für
      Beweis-Screenshots. Ein leeres Projekt lässt das
      Viewport-Bild bitgleich, die Bone-Klemme entspricht dem
      64-Bone-Limit des Shaders
- [x] Animation Box C: Timeline- & Kurven-Panel im Editor — das
      `anim`-Preset dockt ein Timeline-Panel, dessen Scrubbing über
      `anim.*`-Capabilities läuft (ADR-0001): Eine Vorführ-Puppe und
      eine Clip-Bibliothek leben in einem `AnimDoc`, jeder Eingriff
      (Seek, Step, Taste setzen/einfangen/löschen, Kurven-Abtastung,
      Speichern/Laden) ist eine Capability, und der Lineal-Klick
      scrubbt bitgenau wie der direkte Aufruf des reinen Auswerters —
      das Paritätstor beweist, dass Registry-Weg und Kern-Weg an
      jedem abgetasteten Zeitpunkt übereinstimmen. Kurven sind Poly-
      linien über `Channel::sample`, nie eine zweite
      Interpolations-Implementierung; das Panel bietet die volle
      Editier-Fläche, auf der der Sequencer-Box aufbauen kann

## M9 — Online: die Go-Seite ✅

- [x] Netcode-Dienst (Go) mit serverseitigem Interest-Management
      (`services/netd`: deterministisches Interest-Gesetz,
      `WBN1`/`WBD1`-Leitungsformat, JSONL-Steuerung und UDP-Frame-
      Ebene — ADR-0006, docs/netcode.de.md; Golden-Fixtures nageln
      das Byte-Format für den Rust-Spiegel fest)
- [x] Dedicated Server (`crates/re-net`: gespiegelter Leitungs-Codec,
      UDP-Frame-Ebene, Interest-Gesetz, Kunden-Ansicht und
      Hub-Gastgeber — nur Standardbibliothek, über sprachübergreifende
      Golden-Fixtures byte-identisch zu `netd` — plus der kopflose
      `re-dedicated`-Bin; End-zu-End-Tore treiben einen echten
      Rust-Kunden gegen einen echten `netd`-Prozess, CI-Job
      `e2e-netcode`)
- [x] Buildfarm & Launcher-Werkzeuge (`services/buildkit`:
      deterministische Manifest/Plan/Prüf/Diff-JSONL auf dem
      Asset-Cache — nur Standardbibliothek, offline;
      docs/buildfarm.de.md)
- [x] WebGPU-Web-Build der Runtime (`web`-Feature in `re-wgpu`,
      `web-demo`-Bin auf wasm32-unknown-unknown, Trunk-Bündel unter
      `web/`, CI-Job `web` — siehe `docs/web.de.md`)
- [x] Browser-Pixelbeweis des Web-Baus (CI-Job `web-pixel-proof`:
      ein Headless-Chrome mit Software-GPU (SwiftShader) malt das
      Bündel, das Console-Log beweist den Boot und `tools/webproof`
      misst gemalte Geometrie — PNG und Log bleiben als Artefakte.
      Der erste grüne Lauf bewies den ehrlichen Fallback: headless
      gab es keinen WebGPU-Adapter, darum bootete die Runtime „über
      webgl" und malte 45,9 % Szenen-Pixel; docs/web.de.md)

## M10 — Konsolen & Release ✅

- [x] Port-Vertrag für die offenen Traits (gelandet 2026-12-13:
      [console-porting](console-porting.de.md)) — jede Naht, an die
      ein Vendor-Modul andockt, ist benannt: `PlatformApi`/`App` mit
      `Headless` und dem winit-Modul als Referenz, `GfxBackend` mit
      der wgpu-Implementierung und der CPU-Referenz als Pixel-Tor,
      der Audio-Mischer mit `Silent`/cpal-Backends, `re-pack`-
      Speicher und der `re-net`-UDP-Vertrag; dazu die opt-in
      Feature-Schalter, die Lader aus einem Konsolen-Build
      fernhalten, und die Tor-Leiter, auf der ein Port grün bleibt
      (headlose Suiten, Registry-Audit, Determinismus-Beweise,
      Bild-Beweis nach der Web-Vorlage). Das NDA-pflichtige Andocken
      selbst (SDK-Aufrufe in einem Modul, das gegen diese Traits
      gebaut wird, TRC-Checklisten, Kit-Ablieferung) ist und bleibt
      stehende Pflicht des jeweiligen NDA-Inhabers im privaten Repo —
      nach Branchenmuster external, keine Check-Box dieses
      Meilensteins mehr (README Konsolen;
      [ADR-0005](adr/0005-primary-target-desktop.de.md))
- [x] Zertifizierungs-Helfer, Veröffentlichungs-Pipeline (`re-pack`-
      Seite: gesiegelte Pakete — `.rpak` + Seitenwagen-Manifest im
      buildkit-Vertrag, das `buildkit verify` unverändert akzeptiert;
      `release.toml`-Auslage mit Namens-/Semver-Toren, `release.info`
      und `launcher.manifest.jsonl`; `doctor`-Prüfung auf UTF-8,
      Pfad-Lecks und Manifest-Ehrlichkeit; docs/packagefs.de.md. Der
      NDA-pflichtige Teil — TRC-Checklisten, Kit-Ablieferung — bleibt
      bei den privaten SDK-Backends)
- [x] Paket-Dateisystem: mountbare komprimierte Spieldaten-Archive
      (MPQE/.pak-Art) — pro Datei oder Block mit Zstd, Suchtabellen
      für Zufallslesen, Patches als Overlay-Archive (`crates/re-pack`:
      Format `RPAK1` — Seek-Tabelle mit SHA-256 je Datei,
      Bereichslesungen die nur berührte Blöcke entpacken,
      Overlay-Mounts, Goldene-Bytes-Tore; Werkzeug `re-pack` mit
      create/list/extract/verify/patch; docs/packagefs.de.md)

## M11 — KI-nativer Editor: UE5-Breite, Plugin-Offenheit ✅

*Der Editor dieser Engine ist von Tag eins für zwei Arten von Nutzern
gebaut: den Menschen am Viewport und die Agentin am Registry. Ziel ist
die funktionale Breite des UE5-Editors — Landscape, Sequencer, VFX,
Audio, visuelle Skripte, Profiling — realisiert als Plugins auf einer
einzigen Capability-Registry ([ki-integration](ki-integration.de.md)):
Jedes Fenster, das ein Mensch öffnen kann, ist ein Werkzeug, das die KI
aufrufen kann — und ein Satz ersetzt hundert Klicks.*

**Fundament**

- [x] Plugin-Architektur: Engine- und Editor-Funktionen erscheinen als
      Plugins auf einer stabilen Erweiterungs-API (Panels, Importer,
      ECS-Systeme, Render-Pässe, Registry-Werkzeuge); dynamisches Laden,
      versioniert, fremde Plugins sandboxed (natives `.so` oder Wasm)
      — entschieden in [ADR-0007](adr/0007-plugin-architecture.de.md);
      Stufe 1 gelandet (Naht, statische Stufen-1-Plugins für VFX und
      Animation, API-Versionsvertrag); Stufe 2 natives dynamisches
      Laden gelandet als Opt-in-Feature `dynamic`
      (`re-plugin::dynamic`-Lader mit Versions-Handshake und
      Stufen-Wache, Türen `plugin.load` und `plugin.list`, `--plugin`
      im Audit-Kanal, Beispiel-`cdylib` `re-plugin-hello`); Stufe 3,
      die sandboxed Dritte-Stufe, gelandet als Opt-in-Feature `wasm`
      (`re-plugin::wasm`-Sandkasten auf Wasmtime: Treibstoff-Budget je
      Anruf, Größen- und Speicher-Kappen, eine Log-Brücke — kein
      Dateisystem, kein Netz; Gäste melden keine Türen an; die immer
      angemeldeten Türen `plugin.wasm.*` sagen ohne Feature ehrlich ab;
      `--wasm-plugin` im Audit-Kanal)
- [x] Regel der doppelten Adressierbarkeit: keine Editor-Funktion ohne
      Registry-Werkzeug; die UI ist Kunde derselben Werkzeuge
      (undo-sicher, von der Agentin stapelbar) — maschinengeprüftes
      Audit gemäß [ADR-0007](adr/0007-plugin-architecture.de.md), das
      über `editor.registry.audit` / `re-editor --registry-audit` in
      der CI greift
- [x] Skripting-Ebene: eingebettete Skriptsprache (z. B. Lua oder
      Rust-Hot-Load) für Spiellogik und Editor-Automatisierung, ebenso
      als Werkzeuge exponiert — entschieden als Lua auf der
      Capability-Naht in [ADR-0008](adr/0008-scripting-layer.de.md);
      ausgeliefert als Crate `re-script` (vendored Lua 5.4, eine Tür
      `editor.call`, abgespeckte Standardbibliothek,
      Instructionen-Haekchen als Todesklinge) und im Editor verdrahtet
      als Plugin `re-script-stufe` mit `script.run`, `script.run_file`
      und dem Panel `script`

**Editor-Breite (je Punkt: UI-Panel + Registry-Werkzeuge + Plugin)**

- [x] Level-Editor: Snapping und modulare Baukasten-Montage sind mit dem
      `re-level`-Plugin der Stufe 1 geliefert — `level.*`-Werkzeuge
      (Raster, undo-sicheres Transform-Setzen/Schieben, Duplizieren und
      Reihe mit Gier-Schritt, Löschen mit Componenten-Snapshot) plus ein
      `level`-Panel; die räumliche Auswahl kam als `level.pick` /
      `level.pick.rect` (Strahl gegen achsparallele `PickBox`-Hüllen,
      CPU-Kern — Hüllen über die allgemeine Tür `ecs.entity.set` setzbar);
      Durchklick-Picking und ein Schiebe-Gizmo sitzen jetzt im Viewport
      selbst: Das Fenster spiegelt seine Flugkamera jeden Takt in den
      geteilten Editor-Zustand (Kamera-Bewegungen der Agentin gewinnen),
      ein simpler Klick wirft denselben `level.pick`-Strahl wie die
      Konsole, und das Ziehen an einem farbigen Arm committet
      `level.gizmo.drag` — ein Undo-Eintrag, rastengenau, derselbe
      CPU-Kern bis aufs Bit
- [x] Rotations- und Skala-Gizmo: Drei projizierte Ringe drehen (Rechte-
      Hand-Winkel aus zwei Pixelstrahlen, `winkel_um_achse`) und die
      Arme wachsen (`faktor_entlang_achse`, der Achsenebenen-Quotient) —
      committet als `level.gizmo.rotate` (rastert auf das Rotations-
      raster) und `level.gizmo.scale` (Faktor auf 0,05 gerastet,
      begrenzt auf [0,01..100], Hebel-Skalierung der Lagen um den
      Anker), jeder Zug ein Undo-Eintrag durch dieselbe Kommando-Naht;
      das Fenster schaltet die Gizmo-Art per G um und zeigt
      Schiebe-/Dreh-/Skala-Vorschau live
- [x] Terrain-Editor (erste Scheibe): Panel `terrain` und
      `terrain.*`-Werkzeuge entwerfen eine Höhentabelle über der
      XZ-Ebene — undo-sichere Anlege-/Füll-/Pinsel-/Einebnen-Edits, ein
      deterministischer CPU-Value-Noise-Kern (fester Hash,
      Smootherstep-Blende, fBm-Oktaven: gleicher Seed, gleiche
      Landschaft, das PCG-Versprechen), eine Höhenabfrage, verlustfreies
      Speichern/Laden und eine Panel-Miniaturkarte des Reliefs
- [x] Landscape-Malen & Streuen: Farblayer tragen je eine Farbe und
      eine Dichte pro Stützpunkt; ein Pinsel mit quadratischem Falloff
      editiert sie undo-sicher, die Mischvorschau legt sichtbare Layer
      auf weißem Grund mit `c + (farbe - c) * dichte` übereinander —
      dieselbe Formel wie die Material-Mischung. PCG-artige
      Streuregeln (Höhenband, Neigungsgrenze, Same je Regel,
      Skala-Streuung) senken sich deterministisch auf die bilineare
      Höhenfläche
- [x] Landscape-Vermaschung: Das Fenster spiegelt das Terrain-Dokument
      als Viewport-Mesh — `gelaende_mesh` vernetzt das Relief (zwei
      Dreiecke je Zelle, Normalen aus zentralen Differenzen, UVs auf
      Texel-Mitten), `gelaende_textur` bäckt die gemischten Farblayer
      in ein sRGB-Farbblatt, das das Mesh abzastet, und `streu_buendel`
      fasert Streupunkte zu einem Blatt-Mesh je Regel; `terrain.mesh`
      meldet genau die Zahlen, die der Renderer zeichnet, und ein
      FNV-Dokumentstempel baut den Spiegel nur bei sichtbarer Änderung
- [x] Material-Editor: Panel `material` und `material.*`-Werkzeuge
      editieren (undo-sicher) einen Knoten-Graphen — Farb-/Zahl-
      Konstanten, Multiplikation, Mischung mit verknüpften oder
      konstanten Eingängen, vier Kanal-Ausgänge; ein deterministischer
      CPU-Interpreter wertet ihn aus, mit ehrlichen Zyklus- und
      Typfehlern, und ein Generator kompiliert ihn zu einem byte-treuen
      WGSL-Variant: Das Programm spiegelt exakt die Interpreter-
      Formeln, nicht WGSLs `mix`
- [x] Material-Bindung: die Viewport-Pipeline zeichnet Kompilate —
      das Backend setzt das WGSL-Programm des Dokuments zwischen
      Shader-Marken und hält Varianten pro Programmstempel bereit;
      solange ein Graph gebunden ist, reitet jeder leuchtende
      Mesh-Batch auf ihm (Sprites bleiben unlit), ein leerer oder
      ungültiger Graph löst die Bindung, und ungebundenes Rendering
      bleibt bitgleich zur Basis-Pipeline
- [x] Material-Textur-Eingänge: ein `textur`-Knoten tappt die
      Batch-Albedo am Oberflächen-uv (weiß, wenn der Batch keine
      Textur trägt), ein `kanal`-Knoten zapft eine Komponente als
      Zahl ab; der CPU-Kern spiegelt die Sampler-Regel — linear auf
      Mip 0, Kachel-Wrap über die Naht (Repeat, Mip-Mischung und
      Anisotropie bleiben seit M16 Kiste 5 Hardware),
      sRGB-linearisiert — über eine Abtastvorlage und verweigert
      ohne sie ehrlich
- [x] Sequencer: Spuren für Kamera, Animation, Effekt und Eigenschaften
      sind als `re-seq`-Plugin der Stufe 1 geliefert — `seq.*`-Werkzeuge
      editieren Spuren und Keys undo-sicher von Hand oder aus einer
      schlanken Text-Rezeptur, ein CPU-Kern tastet linear interpolierte
      Werte und Stufenschalter ab, und `seq.apply` treibt Editor-Kamera,
      Animations-Doc, Entity-Transforms und die VFX-Vorschau; Audio-
      Spuren sind als Stufenschalter (`ereignis <name> an|aus`) da und
      starten/stoppen lebende `re-audio`-Ereignisse auf dem geteilten
      Editor-Mischer
- [x] VFX-Editor auf `re-vfx`-Graphen — das Panel `vfx` dockt im neuen
      Preset `vfx`: Knoten-Kästen mit Kanten als Ellbogen-Züge,
      Knöpfe zum Anlegen/Prüfen/Abspielen/Stoppen/Speichern,
      Vorschau-Loop mit festem Takt; jede Aktion ist eine
      `vfx.*`-Capability (Agentin & MCP teilen denselben Weg),
      Dokumente wandern verlustfrei durch die Workspace-Sandbox
- [x] Audio-Editor auf `re-audio`-Events — Panel `audio` und
      `audio.*`-Werkzeuge (Busse, undo-sichere Klang-Ereignisse,
      deterministische Sinus-/Sweep-/Rausch-Synthese, Offline-Mix mit
      Peak/RMS, Live-Wiedergabe auf virtueller Uhr, WAV-Ausgabe) sind
      geliefert
- [x] Navigationswerkzeuge: Panel `nav` und `nav.*`-Werkzeuge entwerfen
      ein Begehbarkeits-Raster über der XZ-Ebene — undo-sichere
      Block-/Auflös-Rechtecke, Kollisions-Hüllen der Welt als
      Hindernisse (`nav.build.world`) und ein deterministischer
      A*-Kern (Ganzzahl-Kosten, keine Eckensprünge,
      Sichtlinien-Glättung) mit verlustfreiem Speichern/Laden; dem
      Pfad folgen landete als Verhaltens-Weltanbindung —
      `behavior.tick` läuft einer gebundenen Entity entlang der
      geplanten Raster-Pfade nach
- [x] Navmesh-Backen (Rest): 3D-Hinderungsvolumina (AABBs, deren
      XZ-Fußspur das Raster nur sperrt, wenn sie den Läuferstreifen
      [0, Gehhöhe] schneiden) und Sprunglinks (zusätzliche A*-Kanten
      über Mauern hinweg, Ganzzahl-Kosten 14 je Tschebycheff-Zelle,
      damit die Octile-Heuristik zulässig bleibt) sitzen jetzt über
      dem 2D-Begehbarkeits-Raster — die manuelle Blockliste bleibt
      eigene Schicht, Editier-Werkzeuge brennen Fremdsperrungen nie
      ein, und alte Nav-Dateien laden per Serde-Default unverändert
- [x] Verhaltensgraph-Editor: `behavior.*`-Werkzeuge und das Panel
      `behavior` entwerfen endliche Zustandsmaschinen (Zustände,
      Eintrittswirkungen, überwachte Übergänge, ein benanntes
      Zahlen-Blackboard) als Dokument über die `re-plugin`-Naht —
      undo-sichere Editen plus ein deterministischer CPU-Simulator
      (`reset`/`step`/`run`, Wiedergabe ohne Historie); die
      Weltanbindung (`behavior.bind`/`go`/`tick`) läuft jetzt eine
      reale Entity entlang des Navigations-Rasters, und ein Zustand
      steuert sie über die Blackboard-Werte `ziel_x`/`ziel_z` — die
      Ausspielung von Spiellogik bleibt offen
- [x] Profiler & Frame-Debugger auf der Render-/GPU-Telemetrie: die
      CPU-Seite ist ausgeliefert (`prof.*` — rollender Frame-Zeit-Ring,
      benannte Abschnitte, ein Live-Panel, Hauptschleifen-Messung;
      Laufzeit-Telemetrie, nie Historie); auf der GPU-Seite tragen
      jetzt Szenen-Pass und UI-Overlay wgpu-Timestamp-Queries — die
      aufgelösten Ticks wandern als `gpu:szene`/`gpu:overlay` einen
      Frame nachhängend durch die `prof.section`-Tür, und Treiber ohne
      `TIMESTAMP_QUERY` schweigen ehrlich (bitgleiches Rendering,
      keine Queries abgesetzt)

**KI-Inhaltspipelines (Provider hinter Traits, Ergebnisse werden
normale Assets — der Simulationskern bleibt deterministisch)**

- [x] KI-Sound: prompt-gesteuerte Erzeugung von Effekten und Musik,
      an das Schallereignissystem angeschlossen — `audio.ai.generate`/
      `audio.ai.music` fragen den einen Provider nach einem strengen
      JSON-Synthese-Patch (dieselben Schranken wie `audio.event.add`),
      angenommen als undo-sichere Ereignisse; Agentin und die
      KI-Zeile des Panels gehen durch genau diese Türen, und die
      bestehenden Sequenzer-Audiokeys setzen sie auf die Timeline
- [x] KI-Stimmen: NPC-Dialog zur Laufzeit über LLM-Provider mit
      Budget- und Sicherheitsebene, TTS für die Stimme, Lip-Sync als
      Animation gebacken — geliefert als Plugin `re-voice-editor` auf
      einer Kern-Naht (offline Referenzkern; opt-in http-Endpunkt
      `/v1/audio/speech` über denselben std-eigenen Transport wie die
      Agentin): Türen `voice.kernel`, `voice.config`, `voice.say`
      (Material strömt durch die M8-`VoiceStream`-Mischerschiene),
      `voice.lipsync` (Energiekurve, als JSON sicherbar), `voice.bake`
      (Mundrotationen direkt in Animations-Clip-Kanäle) und
      `voice.dialogue` (das Modell schreibt den Satz hinter einem
      JSON-Vertrag, Steuerzeichen gefiltert, Zeichen-Budget); die
      Aufnahme-zu-Aufnahme-Wandlung dockt durch die Tür `voice.convert`
      an `StimmKern::wandle` an — beide Kerne sagen sie ehrlich ab,
      bis ein Konversions-Endpunkt gesetzt ist)
- [x] Ton am Gerät: echtes Hören hinter dem Opt-in-Feature `sound`
      (cpals `device`-Backend in `re-audio`) — Türen `audio.geraet.an`/
      `audio.geraet.aus`, und `audio.tick` meldet den Hörstatus; der
      Fenstertakt lässt die Audio-Uhr pro Frame laufen, damit Wiedergabe
      im Editor wirklich klingt. Das Gerät lebt auf einem eigenen
      Tonfaden (cpals Strom ist bewusst `!Send`), der Mischer wird über
      eine Sperre geteilt: Maus, Agentin und Lautsprecher hoeren eine
      Wahrheit. Ohne Feature oder Gerät bleibt die klare Absage und der
      stumme Beweispfad unverletzt.
- [x] Assistent im Editor: `agent.run` treibt den In-Process-Agenten
      über einen Std-only-HTTP-Transport (Ollama und jeder
      OpenAI-kompatible Endpunkt, auch llama.cpps Server; TLS und
      Streaming werden ehrlich abgelehnt, Anthropics Transport steht
      aus) — Werkzeuge laufen durch genau die Registry, die auch der
      MCP-Export bedient, unter dem Box-AF-Budget und mit einem
      Freigabe-Hook, der ohne ausdrückliche Genehmigung jeden
      Werkzeugruf blockt
- [x] Zentrale Einstell-Fenster: genau zwei — eines für die Engine
      (allgemeine Felder, persistiert in einer Engine-Datei, plus die
      eine Provider-Einstellung; Boot-Reihenfolge: Datei, dann
      Umgebung als Überschreibung) und eines fürs Projekt (Felder, die im
      .wbproj mitwandern und es dirty machen). Jede Schraube ist eine
      Registry-Tür — `engine.cfg.*`, `project.cfg.*`, `settings.window` —
      geteilt von Maus, Konsole, MCP und Agentin; die Fenster sind
      Overlays, die nur eine geöffnete Tür zeigt
- [x] Sprachsteuerung: die Mikrofon-Box `re-mikro-editor` ist gelandet
      (cpal-Aufnahme auf eigenem Mikrofonfaden, Türen immer
      registriert und ohne Feature `sound` ehrlich absagend) — Geräte
      nennen, Aufnahme starten/stoppen, WAV in die Workspace;
      `mikro.hear` übersetzt die Aufnahme (oder eine beliebige
      Workspace-WAV, darum läuft es auch ohne Mikrofon) über den
      Provider-Endpunkt `/v1/audio/transcriptions` und liefert den
      Text in dieselbe Werkzeug-Registry, die der Assistent bedient —
      Objekte per Zuruf platzieren, bauen und bearbeiten; ein
      Konversions-Endpunkt für `voice.convert` und ein Weckwort-Lauf
      bleiben als Folgearbeit
- [x] Generierungs-Telemetrie: jeder Registry-Schlag und jede
      Provider-Runde wird in einer Lauf-Zelle gemessen und gebucht;
      `telemetry.get/reset/policy` berichten, nullen und deckeln sie —
      über dem Deckel wird abgelehnt, bevor die Tür läuft, und die
      Telemetrie-Türen bleiben deckelfrei, damit ein erschöpfter Lauf
      sich noch prüfen und zurücksetzen kann

## M12 — Prozedurale Welten (Runtime + Editor) ✅

*Rising World und Minecraft haben gezeigt: Spieler akzeptieren eine
generierte Welt als das Spiel selbst. Der deterministische Headless-
Kern (`re-world`) ist genau dafür gebaut — mit einer Designregel aus
dem Produkt: **die Autoren-Beschreibung ist der Input, der Seed wird
aus ihr abgeleitet** (Hash des Parameter-Dokuments), nie umgekehrt.
Kein Seed-Glücksspiel.*

- [x] Beschreibung zuerst: die Autorin definiert Absicht — Biome-
      Karten als Control-Bitmaps (reservierter Wurzel-Schlüssel
      `karten`, mit ehrlichen Kappen geprüft), Dichte-Rezepte
      („dieser Kartenwert setzt mit Faktor X, sonst Y“),
      Feature-Regeln („Fluss vom Gebirge zum südlichen Meer“ — als
      fließende Spline unter M14, nicht als Zellpfad). Der Seed wird
      *abgeleitet*: deterministischer Hash des kanonischen
      Parameter-Dokuments, die Welt-ID ist eine Content-Adresse.
      Varianten = gezählter Hash-Suffix („zehn ähnliche“).
      Hash-Namensräume je Layer: wer eine Sektion ändert, würfelt nur
      deren Zufallsstrom neu — der Rest der Welt bleibt identisch.
      Gezielte Änderungen wirken wie Inpainting in der
      Bildgenerierung: die Control-Bitmaps sind die Maske — eine
      Schicht, die eine Karte referenziert (`karte`, Blend-Rand
      `marge`, `dichte_rezete`/`sonst_faktor`), hängt ihren
      Kapitel-Keim an den Stempel der Kartenregion, die ihr Kapitel
      liest; eine gemalte Zelle würfelt also genau die Kapitel neu,
      deren Keim sie liest (plus Rand), und lässt alle anderen
      keimgleich ruhen — `pcg.inpaint` beweist das in einem
      Keim-Fenster, `pcg.karte`/`pcg.wert` melden eine Karte und
      sampeln sie an Weltkoordinaten, und der goldenen Stempel ohne
      Karte nagelt fest, dass die Saat-Ableitung ohne Karte
      byte-identisch bleibt. Die Spline-Feature-Regeln selbst landen
      unter M14
- [x] Deterministischer Generator-Kern: Noise-Felder und
      Regelauswertung auf den abgeleiteten Strömen —
      plattformübergreifend reproduzierbar, im Multiplayer wandert die
      Beschreibung (oder ihr Hash) statt Geometrie
      (`pcg.feld` sampelt den geteilten Terrain-Rauschkern an
      Weltkoordinaten auf dem abgeleiteten Schicht-Keim; `pcg.chip`
      wertet eine Dichte-Regel als Ablehnungsprobe mit festem Budget
      auf dem Schichtstrom aus — Namespace pro Kapitel, Nachbarn
      rühren sich nicht an; Punkte auf Viertelmillimeter gequantelt
      plus Inhaltsstempel: gleiche Beschreibung, gleicher Stempel auf
      jeder Maschine; nur IEEE-Arithmetik ohne Transzendente, ein
      goldener Stempel nagelt den Beweis über Plattformen fest,
      Tür-Parität ist getestet)
- [x] Runtime-Chunk-Generierung: der Streamer behandelt generierte
      Zellen wie Datei-Zellen (derselbe `CellSource`-Trait) —
      unendliche Terrain unter den bestehenden Budget-, Tier- und
      HLOD-Regeln (`pcg.zelle` meldet eine generierte Clipmap-Zelle:
      grobe Stufen fuegen ihre Unterkapitel deterministisch zusammen,
      eine Basiszelle meldet exakt die Punkte von `pcg.chip`
      (wortgleich getestet), und das
      Inpainting-Versprechen wandert mit — eine Zelle wuerfelt nur,
      wenn eine Karten-Aenderung ihre Lesezone trifft; `pcg.stream`
      geht Clipmap und Streamer Rahmen fuer Rahmen und beweist mit
      seinem Wiederholungsbein (`wiederholung_gleich`): eine
      Beschreibung, ein Ereignisprotokoll — inklusive Laden,
      Verdraengungen und LRU-Opferreihenfolge)
- [x] PCG-Graphen als ECS-Schedules: Generatoren-Knotenketten
      (Wurzel-Schluessel `graphen` — Streuung, Biome-Regeln,
      WFC-artige Tile-Assemblierung), die der Kernel zu einem echten
      `re_ecs::Schedule` compiliert: ein System je Knoten, feste
      Einfuegereihenfolge; `pcg.graph` authored und beweist die
      Bauart (`eingang` zeigt nur auf fruehere Knoten — Zyklen sind
      nach Bauart unmöglich), `pcg.erzeuge` faehrt ein Kapitel;
      ein nackter Streu-Graph meldet exakt die Punkte und den Stempel
      von `pcg.chip` (wortgleich getestet), Biom-Knoten filtern und
      taufen nach Kartenwert, Kachel-Knoten kollabieren ohne
      Backtracking und melden Widersprueche ehrlich; das
      Wiederholungsbein (`wiederholung_gleich`) beweist: eine
      Beschreibung, ein Ergebnis — derselbe Schedule laeuft im Spiel
      und hinter der Registry-Tuer (doppelte Adressierbarkeit: jeder
      Generator ist ein Registry-Tool)
- [x] Erzeugen → Nachbearbeiten: Hand-Edits bleiben als Deltas über
      der generierten Basis liegen (reservierter Wurzel-Schluessel
      `uebermalt` — pro Schicht, in Weltkoordinaten: einen benannten
      Punkt setzen, per Radius loeschen); der Kernel mischt an genau
      einer Naht, hinter `pcg.chip`, damit Streamer-Zellen und
      Graph-Streuung jede Hand erben, während alle Keime ruhen
      (Hand-Edits wuerfeln die generierte Welt nie um — bewiesen: eine
      leere Editliste meldet wortgleich wie das nackteste Dokument,
      der kartenlose Goldstempel bleibt unberührt). `pcg.ueber`
      authored und meldet (Liste ersetzen, einen anhaengen, per Index
      zuruecknehmen — ein Validator fuer Tuer und Kernel alike, die
      Tuer speichert nichts, sie antwortet `dokument_neu` samt
      Sofortblick aufs betroffene Kapitel); `pcg.backe` gefriert ein
      Kapitelfenster zu statischen Zellen nach FileStore-Konvention
      (`l0_x.._y..bin`) und haelt jede Zelle gegen denselben Umweg
      durch die Streamer-Naht (`stromgleich`): gebacken == gestreamt,
      Hand-Edits eingearbeitet, Byte-Summen ehrlich gezählt

## M14 — Wasser: Flüsse, Meer, Sturm ✅

*Mit Kasten 5d (der Wetterbrücke) am 2026-12-13 vollständig
geschlossen. Ehrlicher Rest, als Folge-Boxen am Ende dieses
Abschnitts registriert: die M12-Wetterkarte als Weltbeschreibung und
die Gischt-/Nässe-Speisung für M8. (Die Karte→Schiff-Driftkette
landete am 2026-12-23 als Tür `meer.wetter_drift`; die
Wetterkarte als Weltbeschreibung schloss am 2026-12-26 mit dem
zweiten Schlag — Mehrschicht-Atlas und Karten-Autorität.)*

*Reihenfolge: spielbarer Inhalt kommt zuerst, damit die Engine früh anfassbar ist. (Der frühere Abschluss-Kasten M13 wurde am 2026-12-09 zurückgezogen — siehe sein Eintrag.)*

*Bewusst ein eigener Meilenstein: Wasser greift Weltgenerierung (M12),
Rendering, VFX und Physik zugleich — es landet als eigener Stack,
sobald die Medien-Grundlagen durch sind. Plan details:
[rendering.de.md](rendering.de.md) Abschnitt 7.*

- [x] Fluss-Splines als Welt-Features: authorisierte Mittellinien
      (Catmull-Rom, bogengleich resampelt, Breite/Tiefe/Strömung je
      Knoten), Zellenraster nur als Streaming-Index; kontinuier-
      liches Grabenziehen über exakte Distanz zur Kurve — Fließen um
      jede Biegung, kein 90°-Treppenmuster; Wasseroberfläche als Band
      entlang der Spline mit UV in Fließrichtung; deterministisch
      nach der M12-Regel (Kurvenparameter sind Autoren-Input, der
      Seed leitet sich daraus ab)
- [x] FFT-Meer (Phillips/Tessendorf): mitschiebendes Spektralfeld um
      die Kamera im Clipmap-Streamer, Höhe + Normalen über die
      Rücktransformation; Sturm als Parametersatz (Wind, signifikante
      Wellenhöhe `Hs`) — hohe Dünung bei schlechtem Wetter
      (gelandet 2026-12-12 als M14s Meeres-Kästen, mit ehrlicher
      Grenze: das gezeigte Blatt ist eine feste 200-m-Kachel um den
      Weltursprung, noch kein kameralgender Clipmap-Flicken — die
      `meer.*`-Türen tragen Feld, Normalen, Sturmsatz, Abtaster und
      Netz, `--meer` bindet es opt-in ins gestreamte Bild, und das
      Geräte-Spiegel hält die Parität tap für tap; der Brecher-Kasten
      hat seine Hauben-Hälfte und die Brandungs-Hälfte als Daten-Kiste
      gelandet, die Physik-Kopplung ist mit der Kopplungs-Kiste
      gelandet (`schwimmen.*`), Wetterkarten bleiben in diesem
      Meilenstein offen)
- [x] Brechende Wellen: Weiße Hauben aus der Spur des
      Verschiebungs-Jacobians (Kammfaltung ⇒ Schaum), Brandung über
      einen Flachwasser-Höhenfeld-/Strömungslöser auf einer groben
      lokalen Küstenkarte
      (Hauben-Hälfte gelandet 2026-12-12: die Spur des
      Verschiebungs-Jacobians faltet die Kämme zu einer Schaumdecke
      auf demselben scrollenden Blatt — Türen `meer.brecher`,
      `meer.schaum` (mit Gitternachweis) und `meer.schaumnetz`; der
      f32-Schaum-Abtaster läuft durch denselben Geräte-Kern wie die
      Höhe, Parität tap für tap, und `--meer-schaum` legt das Netz als
      eigenes weißes Mesh ins Bild, opt-in; die Brandungs-Hälfte ist am
      2026-12-12 als Daten-Kiste gelandet: ein linearer
      Langwellen-Löser auf gestaffeltem Gitter mit Spülrinnen-Bett und
      CFL-Weigerung (`meer.flachwasser`), die Ruheküstenmaske
      (`meer.kueste`) und die Brandungs-Bilanz — Lesekriterium Tiefe <
      0,78·Kammhöhe, erster Brecher erfüllt sie nachweislich
      (`meer.brandung`) — ohne Rückkopplung und ohne Bild (die
      Gelände-Anbindung der Küstenlinie reist mit M25); die Speise-
      Hälften — Gischt/Schaum in den M8-Partikelpfad und Nässe in
      die Materialien — sind als Folge-Box am Ende dieses
      Abschnitts ausgegliedert)
- [x] Physik-Kopplung in zwei Stufen: auf dem Offensee-FFT-Wasser
      lesen Körper nur (Auftrieb aus Überflutungstiefe, Drift aus
      dem Strömungsfeld); wo der Flachwasser-/Flusslöser läuft,
      schreiben verdrängungsfähige Körper Quellterme — ein
      Schiffsrumpf treibt Kielwelle und Nachlauf, die das Ufer
      erreichen und dort brechen; eine watende Person macht nur
      kleine Kreise, die zerfallen; Quellenergie gekapselt, die
      schwache Stufe behält den Lese-Downgrade-Pfad (Gerstner ohne FFT,
      ohne Löser) (gelandet 2026-12-12 als die `schwimmen.*`-Türen:
      die Lese-Stufe trägt Körper auf der FFT-Kachel nach linearem
      Tiefgangsgesetz und Winddrift, ohne je ins Spektralfeld
      zurückzuschreiben; die Koppelstufe speist gedeckte Verdrängung
      (0,5 m³ je Schritt, gedeckelte Facetten-Mitnahme) ins
      Flachwasser-Blatt aus 5b — die Kielwelle erreicht das Ufer mit
      zehnfacher Amplitude des Watenden-Kreises (als `ufer_max`
      gemessen, weil die bloße Ankunftszeit selbst der stillen Rampe
      gutgeschrieben würde), und ein Plantscher teilt seine Fall-Energie
      unter einer 2-kJ-Quellkappe, der Rest zählt als Spritzteilchen;
      ohne Löser gilt die Absage: die See bleibt starr, statt einen
      Platscher zu heucheln; ehrliche Schranken: die schwache Stufe
      reitet die FFT-Kachel — der analytische Gerstner-Downgrade ist
      noch nicht entworfen — und dass die Schiffswelle am Ufer bricht,
      ist als Amplitude an den Uferreihen bewiesen, ihr Brecher-Ereignis
      im Brandungs-Buch reist mit der M25-Küste)
- [x] Wetterintegration und Registry-Werkzeuge: M12-Wetterkarten
      treiben den Sturm-Parametersatz; Kurve authorn, Ufer ziehn,
      Sturm setzen sind Registry-Werkzeuge für Menschen und Agenten
      (M11-doppelte Adressierbarkeit) (die Brücke landed 2026-12-13
      als `meer.wetter*`-Türen: eine deterministische synthetische
      Wetterkarte — zweioktaviges Wert-Rauschen als Luftdruckfeld,
      gesät, in −x driftend — deren geostrophische Kurzfassung den
      bestehenden Sturm-Kern in geschlossener Form treibt;
      `meer.wetterkarte` meldet Druck, Wind, Ziel-`Hs` und den
      Sturm-Satz an einer Weltstelle, `meer.wetter_koppel` backt die
      Parametersatz-Historie mit streng monotonem Stärkegesetz
      (Eichung am Standardwind wie bei `meer.sturm`), und
      `meer.wetter_sturm` setzt eine Gauß-Tiefdruckzelle, deren
      Amplitude die Gradienten-Kette gegen den Hintergrundwind in
      geschlossener Form löst (Quadratwurzel, keine Iteration); die
      Box bleibt offen, weil es noch keine M12-Wetterkarte gibt —
      die beiden Folge-Boxen unten tragen, was die Brücke bewusst
      nicht vorgetäuscht hat. *geschlossen 2026-12-26 mit dem
      Zweitschlag der Wetterkarten-Box: die M12-Wetterkarte
      existiert — der `welt`-Block liest das Klima aus den
      Feature-Regeln und der Karten-Herrschaft des Weltdokuments,
      und die ganze Brücke reitet darauf; die Kurven-
      (`wasser.kurve`), Ufer- (`wasser.carve`) und Sturm-Werkzeuge
      (`meer.sturm`, `meer.wetter_sturm`) sitzen als Türen in der
      Registry, der API-Browser adressiert sie für Menschen. Die
      Gischt-/Nässe-Speisung reist als eigene Folge-Box.)
- [x] Wetterkarte als Weltbeschreibung (M12-Erweiterung): regionale
      Wetteratlas aus den Feature-Regeln der Weltenzeugung speist die
      `meer.wetter*`-Brücke, damit Klima und Stürme aus der erzeugten
      Welt gelesen werden statt aus einer gesäten Synthetik
      (registriert 2026-12-13 bei der 5d-Landung, DAUER-Auftrag;
      *erster Schlag gelandet 2026-12-23:* der optionale `welt`-Block
      am Kartenrahmen — `meer.wetterkarte`/`_koppel`/`_sturm`/`_drift`
      lesen das Klima aus dem Feature-Feld der Weltenzeugung
      (dasselbe `pcg::feld`, dessen Keim `schicht_keim` aus dem
      Weltdokument würfelt; Vorgabe-Schicht „gelaende"), die
      driftende Synthetik reitet mit `ruhe` darauf, bei `ruhe` 0
      steht das Feld weltenfest; Goldstempel, Parität gegen die
      Handablesung derselben Regel und Zwei-Welten-Test bewachen
      den Atlas. *Zweiter Schlag gelandet 2026-12-26:* der Atlas ist
      mehrschichtig — `welt.schichten` listet 1..=8 Regeln mit
      eigenem Keim, Oktaven und Klima-Gewicht (negatives Gewicht
      kehrt die Schicht zum Hoch) — und die echten M12-Kartenregeln
      haben Autorität: referenziert eine Schichtregel eine
      Steuerkarte, herrscht ihre Zelle innerhalb des Kartenumfangs
      (normiert aufs Feldband, Vorgabe-Norm der eigene
      Wertevorrat, `norm` überschreibt; derselbe Nächste-Zellen-
      Abtastweg wie das Dichte-Rezept der Streusaat), draußen liest
      weiter das Rauschfeld; `karte_herrscht: false` schaltet die
      Autorität ab, und die alte Ein-Schicht-Form bleibt bitgleich —
      Listen-Eintrag und Altform antworten mit demselben JSON. Der
      neue öffentliche `pcg::KartenLeser` hält die Karten-Formhoheit
      in pcg; ein Mehrschicht-Goldstempel, die Bitgleichheits-Pforte
      zur Altform sowie Karten-Herrschafts-, Normierungs-,
      Flachkarten- und Abschalt-Tests bewachen den Schlag. Die
      Gischt-/Nässe-Speisung aus 5b/5c-Daten bleibt als
      Folge-Box registriert.)
- [x] Karte→Schiff-Driftkette: `see_schwimmen` mit zeitveränderlichem
      Wind — die Wettergeschichte steuert die Lesestufe je Intervall,
      das braucht Blatt-Neuverbereitung je Intervall (registriert
      2026-12-13 bei der 5d-Landung, *gelandet 2026-12-23:* die Tür
      `meer.wetter_drift` in `re-editor::wetter` — `karte_schiff_kette`
      liest je `intervall` Schritte den Wind AN DER SCHIFFSSTELLE aus
      der Karte (Tiefdruckzelle inklusive), bestimmt die Lesestufe über
      den Sturm-Kern in geschlossener Form und bereitet das Blatt neu
      vor; Goldstempel, Zwillingstor und Stufen-Parität mit der
      direkten Kartenablesung bewachen die Kette. Seit demselben Schlag
      fährt das Schiff darauf aus dem Winde: der `segl`-Block (Kurs,
      Segelfläche, Verdrängung) treibt über die Segelpolare
      `segel_kraft` — scheinbarer Wind, No-Go-Zone, Raumwind-Gipfel,
      Reffen im Seegang — mit Kiel (seitliche Fahrt relativ zum Wasser
      wird getilgt) und quadratischem Wasserwiderstand; die Tür meldet
      Logbuch-Zahlen (`fahrt_stempel`, `mittlere_fahrt`, Krängung) und
      Goldstempel wie Kernparität bewachen auch die Segelkette. Und seit
      2026-12-23 macht der `autosteur`-Block (Zweck, Steuergang, Nähe)
      den Kurs zum Zustand: `kreuz_soll` wählt je Takt den Bug — direkte
      Fahrt, wenn der Zweck frei liegt, ein 45°-Am-Wind-Kurs in der
      No-Go-Zone, mit Wende-Marge gehalten — das Schiff kreuzt also in
      Schlägen hoch am Wind, und die Tür meldet `wenden`,
      `kurs_stempel`, `ende_kurs`, `end_distanz` und `ziel_erreicht`. Und seit demselben
       Schlag wechselt der Wind selbst: der `wind_wechsel`-Block (Drehrate
       Kappe ±0.02 rad/s ≈ 69°/min an der Weltuhr, Bodenanteil,
       Grenzhöhe, Verdrehung) dreht den gelesenen Wind langsam — langsam
       genug, dass ein Seemann reagieren kann — und spannt eine
       Grundschicht unter die Höhe (`WindWechsel`, Wurzel-Mischung,
       Haus-Sinus); beide Ketten speisen ihn vor Seegang, Strom und
       Polare, die Tür echo't `dreh_summe`, und die reine
       Windmesser-Tür `meer.wetter_wind` meldet Wind, Winkel, Faktor und
       die Höhe-Tafel, bevor die Kette läuft)
- [x] Folge-Box (registriert 2026-12-13 beim M14-Schluss, reist mit
      M8): Gischt- und Nässe-Speisung — die Kammfaltung übergibt
      Teilchen an den M8-Effektpfad und die Nässe aus
      `schwimmen.naesse` treibt die Materialantwort; die lesende
      Tür steht, es fehlt die Verbraucherseite bei Teilchen und
      Material *(beide Speisungen sind seit 2026-12-25 gebaut:
      `re-editor::gischt` hängt die Verbraucher-Naht `gischt.*` an
      die Registry — `gischt.stoss` lässt eine Kugel durch die
      unveränderte `schwimmen::aufschlag`-Kernrechnung platschen und
      übergibt die gemeldete Spritzwasser-Zahl an eine lebende
      `re_vfx`-Welt
      (Kette Emit→Gravity→Drag, die Bursts stapeln sich in der
      Sammlung des Plug-ins, `gischt.rollt` lässt sie altern,
      `gischt.stand` führt das Buch); `gischt.wirkung` führt die
      Benetzung der Lesetür durch denselben `re_render::benetzt`-
      Kern wie `meer.befeuchtung` — Paritäts-Tor: bitgleiche
      Meldung bei derselben Feuchte, ein trockener Körper bleibt
      bitgenau unbewegt (6 Tore in `gischt.rs`; Producer-Türen und
      Goldstempel unangetastet). Die Materialwirkung endet
      weiter an der Tür (Szenen-Shading hängt am Wasser im Viewport).
      Seit 2026-12-26 zapft auch die Szenen-Matte
      (`felsfeuchte`) den Körper: `felsfeuchte::abstreifen` hebt die
      Zellen im Tropfschatten eines Körpers um die Benetzung, die der
      unveränderte `schwimmen::benetzung`-Kern meldet — bitgleiche
      Parität, ein trockener Körper lässt die Matte bitgenau
      unangetastet (5 Tore in `tests/felsfeuchte.rs`; Goldstempel
      unangetastet). Seit ebendato wird der Schaumwert gestreut: die
      neue Tür `gischt.schaum` liest denselben `benetzung`-Kern wie
      `gischt.wirkung` und setzt `floor(schaum · körner)` Körnchen in
      dieselbe `re_vfx`-Welt (Emit→Gravity→Drag, Schaum-Preset),
      `gischt.stand` führt nun auch ein Schaum-Buch; ein Ort ohne
      Schaum setzt keinen Burst, die Budget-Kappe meldet `ueberlauf`
      ehrlich, und zwei frische Welten bleiben bitgleich (6 Tore in
      `gischt.rs`; Registry 361 → 362, Goldstempel unangetastet).
      Seit 2026-12-26 holt der Bildpfad die Charge ab: die geteilte
      Gischt-Sammlung liegt als Griff am `EditorContext`
      (`ctx.gischt`, dieselbe Zelle, die die Türen füllen — das Muster
      von `prof`/`scheibe`), und `gischt::tafeln` faltet die lebende
      Charge zu kamera-zugewandten Billboard-Batches (ein Quad je
      Teilchen, `re_render::billboard_matrix`, yaw-only), die Headless-
      und Fenster-Zusammenbauer beide anhängen — ein Schaum-Burst
      erscheint als Schaumflocken. Keine neue Tür (Registry bleibt
      362); eine leere Welt (jeder Goldstempel, keine Gischt-Tür im
      Schuss) setzt null Batches, darum bleiben alle vier Pins
      bitgleich (4 Tore in `gischt.rs::bildpfad`; Goldstempel und
      Budget nachgeprüft). Einziger ehrlicher Rest: das Szenen-Shading
      nasser Flächen auf dem Wasser im Viewport, das hängt am Meer in
      der Ansicht*)
- [x] Wolkenverformung durch Wind (Wolkenkasten, registriert
      2026-12-23): Windrichtung und -stärke formen die Wolkendecke —
      die Hülle zieht mit der Weltuhr, Raumwind walzt sie quer zu
      Strassen und reisst Löcher in die Decke, ein Wirbelkern dreht
      sie zur Spiralarme-Zyklone mit blankem Auge, und ab hartem
      Drall steht der Tornadowolken-Trichter im Kern
      *(erster Schlag gelandet 2026-12-23: der Kern
      `re_render::wolkenform` — Wirbel-Scherung ohne Sinus
      (`+ - * / sqrt`, differentielle Drehung plus radiales
      Einlaufen), Drift, Dehnung im Windrahmen, ein quer gequetschtes
      Rissfeld, Auge und Trichter als Blenden der Bewölkung; der
      WGSL-Spiegel `wolkenform.wgsl` (`re_wgpu::WolkenformGpu`) hält
      Tap-Parität — bitgenau, wo die Brüche Identitäten sind, Ulps
      sonst (Tor `re-wgpu/tests/wolkenform.rs`); die Tür
      `meer.wetter_wolken` meldet Feldpunkt, Drall, Blenden,
      Bedeckung samt Kern-Schnitttafel und `raster_stempel`, der
      Wolkenritt-Goldstempel `c0cfc8bcaef850ef` nagelt die Szene
      fest; zweiter Schlag gelandet 2026-12-26: die Szene als
      Verbraucher — `FroxelGrid::inject_with_cloud_wind` kennt den
      Wind, der Wolkenzweig von `cs_froxel` spiegelt die Verformung
      Tap für Tap (`wolken_dichte_wind`, die `wind_*`-Wörter in
      `FogUni`), und `DeferredFroxel.wind` bestellt sie; das Tor
      `re-wgpu/tests/wolkenwind.rs` beweist Sturm, Drift-Uhr, die
      Windstille unter der Wächterin (bitidentisch zur windlosen
      Spur) und den schlafenden Zweig ohne bestellte Hülle)*

## M15 — Zwischensequenzen & Intros ✅

*M7s Konzept ([cinema.de](cinema.de.md)) wird auf ausdrücklichen
Wunsch der Produktverantwortung (Dezember 2026) ein eigener
Meilenstein: ganze Sequenzen und Spiel-Intros, gebaut und abgespielt
im Spiel — ohne externen Videoschnitt. Die Grundlage ist geliefert
und bleibt unter M11 verdient; der Sequencer fährt bereits Kamera-,
Animations-, Effekt- und Eigenschaftsspuren durch Registry-Türen.
M15 ergänzt die Bibliothek, den Player und den Regiesessel.*

- [x] Sequenz als Projekt-Asset: benannte mehrspurige Dokumente
      (Intro, Kapitel, Abspann) neben der Szene als
      `sequenzen/<name>.seq.json` — `seq.lib.list/new/open/save/
      rename/duplicate/delete` wachsen das eine Sequencer-Dokument
      zur Bibliothek; Speichern atomar, Namen durch eine
      Dateinamen-Schranke, jeder Schritt folgt den Workspace-Regeln
- [x] Verwaltungs-Panel: die Bibliothekszeilen des Sequenzers — jede
      gespeicherte Folge ein Klickpunkt (Öffnen), dazu Neu/Öffnen/
      Sichern/Löschen sowie Umbenennen/Duplizieren der aktiven Folge —
      jeder Schritt eine Registry-Tür, Maus wie Agentin durch dieselbe
- [x] Player zur Laufzeit: `cutscene.play/stop/skip/status` auf der
      geteilten Capability-Registry — Kamera-Blenden,
      Eingabe-Übernahme und UI-Verstecken sind Pflichten des Players,
      kein Skript pro Aufruf
- [x] Taktgekoppelte Auslöser: Audio-Cues und VFX-Ereignisse feuern
      im Spiel nach der Uhr der Sequenz, nicht nur im Editor
- [x] Aktions- & Signal-Spur: die Gameplay-Haken — ein Spur-Typ, dessen
      Keys ein benanntes Signal (Einheit spawnen, Dialogoption
      anbieten, Level-Ereignis zünden) an das Spiel übergeben, sobald
      der Playhead sie überquert, auf demselben Cue-Fenster, das
      Audio- und Effekt-Keys schon nutzen; das „Signale ins
      Gameplay" aus dem Kino-Konzept wird eine tür-sichtbare Spur
      ([docs/cinema.de.md](cinema.de.md))
      (Spur-Art `signal`, `sende <name>` in der Rezeptur-Grammatik,
      ein optionaler `daten`-Anhang reitet unbearbeitet mit;
      überquerte Keys landen in einer Signal-Kasse, die `signal.poll`
      meldet und leert, während `signal.peek` zählt ohne zu verbrauchen
      — Scrub und Skip bleiben Niveau, Kanten feuern nur beim Takt,
      und eine frische Wiedergabe startet mit leerer Kasse)
- [x] Intros und Boot-Ablauf: ein Projekt kann eine Intro-Sequenz
      bestimmen, die beim Start läuft — mit Skip-Taste und sauberer
      Übergabe ins Spiel
- [x] Text → Cutscene (aus M11 hierher gezogen): aus einem Satz
      werden Storyboard, Shot-Liste, Kamera-Keys, Blocking und
      Schnitte im Sequencer; nachlesbar, von Hand nacheditierbar,
      über den Pfadtracer-Bake renderbar — reitet auf Box AGs
      Agenten-Transport (`seq.ai.direct` — der Assistent schreibt
      Storyboard und Rezeptur als ein JSON, derselbe Parser, der
      `seq.from_text` prüft, nimmt ab, der Einsatz liegt undo-sicher
      im aktiven Dokument, und die Regie-Zeile des Panels klickt
      genau diese Tür; der Backen selbst ist der nächste Kasten)
- [x] Bildbake: jede Sequenz deterministisch über `re-offline`
      gerendert — gleiches Dokument, gleiche Bilder auf jeder
      Maschine
      (`re_editor::bake::frames` ist der eine Kernel: die Tür
      `seq.bake` backt die aktive Folge in den Workspace, der Befehl
      `re-offline frames --dok` backt eine Datei — beide über den
      CPU-Referenzkern auf der Bodenhalle, Kappen vor dem ersten
      Pixel geprüft, ein ortsneutrales Manifest neben den Frames;
      Wiederholungen sind zeichengleich, im Test bewiesen)

## M13 — Geräte-Profile & Auto-Downgrade 🚫 zurückgezogen

*Zurückgezogen am 2026-12-09 durch den Produkteigner
([ADR-0005-Nachtrag](adr/0005-primary-target-desktop.de.md)). Die
Engine entwirft, prüft und liefert nur fürs Desktop-Tier; der
Pi-Testfall — ein MMO-Client, der auch auf Pi-Hardware läuft — ist
raus. Schwache Hardware wäre, wenn überhaupt, ein eigenes späteres
Produkt, kein Downgrade-Tier dieser Engine. Das Desktop-VRAM-Budget
bleibt, wo es immer lag (M6, [vram.md](vram.md)); die ausgelieferten
Fallback-Bausteine (FSR1-Upscaler, ETC2/ASTC/Basis-Decoder, der
Downlevel-Pfad) bleiben als Web/Mobile-Fallback im Baum — ohne
Profil-Prüfer, ohne Downgrade-Werkzeugkette, ohne Pi-Beweisschleife.
Die Nummer M13 bleibt reserviert: käme je ein Geräte-Tier-Projekt
zurück, wäre das seine Heimat.*

## Wiki — Doku in drei Stufen 🟡

- [x] Rustdoc auf GitHub Pages, automatisch bei jedem Push (`.github/workflows/docs.yml`)
- [x] Nutzer-Handbuch EN/DE als mdBook (`docs/handbook/{en,de}`)
- [x] Faehigkeiten-Matrix EN/DE (`docs/capability-matrix{,.de}.md`) —
      der Rundgang vom 2026-12-10, was ein verkaufsfähiges Spiel
      mitbringt und was RE schon hat: ehrliche Marken plus
      Nachrüst-Vorschläge
- [ ] API-Browser im Editor (`cargo rustdoc --output-format json`,
      geteiltes Registry-Konzept mit den Agenten-Capabilities)
      *(Schlag gelandet 2026-12-25: `re-editor::api` (Plug-in
      „re-api", Naht `api.`) trägt den Katalog — vier Türen
      (`api.laden`, `api.suche`, `api.blatt`, `api.leeren`) heben
      rustdoc-JSON-Auswürfe vom Blech in `BTreeMap`-sortierte
      Einträge, also melden dieselben Dateien in frischer Welt
      bitgleich (5 Tore in `api.rs`); der Lader verzeiht
      Schema-Drift (Art als Wort oder Objekt, `begin_line` oder
      `line`, drei Heimaten des Kistenamens) und eine Datei ohne
      `index`-Objekt ist ehrlich kein rustdoc-JSON. Der Auswurf
      selbst ist Nachtarbeit: der Docs-Workflow trägt den Job
      `rustdoc-json` als Artefakt. Zweiter Schlag gelandet
      2026-12-26: das Browser-Panel ist da — `ApiPlugin::register`
      meldet ein `PanelSpec` „api“, dessen Fähigkeiten die vier
      Türen sind; das ue5-Preset dockt es als Tab an, und es bleibt
      standardmäßig unsichtbar, damit der Leerlauf-Stempel nicht
      wandert. Das Panel weiß nichts selbst: ein Pfad-Feld füttert
      `api.laden`, ein Live-Filter läuft über `api.suche` (leerer
      Text meldet jetzt ehrlich alles), Zeilen wählen in der
      Trefferliste, und das Blatt zeigt `api.blatt` mit greedy
      Wortumbruch — Feldtexte und die Auswahl (Kiste, id) sind
      alles, was es hält (Test `api_browser_ladt_filtert_und_blattert`).
      Ehrliche Reste: der Artefakt-Job reitet seinen ersten Push noch
      unbewiesen, und nichts füttert die Agentin automatisch mit dem
      Auswurf — der Pfad kommt von Hand)*

## Leitfeature — nahtloser Perspektivwechsel 🟡

*Der Sinn der Engine: Strategie-Übersicht ↔ Ego-Sicht einer Einheit ohne
Ladebildschirm — und dieselbe Welt unter einem Shooter oder MMO. Das RTS
ist das erste Testprojekt; Shooter und MMO folgen.*

- [x] Datenseite des Flugs: Tiers + Streaming + Pooling unterbrechen
      nie (M3a/M3b)
- [x] Echtes Datei-IO hinter demselben Trait (M3c)
- [x] GPU-Handoff des Flugs: Triple-Buffering, Zell-Residenz, verzögerte
      Freigabe (`re-world::handoff`, `re-wgpu`)
- [x] Fernfeld-HLOD am Clipmap-Rand (M3d)
- [x] IO-Telemetrie & adaptive Stufenregel (`re-world::telemetry`)
- [x] Strategie-↔Ego-Übergabe mitten im Flug ohne Szenen-Neuaufbau
      (`re-world::ego`)
- [x] Welt-Werkzeuge für Agenten: Streaming- und Szenen-Abfragen auf der
      geteilten Capability-Registry (`re-agent::world`)
- [ ] Kamera- & Timeline-Layer ([cinema.de](cinema.de.md)) — *die
      Kamera-Schicht ist gelandet: `weich` erklärte Kamera-Spuren
      fahren eine Catmull-Rom-Kurve, Keys halten `blick`
      (Blickpunkt) und `fov` (Crash-Zoom) bereit, und `cutscene.play`
      kennt `bis` (Schleifen-Bereich) sowie `schwebe` (Blende über
      einen Sprung in die Folgenmitte). Player und `seq.apply` teilen
      denselben Abtaster wie `seq.bake`/`re-offline frames`, deshalb
      bleiben alte Dokumente bytegleich. Seitdem gelandet: das
      interaktive Timeline-Panel als Dopesheet — ein Druck greift
      eine Taste, der Zug schiebt sie durch `anim.key.move` (der
      Wert wandert mit, eine besetzte Zielzeit sagt ehrlich ab, der
      Spielkopf folgt), alles über die Türen. Offen bleiben die
      Kurvengriffe, das Key-Ziehen im Viewport und die
      Blend-Zonen *zwischen* Folgen.*
- [x] Erster spielbarer Rundflug: RTS-Vertikalschnitt durch alles
      ([rts](rts.de.md)) — *spielbarer Kern gelandet: die `rts.`-Türen
      halten eine CPU-Scheibe (Nav-Raster, Roster, Auswahl per Punkt/
      Rechteck/Kennung/Gruppe, A*-Marschbefehle mit Wegpunkt-Ketten,
      Formation und Halt, ein deterministischer Takt) und den
      Rundlauf selbst — `rts.tauche` gleitet die Kamera per
      `re-world::ego` an eine Einheit, `rts.ueberblick` gibt sie
      zurück, und dieselbe Welt marschiert darunter weiter
      (bytegleiche Nachläufe festgenagelt, keine Historie geschrieben).
      Mit `rts.schau` ist auch die Skript-Schau gelandet:
      Tür-Aufrufe mit Zeitstempel, fester 1/60-Weltschritt, der
      Vorhang fällt von selbst, und die Editor-Schleife pumpt ihn.
      Mit `rts.klick` ist die Maus gelandet: Viewport-Klicks und
      Zug-Kästen picken durch dieselbe Pixelstrahl-Tür, die auch die
      Agentin ruft; ein Rechtsklick (dasselbe Tor mit `modus`
      `"befehl"`) befiehlt der Auswahl den Marsch, die Zifferntasten
      sind die Gruppenplätze — legen und rufen durch `rts.gruppe` —
      und der Zug zeichnet sein Gummiband über den Viewport. Zuletzt
      gelandet: das Spieler-Panel `rts` — Schau starten, stoppen und
      neu legen, Takt, Auswahl, Roster und Ereignis-Ring lesen, jede
      Zeile durch dieselben Türen (die Panel-Zahl der Prüfung rückte
      von 17 auf 18). Kampf, Wirtschaft und Nebel bleiben bewusst
      draußen: diese Kiste beweist den Rundlauf, nicht die
      Genres-Balance.*

## Sicherheits- und Bug-Phase — das Tor vor der Inhalts-Ära ✅

*Lief 2026-12-11 → 2026-12-13 und schloss als Tor vor der Inhalts-Ära.
14 geführte Funde (BUG-001…BUG-014): 13 gefixt, jeder festgenagelt
durch einen Regressionstest hinter der Tür, die er anfasste, 1 wontfix
außerhalb der Trägermatrix (BUG-005, ein Treiber-JIT-Absturz auf dem
kassierten Pi). Der Kamm folgte den Checklisten in
[security.de.md](security.de.md) und [bugs.de.md](bugs.de.md) —
strenges Clippy über den Workspace samt Feature-Matrix
(default/sound/dynamic/wasm), Unsafe-/Unwrap-/Exec-Inventuren,
Dekoder-Härtung gegen lügende Köpfe — und ließ eine Dauerwache an
Bord: die feindliche Türen-Fuzz-Batterie (`tueren_fuzz`: alle
Registry-Türen, tausende feindliche Anrufe) hält jede Tür zum
Antworten oder Ablehnen, nie zum Paniken. Ein geplantes Versprechen
hat dieses Tor nicht gehalten, ehrlich vermerkt: der API-Browser im
Editor kam nicht mit M14 — er bleibt der offene gelbe Punkt am
Wiki-Meilenstein.*

- [x] Beide Checklisten komplett durchlaufen (Disziplin pro
      Meilenstein) — Inventuren, Fuzz, Härtungsgänge, Tabellen in
      beiden Sprachen
- [x] Funde in Schwere-Reihenfolge gefixt, jeder Fix festgenagelt
      durch einen Regressionstest hinter der Tür, die er anfasste
      (BUG-001 d-hiz-Pyramide · BUG-002…007 Vor-Phasen-Log ·
      BUG-008/009 re-pack-Leser · BUG-010/011 Tür-Paniken ·
      BUG-012 Audio-Testvertrag · BUG-013 Dekoder-Allokations-
      gatter · BUG-014 rt-Render-Überlauf)
- [x] Funde-Tabellen in beiden Sprachen aktuell; der
      Startseiten-Wechsel fährt mit dem Phase-1-Schluss raus
      (die README nennt die Stabilitäts-Phase neben den
      Funktionen)

## Werkbank — stehende Werkstatt-Verbesserungen ⬜

*Beschluss des Laufzeit-Rundgangs vom 2026-12-10: Der Pi ist der
Paritäts-Zwilling, nicht der Bauhof. Kettenminuten sind eine
Doktrin-Kostenstelle — man zahlt sie nur dort, wo die
hardware-eigenen Beweise wohnen. Am selben Tag gemessen: dieselben
Tore laufen 0,4-2,5 min je Job auf den x86-CI-Läufern, 45-75 min
als volle lokale Kette auf dem Pi.*

- [ ] CI-Matrix-Ausbau: die Profil-Kombis (T0..T4-Merkmalsätze) und
      die Audit-Serie wandern aus der lokalen Pi-Endkette in
      parallele GitHub-Jobs — gleiche Tore, gleiche Zahlen,
      x86-bewiesen. Die lokale Kette schrumpft aufs Pi-Eigene:
      ARM-Paritäts-Zwillingsläufe, der Idle-md5-Beweis, GPU-Türen
      am echten Treiber — *die Matrix ist gelandet: `profile-tests` läuft die
      fünf Merkmalsprofile (Standard/sound/dynamic/wasm/dynamic+wasm)
      als Lib-Tests plus Release-Bauten, `registry-audits` läuft die
      acht Audit-Profile (mit Native-Plugin- und Wasm-Gast-Varianten)
      gegen ein Sollbild in `scripts/ci/profil-sollbild.txt` durch
      `scripts/ci/profil-vergleich.py`; der Sandkasten-Gast selbst ist
      als `scripts/ci/gast.wat` ins Repo gewandert, sodass CI und
      Kette denselben Modul füttern ([docs/ci.de](ci.de.md)). Die
      Zahlen sind auf diesem x86-Rechner gemessen, nicht von der
      retireden Pi-Kette abgeschrieben. Ehrliche Resten: die Jobs
      beweisen sich erst mit dem nächsten Push; die Ketten-Skripte der
      Werkstatt rufen weiter ihren eigenen Audit-Formatierer außerhalb
      des Repos statt der neuen Repo-Skripte; und Release-Zeitmessung
      wie ARM-/Idle-/GPU-Beweise bleiben bewusst lokal.*
- [ ] Absturz-Meldung: Minidumps und eine lesbare Letzte-Bild-Spur
      auf den geborenen Zielen — ein Sturz, der Spuren hinterlässt
      (Lücken-Abgleich 2026-12-16) — *die Spur ist gelandet:
      `absturz.*` trägt einen rollenden 64-Krümel-Ring (die
      Editor-Hauptschleife setzt pro Rahmen einen Krümel), ein
      opt-in-Panic-Haken schreibt einen lesbaren Sturzbericht mit
      Meldung, Ort, Rückverfolgung und der Spur selbst, und
      `absturz.fall` übt denselben Weg ohne Tod, damit die CI darauf
      turnen kann ([docs/crash.de](crash.de.md)). Ehrliche Resten:
      echte Minidumps warten auf eine Abhängigkeits-Entscheidung
      (Breakpad-Klasse-Crate, bewusst nicht genommen); Signale
      (SIGSEGV/SIGABRT) bleiben der Doktrin gemäß außerhalb der
      fangbaren Hälfte; der Haken lebt nur nativ; und ausgelieferte
      Ross-`.rex`-Spiele melden über das Betriebssystem, nicht über
      dieses Modul.*
- [ ] Lauf-Rücktritts-Tor: die Demo-Szenen tragen ein gemessenes
      Budget in jeden CI-Lauf, damit eine Verlangsamung ein Tor
      reißt statt mitzulaufen — *das Tor ist auf der CPU-Hälfte
      gelandet: `perflauf` geht vier deterministische Laende (PCG-
      Rauschfeld, Relief-Höhe, Nav-A*, Zwischensequenz-Interpreter),
      jede Zeit als Verhältnis gegen einen Kalibrierungs-Zirkel,
      darum hebt sich die Maschinenlänge auf, Bestes von fünf,
      begrenzt durch die dreifache stehende Grenze in
      `scripts/ci/lauf-sollbild.txt` im Job `perf-budgets`
      ([docs/perf.de](perf.de.md)). Zweiter Schlag gelandet
      2026-12-26: Die Bildhälfte hat ihr eigenes Tor im Repo —
      `scripts/ci/bild-tore.sh` misst die vier Goldschüsse (bestes
      von drei) gegen denselben Kalibrierungs-Zirkel und steht auf
      den Budgets in `scripts/ci/bild-sollbild.txt`, erst der
      Stempel, dann die Zeit (ein bewegtes Bild ist ein Befund,
      keine nachzuziehende Zahl); es hat sich beide Wege bewiesen —
      grün auf der lebenden Maschine, rot auf einem frisierten
      Budget. Es reitet die lokale Kette, nicht die Matrix: Zeiten
      des Software-Rasterierers sind keine Zahl für einen geteilten
      Runner. Ehrliche Reste: Der CPU-Job beweist sich erst mit dem
      nächsten Push.*
- [ ] Windows-Desktop als stehendes CI-Tor: der winit-Weg existiert
      und baut — ihn zum zweiten Betriebssystem der Matrix machen —
      *das zweite Betriebssystem ist gelandet: ein `windows`-Job auf
      `windows-latest` baut und testet den Workspace unter MSVC und
      lässt das Registry-Audit gegen dasselbe Sollbild antreten — die
      Linux-Ecken sind bekannt gedeckt (evdev-Pads, der
      `cfg(unix)`-Symlink-Test, sich selbst überspringende
      e2e-Suiten), und keine Tür registriert nach Betriebssystem
      ([docs/ci.de](ci.de.md)). Ehrliche Resten: nach dem Wort des
      Codes geschrieben, beweist sich der Job erst mit dem nächsten
      Push, und ein ehrliches erstes Rot verengt seinen Umfang, statt
      das Sollbild zum Lügen zu erziehen; Go-Dienste und GPU-Beweise
      bleiben Linux-Sache.*

## Phase 2 — die Inhalts-Ära: M16–M29 🟡

*Die Ära des spielbaren Inhalts: was ein Entwickler anfasst und ein
Spieler spürt. Die Startseite trägt diese Ausliste als die laufende;
die Karten unten behalten jeden Unterpunkt. Die Nummern rückten am
2026-12-13 eine hoch: aus dem früheren M17–M28 wurde M16–M27, und
die frühere M16-Schau beschließt die Ära als M28 — die Tour ist
Arbeit am fertigen Haus, keine Rohbau-Arbeit. Arbeitsreihenfolge
nach Beschluss des Autoren vom 2026-12-13: eine Karte nach der
anderen in Zahlenreihenfolge, M16 → M28, keine Sprünge — die frühere
Vorrangliste (M26 → M25 → M27) ist am selben Tag erledigt, und die
Karten unten stehen schon in dieser Ordnung. M29 — der Online-Ausbau —
ist am 2026-12-16 dazugekommen, dem Tag des Lücken-Abgleichs gegen
Game Engine Architecture (4. Aufl.); M30+ bleibt den Riesen am Ende
dieser Roadmap vorbehalten.*

## M16 — Der Startkasten: Inhalt, den ein Entwickler spürt ✅

*Das Werkzeugregal ist voll — 17 Panels, Knotengraphen, PCG,
Wasser, VFX, Sequenzer — doch ein frischer Boot zeigt eine leere
Welt. Dieser Meilenstein ist das Erste, das ein Besucher anfasst:
fertiger Inhalt, durch dieselben Türen, die Maus und Agentin
teilen. Geplant nach der Sicherheits-Phase; die M28-Tour läuft
dann auf diesem Kasten statt ihn nachzuspielen.*

- [x] Der Startkasten (die Baukästen): ein Projekt nennt sein Ziel
      und die Welt, in der es startet — `project.new` und
      `project.vorlage.set` tragen Ziel und Füllung ins Blatt, das
      Einstell-Fenster klickt genau die Türen, die auch die Agentin
      ruft; ein Gastgeber-Filter an der Werkzeugtafel sagt Türen
      fremder Ziele ab, bevor sie laufen — Türen verschwinden nie,
      und der `profile`-Teil des Audits listet jedes Ziel-Versprechen
      (auf web kein Lader und keine Geräte-Türen, auf Konsolen keine
      Lader, Mikrofon überall offen); `vorlage.bauen` schreibt das
      Welt-Rezept des Ziels (Samen, Welt-Budget, Meer) ins Blatt, ein
      Boot mit solchem Blatt rendert genau diese Welt — je Budget
      zweimal bytegleich bewiesen, während die vier Ära-Stempel
      unangetastet halten
- [x] Boot in eine Welt: Datei → Neues Projekt wählt das Ziel und
      bootet eine kleine kuratierte Karte in den Viewport — das Rezept
      des Ziels im Blatt (Same, strecken-Hälfte aus dem Budget, Meer),
      sechs von Hand gestellte Engine-Primitive aufs Relief
      eingebacken (`project.start`, ein Ruf; Menü der Datei und
      Agentin gehen durch dieselbe Tür) und die Kamera rahmt das
      Ensemble vom Westrand; Datei → Neue Scene (`scene.neu`) leert
      Inhalt und Rezept, Name und Ziel bleiben; der Standard-Boot
      bleibt die bewiesene leere Welt — der Idle-Stempel hält
      unangetastet
- [x] Import-Türen für Mesh, Material, Ton und Heightmaps (Raw
      16-Bit und Graustufen rein, Engine-JSON raus und zurück) —
      `terrain.raw.lade` stanzt u16-LE-Rohe-Raster und Graustufen-Bilder
      ins Terrain-Dokument (nächster-Nachbar-decimiert, lauter
      Ganzzahl-Schritte; abgelehnte Rufe lassen das Dokument
      unberührt) und `terrain.raw.schreibe` schreibt sie zurück —
      Rohe → Dokument → Rohe bytegleich; `audio.sample.lade` dekodiert
      WAV (16-Bit-Pcm oder 32-Bit-Float) in eine Live-Mixer-Zelle;
      `material.export` und `material.import` roundtrippen ein
      Bibliotheksmaterial als Engine-JSON mit Datei-Stempel-Dedup;
      Masken reiten die Kiste-2-Tür `asset.lade` — Paritätsbeweis je
      Tür, Maus == Agentin: Terrain-, Audio- und Einstell-Fenster-Zeile
      rufen genau diese Türen, wie überall hier; geprüft 266 Türen /
      17 Panels / null Probleme, während die vier Ära-Stempel und die
      9-Ziel-Matrix unangetastet halten
- [x] Szenen-Eingänge für den Knotengraph: Positions-, Höhen-,
      Steigungs- und UV-Knoten plus weicher Band-/Schwellen-Knoten —
      Höhe und Steigung zapfen ein Reliefblatt, das das Fenster aus
      der Relief-Funktion der Welt backt und als R32Float-Textur
      bindet; CPU-Interpreter und GPU lesen es durch dieselbe
      bitgleiche Ganzzahl-Regel (nächster Texel, Randklemme, kein
      Filter — der GPU-Beweis nagelt sie gegen Linearfilterung fest),
      ohne Blatt verweigert die CPU ehrlich; die Softstep-Rampe des
      Bands ist expandiertes f32, in beiden Welten formelgleich —
      die Voraussetzung für Höhenzonen (Gras, Fels, Schnee nach
      Höhe), nassen Stein am Wasser und triplanaren Fels
- [x] Die Relief-Schattierung steigt um von gemalter Vertex-Farbe
      auf texturierte Schichtkarten, getrieben von den
      Szenen-Eingängen oben — das Splat-Fundament kam mit M16
      Kiste 6 (`kachelung`, `schicht`, `bind_splats`), Gras- und
      Felskarte samt kuratiertem Boden-Entwurf sind gelandet; das
      Fenster stellt jetzt auf den kuratierten Boden-Graphen um
      (M16 Kiste 7): ein zweiter Materialprogramm-Slot, an
      Batches mit der Fahne `terrain`, der die zwei Splat-Schichten
      nach der Neigung der gezeichneten Fläche maskiert (neuer
      Szenen-Eingang `neigung` — `1 − |n · oben|`), je
      Terrain-Dokument umschaltbar über `terrain.splat`; der
      Beweislauf zeigte, dass die Headless-Stempel nie ein
      Terrain-Dokument enthielten — darum rückte kein Stempel, offen
      von der Wache gehalten statt aus Verdacht umgenagelt
- [x] Die Material-Bibliothek: fünf kuratierte Entwürfe (Holz, Metall,
      nasser Stein auf kachelnden Albedo-Karten, Glas als reines
      Graph-Material, Wasser zapft seine Caustics-Karte als
      Emissive-Glühen), geschmiedet durch dieselben Material-Türen,
      auf den Szenen-Eingängen oben; Karten, JSON-Entwürfe, Swatches
      und 2×2-Kachelkontrollen bewahrt `.share/references/materialbib`
- [x] Anisotropische Filterung auf den Samplern — Boden bleibt
      schräg aus der Ferne lesbar statt zu Milchglas zu verschwimmen
      (Autoren-Wunsch 2026-12-10: nicht sofort, mit der
      Materialien-Ära; der Material-Pfad bekam seinen anisotropen
      Kachel-Sampler mit M16 Kiste 5). Kiste 8 beweist, dass das
      Versprechen hält: eine Grabungs-Streifen-Suite (drei GPU-Tore)
      hält vollen Rot↔Weiß-Ausschlag direkt unterm Horizont, wo
      isotropes Mip-Steigen die Streifen zu Brei mitteln müsste —
      auf Material- wie auf Terrain-Route; `anisotropie_stufe()`
      meldet, welche Stufe wirklich gilt (8 mit anisotropem Filtern
      des Adapters, 1 wenn wgpu-core zurückklemmt — ehrliche Grenze,
      kein Treiber-Betrug). Dokumentierte Grenzen: Meer und Schaum
      sind rein prozedural, ohne Textur und ohne Sampler — dort findet
      AF nichts, worauf es greifen könnte; die Basis-Pipeline bleibt
      für die CPU-Parität auf Mip 0 festgenagelt. Die alte Sorge
      „sie rückt den Idle-Stempel" widerlegt der Beweislauf: Idle ist
      reines CPU-Raster, und kein Stempel-Lauf baut einen texturierten
      Batch — alle vier Golde blieben bytegleich
- [x] Das Prop-Kit: Grundformen und Komposition, ohne
      Modellier-Externals — zwei Türen tragen den Kasten:
      `scene.grundform` baut eine der neun Grundformen (box, sphere,
      cylinder, cone, capsule, torus, plane, rect, circle — Aliasse
      cube/rectangle/disc gelten mit), legt das Mesh in die
      Bibliothek und reitet genau die Spawn-Maschine von
      `scene.spawn` (dieselbe Bodenregel: auf_boden, vater,
      bewegung, Material-Prüfung); `netz.kompose` schweißt einen
      Prop aus Teilen — je Teil der Transform in die Vertexen
      gebacken, dann zu einem neuen Bibliotheks-Mesh vereinigt.
      Dokumentierte Grenze: der Verbund hält Geometrie und rechnet
      Normalen neu; uv und je-Teil-Material fallen weg — ein Prop
      trägt ein Material beim Spawn. Maus-Parität: die Zeile
      „Grundformen" im Einstell-Fenster klickt dieselbe Tür, die die
      Agentin ruft; jeder abgelehnte Ruf ließ kein verwaistes Mesh
      zurück (fingerabdruck-belegt). Audit rückte 267 → 269 Tools /
      17 Panels / null Probleme.
- [x] Die frische Startseite: kam, als die Sicherheits-Phase durch
      war — die README zeigt jetzt nur, was lebt: die laufenden und
      kommenden Meilensteine UND einen Stabilitäts-Abschnitt, der
      die Wachen der Phase nennt (Tür-Fuzz, Audit-CI-Tor,
      Goldstempel, scharfer Clippy/Rustdoc), damit Besucher sehen:
      Dieses Projekt hütet die Stabilität, statt nur Funktionen zu
      häufen; die fertige Geschichte zog hierher um — der
      v0.3.0-Aufruf, das Sicherheits-Protokoll und der
      M13-Rückzug standen längst vollständig in den Phase-1- und
      Release-Abschnitten, und die Schlusszahl gesellte sich dort
      dazu (Phase 1 schloss bei 259 Registry-Tools / 17 Panels,
      M16 führt den Zug bis 269), also ging nichts Erreichtes
      verloren, auch nicht in der Doku — Umzug, nicht Löschung,
      und die Nummern blieben fortlaufend (der Neuanfang ist
      Inhalt, nicht Zählung)
- [x] Der Quickstart-Pfad: „eine bespielbare Szene in fünf
      Minuten", zweisprachig, gemessen am üblichen Beweismaßstab —
      das Handbuch bekam ein Quickstart-Kapitel (EN+DE), dessen Rückgrat
      eine Liste von sieben Tür-Rufen ist (`project.start`, drei
      `scene.grundform`, `netz.kompose`, `scene.spawn`,
      `project.save`); ein Beweis-Test
      (`quickstart_kur_laeuft_tuer_fuer_tuer`) spielt genau diese
      Liste nach — Ensemble aus sechsen, die Bodenregel am Relief
      bewiesen, das komponierte Denkmal hält jeden Vertex seiner
      Teile, zehn Knoten im Blatt, Speichern und Nachladen trägt
      dieselbe Szene — und das Kapitel nennt den Charakter der Tür
      ehrlich (jede Grundform stellt auch, das Denkmal ist der
      zehnte Knoten). Der Kasten brauchte keine neue Tür: der Kurs
      schweißt die Türen der vorigen Kisten, die Prüfung bleibt
      269 / 17 / null.

## M17 — Simulationsfelder: Wind, der Wirbel zieht, Licht, das weicht ✅

*Signaturn-Features aus den Notizen des Autoren
([gedanke.txt](gedanke.txt)): ein deterministisches Strömungsfeld
bietet keine ausgelieferte Engine als Erstklass-Bürger — und unsere
Paritäts-Doktrin (gleiche Eingabe, bytegleiches Ergebnis, Maus ==
Agentin) macht es beweisbar, nicht nur hübsch. Geplant nach der
Sicherheits-Phase; die Reihenfolge im Meilenstein fällt damals.*

- [x] Deterministisches Strömungsfeld (der „Raytracing für Wind"-
      Gedanke): ein Euler-artiges Geschwindigkeitsfeld mit
      Vorticity-Confinement, das um Weltgeometrie strömt —
      Vegetation, VFX-Partikel, Wasserwirbel und Audio anzapfen
      dasselbe Feld; Streaming-Budget je Clipmap-Stufe, Keime und
      Stempel wie überall
      (completed 2026-12-16: `re-fields`-CPU-Kern + Clipmap-Stapel +
      bitgenauer WGSL-Spiegel in `re-wgpu` + der wettergetriebene
      Szenen-Stapel in `re-editor::windfeld`; das Feld ist ein
      gemeinsamer Weltzustand, den jeder Verbraucher anzapfen kann —
      das Bestücken der Verbraucher (Vegetation/VFX/Wasser/Audio auf
      dem Bildschirm) ist die Kopplungs-Kiste unten)
- [x] Radiance Cascades: compute-basierte globale Beleuchtung mit
      weichen Schatten, ohne Hardware-Strahlverfolgung — der
      Desktop-Bruder des M7-Pfadverfolgers, um die Kamera gestreamt
      (completed 2026-12-16: CPU-Kern `re_render::gi` mit Weltfenster
      um die Kamera — `anchored`, Snap über `fenster_fuer`,
      zellgenaue Schiebe-Resynchronisation und Zoom-Resync in
      `set_fenster` — dazu der bitgenaue WGSL-Spiegel in `re-wgpu`
      (Fenster-Uniforme inklusive) und der lebende Konsument
      `re-editor::lichtstrom`: Kameraspurts schieben das Kaskadenfeld
      ohne Schimmern und Erlöschen mit, freigelegte Kanten erblühen
      in Takten nach; das Kaskadenfeld in die bestehende Welt zu
      malen, ist — wie bei den Wind-Verbrauchern — die
      Kopplungs-Kiste unten)
- [x] Die Kopplung: die Strömung treibt Brandung/Sprühnebel am
      M14-Wasser und Pollen-/Regen-Advektion am M14-Wetter — der
      Meilenstein verdient seinen Platz in der bestehenden Welt,
      nicht als Demo-Insel
      (erledigt 2026-12-16: vier Kopplungs-Module in `re-editor`,
      jedes headless, deterministisch und getort — `duenst` zapft den
      lebenden Feldwind an jeder Wasserzelle, wandert den Schaum
      ganzzahlig unterwind und schlägt über einer Einsatzschwelle
      neue Weißkappen auf den M14-Flachwasserlöser; `felsfeuchte` und
      `wetter::regen` schreiben den Regen der Wetterkarte in eine
      Feuchte-Matte, die der Feldwind zellenweise trocknet (Nasser
      Fels); `pollenflug` lässt Pollen am Grund sitzen, bis Wind über
      der Abhebe-Schwelle oder Spielernähe sie scheucht, und trägt
      sie feldwärts bis Schwebezeit oder Feststoffwand; und die
      Kopplung läuft jetzt in beide Richtungen —
      `Field::add_wirbel`/`add_schub` schießen über den `FieldStack`
      in alle Ebenen Wirbel und Nachlauf, ein Nachflieger liest den
      Windschatten durch dieselbe `sample`-Tür (die
      Luftfahrt-Wirbelschlepp ist dieselbe Tür, verkehrter Effekt).
      Bildschirm-Verbraucher — Feuchte/Schaum am Materialknoten
      `schicht`, Hang-Entwässerung — und die AccessKit-a11y-Brücke
      liegen im [Backlog](backlog.de.md), nicht vergessen)

## M18 — Licht und Atmosphäre: die Welt hält Zeit ✅

*Ertrag des Machbarkeits-Urteils über die Notizen des Autoren
([gedanke.txt](gedanke.txt)) vom 2026-12-10: Alles hier rechnet
auf reinem WebGPU — browserfreundlich, über die M16-Baukästen in
Stufen, nichts ans Desktop-Pflichtige gebunden. Die Reihenfolge
fällt nach der Sicherheits-Phase; jeder Posten trägt eigene Türen
und Beweise.*

- [x] Weltuhr: Tag/Nacht-Zyklus und Jahreszeiten mit nahtlosen
      Übergängen — eine deterministische Zeitfunktion für Himmel,
      Lichtrichtung, PCG-Farben und den M14-Wetterkasten
      (completed 2026-12-17: `re-editor::weltuhr` — zustandslose
      Türen `weltuhr.*` backen Sonnenstrahl, Saison-Zeltgewichte,
      Himmelsfarbe und ein PCG-Farbkleid aus Weltsekunden auf
      Haus-Trigonometrie; die Uhr ist Opt-in über den Projekt-
      schlüssel `weltuhr.stellung`, und der Live-Loop des Editors
      speist sie: Klarfarbe, Lichtrichtung zur Laufzeit
      (`re-wgpu::WgpuBackend::set_light_dir`) und das Jahreskleid des
      Reliefblatts; der Wetterkasten trägt jetzt das ganze Schaltjahr
      (Kappe 30 → 366 Tage) und meldet ruhige Stunden als Stille
      statt als Fehler; das Jahr rollt bitgleich um, und alle vier
      Bild-Pins bleiben bytegleich)
- [x] Volumetrischer Nebel mit Lichtschächten (Froxels): volle
      Stufe auf dem Desktop, halbe Auflösung plus Zeitmittelung
      im Browser, billige Screen-Space-God-Rays als Web-Boden —
      1-3-ms-Klasse auf gängigen Desktop-Grafikkarten, per
      Technik gemessen, kein Raytracing-Problem
      (completed 2026-12-17: Kern und Live-Stufe der Foxel-Kette
      landeten schon in M6; diese Kiste kodifiziert die Treppe —
      `re_render::froxel::stufe_fuer` antwortet volles Raster auf
      dem Desktop, halbes Raster mit Vierteldicht-Zeitmittelung im
      Browser, rasterfreier God-Rays-Boden ohne Speicher-Texturen —
      und landet den Boden selbst: `re_render::godrays`
      (Radial-Tritt, f32-Spur) mit seinem Zug-für-Zug-Spiegel
      `cs_glow` (`re-wgpu::GlowGpu`), Parity-Tor auf dem
      Software-Adapter grün; fünf zustandslose Türen `nebel.stufe/
      .feld/.strahl/.schacht/.godrays` adressieren Feld,
      Strahlmarsch, Lichtschacht und Leuchten — der Schacht mehrt
      das Streulicht messbar, und die Weltuhr aus Kiste 1 dimmt
      die Sonnenglut um Mitternacht auf bitexakte Null;
      Kostklasse per Technik gemessen: die CPU-Referenz bewältigt
      das desktop-große Raster (120×68×32) in 8,0 ms auf einem
      Kern, während der GPU-Spiegel eine einzige 261k-Fäden-
      Injektions-Dispatch ist plus ein in den Licht-Pass
      eingekettelter Marsch mit 255:1-Abbruch; Zeitstempel je Pass
      bleiben M19-Punkt; alle vier Bild-Pins bytegleich)
- [x] Screen-Space-Reflexionen und -Beleuchtung dazu eine weiche
      Umgebungsverdeckungs-Stufe
      (completed 2026-12-17: `re_render::glanz` trägt die drei Kerne
      auf einem Marsch — `spiegelung` wirft den Reflexionsstrahl durchs
      Projektionsbild (nächster Texel, vierstufige binäre Nachlesung,
      Winkel-/Rand-/Abstandsblende), `ausleuchtung` nimmt denselben Tritt
      als Screen-Space-GI mit einer Abstrahlung (PCG-gespreizter Strahl,
      halbes Gewicht), und `dmpfen` ist die weiche Stufe: PCG-Scheiben-
      taster auf der Tiefenpur, linearer Rand, ohne einen einzigen
      Transzendenten. Die Treppe ist kodifiziert (`stufe_fuer`): voller
      Marsch auf dem Desktop, SSGI + Dämpfung bis ein Browser-Megapixel,
      darunter nur Dämpfung — der Boden braucht allein das Tiefenfeld.
      Zug-für-Zug-Spiegel `cs_glantz`/`cs_daempfen` (`re-wgpu::GlanzGpu`,
      Parity auf dem Software-Adapter grün). Fünf zustandslose Türen
      (`glanz.stufe/.kabinett/.spiegel/.streu/.dampf`) adressieren Treppe
      und Kerne auf einer kanonischen Szene (Boden + Kugel, analytisch in
      Sichtkoordinaten); Zwillinge bitgleich, Tür==Kern geprüft,
      Goldstempel genagelt. Die Kost, per Technik: die CPU-Referenz
      (ein Kern, Release) marschiert ein Achtel-HD-Fenster (320×180,
      32 Tritte) in 16,6 ms und dämpft es (16 Taster) in 15,3 ms — eine
      Decke, nicht die GPU-Zahl; die GPU läuft beide als je ein
      paralleler Dispatch, und Zeitstempel je Pass bleiben M19-Punkt;
      alle vier Bild-Pins bytegleich)
- [x] Clustered-Forward+-Beleuchtung: hunderte dynamische Lichter
      über Compute-Cluster, von beiden Baustufen redlich geteilt
      (completed 2026-12-17: der Produktions-Cull stand schon —
      `re_render::cluster` samt Compute-Pass `cs_cull` in
      `deferred.wgsl` — doch die CPU-Referenz kannte keine Kappe,
      während die GPU je Cluster sieben Lichter hält; Parity in der
      Skala hielt nur durch manuelles Nachschneiden im Test.
      `re_render::clustered` macht die Kappe zum Kernbestandteil:
      `cull_lichter` kappt zug um zug wie der Pass (die ersten
      sieben in Index-Reihenfolge) und meldet den Verlust stattdessen
      offen (`gekappte` Cluster, `verworfene` Lichter); `dichte`
      staffelt die Belegung; `bedeckung` samt Zwei-Auflösungs-Beweis
      zeigen: Culling ändert nur die Kosten, nie das Bild — jedes
      erreichende Licht steht in der Rohliste seines Clusters, jedes
      gelistete Nicht-Bedecker-Licht steuert exakt null bei. Die
      Teilung ist behauptet und bewiesen: `faktoren_fuer` antwortet
      beiden Baustufen Kachel 16 / Scheiben 4 / Kappe 7 — ein Kernel,
      keine versteckte Browser-Hälfte — und das neue Hunderte-Tor
      treibt 200 deterministische Lichter durch den Produktionspass
      (Software-Adapter): die GPU-Listen stimmen Wort für Wort mit
      dem gekappten CPU-Beleg, die geschnittenen Zellen
      eingeschlossen. Fünf zustandslose Türen (`cluster.stufe/
      .schwarm/.aufnahme/.ueberlauf/.pixel`) adressieren Faktoren,
      die kanonische Schar, Belegungsdichte, Kapp-Protokoll und das
      Pixel-Urteil; Zwillinge bitgleich, Tür==Kern geprüft, fünf
      Goldstempel genagelt. Die Kost, per Technik: die CPU-Referenz
      (ein Kern, Release) cullt 200 Lichter in 127 ms bei 1280×720
      und 291 ms bei 1920×1080 je Rahmen — eine Decke, nicht die
      GPU-Zahl; die GPU verteilt dieselben Kugel-Prüfungen auf einen
      parallelen Dispatch, und Zeitstempel je Pass bleiben M19-Punkt;
      alle vier Bild-Pins bytegleich)
- [x] Virtual Shadow Maps als Nachfolger der Kaskadenschatten;
      Sondenvolumina für gebackenes Streulicht — Geschwister der
      Offline-Modi des M7-Pfadverfolgers
      (abgeschlossen 2026-12-17: `re_render::vsm` trägt die
      virtuelle Schattenkarte — eine Seitentabelle über einem
      physischen Kachel-Pool, ein deterministischer LRU-Einzug
      (`einziehen` meldet jede Vertreibung statt sie zu schlucken),
      kachelbegrenzter 3×3-Seiten-PCF und das Nachfolger-Maß
      selbst: Seiten werden je Objekt gezogen, die Texeldichte
      bleibt konstant, wo eine Kaskade mit dem Quadrat fällt. Eine
      ungestellte Seite antwortet volle Helligkeit — kein Schatten,
      ehrlich gemeldet. Die zustandslose Hälfte hat einen
      Zug-für-Zug-WGSL-Spiegel (`cs_vsm`, `re-wgpu::VsmGpu`):
      Adressworte wortgetreu gleich, PCF-Züge innerhalb der
      Doktrin-Toleranz, Parität grün auf dem Software-Adapter; der
      Einzug selbst bleibt Kern-Sache, die GPU malt nur, was der
      Kern gestellt hat. `re_render::sonde` backt Sondenvolumina —
      L1-Sonden über der kanonischen Halle, je Sonde ein
      Fibonacci-Fächer durch denselben SDF-Strahl, den die
      Offline-Modi des M7 reiten, dreifach-linear gewichtete
      Richter-Abfrage; Inferenz offline, drei Mul pro Pixel zur
      Laufzeit, und — wie die Offline-Modi — ohne WGSL-Spiegel:
      Backen ist keine Frame-Arbeit. Fünf zustandslose Türen
      (`vsm.stufe/.einzug/.sicht`, `sonde.feld/.abfrage`) adressieren
      Maße, Einzug-Protokoll, Pixel-Urteil, gebackenes Feld und
      Punkt-Abfrage; Zwillinge bitgleich, Tür==Kern-Parität und
      fünf Goldstempel genagelt; Registry 289 → 294. Kost nach
      Technik: die CPU-Referenz (ein Kern, Release) backt ein
      4×4×4-Feld mit 64 Richtungen in 1,34 ms und ein 6×6×6 mit
      128 in 8,69 ms, und treibt 1024 Seiten durch 48 Kacheln in
      acht Runden über 2,34 ms — Obergrenzen, nicht die GPU-Zahl;
      der GPU-Spiegel läuft als eine parallele Group je
      Anfrageblock, GPU-Zeit je Pass bleibt M19-Punkt; alle vier
      Bild-Pins byte-identisch)
- [x] Das Film-Kästchen auf der Nach-Kette: zuerst Bloom, dann
      Schärfentiefe und Bewegungsunschärfe, Randabdunklung/Korn/
      Farbsäume — dazu ein Web-Boden FXAA-Art für die
      Kantenglättungs-Stufe (Rundgang-Beschluss 2026-12-10: der
      LOOK moderner Spiele gehört in diese Ära)
      (fertig 2026-12-17: `re_render::film` trägt fünf zustandslose
      Pixel-Pässe über einem kanonischen HDR-Bild — ein Leucht-
      Zeltkreuz-Bloom, Schärfentiefe als ganzzahliger Kreis der
      Unschärfe über einem Kasten-Mittel (die Fokalebene bleibt
      bitgleich), Bewegungsunschärfe als `Schritte + 1` gleich
      schwere bilineare Taps entlang der Geschwindigkeit, und der
      Kantenauftritt — chromatische Aberration, Vignette, dann das
      bijektive hash32-Korn, das die GPU wortgetreu nachspielt —
      samt einem FXAA-Boden der Konsolenklasse, der überall
      bitgleich antwortet, wo sein Fünf-Luma-Spanntest schläft.
      `stufe_fuer` ist die redliche Stufenleiter: Desktop fährt das
      volle Kästchen ohne FXAA, der Browser den schmalen Bloom mit
      Boden — ein Kernel, zwei Stellungen, kein versteckter
      Zweitkernel. Alle sechs Pässe haben einen Zug-für-Zug-
      WGSL-Spiegel (`film.wgsl`, `re-wgpu::FilmGpu`): Parität grün
      auf dem Software-Adapter, wortgetreu auf den Ganzzahl-Pfaden
      (Korn-Hash, beide Durchgriffe). Sechs zustandslose Türen
      (`film.stufe/.bloom/.schaerfe/.zug/.korn/.fxaa`) adressieren
      die Leiter, die vier Pässe und das Treppen-Urteil;
      Zwillinge bitgleich, Tür==Kern-Parität und sechs
      Goldstempel genagelt; Registry 294 → 300. Kost nach
      Technik: die CPU-Referenz (Einzelkern, Release) geht ein
      320×180-Bild in 2,83 ms für das Zeltkreuz bei Radius 5,
      0,94 ms für Schärfentiefe bei Radius 4, 6,38 ms für vier
      Zug-Taps, 3,90 ms für den kombinierten Kantenauftritt und
      4,72 ms für den FXAA-Boden — Obergrenzen, nicht die
      GPU-Zahl; jeder Pass ist ein oder zwei parallele Dispatches
      im Spiegel, GPU-Zeit je Pass bleibt M19-Punkt; alle vier
      Bild-Pins byte-identisch)
- [x] Beläge/Decals: Blut, Ruß, Graffiti — auf die aufgeschobene
      Bahn projiziert, durch Türen lesbar und heilbar, von beiden
      Baustufen redlich geteilt (Lücken-Abgleich 2026-12-16)
      (fertig 2026-12-18: `re_render::belag` projiziert Wurf-Boxen
      auf eine G-Buffer-artige kanonische Ziegelmauer (Albedo +
      Tiefe je Texel) — eine Tschebytscheff-Kantenblende über x, y
      und Tiefe (so nehmen die Mörtelfugen, tiefer als die
      Steinflächen, messbar weniger Farbe an), ein deterministisches
      `hash32`-Muster je Art (Blut-Klecks mit Spritzsaum,
      Russ-Ring mit genarbter Innenkante, Spray-Blöcke mit
      Overspray) und eine Frische `1 − alter/lebensdauer`, die
      abgelaufene Würfe ehrlich löscht. Beide Baustufen fahren
      denselben Kernel: `stufe_fuer` unterscheidet nur Muster-
      Teilung (texelfein gegen halbzollig) und die Kappe je Wand,
      und `fuellen` meldet jeden gekappten Wurf offen, statt ihn zu
      verschlucken. `deckung_karte` und `abziehen` haben einen
      Zug-für-Zug-WGSL-Spiegel (`belag.wgsl`, `re-wgpu::BelagGpu`):
      Parität-Tor `re-wgpu/tests/belag.rs` grün auf dem
      Software-Adapter — alle drei Arten, Box-Lokalität und der
      Durchgriff (Stärke null, vergangene Würfe) wortgetreu. Sechs
      zustandslose Türen (`belag.stufe/.kanne/.abdruck/.muster/
      .alter/.heilen`) adressieren die Leiter, die Kanne, die
      Mischung, das Drei-Arten-Urteil, die Alterung und die
      Reparatur des kanonischen Neuner-Rings; Zwillinge bitgleich,
      Tür==Kern-Parität und sechs Goldstempel genagelt; Registry
      300 → 306. Kost nach Technik: die CPU-Referenz (Einzelkern,
      Release) legt sechzehn Würfe r=10 über eine 320×180-Mauer in
      2,56 ms und eine kastenbegrenzte Deckungs-Karte in 0,02 ms —
      Obergrenzen, nicht die GPU-Zahl; GPU-Zeit je Pass und die
      Verdrahtung in die laufende Deferred-Bahn (die Mauer hier ist
      die kanonische Türen-Szene) bleiben M19-Punkte; alle vier
      Bild-Pins byte-identisch)

## M19 — Der schwere Geometrie-Pfad: Meshlets, GPU-gezeichnet ✅

*Nur Desktop-Profil, redlicher Browser-Fallback Pflicht (wgpu
kennt keine Mesh-Shader — die Nanite-Idee rettet sich als
Compute-Meshlets mit Indirect-Rufen). Beschluss 2026-12-10: ein
eigener Meilenstein, kein Nachrüstsatz.*

- [x] Meshlet-Pipeline: Meshes clustern, Culling auf der GPU
      (Frustum plus Hi-Z-Verdeckung), Zeichnen über Indirect-Rufe
      — die Desktop-Stufe des M16-Baukastens
      (fertig 2026-12-18: `re_render::meshlet` zerlegt den
      Indexraum der Meshes in Ballen aus ≤ 32 Dreiecken und ≤ 64
      Vertexen — deterministische Grenzflächen-Ausweitung
      (nächster Dreieck-Mittelpunkt zum laufenden Cluster-
      Schwerpunkt, ID-Tiebreak), ein räumlicher Fallback, wenn die
      Grenze versiegt, Bereiche je Mesh und Welt-Kugeln, die die
      umgeformten Vertexe des Ballens nachweislich umschließen
      (8 Unit-Tests). Auf der GPU entscheidet ein neuer Graph-
      Knoten `d-msl` (`cs_msl`) je (Instanz, Meshlet)-Paar —
      Instanz-Frustum auf der Weltkugel, Verdeckung nur in
      Meshlet-Feinheit durch dieselbe eine Frame nacheilende
      Hi-Z wie im Maschen-Pfad — kompaktiert Instanz-IDs in
      Meshlet-Schubladen (atomicAdd, darum je Schublade als Menge
      abgeglichen) und füllt je Meshlet eine
      `DrawIndexedIndirectArgs`-Zeile; die Geometrie-Shader sind
      unverändert dieselben wie im Getrieben-Pfad, Kanal-Parität
      ist damit Bauart. Opt-in über `GdrFrame::with_meshlets`
      (Meshlet- und Maschen-Konfiguration schließen sich aus).
      Beweis-Tor `re-wgpu/tests/meshlet.rs`, vier Gates grün auf
      dem Software-Adapter: Pass-Folge d-cull → d-msl → d-geometry
      → d-hiz, konservative Rahmen-1-Sicht (durchlässige Pyramide),
      Rahmen-2-Trennung innerhalb EINER Instanz — 7 von 25 Ballen
      des Gitters fallen hinter der Wand, 18 bleiben offen, eine
      Entscheidung, die die Maschen-Stufe nicht einmal ausdrücken
      kann — und der CPU-Spiegel `meshlet::cull` sagt Zug für Zug
      dasselbe über Anzahlen, Arg-Zeilen und sichtbare Mengen je
      Meshlet, gebaut auf der Pyramide aus der zurückgelesenen
      Rahmen-1-Tiefe; dazu der Meshlet-G-Buffer bytegleich zum
      klassischen Pro-Batch-Pfad. Die vier Bild-Pins blieben
      byte-identisch; Mesh-Shader bleibt ein späterer
      M19-Kasten)
- [x] Visibility Buffer plus Bindless-artige Texturarrays;
      Material-Abfragen durch den bestehenden Knotengraph-
      Compiler
      (fertig 2026-12-18: die Geometrie-Zeichnung wirft jetzt ein
      gepacktes u32-Wort je Pixel — Meshlet (15) | Schublade (12) |
      Dreieck (5), freie Pixel 0xFFFFFFFF — plus Tiefe über die
      gemeinsamen Meshlet-Indirect-Zeilen, und ein neuer Graph-
      Knoten `d-vis` (`cs_vis`, eingeordnet nach `d-hiz`, vor
      `d-light`) materialisiert den G-Buffer vollflächig aus diesem
      Wort: Er löst das gewinnende Dreieck aus dem Schlüssel-Pool
      neu auf, interpoliert mit den Bildschirm-Gewichten des
      Rasterers (bildschirm-lineare Kanten, clip-w perspektivisch —
      dieselbe Formel wie im Spiegel) und holt die Oberfläche aus
      einer Platte 64-Byte-Records (Albedo+Metallisch,
      Rauheit+Materialnummer, uv-Wandlung, Palettenschicht,
      Graph-Mischung) plus einem Bindless-artigen RGBA8-
      Texturarray — ADR-0003' zweite Oberflächenquelle auf
      demselben Beleuchtungs-Pass. `re_render::sichtpuffer` ist der
      CPU-Spiegel von Schlüssel-Format, Cull-Reihenfolge,
      Tiefenvergleich, Baryzentriken und der Abruf-/Pack-Kette.
      Opt-in über `GdrFrame::with_meshlets(..).with_vis()` (die
      Stufe braucht die Meshlet-Kette — der Eingang weist sie
      sonst ab — und die Maschen-Konfiguration bleibt unberührt);
      Velocity reitet die statische 0 des Meshlet-Pfads (die
      Geometrie-Zeichnung klärt das RG16F-Ziel schwarz, weil wgpu
      Storage-Bindings für dieses Format verbietet, darum trägt
      `cs_vis` nur gb0 und gb1). Beweis-Tore grün auf dem
      Software-Adapter: `re-wgpu/tests/sichtpuffer.rs` — Pass-Folge
      d-cull → d-msl → d-geometry → d-hiz → d-vis → d-light →
      d-tonemap, der CPU-Spiegel malt dasselbe Bild Wort für Wort
      (Tiefe auf 1e-5 genau, null randläufige Pixel), der G-Buffer
      bytegleich zu `fetch` + `predict_gbuffer` inklusive
      Clear-Werten auf freien Pixeln, Kanal-Parität zum
      Meshlet-Pfad ohne Palette und ohne Graph, Paletten-Routing
      Wort für Wort (Schicht 0 rot, Schicht 1 grün, ohne Schicht
      Konstante) und ein gebundenes Programm, das 1 / 0.5 / 0
      nebeneinander mischt — dazu
      `re-editor/tests/sichtpuffer_graph.rs`: Das echte Kompilat
      des Knotengraph-Compilers (`wgsl()`) treibt `cs_vis`, während
      die echte Interpretation (`auswerten()`) die Referenz ist;
      `graph_mix` mischt je Schublade Record→Graph, ein Frame ohne
      Bindung führt allein das Record-Material (der Mischgrad gilt
      nur mit gebundenem Programm), und Lösen stellt den früheren
      Frame bitgenau her. Die vier Bild-Pins blieben
      byte-identisch)
- [x] Zwei-Pfad-Parität: die Streaming-Welt bytegleich zwischen
      schwerem und klassischem Pfad, Szene für Szene, bewiesen
      wie jeder andere Kasten
      (vollendet 2026-12-18: `re-wgpu/tests/zweipfad.rs` treibt
      dieselbe Instanz-Tabelle durch alle vier Stufen — klassische
      Batch-Liste, getriebene Tabelle, Maschen-Indirect,
      Sichtpuffer-Materialisierung — und fordert das Endbild Byte für
      Byte gleich, Szene für Szene: Halle mit zwei Lichtern,
      Mehframen-Okklusion hinter der wachsenden Hi-Z-Pyramide,
      Kaskaden-Schatten der Sonne, der Punktlicht-Würfelatlas und
      Temporal + FSR über drei Frames; eine Gegenprobe prüft, daß die
      Schattenbestellung die Pixel wirklich bewegt — ihre Tore sind
      nicht hohl. Mit dem Tor landen zwei echte Gebrechen: Im
      Getriebemodus blieb das Batch-Prep leer, darum malten
      `d-shadow`/`d-pshadow` auf der schweren Stufe schweigend leere
      Schattenkarten — das Werfer-Prep kommt nun Zug um Zug aus der
      Instanz-Tabelle; und `cs_vis` schrieb die Objekt-Normale in
      gb1, wo beide Zeichenstufen die Welt-Normale tragen (der
      CPU-Spiegel stimmte mit dem Shader überein, darum blieben die
      Tore der Kiste 2 grün), und beleuchtete die Rückseite
      gedrehter Geometrie, als sähe sie die Kamera. Daß die
      Graph-Eingänge der Sichtpuffer-Stufe (`welt`, also `hoehe`)
      Objekt-Raum bleiben, steht hier ehrlich notiert — außerhalb des
      Paritätsgebiets, für einen späteren Graph-Kasten. Alle vier
      Bild-Pins unverändert — auf der Vorwärtsstufe rührte nichts;
      der Editor-Viewport bleibt unberührt)
- [x] GPU-Zeitstempel im Profiler-Panel — Millisekunden je Pass,
      echte Zahlen, der Profiler der Doktrin
      (vollendet 2026-12-18: `re_wgpu::passclock::PassClock` hält ein
      Query-Set mit Zwei-er-Schlitzen je benannter Stufe der
      Deferred-Kette — Einzelpässe stempeln durch ihren Deskriptor,
      Schleifen-Stufen (Hi-Z-Level, Schatten-Kaskaden,
      Punktlicht-Würfel, optional gebundene Äste) umschließt der
      Encoder-Stempel, sodass die Stufe als Ganzes misst, auch wenn
      ihr Ast leer läuft. Höchstens eine Runde reist heim — über den
      eigenen Frame-Encoder der Kette (Resolve → Staging → asynchrones
      Map); der Bericht kommt einen Frame nachhängend in
      Graphausführungsordnung, und `WgpuBackend::gpu_passbericht()`
      speist jeden Eintrag durch dieselbe `prof.section`-Tür wie die
      Box-AC-Uhr — Panel und Agentin lesen dieselben Zahlen. Treiber
      ohne `TIMESTAMP_QUERY` behalten die schweigende Uhr: keine
      Abfragen, Rendering Bit für Bit gleich, alle vier Bild-Pins
      unverändert. Beweistore: `re-wgpu/tests/passclock.rs` (blinde
      Pässe, ehrliches Unterwegs-Verweigern) und
      `re-wgpu/tests/passbericht.rs` (der echte Bericht der Kette auf
      dem Software-Adapter — d-cull 0,17, d-geometry 0,24, d-light
      0,28, d-tonemap 0,14 ms, jeder Name aus dem Stammbuch der
      Kette, das Rad rahmt Frame für Frame neu). Der Editor-Viewport
      malt weiter die Vorwärtsstufe, darum zeigt sein Panel Box ACs
      `gpu:szene`/`gpu:overlay`; die Stufen-Zeilen reiten dieselbe
      Tür, sobald ein Prozess die Kette fährt)
- [x] Textur-Streaming und virtuelle Texturierung: seitenweise
      gelieferte Karten auf dem zentralen VRAM-Haushalt
      (docs/vram.md) — die andere Hälfte des schweren Pfads, damit
      große Textursätze nicht resident liegen (Lücken-Abgleich
      2026-12-16)
      (fertig 2026-12-18: `re_render::kachelstrom` ist der CPU-Kern —
      eine Seitentabelle über der Mip-Pyramide der RGBA8-Ebenen und
      ein LRU-Strom, der Nachbestellungen bis zum Byte-Budget unter
      einer Slot-Decke befiehlt und die unbeliebtesten Seiten entlässt;
      deterministisch und GPU-frei, 14 Einheiten-Türen. Der
      Materialisierungs-Pass `cs_vis` in `re-wgpu` tastet nun
      seitenvermittelt: ein 128×128-Slot-Arrangement (je vier
      64er-Seiten pro Ebene, unter dem Ebenen-Limit gehalten) plus ein
      Seiten→Slot-Speicherpuffer an Bindung 16, Nächster-Texel per
      Ganzzahl-Rechnerei — `pal_wrap` folgt dem CPU-Spiegel
      `wrap_floor` (Klemmung inklusive), darum bleiben Sichtpuffer-,
      Zwei-Pfad- und Graph-Tor bytegleich. `GdrFrame::with_vis_budget`
      gibt die Residenz an den Strom; ohne ihn bucht der Vollvorrat
      alles synchron — ein Sample-Pfad, die alten Türen unberührt. Das
      Tor `re-wgpu/tests/kachelstrom.rs` beweist Parität (Strom gleich
      dem Vollvorrat nach dem Einlaufen, nur die nötigen 32 von 256
      Seiten resident), Wirksamkeit (ein 4-Seiten-Budget schreibt
      tausende Bytes weiß, darum ist das Paritätstor nicht hohl) und
      Wanderung (zieht der Bedarf aus einer Ecke ab, entlässt der Strom
      und füllt neu — der eingelaufene Frame wieder bytegleich zum
      Vollvorrat))

## M20 — Deterministische Fäden ✅

*Der schwerste der Notizen ist keine Code-, sondern eine
Doktrin-Frage: Parallelität muss jede Maschine bytegleich halten.
Geplant als eigener sorgfältiger Meilenstein, sobald die
Inhalts-Ära läuft.*

- [x] Ein Task-Modell mit fester Join-Reihenfolge: Arbeit teilt
      sich über Kerne, Ergebnisse verschmelzen auf jeder Maschine
      in derselben Reihenfolge, keine Fließkomma-Umgruppierung —
      Beweis: Zwillingsläufe, Bytevergleich
- [x] Erste Abnehmer-Kandidaten: eine Bake-Farm im Editor, die
      M17-Feldlöser, Streaming-Dekompression

## M21 — Der Spiel-Kreislauf-Kasten: Spiele, die man in der Hand hält ⬜

*Beschluss des Rundgangs vom 2026-12-10
([capability-matrix.de.md](capability-matrix.de.md)): Die Engine muss
nachweisbar SPIELBAR sein — Kurs des Autoren: nach dem Startkasten,
„wir bauen sie für andere, die damit arbeiten". Läuft nach M16, vor
M17.*

- [x] Eingabegeräte: Gamepad, Touch und Tasten-Belegung über eine
      geräte-freie Aktions-Naht — dieselben Türen wie die Maus
      (`re-platform::input` wächst; layout-freie Tasten bleiben)
- [x] Haptik: Ruckeln und adaptive Rückmeldung, wo der Treiber
      mitredet (`re-platform::haptics`, evdev-Force-Feedback hinter
      derselben Tür)
- [x] Spielstände: Plätze, Auto-Rettung, versionierte Hüllen —
      dichte Serialisierung, bewiesen durch Zwillings-Speichern und
      -Laden auf Byte-Gleichheit (`re-platform::saves`, Hülle RSAV1)
- [x] Pausen-Naht und Zeitlupe für Spielende (der schritt-feste
      Kern bleibt unangetastet) — `re-platform::pace`
- [x] Optionen-Menü im Spiel: Grafik/Ton/Steuerung lesen genau das
      Einstellungs-Dokument, das der Editor editiert — `re-platform::options`
- [x] Bild-Aufnahme und Foto-Modus; Erfolgs- und Statistik-Nähte für
      die Beglaubigungs-Nachbarn (M10) — `re-platform::photo`
      + `WgpuBackend::shoot_png`, `re-platform::achievements`
- [x] Spieler-HUD und Widget-Kasten: Knöpfe, Listen, Ziehen — der
      Front-Baukasten des Editors (M3) zum Laufzeit-Kasten für
      Spieler verkleinert (Lücken-Abgleich 2026-12-16) — die Crate
      `re-hud`: Ereignis-Brief (Maus/Touch/Gamepad → `UiInput`) plus
      Anker, Balken, Listen
- [x] Übersetzung: Text-Tabellen, RTL/CJK-Setzung, reiche
      Text-Umschläge — Anfangsinhalte wollen sprechbar auslaufen
      (`re-platform::l10n`, `re-render::ui::script`)
- [x] Wurzelbewegung und Zu-Schichten: Clips, die den Körper im
      Spiel bewegen, zielendes Stehen und Nach-Setzen der Schritte
      verfahren darüber
      (`re-core::anim` — `RootTracker`, `AdditiveLayer`, `aim`/`plant`)
- [x] Geteilte Fläche: zwei Spieler, eine Maschine — die
      Kamera-Naht wächst um eine zweite Sicht (`re-render::camera` —
      `Viewport`, `split_views`, `view_at`; `re-wgpu` — `SplitView`,
      `render_splits`)

## M22 — Physik-Stufe II: Gelenke, Stepper, Räder ✅

*Beschluss 2026-12-10: ein eigener Meilenstein, der auf der
Löser-Naht reitet, die M14 Posten 4 (Wasser-Physik) bewiesen haben
wird. Läuft nach M21.*

- [x] Gelenk-Fügung: Scharniere, Kugelgelenke, Federn — Türen und
      Ragdolls; eine deterministische Zwangs-Kette im
      Zwillingslauf-Beweis (`re-physics`: `Joint`, `World::add_joint`,
      `tests/joints.rs`)
- [x] Figuren-Stepper: Kapsel gegen Relief und Wasser; Hänge,
      Stufen, Sprünge — Parität mit den Wasser-Kästen (`re-physics`:
      `Stepper`, `tests/stepper.rs` bis zum bitgenauen Zwillingslauf)
- [x] Fahrzeuge: Rad-Bewegung auf demselben Löser; Boote koppeln
      ans M14-Meer (`re-physics`: `World::add_kart`, `kart_drive`,
      Scharnier-Motoren, `tests/vehicle.rs` bis zum bitgenauen
      Zwillingslauf)
- [x] Stoff und weiche Körper als späterer Kasten, wenn die
      Nachfrage ihn nennt *(genannt 2026-12-23 und gelandet: `Stoff` —
      ein Punktnetz mit Streck-, Scher- und Biegezwingen als Tischtuch
      und Flagge, festhaltbar, von Ebenen und Kugeln mit Reibung
      gefangen — und `DruckKoerper`, ein Acht-Knoten-Quader, dessen
      Ruhevolumen eine unsichtbare Lunge atmet; beides Verlet mit
      Positions-Projektion, reine Grundrechenarten und `sqrt` in
      fester Reihenfolge, Eigenkontakt bewusst ausgespart;
      `tests/stoff.rs` bis zum bitgenauen Zwillingslauf)*

## M23 — Wirklichkeiten: VR und XR ⬜

*Urteil des Autoren 2026-12-10, gehalten 2026-12-11: der letzte
Meilenstein des ursprünglichen Kurses — die Engine packt ihn erst
an, wenn Kerne und Inhalte stehen; nichts davor wird dadurch
aufgehalten. Hinter ihm steht inzwischen nur noch die Patch- und
Update-Kette (M24). OpenXR-Weg, Stereo-Pipeline,
Bewegungs-Paritätsbeweise.*

- [ ] OpenXR-Sitzung plus Stereo-Render-Pfad durch den
      Render-Graphen
- [ ] Fortbewegungs-Kasten (Teleport, weich) mit Komfort-Stufen
- [ ] Steuerungs- und Hand-Eingaben durch die M21-Aktions-Naht
- [ ] Redliche Web-Absage: die Baukästen verbergen die VR-Türen,
      die kein Browser öffnen kann

## M24 — Patch- und Update-Kette: Spiele aktuell halten, ohne die Welt neu zu laden ⬜

*Beschluss des Autoren 2026-12-11: eigener Meilenstein, hinter alle
bestehenden Karten gehängt — die bisherige Reihenfolge bleibt
unangetastet. Der Verpackungs-Kern hat Datei-Patches schon bewiesen
(Overlay-Archive in `re-pack`, Manifeste in `buildkit`); dieser
Meilenstein macht daraus den Auslieferungs-Kreislauf, der nur
bewegt, was sich wirklich geändert hat.*

- [x] Update-Client (Launcher-Seite): `launcher.manifest.jsonl`
      holen, SHA-256 je Datei prüfen, den Stapel
      `[base, patch1, ...]` mounten
- [x] Lösch-Semantik: was oben entfernt wurde, verschwindet auch
      beim Spieler (Patches tragen Löschungen bewusst nicht —
      docs/packagefs.md; das Manifest entscheidet)
- [x] Versions-Kette: welcher Patch auf welchen Stand passt — die
      Semver-Tore stehen, die Patch-zu-Verbindungs-Landkarte muss
      ehrlich auflösbar bleiben
- [x] Ehrliche Anzeige: Patch-Größe, geprüfte Hashes, sauberer
      Rückfall auf den alten Stapel, wenn eine Prüfung fehlt
- [ ] Binär-Delta für große Einzeldateien (bsdiff-artig) — erst
      terminiert, wenn die Datei-Körnung auf echten Daten messend
      zu grob ist *(gemessen und gebaut 2026-12-24: sie ist zu
      grob — ein 2-MB-Mesh-Blob mit je einem geänderten Byte alle
      20.000 bewegt die Kette aus den Kisten 1–4 voll mit
      2.097,152 Bytes, wo das neue RDIF1-Delta mit 1.018 auskommt
      (0,05 %); zwei Änderungen in einem 577-KB-Daten-Blob: 179 B;
      100 KB neuer Stoff vor einen 622-KB-Blob gesetzt: 102.561 B
      gegen die ganze Datei (84 % weniger). Trägern ist
      `re_pack::delta`: ein gieriger Sucher auf einer
      Suffix-Tafel (deterministische Verdopplung mit stabilen
      Zähl-Sortierungen) legt einen Kontroll-Strom aus
      Kopier-/Literal-Anweisungen und einen Differenz-Daten-Strom,
      beide durch zstd Stufe 3, unter einem 96-Byte-Kopf mit den
      SHA-256 von Basis und Ziel — falsche Basis oder ein
      angerissenes Delta sind ein Fehler, nie ein halbes Bild
      (`tests/delta.rs`, `tests/koernung.rs`, bitgleiches
      Nachbacken bewiesen). Das Werkzeug kennt `re-pack delta` und
      `re-pack falte`; der Auslieferungs-Lauf kennt
      `update::anwende_deltas` und `re-pack update apply -deltas`
      und versucht das side-by-side-Angebot `<pfad>.rdif` mit
      sauberem Rückfall auf die ganze Datei — der nackte
      `anwende`-Pfad bleibt unangetastet, die Kisten 1–4 behalten
      ihre bitgleichen Tore. Die Verleger-Seite legt die Angebote
      seit 2026-12-25 selbst: `assemble … -vorher <alte-auslage>`
      (Bibliothek: `release::lege_delta_angebote`) backt ein
      `<pfad>.rdif` neben jede geänderte Datei der vorigen
      Auslage — neue, unveränderte und Meta-Dateien bleiben
      offerfrei, das Manifest nennt Angebote bewusst nicht, und
      der `doctor` prüft Magie, Kopf und Ziel-Summe gegen die
      Nachbar-Datei; ein End-zu-End-Tor zeigt den gefalteten
      Blob-Lauf über den Diener (re-pack: 12 Update-Tore). Offen:
      `buildkit` backt seine Veröffentlichung noch ohne dieses
      Vorher-Koppel, und ein Delta bindet genau eine Basis
      — längere Ketten gehen weiter Schritt für Schritt*

## M25 — Wasserwelt: alles unter der Oberfläche ⬜

*Autoren-Beschluss 2026-12-12 (der Kochtopf auf dem Herd, und ein
Tauchgang darunter): Eine Küchen-Beobachtung wird Meilenstein —
bewegtes Wasser bricht das Licht, sodass der Topfboden zu schwimmen
scheint; die Sonne wirft kriechende Muster-Netze (Kaustiken) auf
Sandböden; und tief unten wird es finster bis auf die helle Haut über
mir, während trübes Wasser jedem Lichtstrahl das Leben schwer macht.
M14 gab dem Wasser seine Oberfläche und seine Strömung; dieser
Meilenstein ist die zweite Hälfte — alles, was man *durch* es
hindurch sieht, was es beleuchtet und was es trägt. Er baut auf
M14s Flachwasser-Löser und Brecher-Kästen auf und landet hinter der
Sicherheits-Phase, solange der Autor nicht anders entscheidet.*

- [ ] Brechungs-Durchgang (Echtzeit): die Szene OHNE Wasserflächen in
      ein Zusatz-Bild rendern, es durch die Oberflächen-Normalen von
      See und Flüssen sampeln (Schirm-Raum-Versatz), Fresnel-Mischung
      mit der bestehenden Spiegelung, Tiefen-Fade zum sichtbaren
      Grund; nur opt-in-Türen, Idle-Bild und beide Beweis-Stempel
      bleiben bitgleich *(erster Schlag gelandet 2026-12-23: der
      Brechungs-Kern `re_render::brechung` — Schirm-Raum-Parallaxe
      aus der Abplattung des scheinbaren Grunds (`tiefe·(1−N_LOT)·
      n.xz/cos`), Fresnel als Schlick-Polynom, Tiefen-Fade als
      rationale Beer-Form `1/(1+k·d·3/Trübung)` je Kanal mit
      Rot-zuerst-Extinktion; der WGSL-Spiegel `brechung.wgsl`
      (`re_wgpu::BrechungGpu`) hält Tap-Parität — bitgenau wo die
      Brüche Identitäten sind, Ulps sonst; die opt-in-Tür
      `meer.brechung` meldet Versatz, Fresnel, Durchlässigkeit und
      mischt auf Wunsch Grund und Spiegelung zur fertigen Farbe —
      der Viewport bleibt unangetastet, Idle-Bild und Beweis-Stempel
      bitgleich; das Zusatz-Bild der Szene OHNE Wasser tatsächlich
      durchzusamplen bleibt dem Viewport-Pass vorbehalten)*
- [ ] Kaustiken auf dem Grund: animierte Lichtmuster, getrieben von
      demselben Spektralblatt, das schon weiß, wo sich Kämme ballen,
      auf Sand und Fels projiziert, Stärke nach Wassertiefe und mit
      der Trübung ausklingend; ehrlich als Echtzeit-Näherung
      dokumentiert, nicht als getracktes Licht *(erster Schlag
      gelandet 2026-12-23: der Kaustik-Kern `re_render::kaustik` —
      die diskrete Laplace-Kurve des scrollenden Spektralblatts
      (Fuenferstern des Ozean-Abtasters, Schritt = Gitterweite) und
      der paraxiale Fokus `1 - 0.25 * tiefe * kurve`, worin 0.25 =
      (n-1)/n die Brechkraft der Wasseroberflaeche ist; ueber dem
      Linienfokus klemmt die Kappe 6 — die Naeherung tut nicht so,
      als traege sie mehr; der Farb-Fade ist die bestehende rationale
      Beer-Form aus `crate::brechung` — Rot stirbt zuerst, Truebung
      dunkelt alles (eine Wahrheit, nicht zwei Regler); der
      WGSL-Spiegel `kaustik.wgsl` (`re_wgpu::KaustikGpu`) haelt
      Tap-Paritaet — ruhige Blaetter bitgenau, krause innerhalb der
      FMA-Ulps; die opt-in-Tuer `meer.kaustik` meldet Kurve, rohen
      Fokus, Helligkeit, gefaerbtes Muster sowie Kachel- und
      Wertstempel — das Muster wandert von selbst mit dem Blatt; es
      tatsaechlich auf die Grund-Geometrie zu projizieren bleibt dem
      Verbraucher vorbehalten, der Viewport bleibt unangetastet,
      Idle-Bild und alle Beweis-Stempel bleiben bitgleich)*
- [ ] Extinktion und Tiefen-Gefälle: Beer-Lambert-Dämpfung entlang des
      Blickstrahls unter Wasser — Rot weicht zuerst, tiefes Wasser wird
      blaugrün und dunkler, je tiefer man schwimmt, und nach oben
      sieht man die helle Haut der Oberfläche; Trübung skaliert
      denselben Koeffizienten, damit eine Handvoll Sediment die Welt
      sichtbar verdüstert *(erster Schlag gelandet 2026-12-23: der
      Tiefenlicht-Kern `re_render::tiefenlicht` — Dämpfung entlang
      der Blickstrecke und Umgebungslicht auf Kameratiefe, beide
      durch dieselbe rationale Beer-Form aus `crate::brechung` (eine
      Wahrheit, nicht zwei Regler; Rot stirbt zuerst, Trübung
      dunkelt alles), dazu der Snell-Fenster-Faktor linear vom
      Kritik-Kosinus 1/n zum Lot — wer flacher als 48,6° zur
      Oberfläche schaut, sieht keine helle Haut, sondern die
      gespiegelte Finsternis; der WGSL-Spiegel `tiefenlicht.wgsl`
      (`re_wgpu::TiefenlichtGpu`) hält Tap-Parität — saubere
      Achs-Sonden bitgenau, 997 wilde LCG-Richtungen innerhalb der
      FMA-Ulps; die opt-in-Tür `meer.tiefenlicht` meldet Dämpfung,
      Umgebung, Fenster, Haut und Wertstempel — den Blickstrahl
      tatsächlich gegen die Szene zu laufen und die Kamera
      unter Wasser zu setzen bleibt dem Verbraucher vorbehalten,
      der Viewport bleibt unangetastet, Idle-Bild und alle
      Beweis-Stempel bleiben bitgleich)*
- [ ] Trübung und Befeuchtung als Autor-Türen: klares bis milchiges
      Wasser, dunkler werdender Sand — je eine Registry-Tür, Maus und
      Agentin durch dieselbe (füttert M16s Material-Zeit)
      *(erster Schlag gelandet 2026-12-23: die Sicht-Tiefe
      `re_render::brechung::sicht_tiefe` stellt die rationale Beer-Form
      exakt um — die Saeule, die einem Kanal nur noch ein Viertel
      seines Lichts laesst, ist `truebung/k`, Grundrechenarten allein,
      ohne Logarithmus; ein Kanal ohne Extinktion meldet TIEFE_MAX als
      ehrliches unbegrenzt — und der Benetzungs-Kern
      `re_render::benetzt` haelt die zwei Wirkungen des Wasserfilms
      zusammen: Daempfung (`1 − 0.75·saugkraft·feuchte`), kuehle
      Film-Beimischung und ein Glanz, der linear mit der Naesse aus
      der trockenen Haut tritt; bei `feuchte` 0 bleibt die Basis
      bitgenau und der Glanz exakt null, die trockene Welt wird nicht
      um eine Bitstelle bewegt. Die Tueren `meer.truebung` (Klarheit
      0..=1 — Kleidung von klar bis milchig, Sicht-Tiefe je Kanal,
      Durchlaessigkeit an den Muster-Saeulen 0,25/1/4/16 Metern,
      Wertstempel; der `optik`-Block wie bei `meer.brechung`
      einzeln ueberschreibbar, `klarheit` gewinnt ueber
      `optik.truebung` — eine Wahrheit, nicht zwei Regler) und
      `meer.befeuchtung` (Naesse, trockene Basis-Albedo, Saugkraft,
      Beimischung und Film-Glanz — meldet nasse Albedo, Glanz,
      Dunkel-Faktor, Kleidung und Wertstempel) melden Maus und
      Agentin durch dieselbe Hand; zweimal gleiche Gaben geben
      bitgleiche Meldung (Zwillingstest genagelt), vier Goldstempel
      je Tuer festzunagelt. Ehrlich: dieser Schlag meldet die
      Autoren-Zahlen — ein WGSL-Spiegel des nassen Grunds gehoert
      nicht dazu und bleibt, wie das tatsaechliche Absaugen der
      Naesse, dem Verbraucher vorbehalten (M16s Szenen-Eingang
      `feuchte` zapft dieselbe Matte); an der Szenen-Pipeline wurde
      nichts angefasst, Idle-Bild und alle Goldstempel bleiben
      bitgleich)*
- [ ] Strömungen die tragen und ziehen: ein Oberflächen-Driftfeld aus
      dem vollen Stokes-Drift des Spektralblatts, das Schwimmer und
      Treibgut langsam Richtung Strand oder offene See schiebt, und
      darunter ein Sog, der nach unten zieht — beides wächst mit dem
      Fetch: klein an der Brandung, am stärksten auf offener See
      (ehrlich als grobe Stufe); dazu ein Riss als Feature der
      Brandungszone, der kanalbasiert durch die Brecher seewärts
      trägt — die Tür meldet Drift, Sog und Riss an der Stelle, Maus
      und Agentin durch dieselbe Hand; `schwimmen` erbt das Feld statt
      des groben Wind-Faktors, und die Treiber-Kiste zapft dieselbe
      Rechnung
      *(erster Schlag gelandet 2026-12-23: der Kern
      `re_render::stroemung` haelt die vier Wirkungen in
      Haus-Arithmetik zusammen — Wind-Drift (derselbe Faktor wie in
      `schwimmen`, eine Wahrheit), Stokes-Drift erster Ordnung aus der
      Tiefe-Wasser-Relation `ω = sqrt(G·k)` (landwaerts, quadratisch in
      der Hoehe), Riss mit Fetch-Verwehung (nur in Brandungsnahe,
      seewaerts) und Sog, der mit dem Fetch waechst — auf offener See
      am staerksten, Benutzerwunsch — ueber die rationale
      Saettigungskurve `abstand/(abstand+250)`, ohne Transzendente;
      die Tuer `meer.stroemung` meldet Fetch-Faktor, Drift-Anteile,
      Strom, Betrag, Sog, Kleidung (kaum bis gefaehrlich) und
      Wertstempel — bei Wind 0, glatter See und ohne Riss liegt alles
      bitgenau auf null, Zwillinge melden bitgleich, vier Goldstempel
      festzunagelt; ehrlich: `schwimmen`-Verbrauch, WGSL-Spiegel und
      die Treiber-Kiste bleiben dem Verbraucher-Schritt vorbehalten,
      an der Szenen-Pipeline wurde nichts angefasst, Idle-Bild und
      alle Goldstempel bleiben bitgleich)*
- [ ] Brandung an Wänden: wo eine Welle auf Mauer, Buhnkopf oder Rumpf
      trifft, schlägt sie auf — Anschlagpunkt und Sprunghöhe aus der
      Energie der laufenden Welle (gesättigt, nie über das Ziel
      hinausschießend); der zerstäubende Schaum fällt auf dieselbe
      Matte wie der Brecher-Schaum (`schaum_abtasten`) und nagt mit
      der Frische; Kern, WGSL-Spiegel und Tür melden Anschlag, Höhe
      und Schaum tapgenau
      *(erster Schlag gelandet 2026-12-24: der Kern
      `re_render::anschlag` haelt den Anschlag in Haus-Arithmetik —
      Kamm-Ankunft als Dreieck `|2p−1|` über der Phase
      `bruch(zeit/T)` (Tiefe-Wasser-Periode, kein Sinus), Einfall als
      Betrag des Skalarprodukts normierter Zeiger, Schlag gesättigt
      (glatte See schlägt bitgenau nicht an), Sprunghöhe
      `0,8 · H · schlag` nie über das Ziel, Treffer-Rampe über eine
      Viertel-Sprungbreite mit Zehenbreit Sprühgrenze, Schaum als Zahl
      für dieselbe Matte wie der Brecher-Schaum; die Tür
      `meer.anschlag` meldet Periode, Krone, Einfall, Schlag,
      Sprunghöhe, Treffer, Schaum, Kleidung (keiner bis brechend) und
      Wertstempel — Zwillinge melden bitgleich, vier Goldstempel
      festzunagelt; ehrlich: WGSL-Spiegel, Schaum-Matten-Verbrauch und
      Autor-Routine bleiben dem Verbraucher-Schritt vorbehalten, an
      der Szenen-Pipeline wurde nichts angefasst, Idle-Bild und alle
      Goldstempel bleiben bitgleich)*
- [ ] Tubes an Brandungen: der Brecher-Typ aus dem Verhältnis von
      Wellenhöhe zu Wassertiefe (spülend, rollend, stoßend)
      entscheidet, ob sich die Kammlinie überrollt und eine Walze
      steht — Röhren-Länge und Wölbung als Melde- und Autor-Zahlen
      für Kamera, Silhouette und Surfer-Station; Kern und Tür melden
      Typ, Wölbung und Röhre — ehrlich als Silhouetten-Modell, nicht
      als getrackte Luftöhle
      *(erster Schlag gelandet 2026-12-24: der Kern `re_render::walze`
      haelt die Typus-Rechnung in Haus-Arithmetik — relative Tiefe
      `H/t` als Scheide, zwei rationale Rampen als Zelt über
      spuelend/rollend/stossend, Wölbung als Rollend-Anteil, Röhre als
      Länge `1,6·H·w` und lichte Höhe `0,55·H·w` für Kamera,
      Silhouette und Surfer-Station; die Tür `meer.walze` meldet rel,
      Typus, die drei Gewichte, Wölbung, Röhrenmaß und Wertstempel —
      glatte See heißt spuelend und steht bitgenau ohne Walze,
      Zwillinge melden bitgleich, vier Goldstempel festzunagelt;
      ehrlich: WGSL-Spiegel, Surfer-Station und Kamera-Zapfen bleiben
      dem Verbraucher-Schritt vorbehalten, an der Szenen-Pipeline
      wurde nichts angefasst, Idle-Bild und alle Goldstempel bleiben
      bitgleich)*
- [ ] Treiber: kleine Objekte, die die Strömung mitnimmt (M8s
      Partikel-Pfad) — ein Blatt schommelt oben, ein schweres Körnchen
      sinkt langsam, die Dichte entscheidet; aussetzen, treiben und
      wieder einfangen über dieselben Türen, die die Strömung melden
      *(erster Schlag gelandet 2026-12-24: der Kern `re_render::treiber`
      führt einen Treiber-Zustand (Weltstelle, Tiefe, Dichte) durch den
      Takt und zapft dafür denselben Strom-Kern an wie die Tür
      `meer.stroemung` — volle Mitnahme ohne Schlupf, Sinkrate
      `sog + (dichte−1)·0,05` mit Auftrieb unter 1, Oberfläche und
      Sohle fangen ein, was dort anliegt, Status schwimmt, schwebt,
      sackt oder liegt; die Tür `meer.treiber` setzt aus, treibt und meldet
      Zustand, Geschwindigkeit, Sinkrate und Wertstempel — ruhiges Feld
      bei Dichte 1 liegt bitgenau still, Zwillinge melden bitgleich,
      vier Goldstempel festzunagelt; ehrlich: keine Eigenträgheit und
      kein Rotationsspiel (dokumentiert), M8s Partikel-Pfad und
      Schwimmen-Verbrauch zapfen dem Verbraucher-Schritt vorbehalten,
      an der Szenen-Pipeline wurde nichts angefasst, Idle-Bild und alle
      Goldstempel bleiben bitgleich)*
- [ ] Strand-Sediment: die Brandung schiebt Sand und Muscheln hin und
      her (Grundlast), Brecher über Sandboden wirbeln Fahnen auf
      (Resuspension), und die Fahne wandert langsam zu Boden, wo das
      Wasser ruht, und baut den Grund wieder auf (grobe Ablagerung,
      ehrlich als grobe Stufe gekennzeichnet); das Konzentrations-Feld
      IST die
      Trübung — eine Wahrheit, nicht zwei Regler
      *(erster Schlag gelandet 2026-12-24: der Kern `re_render::sediment`
      hält die Rechnung in Haus-Arithmetik — Brechen-Gewicht als
      `rollend + stossend` aus demselben Walzen-Zelt (keine zweite
      Scheide), Nachschub `0,35·sandig·b·H` (Fels wirbelt bitgenau
      nichts), Absetzen `0,5·(1−min(1, Strom/0,25))`, stationäre
      Lösung `resusp/(resusp+absetz+0,15)` als Konzentration immer
      unter eins und bei glatter See bitgenau null, Grundlast
      quadratisch im Schub mit vollem Deckel, Aufbau `absetz·konz`;
      die Klarheit `1−konz` ist exakt komplementär und genau die Zahl,
      die `meer.truebung` als 'klarheit' nimmt — eine Wahrheit, nicht
      zwei Regler; die Tür `meer.sediment` meldet alles samt Kleidung
      (klar bis sandbrei) und Wertstempel, Zwillinge melden bitgleich,
      vier Goldstempel festzunagelt; ehrlich: grobe Stufe — keine über
      die Zeit geführte Karte, keine Korn-Sortierung, Verbraucher
      führen die Zeit; an der Szenen-Pipeline wurde nichts angefasst,
      Idle-Bild und alle Goldstempel bleiben bitgleich)*
- [ ] Physikalisch getrackte Kaustiken (die M7-Spur): dielektrisches
      Material im Pathtrader-Kern und seinem WGSL-Spiegel — Snell,
      Totalreflexion, Fresnel; der Bake zeigt dann die echten Brenn-
      linien, die der Echtzeit-Durchgang nur nähert, Parität Zug um
      Zug wie immer
      *(erster Schlag gelandet 2026-12-24: der dielektrische Zweig im
      Kern `re_render::pt` — `refrakt` (Snell in Vektorform,
      Totalreflexion als `None`) und `fresnel` (Schlick, Fünfte Potenz
      als Multiplikation, Randwerte bitgenau), eine IOR-Tabelle an der
      Szene: fehlender, `<= 1.0` oder `NaN`-Wert = Diffusfläche, der
      diffuse Pfad bleibt BITGENAU der alte (Paritätswache); ein
      Dielektrik-Schritt zieht genau einen Stromzug. Der
      `sdf::trace`-Kern lässt Strahlen, die im Innern eines Körpers
      starten, erst entkommen — aussen ist die Rechnung Zug für Zug
      die alte, der Spiegel-Test `sdf` bleibt grün. Die Brennlinien-
      Tore: eine Glaskugel bündelt an ihrem Brennpunkt über das
      Zehnfache der nackten Stelle, die Brennpunkt-Summe stempelt von
      Lauf zu Lauf bitgleich (`9cca5d8262f94f67`); ehrlich: der
      WGSL-Spiegel `pt.wgsl` zieht noch nicht nach — ohne IOR-Tabelle
      ist sein Pfad unverändert gültig, die Zug-um-Zug-Parität für
      Dielektrika kehrt mit dem Spiegel zurück; keine Editor-Tür, die
      M7-Spur ist Kernarbeit)*
- [ ] Beweis-Szenen: der **Topf-Test** — Topf, schwallendes Wasser
      (M14s Löser), gestreifter Boden — in der die Oberflächen-
      bewegung das Bodenbild sichtbar durch das Wasser schwimmen muss,
      Stempel-Paare headless-vergleichbar in beiden Zuständen; und
      der **Strand-Test** — ein Brecher über flachem Sand hebt eine
      Sediment-Fahne, die Trübung steigt, das Wasser klart wieder auf
      wie die Fahne sinkt, eine von Lauf zu Lauf vergleichbare
      Stempel-Kette
      *(erster Schlag gelandet 2026-12-24: der Kern `re_render::beweis`
      beweist beide Szenen headless in Haus-Arithmetik — der Topf tastt
      den gestreiften Boden am gebrochenen Ort (`Schwimmen = Neigung ·
      Tiefe · 0,25`, die Kleine-Winkel-Naeherung), sodass die ruhige
      Flaeche bitgenau den nackten Boden zeigt, waehrend M14s
      Schwall-Loeser das Bild sichtbar verbiegt; die Stempel-Paare
      stehen fuer beide Zustaende fest (`ea8e72bda425d325` Ruhe,
      `4d808e62a53d5e93` Wall, an 0,25-m-Streifen gelesen); die
      Strand-Kette fuehrt die Fahne durch die Zeit
      (`k += (resusp·(1−k) − absetz·k)·dt`) auf genau den Zahlen des
      Sediment-Kerns, bei Ebbe halbiert sich die Konzentration bitgenau
      je Schritt, und die Flut-Ebbe-Kette stempelt
      `a922607bd58500f7` von Lauf zu Lauf bitgleich; ehrlich: das ist
      der Rechen-Beweis, noch nicht das Fensterbild — die Szenen-
      Pipeline bleibt unangetastet, Idle-Bild und alle Goldstempel
      bleiben bitgleich, die Szenen-Anzapfung folgt in eigenem Schritt)*
- [ ] Raumklang: Hall- und Verdeckungszonen, dass Höhle und Feld
      ohne Autor-Glück verschieden klingen, und ein Tauch-Mix, wenn
      das Ohr unter Wasser geht — `route_reverb` (M8) ist die Naht,
      auf der das wächst (Lücken-Abgleich 2026-12-16)
      *(erster Schlag gelandet 2026-12-24: der Kern `re_audio::raumklang`
      — Hall-Zonen als Kreise mit Preset und Anteil (die erste tragende
      Stelle in Listenreihenfolge entscheidet, kein Raten), Verdeckung
      durch Scheiben mit rationaler Sehnen-Dämpfung
      (`1/(1 + lane·dichte)`, Höhe dreimal so hart wie Tiefe; freie
      Sicht liefert bitgenau die Eins) und der Tauch-Mix nach Tiefe:
      Pegel sinkt, der Eine-Pole-Pol wird träge, der Hall-Anteil
      steigt — bei Tiefe 0 stehen die Luftwerte exakt da. Die
      `Klanglage` reicht ihre Hallzeit unmittelbar durch
      `route_reverb` (M8), der zugehörige `Daempfer` lässt bei Pol 1
      jedes Sample bitgenau durch. Tore: Höhle gegen Feld mit
      demselben Impuls gemessen — der späte Schwanz wirft über das
      Zehnfache; der Entscheidungs-Walk stempelt von Lauf zu Lauf
      bitgleich (`28f05129a9b59604`); ehrlich: Mixer und Editor-Tür
      zapfen den Kern noch nicht an — die Szene liefert Geometrie,
      die Anzapfung folgt in eigenem Schritt; die Audio-Tore des
      Bestands laufen unverändert weiter)*
- *Depot-Gedanken, nicht eingeplant:* Perlen und Sprudeln,
      Regen-Tüpfel auf stehendem Wasser, wallende Wasserpflanzen, Eis
      und Zufrieren — jeder wird ein Kasten, wenn der Boden darunter
      existiert.

## M26 — Zerstörung aller Art: Dinge, die gut zerfallen ⬜

*Autoren-Beschluss 2026-12-12 (die Abriss-Liste des Nutzers): wird ein
Baum gefällt, soll er fallen wie Holz fällt; wird er gesprengt, soll
er in Splitter und Äste bersten;beim Auto bleibt die Delle, bis die
Welle bricht und der Tank geht; am Haus fliegt eine Wand raus oder das
ganze Haus geht über seine eigenen Lastpfade zu Stein; Bruch bleibt
Bruch — Stein zu Stein, Glas zu Splittern. Jeder Bruch ist
deterministisch (der Same wählt die Bruchlinien — gleicher Same,
gleiche Ruine), jede Tür ist eine Registry-Tür — Maus und Agentin
zerstören durch genau dieselbe. Baut auf M22s Gelenke (Scharniere,
Ausreißen; wo M22 noch nicht steht, reißt es ohne Scharnier) und auf
M14s Wasser-Kopplung (ein Aufschlag ist Verdrängung, keine Deko).
Hinter M25 eingeplant, solange der Autor nicht anders entscheidet.*

- [ ] Schaden als Zustand, nicht als Flag: materialgerechte Antwort
      nach Schwellen — Holz splittert, Stein platzt ab, Metall
      verbeult und reißt, Glas bricht; Schaden sammelt sichtbar an
      (vor dem Schrott kommt die Delle) und ist türseitig lesbar und
      reparierbar
      *(erster Schlag gelandet 2026-12-24: der Kern `re_physics::schaden`
      — Schaden als Summe, Stufe aus Schwellen: Holz splittert ab 0,25
      und bricht bei 1,0, Stein traegt mehr (0,35/0,75/1,2), Metall ist
      zaeh (Wirkung 0,45, Bruch erst bei 1,4), Glas ist spröde: ein
      Schlag unter der Schwelle hinterlaesst BITGENAU nichts, einer
      darueber bricht sofort; vor dem Schrott steht die Delle — die
      Stufe folgt der Summe und ueberspringt bei kleinen Schlaegen
      nichts. Energie teilt sich in Schlucken und Durchgang (der Rest
      wirft den Koerper weiter — M22s Naht); Reparatur senkt Summe und
      Stufe, bei Glas ehrlich Scheiben-Tausch; Muell (NaN, negativ)
      ruehrt nichts an. Tore: derselbe Schlag antwortet je Material
      anders; die Holz-Stufenkette 0,1,1,2,2,2,3...; Kette und
      Stufengang; der Entscheidungs-Walk stempelt von Lauf zu Lauf
      bitgleich (`cae311f1f008bd24`). Ehrlich: die `schaden.*`-Tuer
      fehlt noch — lesbar ist der Zustand ueber `bericht`/`stufe_wort`
      (ASCII) vorbereitet, die Same-Stueckelung wohnt in Kiste 2)*
- [ ] Deterministischer Zerbruch: Stückelung nach Same — gleiches
      Objekt, gleicher Schlag, gleicher Same ⇒ gleiche Stücke; die
      Brocken sind konvexe Physik-Körper mit eigener Material-Identität
      und werden über ein Trümmer-LOD ausgedünnt, damit alte Ruinen
      weniger kosten
      *(erster Schlag gelandet 2026-12-24: der Kern `re_physics::zerbruch`
      — Bruchstücke als Schnittmenge von Halbräumen: der Quader kommt
      mit seinen sechs Randebenen, jeder Bruch wirft genau eine Ebene
      dazu (drüben mit `−n`), darum überlappen die Stücke per Bau nie
      und füllen das Objekt exakt. Welcher Schnitt als nächster fällt,
      wo er sitzt und wie er liegt, entscheidet allein der Same —
      dieselbe Schlagfolge, bitgleich dieselbe Ruine. Die Ebene sitzt
      am Stück-Mittelpunkt mit Same-Versatz, auf 0,45 der kürzeren
      Seite begrenzt, damit beide Seiten atmen; gewählt wird das
      schlag-nächste Stück (ohne Schlag: das größte Volumen). Volumen
      und Ecken rekonstruiert: Ebennentripel als Ecken, 2D-Hülle pro
      Ebene, Divergenzsatz — alles Hausarithmetik, von Lauf zu Lauf
      bitgleich. `wurf` gibt Schwung vom Schlagpunkt weg, rational
      fallend mit der Entfernung; `als_brocken` übergibt an die
      Löser-Naht: massegleiche Quader mit Material aus `schaden`,
      damit jedes Trümmerstück seine eigenen Schwellen trägt (ehrlich:
      der Löser kennt noch keine convex hulls — Formtreue folgt mit
      seinem Convex-Hull-Körper). Tore: derselbe Schlag mit demselben
      Same stempelt bitgleich, ein anderer Same bricht anders; die
      Volumensumme hält bei 1, 2, 5, 13 und 33 Stücken (kein Hauch
      fehlt, keines ist hauchdünn); kein Eck entkommt der Kiste; das
      Tempo fällt mit der Ferne und fliegt nie zum Schlag zurück;
      Müll (NaN, negativ) wirft und zerfällt nicht. Der Zerbruchs-Walk
      stempelt von Lauf zu Lauf bitgleich (`7e4b84400ee11c01`).
      Ehrlich: das Trümmer-LOD (altes Geröll ausdünnen) wohnt noch
      nicht hier, und keine Tür ruft den Zerbruch auf)*
- [ ] Bäume: ein Säge-Schnitt setzt Kerbe und Fallrichtung; der Stamm
      fällt, bricht an der Kerbe, die Wurzeln reißen aus dem Grund;
      Sprengung fällt den Baum nicht — sie zerlegt ihn (Stamm zu
      Splittern, Krone zu Astwerk)
      *(erster Schlag gelandet 2026-12-24: der Kern `re_physics::baum`
      — `faellig` entscheidet aus Kerbe, Tiefe, Rückhöhe und Wind das
      Schicksal: sauber nach der Kerbe (bitgenau ihre Normale), Wind
      ab `8·Tiefe` m/s, Bock bei zu dünner Scharnierlinie oder Rück
      unter der Linie, Stecken ohne Biß; `wurzeln` rechnet Wurzelhalt
      ∝ Radius³ gegen das Kipp-Moment — reißt der Ballen, sitzt das
      Scharnier am Boden; `faellen` baut eine echte M22-Welt (Boden,
      Stumpf, Stamm, Scharnier) und fällt den Baum, bis er liegt —
      dorthin, wohin die Entscheidung zeigt, Zwillinge bitgleich;
      `explosion` zerschmettert Stamm und Krone durch
      `zerbruch::zerlege` — gleicher Same, bitgleich dieselben
      Splitter, Wucht zählt Stücke, Müll zerfällt zu nichts. Tore:
      Schicksalsscheidung über allen Schwellen; Windgrenze 2,6 hält /
      2,9 gewinnt; Kerb-Richtung bitgenau; der Fall liegt und zeigt
      nach +x; Wurzel hält bei Festigkeit 10 und reißt bei 1; die
      Explosion stempelt, und mehr Wucht splittert mehr. Der
      Fäll-Walk stempelt von Lauf zu Lauf bitgleich
      (`edc3f0701f76b5fa`). Ehrlich: keine Tür ruft den Baum auf;
      Stamm ist Quader statt Zylinder, Krone ein Kasten; der Bock
      simuliert den Scharnier-Bruch als Kick — Aufspringen gehört an
      die Kontakt-Naht)*
- [ ] Fahrzeuge: Schaden wandert von der Delle bis zum Totalschaden —
      Türen reißen ab, Achsen brechen (M22s Gelenke), ein brennender
      Tank raucht und zählt seine Zeit herunter, sein Bersten ist der
      nächste Knall in der Kette
      *(erster Schlag gelandet 2026-12-24: der Kern `re_physics::fahrzeug`
      — sechs Teile (Rahmen, zwei Türen, zwei Achsen, Tank) tragen je
      ihr eigenes `Schaden`-Konto aus Kiste 1, Masse je Teil: dünnes
      Blech nimmt pro Schlag mehr Wirkung; abgerissene Tür (Stufe 3)
      fährt noch, krumme Achse halbiert das Tempo, gebrochene
      Vorderachse bricht die Lenkung, zwei Brüche oder Rahmenbruch
      sind Totalschaden; der Tank raucht ab Stufe 1, zündet ab Stufe 2
      und zählt bei festem Takt linear herunter — am Grund berstet er
      mit festem Druck, und `uebergebe` macht den Nachbar-Tank zum
      nächsten Knall in der Kette; der Platzende frisst keine Schläge
      mehr. Tore: Tür reißt und der Wagen fährt; Achsen krümmen,
      brechen, halten; Rauch, Flamme, bersten nach ~20 Sekunden
      (1200 Schritte, Zwillinge bitgleich); die Kette zündet B, ohne
      Bersten gibt es nichts, und Zwillinge aschen bitgleich ein; Müll
      (NaN, negativ) rührt nichts an; der Bericht ist ASCII und stabil
      (`tuer_links=bruch`, `tank=geplatzt`). Der Fahrzeug-Walk stempelt
      von Lauf zu Lauf bitgleich (`8974072265f45e5a`). Ehrlich: die
      Achsen sind noch keine echten M22-Gelenke im Löser, und
      abgerissene Türen fliegen nicht ab — die Übergabe an die
      Löser-Naht folgt; kein Rauchbild, linearer Verbrauch)*
- [ ] Gebäude: Lastpfade sind das Modell — jede Wand und jeder Balken
      kennt seine Last; fliegt eine Wand raus, fällt nur das Fach über
      ihr; fällt eine Stütze, geht der fortlaufende Einsturz durchs
      ganze Haus, Geschoss für Geschoss, in einen Trümmerhaufen
      *(erster Schlag gelandet 2026-12-24: der Kern `re_physics::gebaeude`
      — Bauteile mit Eigengewicht, Tragkraft und Auflager-Liste;
      `lasten` reicht die Last in festen Jacobi-Runden nach unten
      (gleichmäßig geteilt auf die lebenden Träger, tote zählen nicht
      mit) — bitfest von Lauf zu Lauf; `stuerze` prengt erst und zählt
      dann Runde für Runde: wer alle Auflager verliert oder über seine
      Tragkraft wächst, fällt, nach Id geordnet — eine Wand weg und
      nur die Spanne darüber stürzt, die Stütze weg und der
      fortlaufende Einsturz geht die Kette entlang, Geschoss für
      Geschoss; `ueberlast` bringt auch ohne Sprengung zu Fall;
      bruchfeste Grund-Elemente (Tragkraft Müll oder negativ) brechen
      nie, Müll-Gewicht zählt 0, eine Auflager-Id ins Leere ist kein
      Halt. Tore: jede Wand weiß, was sie trägt (105 auf w2 bei 60 —
      Überlast zeigt sie); eine Wand weg und nur die Spanne fällt; die
      Stütze weg und der Turm geht progressive [s1, s2, s3]; Überlast
      ohne Sprengung wirft erst die Wand, dann die Spanne; Grund und
      Müll brechen nicht; der Bericht ist ASCII und stabil
      (`e1=gestuerzt`). Der Gebäude-Walk stempelt von Lauf zu Lauf
      bitgleich (`81a8150c12749c4b`). Ehrlich: keine Tür ruft das
      Gebäude auf; gefallene Elemente sind Zustand, keine abfliegenden
      Körper — die Zerstückelung besorgt `zerbruch`, wenn die Tür
      kommt; ein Biegemodell gibt es hier nicht)*
- [ ] Sprengung ist eine Tür: Impuls mit Abfall, Schadensradien mit
      Material-Abfall, Kettenreaktion in benachbarte Tanks und
      Träger; der Krater gräbt sich durch dieselbe Schnitz-Tür ins
      M12-Gelände, die auch die Flüsse benutzen
      *(erster Schlag gelandet 2026-12-24: Kern `re_physics::sprengung`
      plus die Krater-Tür `sprengen.krater` im Editor. Die Welle:
      Impuls `wucht/(1+d)` (rationaler Abfall), Schadensradius je
      Material skaliert (Glas 1,5 · Holz 1,0 · Stein 0,7 · Metall 0,5),
      Energie linear fallend — Müll trifft nichts. `detoniere` zählt
      die Kette: jeder Tank, dessen Treffer auf dem eigenen
      Schaden-Konto Stufe 2 wäre, wird selbst zur Welle, jedes Ziel
      höchstens einmal, in Wellenordnung — `panzer_zuenden` schlägt
      direkt auf Fahrzeug-Tanks (Kiste 4), `traeger_sprengen` prengt
      Bauteile und überlässt den Einsturz `Gebaeude::stuerze`
      (Kiste 5). Der Krater gräbt durch dieselbe Schnitz-Maschine wie
      `wasser.carve`: Aetzprofil `tiefe·(1−u²)²` über der Entfernung
      zum Einschlag, durch die Historie, undo-sicher; wer zweimal
      sprengt, gräbt tiefer; trockene Krater schreiben keine
      Historie. Tore: Druckabfall über allen Müllfällen;
      Materialgrenze Glas trifft / Metall nicht; lineare Welle,
      Stoßrichtung vom Zentrum fort; Kette zündet A, B, C in
      Wellenordnung und versiegt unter der Schwelle; die Panzer-Naht
      entzündet nur den Nachbarn; ein Knall prengt die Stütze und der
      Turm folgt; der Walk stempelt bitgleich (`7543126ade344ffc`).
      Editor-Tor: Sohle, Böschung parity mit dem Flussprofil, zweiter
      Knall tiefer, doppeltes Undo exakt, trockener Krater und
      Parameter-Müll ehrlich, Zwillinge bitgleicher Relief-Stempel
      (535 Tore).)*
- [ ] Trümmer kennen ihr Material: Steine stapeln und setzen sich
      (grobe Stufe, ehrlich so gekennzeichnet), Splitter verrotten auf
      Zeit, Metallteile bleiben liegen, wo sie zum Liegen kamen; was
      ins Wasser fällt, ist M25s Sache — Spritzer, Welle und Nasse
      sind längst Türen von M14 und M25
      *(erster Schlag gelandet 2026-12-24: Kern `re_physics::truemmer`
      — der Haufen als Konto der Liegengebliebenen. Steine stapeln:
      `hoehe` wächst um `masse/flaeche`; bei `SETZZEIT` (600 s) setzt
      sich der Haufen genau einmal um `SETZFARKTOR` (0,75) — eine
      grobe Stufe, als solche gekennzeichnet, kein Kriechmodell.
      Splitter verrotten auf Zeit: Glas nach 8 s, Holz nach 40 s
      (`rotzeit`), Stein und Metall nie; Metall liegt, wo es zum
      Liegen kam, unverrückt. Was unter der Wasserlinie fällt, geht
      an M25: `an_wasser` zählt die Übergabe, stapelt nicht mit, und
      Spritzer, Welle und Nasse bleiben dortige Türen. Muell rechnet
      mit: nicht endliche Masse oder Ort landet nirgends,
      Muell-Zeitschritte rühren das Alter nicht an, `bericht` ist
      ASCII und zweimal dieselbe Wahrheit. Acht Tore: jede Art kennt
      ihre Zeit, Splitter faulen pünktlich, Metall bleibt liegen,
      Stapel und die eine Setzung, die Wasser-Übergabe samt Müll,
      Muell rührt den Haufen nicht an, der Bericht stabil, der Walk
      stempelt bitgleich (`08bbc55f8a02b2f4`). Ehrliche Lücken: der
      Haufen ist ein Konto, kein Löser-Körperstapel — es gibt keine
      Kontaktgeometrie und kein Rutschen; keine Tür, der Kern sitzt
      noch in keiner Szene; die Verrottung ist Zählen, kein
      Materialabbau an der Festigkeit.)*
- [ ] Beweis-Szenen: der Abriss-Test — headless und deterministisch —
      der Baum fällt zur Säge, das Haus geht Geschoss für Geschoss,
      eine Tank-Kette zündet durch, ein Stein plumpst ins Wasser und
      die Oberfläche antwortet mit rollender Welle; in jedem Zustand
      von Lauf zu Lauf vergleichbare Stempel-Ketten
       *(erster Schlag gelandet 2026-12-24: `re-editor`-Integrationstest
       `tests/abriss_beweis.rs` — sechs Tore, je Zwillingsslauf bitgleich,
       festgenagelte Stempel: Baum `7eb423f69ce8b2aa`, Haus
       `5ac3c0bcc8d66f05`, Tank-Kette `2143325d924bb435`, Welle
       `fc8e4c5ff20fc26a`, die Kette über alle vier Zustände
       `3db281740e89d7d8`. Der Stein übergibt bei M25 (`an_wasser`) und
       M14 antwortet: der neue Adapter `FlachKarte::schlag` gräbt die
       Mulde ins Blatt, die zurückfedert und als Welle vom Einschlag fort
       wandert; trockenes Land sagt ehrlich ab. Honest gaps: die
       Bild-Szene im Fenster zapft diese Zahlen noch nicht — sie bleibt
       dem Bild-Schritt vorbehalten, kein Bild-Pin wurde angefasst; der
       Schlag ist eine Volumen-Mulde, kein Splash mit Schaum oder
       Tropfen.)*
- *Depot-Gedanken, nicht eingeplant:* weiter brennende Wracks,
      übergreifendes Feuer, klebriger Schlamm, Bodenverdichtung unter
      Ketten, wiederverwendbare Trag-Skelette für gebaute Häuser —
      jeder wird ein Kasten, wenn der Boden darunter steht.

## M27 — Langsam und zäh: Flüssigkeiten, die nicht platschen ⬜

*Autoren-Beschluss 2026-12-12 (der Farbeimer): Manche Flüssigkeiten
verweigern die Welle — Farbe bewegt sich gleichmäßig, langsam, leise,
und zähes Öl häuft sich, statt sich dünn zu machen. Die Physik gibt
dem Nutzer recht: Innere Reibung (Viskosität) wandelt jede Welligkeit
in Millisekunden in Wärme — vom Schwung bleibt nichts als Kriechen.
Wasser ist der Grenzfall fast ohne Reibung, Farbe sein Gegenstück —
deshalb bekommt Farbe keinen Wellen-Löser mit Zäh-Regler, sondern ein
eigenes Regime: Kriechstrom als Dünnfilm, dazu eine Substanz-Tafel,
die auch Farbe, Trocknung und Anhaften an Material vorgibt. Hinter
M26 eingeplant, solange der Autor nicht anders entscheidet.*

- [ ] Substanz-Tafel als Quelle: Wasser, Öl, Farbe, Honig, Schlamm —
      je Viskosität, Dichte, Oberflächenspannung, Anhaften,
      Trocknungszeit, Farbe; eine Tür liest das Set, eine Tür setzt es
      — Maus, Agentin und Shader trinken aus derselben Quelle
       *(erster Schlag gelandet 2026-12-24: `re_physics::substanz` trägt
       die Tafel — fünf Stoffe mit Viskosität, Dichte,
       Oberflächenspannung, Anhaften, Trocknungszeit (null = trocknet
       nie) und Farbe, jede Zeile prüft gegen ihren Bereich, jede
       Absage lässt die Tafel unangetastet. Im Editor wohnt sie als
       eine Zelle hinter zwei Türen: `substanz.lesen` meldet das ganze
       Set samt Stempel `9d760f653e956f64`, `substanz.setzen`
       korrigiert ein Feld (negatives `trocknet` meldet trocknungslos).
       Acht Tore. Honest gaps: die Zahlen sind Näherungswerte aus dem
       Alltag, keine Messdaten; ein Panel gibt es noch nicht, und der
       Shader trinkt erst, sobald der Dünnfilm-Löser folgt.)*
- [ ] Dünnfilm-Löser (Kriechstrom): Schichtdicke als Feld auf Wand
      und Boden, Ausbreitung mit h³ / Viskosität — Farbe läuft langsam
      und gleichmäßig, Honig spürbar langsamer, Wasser rinnt sofort
      ab; monotoner Zerfall ist Test-Versprechen: kein Überschießen,
      kein Schwingen, von Lauf zu Lauf beweisbar
       *(erster Schlag gelandet 2026-12-24: `re_physics::duennfilm`
       trägt den Löser — ein Feld Schichtdicke auf ebenem Grund, pro
       Naht und Schritt wandert ein Anteil des Gefälles, und der
       Anteil wächst mit der Kubik der Dicke (auf ein Maßstab von 1 mm
       bezogen) und fällt mit der Zähigkeit. Die Kappe von einem
       Viertel pro Naht ist das ganze Versprechen: keine Kuppe wächst
       über die höchste vorher, die Rauhigkeit fällt Schritt für
       Schritt, die Menge bleibt bitgenau erhalten, und ein Guss
       färbt nie zurück. Fünf Tore: Mengentreue, monotoner Zerfall,
       die Zähigkeits-Ordnung (Wasser > Farbe > Honig nach 80
       Schritten), Muell-Absage, Zwilling bitgleich. Die Tafel aus
       Kiste 1 ist die Quelle — `Film::aus_substanz` trinkt dieselbe
       Zahigkeit. Honest gaps: der Film liegt auf dem Boden, Wand und
       Boden-Feld und die Tür in die Szene folgen mit den Tropfen
       (Kiste 3); der Dickemaßstab ist ein Hausmaß, keine Messgröße,
       in reinen SI-Metern wäre die Kubik numerisch tot.)*
- [ ] Tropfen, Runzeln, Anhaften: Tropfen laufen an Wänden herab,
      ziehen Bahnen, sammeln sich in Ecken; Spritzer färben Material
      (M16), die Haut trocknet mit der Zeit und wird still — was
      trocken ist, fließt nicht mehr und hält, was man anfasst
       *(erster Schlag gelandet 2026-12-24: `re_physics::tropfen`
       trägt die Wand — eine Kolonne Reihen, jede schiebt höchstens
       die Hälfte ihres fließenden Gehalts eine Stufe tiefer, die
       Geschwindigkeit wächst mit der Kubik der Dicke und fällt mit
       der Zähigkeit. Die Bahn haftet, wo es herging: ein Zehntel des
       höchsten Standes, mal dem Anhaften aus der Tafel, sinkt nie
       mehr weg; Farbe malt so eine lesbare Route, Wasser fast keine.
       Die Ecke unten sammelt, `in_film` übergibt an den Boden wie
       bei M25. Die Haut kommt mit der Ruhe: wer 120 s nicht
       angefasst ward, fließt nicht mehr und hält still, was in ihm
       steht — frischer Nachschub weicht sie auf. Sechs Tore:
       Kriechen und Mengentreue, Bahn-Ordnung, Häute, Eckensammlung
       mit Bodenübergabe, Muell-Absage, Zwillinge bitgleich.
       Gemessen, nicht erfunden: Wasser braucht 35 s durch 2,4 m
       Wand, Öl 1618 s, Honig rund zehn Stunden — Farbe bleibt
       unterwegs stehen, denn die Kubik der dünn werdenden Schicht
       bremst sie aus. Honest gaps: einspurige Kolonne, kein
       Grundriss; Spritzer und das Abfärben an M16-Materialien
       folgen mit der Tür in die Szene.)*
- [ ] Ehrliche Zwei-Regime-Grenze: der See macht Wellen (M14s Löser),
      die Schicht nicht (dieser Löser); ein Eimer in den See ist ein
      Aufschlag mit Welle (M14s 5c), ein Eimer auf den Boden ist ein
      Film mit Rand; wo beide sich treffen (Farbe in die Lache),
      tauschen sie über Quell- und Senken-Türen, nicht über einen
      gemeinsamen Wellen-Fundus
       *(erster Schlag gelandet 2026-12-24: `re_editor::ufer` stellt
       die Grenze — ein See und ein Film auf demselben Grundriss,
       zwei Regime, kein gemeinsamer Fundus. Der Eimer in den See ist
       M14s Schlag (Mulde, rollende Welle); derselbe Eimer auf den
       Boden ist Kiste-2s Film (Kriechen, nie eine Mulde, die Kuppe
       wächst nie). Der Tausch geht durch zwei Türen, die nur Masse
       kennen: `FlachKarte::giessen` (Quell-Tür — kein Puls, keine
       Facen, nur der Stand steigt, Meter-Kappe) und
       `FlachKarte::zapfen` (Senken-Tür — der Stand sinkt, das Bett
       wird nie durchstossen); `Ufer::abfliessen` und `Ufer::schaepfen`
       führen sie auf: erst klopft der Empfänger, nur dann gibt der
       Sender her — jede Absage lässt beide Welten bitgleich heil.
       Sechs Tore: ein Eimer zwei Regime, Quell-Tür still und
       mengentreu (nur die eine Zelle steigt, Facen bleiben null),
       Senke mit Bettwächter, kein gemeinsamer Fundus (während der
       See nach dem Schlag 400 Schritte schwällt, führt der Film
       litergenau, was gegossen ward), Muell-Absage, Zwillinge
       bitgleich. Film-seitig neu: `Film::leeren` — das Leeren einer
       Zelle mit Mengenmeldung (Tor in re-physics). Ehrlich: die
       Türen sind explizit, keine automatische Schwemme; Beweis-Szene
       mit Stempel-Kette folgt als letzte Kiste.)*
- [ ] Beweis-Szene: der Farbe-Test — headless und deterministisch:
      gegossene Farbe breitet sich ohne einzige Welligkeit gleichmäßig
      aus (Energie-Zerfall monoton), ein Kontroll-Tropfen Wasser
      runzelt auf derselben Fläche, Farbe aus Höhe häuft Falten —
      Stempel-Kette aus Schicht-Feld und Dekal-Liste, von Lauf zu
      Lauf vergleichbar
       *(erster Schlag gelandet 2026-12-24: `crates/re-editor/tests/
       farbe_beweis.rs` beweist es headless — vier Tore auf demselben
       Grundriss: derselbe Eimer (2 Liter) wellt im See — mindestens vier
       Vorzeichenwechsel am Beobachter, Kamm und Mulde —, während sein
       Zwilling auf dem Land als Film kriecht, dessen Kuppe nirgends über
       den Rundungs-Frieden (1e-9 m) wächst; gegossene Farbe breitet sich
       ohne einzige Welligkeit — Rauhigkeit und Kuppe fallen monoton, die
       Menge bleibt bitgenau erhalten; ein Strahl aus Höhe häuft Falten —
       gemessen 2,6 mm gegen 1,0 mm des getakteten Tropfens derselben
       800 µl — und versiegt er, zerfällt die Falte wieder monoton,
       Ringen kennt der Film nicht; dazu die festgenagelte Stempel-Kette
       aus vollem Schicht-Feld plus Dekal-Liste (alle Zellen über 10 µm,
       in Grundriss-Reihenfolge) — `4f31d4e54f082af8`, von Lauf zu Lauf
       gleich. Ehrlich: Kern-Beweis, noch ohne Szenen-Türen für Film,
       Wand und Ufer und ohne Bild-Szene im Fenster — kein Bild-Pin
       angefasst; die folgen mit den Türen.)*
- *Depot-Gedanken, nicht eingeplant:* Seilwinden-Effekt (Honig häuft
      sich in Schlingen), Oobleck (unter Schlag fest, in Ruhe flüssig),
      Farb-Mischen auf dem Boden, Schleim-Spuren mit Kleben, glimmende
      Lava, die zu Stein kühlt, Farbe, die im Alter abblättert — jeder
      wird ein Kasten, wenn der Boden darunter steht.

## Ton-Kit — die Audio-Ära ⬜

*Autoren-Wunsch 2026-12-14, mitten an Kiste 4: 3D-Objekte haben Tür
und Schmiede — wie entstehen Musik und Soundeffekte? Alles Folgende
ist reine CPU-DSP (`re-audio`) und teilt sich kein Pixel mit den
Bild-Stempeln; die drei Wege, die es schon gibt — Synthese-Ereignisse
(Sinus, Sweep, deterministisches Rauschen), WAV-Import
(`audio.sample.lade`) und die Agentinnen-Türen (`audio.ai.generate`,
`audio.ai.music`) — bleiben, wie sie sind, und wachsen nur weiter.
Läuft nach der Material-Ära (M16); den genauen Platz holt es sich vor
der Tour (M28).*

- [ ] Wellenformen und Hüllkurve: Sägezahn, Rechteck und Dreieck
      neben dem Sinus; eine echte ADSR (Attack, Decay, Sustain,
      Release) als benannte Patch-Felder — deterministische
      f32-Rechenkette, dieselbe Klemm-Disziplin wie bei
      `audio.event.add` *(erster Schlag
      gelandet 2026-12-24: der Kern `re_audio::wellen` liefert
      Sägezahn, Rechteck und Dreieck als stücklineare Impulse auf der
      Phase 0..1 und die vier benannten Felder als stücklineare Kurve;
      `ton()` fügt Impuls, Pegel und Tor Punkt für Punkt in f32 —
      kein einziges Transzendente, Zwillinge mischen bitgleich.
      `audio.event.add` und `_set` nehmen `attack`, `decay`,
      `sustain` und `release` an (Sekunden klemmen auf 0..=10,
      Hallen auf 0..=1, Nicht-Endliches fällt auf die
      Durchlasse-Kurve zurück), der Patch (`audio.ai.*`) kennt alle
      elf Felder und `audio.get` liest die Kurve zurück; Formen mit
      benannter Kurve tauschen die 5-ms-Randblende gegen die ADSR,
      Altdokumente ohne die vier Felder bleiben bitgleich auf dem
      alten Pfad — fünf Kern-Tore und vier Tür-Tore wachen.
      Ehrlicher Rest: die Formen sind nicht bandbegrenzt — hohe
      Frequenzen altern als reine Sprungfunktion —, und das Panel
      zeichnet die Kurve noch nicht.)*
- [ ] Ein Noten-Lattice: ein `note`-Feld (Halbton → Hz) plus
      Skalen- und Quantisierungs-Helfer, damit `audio.ai.music`
      Melodien und Akkorde schreiben kann statt Bündel aus
      Einzeltönen *(erster Schlag
      gelandet 2026-12-24: der Kern `re_audio::noten` gibt die
      Kammzähne 0..=127 als Hz — 69 = A4 = 440, die Oktaven sind
      exakte Bitmuster-Potenzen von 2, die Zwölftel stehen als
      gelernte Tafel da, log und pow werden nie gefragt; `schnappe`
      rastet Halbtöne in eine Skala (chromatisch, dur, moll,
      pentatonisch, blues; Gleichstand rastet abwärts),
      `naechster_halbton` sucht den nächsten Zahn per Suchlauf, und
      `raster_zeit` rundet Zeiten auf Stufen. Fünf Kern-Tore wachen
      über Anker, Monotonie, Einrasten, Suchlauf und die
      Zwillingssatz-Leiter, drei Tür-Tore die Verkabelung: Patch und
      Türen (`audio.event.add`/`_set`, `audio.ai.*`) nehmen `note`
      und lassen es `freq` überstimmen, `audio.get` liest den Zahn
      zurück, und die Musik-Tür rastet das ganze Bündel optional in
      eine `skala` ein und hobelt Längen auf ein `raster` — ohne
      Zahnangabe findet der Suchlauf den passenden. Ehrlicher Rest:
      Der Zahn wird getragen, nicht gezeichnet; Akkorde bleiben
      Bündel aus Einzeltereignissen, und das Notenraster des
      Sequenzers kommt mit Kiste 3 (dem Takt-Dokument).)*
- [ ] Ein Takt-Dokument: BPM und ein Schritt-/Takt-Raster als Daten
      — arrangierte Musik statt Ton-Bündel; des Sequenzers
      Audio-Tasten reiten das Raster, Zwillinglauf-Determinismus
      wie überall *(erster Schlag
      gelandet 2026-12-24: der Takt-Kern in `re_audio::noten` atmet
      ohne Transzendente — `schlag_zeit` teilt 60 durchs Tempo
      (klemmt auf 20..=300, Müll fällt aufs Haus-Tempo 120),
      `stufen_zeit` schneidet den Schlag in 1..=16 Teile,
      `schlag_zu_zeit` reitet Schlagzahlen auf die Zeitachse und
      `zeit_auf_stufe` hobelt Zeiten auf die nächste Rasterstufe;
      zwei Kern-Tore wachen über Anker, Klemmung und den
      Zwillingssatz. Das Audio-Dokument trägt das Takt-Feld `tempo`
      (bpm, Schläge, Stufen; Default 120/4/4 — Altdokumente ohne
      Feld atmen weiter wie das Haus), die Tür `audio.tempo.set`
      setzt jedes Feld einzeln, klemmt und meldet die Sekunden
      (Schlag, Stufe, Taktlänge) zurück, `audio.get` liest den Takt
      mit, und `audio.ai.music` darf mit `takt_raster` die
      Rasterstufe des Dokuments als Längen-Raster nehmen. Die
      Sequenzer-Tür `seq.key.set` reitet mit: `schlag` (Schlagzahl)
      überstimmt `t`, `rastern` hobelt die Zeit auf die Stufe —
      drei Redaktions-Tore wachen über Atmung, Undo und Reiten.
      Ehrlicher Rest: Das Panel zeigt den Takt noch nicht, die
      Musik-Tür schreibt weiter Einzel-Ereignisse (Akkorde bleiben
      Bündel), und ein Klick-Arrangement fehlt.)*
- [ ] Effekte-Baukasten: Soundeffekte aus Rezepten backen (Ton- und
      Rausch-Anteil, gleitende Frequenz, Dämpfung, Schwank, Hülle) —
      das Spiel ruft benannte Rezepte, Spieler und Agentin legen
      eigene dazu, derselbe Same backt denselben Klang
      *(Nutzerbestellung 2026-12-24, nach Kiste 3; erster Schlag
      gelandet ebenda: der Kern `re_audio::effekte` braut neun
      klemmende Zahlen zu Rahmen — SplitMix64 würfelt das Rauschen,
      stücklineare Schwingung, Einpol-Dämpfung, Schwankzittern und
      Dreieck-Hülle, kein Transzendente; fünf Kern-Tore wachen über
      Vorrat, Länge und Rand, Samen, Müll und Dämpfer. Das
      Audio-Dokument trägt die eigenen Rezepte als Daten (`rezepte`,
      Altdokumente kennen nur den Vorrat); durch die Türen ruft es
      das Spiel: `audio.sfx.list` zeigt den Vorrat (Klick, Schritt,
      Schlag, Explosion, Surren, Piep, Platscher, Wischen) und die
      eigenen Rezepte, `audio.sfx.set` backt oder überarbeitet eins
      Feld für Feld — Müll wird Hausmaß, Undo nimmt jeden Tritt
      zurück —, und `audio.sfx.play` wirft die Stimme live an
      (derselbe Same backt bitgleich). `audio.get` liest die eigenen
      Rezepte mit. Zweiter Schlag gelandet ebenda: das Panel trägt
      die Werkbank — Namensfeld und Backen-Knopf gehen durch
      `audio.sfx.set`, ein Klick auf eine Rezept-Zeile wirft live
      durch `audio.sfx.play` an; ein klickendes Tor wacht über
      Mahnung, Backen und Klingeln. Ehrlicher Rest: Die Rezepte
      leben als Live-Türen und Panel-Werkbank — Offline-Mix,
      Sequenzer-Audiokeys und die KI-Patch-Schiene kennen sie noch
      nicht.)*
- [ ] Mischpult: die Mischer-Regler durch die Tür — Geschwindigkeit
      und Tonhöhe, Hall-Weg, Zielbus und verzögertes Wiedergeben
      *(Nutzerbestellung 2026-12-24, nach Kiste 4; erster Schlag
      gelandet ebenda: der Kern gibt jeder Stimme mit
      `VoiceCmd::hall` einen pre-fade Hall-Zapfen (0..=1, geklemmt,
      Müll fällt trocken; drei Kern-Tore wachen über Bitgleichheit
      bei Null, hörbaren Nachklang und Klemmung). Der
      Editor-Mischer bootet mit Hall-Bus (Haus-Nachhall 1,2 s), und
      `audio.bus.add` wie `audio.bus.gain.set` spiegeln auf die
      Live-Schiene — Dokument, Bank und Ohr sehen dieselben Namen,
      `audio.get` listet die lebendigen Busse. `audio.sfx.play` nimmt
      die ganze Reglerreihe: `speed` (0,25–4, Tonhöhe und Tempo
      zugleich), `hall` (0–1), `bus` (unbekannte Namen lehnt es ab
      und nennt den Weg) und als Versatz `verzoegerung` in Sekunden
      oder `schlag` in Schlägen, die der Takt des Dokuments in Zeit
      münzt (der Taktstock überstimmt die Stoppuhr) — der Versatz
      liegt Stille-Rahmen vor, der Mischer lernt keinen neuen
      Zustand. Zwei Editor-Tore wachen über Reglerreihe und
      Taktstock. Ehrlicher Rest: Die Werkbank im Panel kennt die
      Regler noch nicht; dass der Offline-Mix keinen Hall-Bus baute
      und Ereignisse trocken klangen, holt Kiste 7 nach.)
- [ ] Neue Künste für Effekte: Rückwärts, Echo, Sättigung und Filter
      *(Nutzerbestellung 2026-12-24, gelandet ebenda als zweiter Schlag:
      der Kern braut in `effekte.rs` fünf Künste auf fertige Rahmen —
      `ruckwaerts` (Umkehrung), `echo` (Nachklang mit eigener Zeit,
      Schwanzlänge durch Integer-Schleife statt Logarithmus, auf acht
      Sekunden gedeckelt), `saettige` (stücklinearer Weichklipper mit
      Knee), `tiefpass` und `hochpass` (Einpol-Folge mit Ecke
      `x/(1+x)`, ohne Exponenten). Jede Kunst läßt bei neutraler Zahl
      die Rahmen unberührt, drei Kern-Tore wachen über Umkehrung,
      Dunkelpfade, Echo-Schwanz und Müll als Neutralität. Die Tür
      `audio.sfx.play` reicht die Künste durch: `ruckwaerts`, `echo`
      (mit `echo_zeit` und `echo_ruck`), `sat`, `pass` (`tief`/`hoch`)
      mit `pass_hz` — in der Reihenfolge Sättigung, Paß, Echo,
      Umkehrung, vor dem Startversatz; ein Editor-Tor prüft, daß
      neutrale Künste Rahmen und Peak bitgenau lassen. Ehrlicher Rest:
      Die Rezepte tragen die Künste noch nicht (neun Zahlen bleiben
      es), und das Panel zeigt sie nicht — dass der Offline-Mix
      weder Hall noch Künste kannte, holt Kiste 7 für den Hall
      nach.)**
- [ ] Stimmung und Sidechain: Autotune als Raster in den Rezepten,
      Hall auf Ereignisse im Dokument, Sidechain-Ducking auf Schienen
      *(Nutzerbestellung 2026-12-24, gelandet ebenda als dritter
      Schlag: der Kern gibt dem Rezept mit `stimmton` (0..=1,
      geklemmt) und `stimmung` (eine Stufe aus `noten::SKALEN`, None
      bleibt chromatisch) eine Rast, die `backen` vor dem Backen
      überfällt — `schnappe` klettert die Stufen in Ganzzahlen, kein
      Transzendente; zwei Kern-Tore prüfen, dass 437 Hz bei vollem
      Stimmton bitgleich wie die rein gerufene 440 backt, ein halber
      Stimmton noch schief steht, und die Dur-Tafel 466 Hz auf die
      440 zieht. Das Rezept im Editor trägt die Stimmung als Daten:
      `stimmton` und `stimmung` (Name, Tafel, Hausmaß chromatisch),
      `audio.sfx.set` nimmt beides und weist erfundene Namen beim
      Namen ab, Altpapier ohne die Felder bleibt frei und chromatisch.
      Zweiter Streich: jedes Ereignis bekommt `hall` (0..=1) durch
      `audio.event.add`, `_set` und den KI-Patch (dreizehn Felder),
      und der Offline-Mix stellt die Hall-Zelle nur auf, wenn wirklich
      ein Ereignis den Raum will — trockene Altdokumente mischen
      bitgleich. Dritter Streich: die Schiene trägt den Sidechain
      (`key`, `threshold`, `ratio`, `attack_ms`, `release_ms`), die
      neue Tür `audio.bus.duck.set` spiegelt ihn auf die Live-Schiene
      (der Rückmeldeweg meldet `live`), `audio.get` zeigt das Ducking
      bei der Bus, und niemand ist sein eigener Schlüssel. Nebenbei
      reicht jede neue Schiene ihr Eigen an den Master durch — ohne
      Zapfen verpuffte der Klang bisher in ihr. Vier Editor-Tore und
      zwei Kern-Tore wachen; re-audio zählt 108, re-editor 566.
      Ehrlicher Rest: Die Stimmung wirkt in den eigenen Rezepten,
      nicht auf dem Live-Wurf (`audio.sfx.play` hat keinen
      Stimmton-Regler), das Panel zeigt Raster und Ducking nicht, und
      die Live-Spiegelung der Duck-Tür rollt — wie bei `audio.bus.add`
      (Kiste 5) — per Undo nicht zurück.)**

## M28 — Finale: die Demo-Tour — ein Tag im Hafen ⬜

*Ehrenkasten und Schlusskarte dieser Ära, bestellt Dezember 2026
(Nutzerwunsch) und vom Autoren am 2026-12-13 ans Ende gesetzt: die
Schau ist keine Rohbau-Arbeit. Sie beginnt erst, wenn Engine und
Inhalts-Meilensteine durch sind, zeigt also ein fertiges Haus statt
Gerüst. Die Tour ist eine interaktive Schau — „ein Tag im Hafen" —
die fast jedes System einmal von vorn bis hinten durchgeht und die
Paritäts-Doktrin mit denselben Inhalten beweist: Was die Maus zeigt,
muss ein Agent Tür für Tür nachbauen können.*

- [ ] Der Auftakt: die Projekt-Intro folgt schreibt `seq.ai.direct`
      aus einem Satz; überquerte Signal-Keys geben Kapitelwechsel an
      das Gameplay (`signal.poll`) *(erster Schlag
      gelandet 2026-12-24: die ganze Kette läuft Tür für Tür und ist
      gemessen — ein Modell schreibt über `seq.ai.direct` die
      Intro-Folge aus einem Satz (Kamera-Spur und Signal-Spur mit
      Kapitelmarken), die Wiedergabe reitet die Marken, `signal.poll`
      liefert jeden Kapitelwechsel genau einmal ans Gameplay und die
      Kasse bleibt danach leer, Undo nimmt den ganzen Auftakt zurück;
      ein Tor wacht über der Kette. Ehrlicher Rest: das ist der
      Mechanismus-Beweis, nicht die Schau selbst — die Hafen-Inhalte
      (Terrain, Wasser, Nav, VFX, Material, Partitur) und ihre
      Kapitel kommen mit den folgenden Kisten.)*
- [ ] Die Welt: ein M12-Terrain-Seed plus Landschaftsbemalung und
      M14-Wasser — jeder Rechner zeigt denselben Hafen
      *(erster Schlag gelandet 2026-12-25: der Kern `re_editor::hafen`
      fügt die drei Wahrheiten zu einem Ort — das echte M11/M12-
      Value-Rauschen (`terrain::rauschen`, vier Okaven) bildet das
      Land, eine Same-unabhängige Wurfschüssel schält das Hafen-
      becken aus, und der Kai-Ring steht auf jedem Same planiert
      eine halbe Metrier über der Wasserlinie; der echte M14-Löser
      (`flachwasser::FlachKarte`) füllt das Becken bis zur Linie und
      führt es — ruhige Wasserfläche bleibt bitgenau ruhige, ein
      Quellpuls wallt, und jede trockene Zelle behält während des
      ganzen Laufs exakt null Oberfläche, weil der Löser Land nur
      als Mauer kennt; die Landschaftsbemalung ist die erste
      treffernde Regel in einer Liste (Kai, Grund, Fels, Strand,
      Wiese), derselbe Same malt also denselben Hafen (`Tore in
      hafen.rs`: 7 Tore, Nachfahren bytegleich). Ehrlicher Rest: das
      ist die Abrechnungsprobe, noch nicht die Tour-Szene selbst —
      keine Editor-Tür und keine Viewport-Verkabelung; die Tour baut
      Welt, Leute und Look in den folgenden Kisten)*
- [ ] Die Leute: Nav-Patrouillen und Verhaltensgraphen; Audio-Cues
      der Cutscene wecken die Wache
      *(erster Schlag gelandet 2026-12-25: ein Tor kettet die Leute
      end-to-end über die echten Türen — eine Wache schläft neben
      einem Nav-Raster, dessen Mauer der A* nicht durchschlägt, der
      Audio-Key der Eröffnung feuert durch cutscene.tick in die
      lebende Engine, Gameplay hört sie in `audio.get` und zündet
      das Blackboard, und von dem Takt an geht der Verhaltensgraph
      die Patrouille um die Mauer zum Kai-Punkt; jeder probierte
      Tritt bleibt von blockierten Zellen fern, und zwei Maschinen
      spielen die Runde bitgleich nach, Spur inklusive
      (re-editor-Bibliothek: 574 Tore). Ehrlicher Rest: eine Wache,
      ein Bein, ein Cue — Patrouillen, die Wegepunkte abwechseln,
      und ein Hören, das mit der Entfernung verblasst, warten auf
      die Tour-Szene selbst)*
- [ ] Der Look: VFX-Graph (Funken, Nebel) und Material-Knotengraph
      (lackter Rumpf) live in den Panels nacheditiert, Kamera läuft
      *(erster Schlag gelandet 2026-12-25: ein Tor filmt das live
      Nacheditieren auf dem fahrenden Shot — die Kamera reitet ihren
      Zwei-Key-Track, während der Funken-Emitter über `vfx.node.set`
      auf zehnfache Rate umgeknotet wird (Vorschau neu angestellt,
      das Logbuch zeigt mehr Funken), der Rumpf mit einem
      `material.node.set` lackiert wird (der ausgewertete Rauhwert
      sinkt, das kompilierte WGSL ändert sich, Undo stellt den alten
      Glanz her) und der Nebel über `nebel.strahl` dichter gestellt
      wird (streng tiefere Transmittanz, der Stempel bitstabil); die
      Kamera hält für keinen Edit an und landet auf dem letzten Key,
      und zwei Maschinen schreiben bitgleiche Logbücher
      (re-editor-Bibliothek: 575 Tore). Ehrlicher Rest: Panel und
      Kette teilen sich die Türen, nicht den Schirm — die Edits im
      Viewport sehen (Bild-Pins des Tour-Shots) und vom
      Szenendokument getragene Nebelfelder folgen in späteren
      Kisten)*
- [ ] Die Übergabe: Cutscene mitten in der Szene, Esc überspringt,
      Gameplay läuft durch dieselben Türen weiter; das
      Profiler-Panel bleibt eingeblendet
      *(erster Schlag gelandet 2026-12-25: ein Tor spielt die
      Übergabe auf den echten Türen — eine Wache patrouilliert, der
      Profiler zählt, eine Cutscene mitten im Spiel nimmt die Kamera
      und verbirgt die Fläche, doch die Welt tickt dahinter durch
      dieselben Türen weiter (Profiler-Frames, Verhaltens-Takte, das
      Übergabe-Signal liegt in der Kasse); Esc setzt die Endstellung,
      löst beide Sperren und feuert keine Kante nach, und Gameplay
      läuft durch genau diese Türen weiter: neuer Wegpunkt, die Wache
      geht, das Spiel steuert wieder die Kamera, der Profiler meldet
      ehrlich alle achtzehn Frames; zwei Maschinen schreiben
      bitgleiche Übergabeprotokolle (re-editor-Bibliothek: 576 Tore).
      Ehrlicher Rest: die App gibt das Profiler-Panel noch dem
      UI-Anspruch der Cutscene preis — es hinter der Blende
      eingeblendet zu halten ist App-Putz; die Esc-Taste im Spiel
      läuft bereits durch cutscene.skip)*
- [ ] Der Film: dieselbe Folge über `re-offline` Frame für Frame
      gebacken und zum Video geschnitten — deterministisch, bei
      jedem Lauf zeichengleich *(Erstschlag gelandet 2026-12-25:
      `bake::schneiden` fasst die Rohbilder jedes Backens zu einem
      unkomprimierten AVI (RIFF, RGB24-`00db`-Brocken, `idx1`-
      Verzeichnis) — reine Byte-Arithmetik ohne neue Abhängigkeit,
      darum ist der Schnitt auf jeder Maschine bitgleich; die Tür
      `seq.bake` nimmt den Auftrag `film`, `re-offline frames`
      bekam `--video`, und das Manifest meldet den Streifen unter
      `video`; vier Lib-Tore beweisen Kopf- und Pixeltreue gegen
      die PNG-Frames, bittreue Wiederholung und Tür-Kern-Parität
      bis in den Streifen (re-editor lib: 580 Tore), und ein
      Integrationstor treibt das echte `re-offline`-Binär zweimal
      über ein Tour-Dokument: Bilder, Manifest und `film.avi`
      bytegleich, und ohne Auftrag kein Streifen. Ehrlicher
      Rest: der Streifen ist rohes RGB24 — ein komprimierter Codec
      brauchte einen echten Encoder und bleibt draußen — und er
      trägt nur das Bild, der Ton folgt mit der Partitur)*
- [ ] Der Beweis: ein Agent baut die ganze Tour allein über die
      Registry nach, ohne Maus — und die Tour exportiert sich als
      Projektblatt in den Workspace *(Erstschlag gelandet 2026-12-25:
      ein Plugin `re-tour` hängt drei Türen an die Naht — `tour.bauen`
      malt den Hafen aus einem Samen über den Kiste-2-Kern (Grund,
      Bemalung, stille Beckentiefe, drei FNV-Stempel), `tour.blatt`
      exportiert den gebauten Hafen und die aktive Folge als
      `tour.hafen` und `tour.folge` ins Projekt-Blatt (ein
      `project.save` legt sie in den Workspace), und `tour.reise`
      baut die ganze Tour allein aus dem Blatt nach und nagelt jeden
      Stempel gegen das Blatt, bei einem falsen ehrlich ab; drei Tore
      beweisen, dass zwei unabhängige Agentenläufe bitgleiche
      Protokolle und zeichengleiche `.wbproj`-Dateien schreiben, dass
      eine fremde Welt das Blatt lädt und die Tour bis auf dieselbe
      Folge heimholt, und dass jede Tür ohne ihre Vorarbeit ehrlich
      scheitert (re-editor lib: 583 Tore). Ehrlicher Rest: das Blatt
      trägt Welt und Folge, noch nicht die Leute oder den Look —
      Verhalten und Material warten auf eigene Tour-Schlüssel; die
      Agentin hier ist die Türfolge des Skripts, eine LLM-Hand am Rad
      folgt mit dem System-Provider)*
- [ ] Die Partitur: angepasste Musik — Schichten und Um-Spielen,
      dass die Stimmung der Tour dem Spiel folgt (Lücken-Abgleich
      2026-12-16) *(Erstschlag gelandet 2026-12-25: ein Plugin
      `re-partitur` stapelt Stimmungs-**Schichten** aus Loop-Ereignissen
      über den Live-Mischer — `partitur.setze` stellt Schichten auf
      (Ereignis, Gewinn, Signal, Blende in Sekunden), `partitur.start`
      wirft die Anfangsschicht an, `partitur.signal` schlägt auf ein
      Gameplay-Signal um und der Mischer malt beide Rampen (Fade-In und
      Release, auf jeder Maschine bitgleich), `partitur.stand` meldet,
      welche Schicht klingt, und `partitur.blatt` exportiert die
      Partitur ins Projekt-Blatt (`partitur.schichten`), sodass
      `project.save` sie in der `.wbproj` trägt; vier Tore beweisen,
      dass die Bühne auf Signale antwortet, dass die Partitur durch
      eine fremde Welt per Blatt heimwandert, dass zwei Läufe bitgleich
      stehen und dass jede Tür ohne ihre Vorarbeit ehrlich scheitert
      (re-editor lib: 587 Tore). Ehrlicher Rest: die Partitur ist nur
      geblendet — kein taktgleiches Um-Spielen (ein taktfester
      Schicht-Eintritt wartet auf den Schlag-Takt des Tempo-Dokuments
      in der Tür), und das Blatt trägt die Gestalt der Partitur, nicht
      das Audio-Dokument selbst, eine fremde Welt muss die Loop-Ereignisse
      also selbst kennen)*


## M29 — Der Online-Ausbau: Partien, die das Internet überstehen ⬜

*Lücken-Abgleich vom 2026-12-16 gegen Game Engine Architecture
(4. Aufl.), Kurs des Autoren: M9 hat Draht und eigenen Rechner
bewiesen; was der kompetitive Betrieb noch braucht, läuft hinter M28
als Schwanz dieser Ära — jeder Posten hält die Doktrin:
deterministische Zwillinge, Registry-Türen.*

- [ ] Vorhersage und Rückspulung des Clients: Latenz verstecken,
      ohne die Deterministik anzufassen — Zwillingsläufe spielen
      dieselbe Partie auf beiden Enden zeichengleich nach
      *(erster Schlag gelandet 2026-12-24: `re_net::rollback` trägt
      den Mechanismus — ein Takt-Raster-Schritt über einen fremden
      Schritt-Mechanismus, Vorauslaufen mit letztbekannten Eingaben
      als gezählte Schätzungen, Rückspulung später Eingaben vom
      ihren Takt bis zur Spitze mit demselben Mechanismus, `confirm`
      heilt einen falschen Takt und versiegelt jenseits der Spitze
      nach vorn, ein ehrliches `window`, dessen stale-Zähler dafür
      sorgt, dass ein Lauf nie über einer verjährten Korrektur
      panikt; Wahrheitstabellen stehen `BTreeMap`-sortiert, also
      backt ein Nachfahren bitgleich (`tests/rollback.rs`:
      Gastgeber-Zwilling und rückspulender Kunden-Zwilling enden
      zeichengleich an der Spitze; docs/netcode.md §8). Ehrlicher
      Rest: das ist der Mechanismus-Beweis — der Eingabe-Strom
      reitet noch keine echten `frame`-Pakete durch eine laufende
      Sitzung, und kein Spiel fährt ihn noch)*
- [ ] Paarung und Wartezimmer: Sitzungs-Suche, Beitritt und
      Abschied, verschlüsselte Sitzungen
      *(erster Schlag gelandet 2026-12-24: `re_net::lobby` trägt die
      Mechanik — Sitzungen im `BTreeMap`, Auslage kanonisch nach
      (name, id) sortiert, also backt ein Nachfahren bitgleiche
      Antworten; ein Protokoll mit monotonem `seq`, das abgewiesene
      Versuche nicht dreckig machen; Besitzers Abschied schließt die
      Runde; Schlüssel verglichen in Konstantzeit, aber ehrlich
      benannt: eine Türschwelle, keine Verschlüsselung
      (`tests/lobby.rs`: 8 Tore; docs/netcode.md §10). Ehrlicher
      Rest: echte Sitzung-Verschlüsselung wird hier bewusst nicht
      handgemacht — sie braucht eine Krypto-Entscheidung, die dieses
      Crate unter ADR-0006 nicht treffen kann. Folgeschlag gelandet
      2026-12-25: die Haut reitet die live Leitung — der `Host`
      besitzt eine `Lobby` und bedient `TYPE_LOBBY = 0x0A`-Rahmen
      begrüßter Kunden, eine JSONL-Zeile rein, eine mit der `folge`
      des Protokolls gestempelt raus, also schmutzen Abweisungen das
      Protokoll nie, und dieselbe Befehlsfolge in zwei frische
      Gastgeber antwortet bitgleich (`tests/live.rs`;
      docs/netcode.md §12). Ehrlicher Rest: nur eine
      Rust-Gastgeber-Erweiterung — der Go-`netd` hat noch keine
      Lobby-Befehle auf seinem stdin, und eine anonyme
      Paarungs-Ebene vor hello ist nicht diese Kiste)*
- [ ] Nachspiele: den Eingabe-Strom aufzeichnen und zeichengleich
      wieder abspielen — die Statistik-Nähte aus M21 speisen die
      Tafel
      *(erster Schlag gelandet 2026-12-24: `re_net::replay` trägt den
      `RPL1`-Behälter — Magie, Spielname, Taktrate, der Eingabe-Strom
      in §8-Kodierung kanonisch nach (Spieler, Takt) sortiert, und am
      Ende eine handgemachte FNV-1a-Prüfsumme, die Korruption fängt,
      nicht einen Fälscher; strenge Decoder (fremde Magie,
      Abschnitte, Reste, lügende Längen, doppelte Zeilen und Takt
      Null sind Fehler), `fahren` schiebt eine Aufzeichnung
      pünktlich wie beim Gastgeber durch einen `Replica`, und die
      Tore nageln Gold-Bytes, bitgleiches Nachbacken und den Beweis
      fest, dass die Aufnahme die volle Stand-Spur der Live-Partie
      Takt für Takt nachspielt (`tests/replay.rs`; docs/netcode.md
      §9). Folgeschlag gelandet 2026-12-25: der Aufnehmer lebt im
      Gastgeber — jede angenommene Avatar-Bewegung bleibt als
      `(sitzung, takt)` → Rahmenkörper am Takt erhalten, den sie
      treibt; die letzte Bewegung des Taktes gewinnt,
      `Host::aufnahme` liefert den sortierten Strom,
      `Host::nachspiel` backt ihn als `RPL1`, und wer die Aufnahme
      durch einen `Replica` schickt, ended die zwei Avatare auf den
      exakten Stellen des Gastgebers; `re-dedicated --record PFAD`
      schreibt die Datei beim Laufende (`tests/live.rs`, e2e-Tor in
      `tests/e2e_dedicated.rs`; docs/netcode.md §12). Ehrlicher
      Rest: die Statistik-Nähte aus M21 speisen die Tafel noch
      nicht — eine Aufnahme trägt keine Partie-Ergebnisse)*
- [ ] Sprechen unter Spielern (VoIP): Stimme über die Sitzung; die
      Aufnahme lebt schon in `re-audio` (`mikro`)
      *(erster Schlag gelandet 2026-12-24: `re_net::voice` trägt die
      Mechanik — ein PCM16-`VoiceFrame`-Draht auf den crate-eigenen
      Varinten (beide Enden streng) und ein pull-getriebener
      `Empfang`: keine Uhr, kein Thread, also backt ein Nachfahren
      bitgleich; Wiederhol-Heilung im `BTreeMap`-Fenster,
      `spaet`/`doppel`/`rand`-Verwürfe gezählt, eine fehlende Karte
      mit Auslauf-Blende verdeckt und die Rückkehr eingeblendet,
      Doppel-Verdeckung stille, der Lauf startet bei der kleinsten
      ankommenden `seq` (`tests/voice.rs`: 9 Tore; docs/netcode.md
      §11). Ehrlicher Rest: bewusst kein Audio-Codec — einen
      handzumachen verbietet ADR-0006; eine Codec-Wahl (oder ein
      System-Dienst) muss anderswoher kommen; die Aufnahme aus
      `re-audio`s `mikro` hängt noch nicht an der Sitzung, und
      Echo-Unterdrückung wie Stille-Unterdrückung haben hier keinen
      Schlag)*


## M30 — Hintergrundküche: Shader kochen, während das Spiel läuft ⬜

*Wunsch des Autoren 2026-12-23 (eine Beobachtung vom Nachbar-PC:
God of War — Episode Day braucht beim Erststart eine knappe
Viertelstunde Shader-Kompilation auf einer 16-Kern-Maschine, und
die Zahl wächst mit jedem Titel, der sein PSO-Vorkochen dem Spieler
überlässt). Die Engine baut ihren Anteil selbst: rund 64
Shader-Eintritte — aber jede Pipeline entsteht heute eager auf dem
Aufruf-Thread (`deferred.rs` allein baut sechzehn beim Init), und
neue Materialvarianten kocht der Frame-Thread sich selbst
(`pipe_graph` in `lib.rs`). Das übernimmt die Küche: beim Start nur,
was das erste Bild braucht — den Rest garen die Kochplatten im
Hintergrund, während gespielt wird.*

- [ ] Pipeline-Register und async Lager: Pipelines als Spezifikation
      registrieren (WGSL + Layout + Priorität) und abseits des
      Frame-Threads kompilieren lassen; der Renderpfad holt aus dem
      Lager, was fertig ist, und zeichnet sonst die billige
      Fallback-Pipeline — beim nächsten Frame wird scharf
      geschaltet; Prioritäts-Schlange: Boot-Set, Sichtbares,
      Vorhergesagtes, Rest. Idle-Bild und Beweis-Stempel bleiben
      bitgleich — Pin-Läufe fahren die Küche synchron
      *(erster Schlag gelandet 2026-12-24: `re_wgpu::kueche` trägt
      die Mechanik — ein `Rezept` mit handgemachter FNV-1a-`praegung`,
      eine stufen-geordnete Schlange (Boot-Set, Sichtbares,
      Vorhergesehenes, Rest), die je Aufruf `budget` Platten in
      kanonischer Ordnung gart, `waehle` antwortet dem Renderpfad
      scharf oder Ersatz, die Pin-Straße `sync` kocht eine gemeldete
      Prägung sofort, und das Kochwerk ist hereingetragen, nie
      erfunden — also fahren Tore ohne GPU und ohne Uhr, und Gift
      zählt `gescheitert` mit `grund` und geht nie wieder in die
      Schlange (`tests/kueche.rs`: 8 Tore; docs/rendering.md §12).
      Ehrlicher Rest: die Mechanik ist noch keine Verkabelung —
      `pipe_graph` und die eifrigen Init-Pipelines laufen noch nicht
      über die Küche, kein Hintergrund-Thread treibt `abeite`, und
      die billige Ersatz-Pipeline hat noch keinen eigenen Shader;
      bis dahin bleiben Pin-Läufe synchron und bitgleich)*
- [ ] Zweistufiger Speicher: nagas WGSL→SPIR-V-Ausgabe über dem
      Shader-Stempel in einem Cache-Verzeichnis verankern (zweiter
      Start: keine eigene Übersetzungsarbeit), dazu den
      Treiber-Cache bewusst machen (Mesa `MESA_SHADER_CACHE_DIR`,
      Vulkan-Pfade der Hersteller) — ehrlich dokumentiert, was sich
      der Treiber merkt und was nicht
      *(erster Schlag gelandet 2026-12-24: `re_wgpu::einwecker` trägt
      die Mechanik — eine Dose über der Prägung in der
      Cache-Wurzel; ihr strenges Format (Magie, Schema, Marke, Länge,
      Inhalt, FNV-1a) macht abgebrochene und zerrüttete Dosen immer
      zum Wurf, nie zur Lüge; atomarer Schreib über `.part` und
      `rename`; Platten-Pech zählt `io_fehler` und reicht den Inhalt
      trotzdem aus der Hand — die Küche darf am Einpacken nicht
      scheitern; Dosen über der Grenze werden übersetzt, nie gelegt;
      und `setze_treiber_caches` biegt Mesas `MESA_SHADER_CACHE_DIR`
      in die gewählte Wurzel (`tests/einwecker.rs`: 8 Tore;
      docs/rendering.md §13). Ehrlicher Rest: der Renderpfad reicht
      noch keinen echten naga-Übersetzer durch — die Übersetzung ist
      hereingetragen, ihre Verkabelung wartet auf den eigenen Schlag
      der Küche; Hersteller-Pfade jenseits von Mesa sind
      dokumentiert, nicht gefahren)*
- [ ] `grafik.vorwaerme`-Tür: das Spiel meldet der Küche, was die
      nächste Zelle braucht (Materialien, Türen, Wetter); die
      Vorhersage speist das Streaming; opt-in, Maus und Agentin
      durch dieselbe Tür
      *(erster Schlag gelandet 2026-12-24: `re_wgpu::vorwaerme` —
      eine Tür, ein Befehlsvorrat, Maus wie Agentin drücken dieselben
      `Befehl`e; opt-in (zu bis `Ein`, Abweisungen ändern nichts als
      einen Zähler); harte Namens-, Mengen- und Zell-Grenzen machen
      lügende Meldungen zum `Vorwand`, nie zum Wink; Meldungen je
      Zelle verschmelzen als sortierte Mengen mit letztem Wetter;
      `vorhersage` legt den Bedarf kanonisch aus und `spüle` trägt
      ihn auf Stufe Vorhergesehen in die Küche — hinter dem Boot-Set,
      und nie eine Prägung zweimal; `vergisst` kappt alte Zellen ab,
      wenn das Streaming nachrückt (`tests/vorwaerme.rs`: 8 Tore;
      docs/rendering.md §14). Ehrlicher Rest: die Tür ist der
      Mechanismus, noch kein Anrufer — `re-editor` und die
      Streaming-Schicht drücken `Melde` noch nicht)*


## Riesen und geparkte Gedanken — nicht terminiert ⬜

*Ideen aus den Notizen mit Machbarkeits-Urteil vom 2026-12-10,
aber ohne Termin; jede wird ein eigener Meilenstein, wenn der
Grund sie trägt.*

- [ ] Nahtloser Flug von Oberfläche bis Orbit: braucht einen
      Anchoring-Umbau für Millionen-Meter-Koordinaten — groß,
      möglich, später
- [x] Zerstörung und Bruch — die Liste ist verlassen, seit M26
      gebucht ist (Urteil des Autoren 2026-12-12); ein terminierter
      Meilenstein, kein Riese mehr
- [ ] Lippenbewegungen: Visem-Spuren im Sequenzer, gespeist von
      den Stimm-Türen — Autorschaftsarbeit, passt in die M16-Ära
- [ ] Genre-Gastgeber (von RTS bis MMO, Weltraum-Handelsimperien):
      die Engine bleibt genre-neutral — das lebt im Skriptwesen
      und Netcode, wenn der Mehrspielerteil öffnet, nicht in
      Engine-Funktionen
- [ ] Bewusst abgelehnt: digitale Menschen nach MetaHuman-Art —
      ein Content-Ökosystem, keine Engine-Tür


## Releases — die Leiter zur 0.9.0 ⬜

*Kurs des Autoren, Beschluss 2026-12-10: jede fertige Ära bekommt
einen Versions-Tag, und der letzte ist der erste Release, mit dem
man wirklich arbeiten kann.*

- [x] v0.3.0 — getagged am 2026-12-13, als M14 durch war: die
      Wasser-Ära vollständig, gehärtet von der Sicherheits- und
      Bug-Phase
- [x] Die Sicherheits- und Bug-Phase fixt auf v0.3.0 auf und zeigt
      sich auf der Startseite — die frische README (der
      Startseite-Kasten von M16) nennt die Phase und ihre
      stehenden Wachen neben den laufenden Meilensteinen;
      Stabilitätsarbeit will gesehen werden, nicht im
      Änderungsprotokoll verschwinden
- [ ] v0.4.0 bis v0.8.0: die Meilensteine der Inhalts-Ära
      dazwischen taggen mit ihrer Landung, in Zahlenreihenfolge
      (M16, M17, M18, M19, M20, M21 …), M28 — das Finale — als
      letzter Tag der Ära
- [ ] v0.9.0 — der erste echte Release: der Editor öffnet mit
      Grundformen, Materialien und Oberflächen mit ECHTEN
      Grundtexturen für alle Oberflächen — authored assets
      (ComfyUI erzeugt sie vorgelagert, die Engine importiert sie
      durch die Türen, Prüfsummen gepinnt), bewusst NICHT
      prozedural; ein Neuer kann am Tag des Bootens anfangen zu
      arbeiten


---

*Update-Disziplin: Jede gemergte Funktion setzt in diesem File und
seinem Zwilling [roadmap.md](roadmap.md) im selben Commit ihren Haken.*
