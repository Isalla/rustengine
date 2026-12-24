# Render- und Effekte-Pipeline

[English](rendering.md) | Deutsch

Plan der visuellen Engine: von der aktuellen Rasterisierung (M1) über
moderne Pipelines bis Raytracing und Path-Tracing. Alles unter einem Dach:
HDR-Pipeline durchgängig, jede Stufe austauschbar, Fallback-Kette nach
unten immer spielbar — auch im Browser. Qualitätsentscheidungen werden
für das primäre Ziel gedacht — aktuelle Desktop-PCs mit 8–16 GB VRAM
([ADR-0005](adr/0005-primary-target-desktop.de.md)) — und von dort
herunterskaliert, nie vom schwächsten Gerät hinauf.

## 0. Grundlagen, die alle Stufen tragen

* **HDR-Pipeline:** Szenenwerte physikalisch (Nits), Tonemapping (ACES,
  AgX als alternative Kurve) als eigener Post-Pass, Belichtung
  automatisch mit Augen-Adaption und manuellem Override.
* **Temporale Daten ab M5 verpflichtend:** Tiefen- und
  Bewegungsvektor-Puffer sind Teil der Pipeline, weil Upscaler, GI,
  Reflexionen und Reconstruction darauf aufbauen.
* **Quality-Tier-System:** jedes Feature meldet, welche Stufe
  (WebGPU / Deck/Integriert / Desktop / Desktop+RT) es braucht; der
  Projekt-Renderer setzt daraus ein Pipeline-Profil zusammen.

## 1. Stand M1/M2 (Rasterisierung V1) — ✅

* Forward+ mit Cluster-Lichtern, kaskadierte Schatten, Post-Kette
  (Bloom, Tonemap), glTF-Materialien; Offscreen und Fenster über
  `GfxBackend`/wgpu (Vulkan/Metal/WebGPU, DirectX über wgpu).

## 2. Pipeline V2 (M5) — Deferred HDR und Schatten 2.0

* G-buffer-Deferred-Lighting (albedo, normal, material-IDs,
  Depth+Motion) für viele dynamische Lichter; Forward-Patch für
  transparente/emissive Objekte.
* **G-Buffer-Layout — entschieden ([ADR-0003](adr/0003-gbuffer-first-visibility-buffer.de.md)):**
  Box 1 erscheint mit dem klassischen MRT-G-Buffer (Albedo+Metallic,
  oktaedrische Normalen, Roughness/Material, Depth+Motion) — der
  einzige Oberflächen-Lieferant, den jede Stufe inklusive WebGPU läuft.
  Der Lighting-Pass liest über eine abstrakte
  Oberflächen-Abfrage-Schnittstelle; der **Visibility Buffer**
  (Instance+Primitive-ID, Material aus Bindless-Arrays) kommt später
  als zweite Quelle für die Desktop-Stufe dazu — der GPU-getriebene
  Pfad unten ist seit M5 umgesetzt — gleiches Lighting, ~60 MB → ~8 MB
  Geometrie-Traffic bei 1080p unter der Strategie-Kamera.
* **Render-Graph (umgesetzt, M5):** die Pass-Kette (Cull → G-Buffer →
  Lighting → Post → FSR1) wird einmal als Daten in `re_render::graph`
  deklariert; `re-wgpu` kompiliert sie je Konfiguration, und der
  Executor folgt dem kompilierten Ablauf — der Code schreibt die
  Reihenfolge nicht mehr vor (der Sortierer stellt das Licht-Culling
  vor die Geometrie; beide sind unabhängig). Die Übergänge liegen dem
  Plan bei: auf wgpu implizit (das Backend leitet sie aus Attachment-
  und Bind-Nutzung ab), als Daten für spätere explizite Backends.
  Textur-Aliasing folgt mit einem eigenen Target-Pool — die
  Lebensspannen sind berechnet, wgpu allokiert noch selbst. Der
  Shadow-Pass ist mit Schatten 2.0 als bedingter Knoten eingezogen
  (nur bei konfigurierter Sonne im Plan; der Executor adressiert
  Pässe über aufgelöste Namen, nicht über feste Indizes).
* **Schatten 2.0 — kaskadiert (umgesetzt, M5):** eine Depth-Schicht je
  Kaskade in einer `Depth32Float`-2D-Array-Textur, Kugel-Fit mit
  Texel-Snapping, Matrizen pro Frame vom CPU-Kern (`re_render::shadow`
  — die Zug-fuer-Zug-Referenz). Der Lighting-Pass rekonstruiert
  Weltpositionen aus der Tiefe und sampelt 3x3-PCF durch einen
  Hardware-Compare-Sampler (`LessEqual`: Referenz <= Texel — exakt die
  Richtung von `compare_bilinear` im Kern; die Map liegt über eine
  gespiegelte Licht-Matrix in der Zeilen-Konvention des Kerns). Das
  Testtor beweist Map-Tiefen gegen die analytische Projektion und
  jeden Bodenpixel gegen Kern-PCF auf der Readback-Map.
  Schatten-Karten-Atlas und Virtual-Shadow-Map-artige Feinheiten
  bleiben spätere Stufen (braucht Mesh-Streaming aus M3).
* **Schatten 2.0 — geclustert (umgesetzt, M5):** schattenwerfende
  Punktlichter rendern sechs Gesichter in eine `Depth32Float`-
  2D-Array-Atlas-Map (Schicht = Slot · 6 + Gesicht, bis zu vier
  Lichter, Ferne = Reichweite des Lichts). Der CPU-Kern
  `re_render::pointshadow` ist die Zug-fuer-Zug-Referenz:
  Achsen-Gesichtswahl (x, dann y, dann z — die WGSL spiegelt exakt
  diese Gleichstands-Kaskade), 90°-Perspektive je Gesicht,
  Neigungs-Bias gegen die Lichtrichtung, 3x3-Box-PCF durch denselben
  `LessEqual`-Compare-Sampler wie beim Sonnen-Pass. Der geclusterte
  Lighting-Pass multipliziert jeden Licht-Beitrag mit dessen
  Atlas-Sichtbarkeit (`sh = [Slot+1, Welt-xyz]` im GPU-Licht; Slot 0
  bleibt unbeschattet). Das Testtor beweist Atlas-Tiefen gegen die
  analytische Gesichts-Projektion und jeden Bodenpixel gegen Kern-PCF
  auf der Readback-Map — inklusive Kernschatten: die schattierte
  Region ist nachweislich dunkler als die beleuchtete.
* **GPU-getriebener Draw-Pfad (umgesetzt, M5):** Compute-Culling
  (`cs_gdr` in `deferred.wgsl`) spiegelt den Kern `re_render::gdr::cull`
  Zug um Zug — Gribb/Hartmann-Frustumtest plus Hi-Z-Okklusionsbeweis —
  und verdichtet sichtbare Instanz-IDs auf Listenschubladen je Mesh und
  Indirect-Draw-Argumente (`DrawIndexedIndirectArgs`, dichte
  20-Byte-Records), die ein Multi-Draw abarbeitet. *Abweichung,
  ehrlich benannt:* geplant waren bindless Textur-/Material-Arrays;
  wgpu 30 hat kein Bindless, darum liefert die portable Variante —
  eine Storage-Tabelle je Instanz (Welt-Matrix, AABB, Materialwerte
  inline), die die Geometrie-Pipeline über `instance_index` adressiert
  (`first_instance` der Schublade trägt den Listenanfang,
  `INDIRECT_FIRST_INSTANCE`), Material läuft als flacher Interpolator
  in den Fragment-Shader. Alle Batch-Meshes teilen pro Frame einen
  gepackten Vertex-/Index-Buffer. Die Hi-Z-Pyramide (R32Float-Mip-Kette,
  2×2-Min, Mip 0 eine 1:1-Tiefenkopie) entsteht am Frame*ende* — die
  Okklusionsentscheidung sieht die Tiefe des Vorschaubilds, UE4-artig:
  eine Frame spät, nie falsch verdeckt (Mip 0 startet auf 1.0, die
  erste Frame cullt nichts). Der Beweis steigt vom Level der
  Fenstergröße bis Mip 0 ab (pixelgenau); Fenster über 4096 Pixel
  überspringen den Beweis und bleiben sichtbar.
  `MULTI_DRAW_INDIRECT_COUNT` und `INDIRECT_FIRST_INSTANCE` werden per
  Schnittmenge mit dem Adapter erbeten; ohne sie zeichnet der Executor
  einen Indirect-Call pro Schublade, und ganz ohne Getrieben-Frame
  bleibt der klassische Pro-Batch-Pfad unberührt. Bis zu 16
  Mesh-Schubladen (`GDR_MAX_MESHES`). Der Kern ist Testreferenz Zug um
  Zug: das Integrations-Gate prüft Pass-Reihenfolge, konservative
  Rahmen-1-Sicht, Frame-2-Culling mit Listen- und
  Argumentvergleich je Schublade gegen den CPU-Spiegel (atomicAdd füllt
  die Liste nichtdeterministisch — der Abgleich ist je Schublade als
  Menge) und dass der Getrieben-G-Buffer dem klassischen Kanal für
  Kanal gleicht.
* Die Meshlet-Stufe (M19, nur Desktop) fährt dieselbe Kette eine
  Feinheit tiefer. `re-render::meshlet` zerlegt den Indexraum der
  Meshes in Ballen aus ≤ 32 Dreiecken / ≤ 64 Vertexen —
  deterministische Grenzflächen-Ausweitung mit räumlichem Fallback,
  Bereiche je Mesh und Welt-Kugeln, die die umgeformten Vertexe des
  Ballens nachweislich umschließen. Auf der GPU entscheidet der
  Graph-Knoten `d-msl` (`cs_msl`) je (Instanz, Meshlet)-Paar:
  Instanz-Frustum auf der Weltkugel, Verdeckung nur in
  Meshlet-Feinheit, durch dieselbe eine Frame nacheilende Hi-Z;
  sichtbare Instanz-IDs werden je Meshlet kompaktiert (atomicAdd)
  und je Meshlet eine Indirect-Zeile gefüllt. Die Geometrie-Shader
  sind unverändert dieselben wie im Maschen-Pfad, Kanal-Parität ist
  damit Bauart. Opt-in über `GdrFrame::with_meshlets` (schließt die
  Maschen-Konfiguration aus). Das Beweis-Tor
  (`re-wgpu/tests/meshlet.rs`) zeigt die Trennung, die die
  Maschen-Stufe nicht ausdrücken kann: 7 von 25 Ballen eines
  Gitters fallen hinter einem Verdecker in EINER Instanz, während
  18 offen bleiben, der CPU-Spiegel `meshlet::cull` sagt Zug für
  Zug dasselbe über Anzahlen, Arg-Zeilen und sichtbare Mengen je
  Meshlet, und der G-Buffer bleibt bytegleich zum klassischen Pfad.
* Die Sichtpuffer-Stufe (M19, nur Desktop) behält den
  Beleuchtungs-Pass und tauscht die Oberflächenquelle (ADR-0003).
  Mit `GdrFrame::with_meshlets(..).with_vis()` schreibt die
  Geometrie-Zeichnung ein gepacktes u32-Wort je Pixel — Meshlet
  (15) | Schublade (12) | Dreieck (5), freie Pixel 0xFFFFFFFF —
  plus Tiefe, durch dieselben Indirect-Zeilen wie die
  Meshlet-Stufe; ein neuer Knoten `d-vis` (`cs_vis`, nach `d-hiz`,
  vor `d-light`) materialisiert den G-Buffer vollflächig aus dem
  Wort: Er löst das gewinnende Dreieck aus dem Schlüssel-Pool neu
  auf, interpoliert mit den Bildschirm-Gewichten des Rasterers und
  holt die Oberfläche aus einer Platte 64-Byte-Records
  (Albedo+Metallisch, Rauheit+Materialnummer, uv-Wandlung,
  Palettenschicht, Graph-Mischung) plus einem Bindless-artigen
  RGBA8-Texturarray, getastet über einen linearen Sampler — kein
  Texturverkehr auf der heißen Geometrie-Pfade. Das
  Velocity-Ziel reitet in der Geometrie-Zeichnung bei der
  statischen 0 des Meshlet-Pfads (wgpu verbietet Storage-Bindings
  auf RG16F, darum trägt `cs_vis` nur gb0 und gb1).
  `re-render::sichtpuffer` ist der CPU-Spiegel — dasselbe
  Schlüssel-Format, Cull-Reihenfolge, Less-Tiefenvergleich,
  Baryzentriken und Abruf-/Pack-Kette — und ein gebundenes
  Materialprogramm (M11-Compiler) mischt je Schublade
  Record→Graph über dasselbe `graph_mix`, das der Interpreter
  rechnet; ohne gebundenes Programm gilt der Mischgrad ehrlich
  nichts. Opt-in verlangt die Meshlet-Kette. Die Beweis-Tore
  (`re-wgpu/tests/sichtpuffer.rs`,
  `re-editor/tests/sichtpuffer_graph.rs`) halten Wort-für-Wort-
  Sicht und Tiefe gegen den Spiegel, bytegenaue G-Buffer-Kanäle
  inklusive Paletten-Routing, Kanal-Parität zum Meshlet-Pfad ohne
  Bestellung und das Kompilat gegen seine eigene Interpretation —
  alles auf dem Software-Adapter.
* Watchlist: Mesh-Shader (Nanite-artig, Task-/Mesh-Stufen) sind in
  wgpu noch experimentell — die Compute-Meshlet-Stufe oben ist der
  redliche Ersatz; die VSM-Feinheiten sind der Einstiegspunkt,
  sobald sie reif sind.
* SMAA + optionales TAA; alles in WGSL über wgpu. Debug-Pfad:
  RenderDoc-Frame-Capture funktioniert auf den nativen
  Vulkan/DX12/Metal-Pfaden ohne Zusatzarbeit.
* **TAA-Qualitäts-Doktrin (Produkt-Anforderung: kein Brei, keine
  Geister).** TAA ist der Pass, den schlampige Umsetzung doppelt
  bezahlt: zu viel Akkumulation macht Geister, zu hartes Klemmen macht
  Brei. Bindende Regeln für die GPU-Implementierung (CPU-Referenz:
  `re-render::temporal`):
  * Akkumulationsfenster begrenzen (≤ 8–16 wirksame Samples) und bei
    Disokklusion vollständig zurücksetzen — eine unendliche History
    ist Blur-Quelle Nr. 1.
  * History-Zugriff darf nicht verwischen: gedithelter oder
    bikubischer Sample, nie pauschal bilinear (Doppel-Verwischung ist
    der klassische TAA-Brei).
  * Klemmen in YCoCg mit Variance-Box plus Dehnung zur History
    (Jimenez 2014) — harte RGB-Boxen shimmern an Kontrastkanten.
  * Velocity muss subpixelgenau sein (Objekt- plus Kamerabewegung,
    Reverse Z); falsche Velocity geistert auf eine Art, die kein
    Clamp verstecken kann.
  * Ein Schärfen-Pass (CAS-Art) nach dem temporalen Resolve stellt
    den Kantenkontrast wieder her — Schärfen gehört zur TAA, nicht zu
    den optionalen Extras.
  * Qualitäts-Gates, bevor eine TAA-Version erscheint: auf
    Referenzszenen (Schwenk, Rotation, feine Geometrie — Zaun/Gras/
    Stromleitung) gegen supersampled Ground Truth gemessen; keine
    Ghost-Pixel über Schwellwert, Schärfe innerhalb weniger Prozent
    der Ground Truth. Die konkreten Zahlen setzt die erste
    Implementierung, sie bleiben in dieser Datei stehen.
* **Upscaling-Adapter (`re-upscale`)** — Trait, Backends als Module:
  * **FSR 1 (EASU + RCAS) — umgesetzt** (M5): CPU-Kern `re_render::fsr`
    (Port von AMD `ffx_fsr1.h`, MIT) + WGSL-Spiegelung in der
    Deferred-Kette hinter dem Tone-Mapping. Weg der schwachen Stufe:
    intern mit
    1/Skala rendern, EASU + RCAS aufs Display, 8-Bit-Zwischenpuffer
    wie bei AMD. Die WGSL spiegelt den CPU-Kern Zug-fuer-Zug
    (Pixel-Diff-Tor); das Qualitaetstor verlangt, dass FSR1 im MAE
    gegen den nativen Frame Bilinear schlaegt.
  * **Temporaler Upscaler (eigen, FSR2-Art) — umgesetzt** (M5): der
    Desktop-Pfad zwischen Lighting und Tone-Mapping. Das interne
    HDR-Render (1/Skala, Halton-Jitter aus `re_render::jitter`) wird im
    display-grossen `d-temporal`-Pass gegen eine unjitterte
    RGBA32F-History akkumuliert; die Kette endet display-gross in
    Tone-Mapping + RCAS (geteilt mit der FSR1-Stufe). CPU-Kern
    `re_render::tupscale` — die WGSL spiegelt ihn Zug-fuer-Zug
    (Mehrframe-Spiegel-Tor): Der Frame-Tap wird mit der absoluten
    Jitter-Phase auf die Akkumulations-Rasterung gezogen und aufs
    naechste interne Texel gepunktet (die Akkumulation ist selbst der
    Filter — die Mittelung ueber 16 Subpixel-Phasen schlaegt jede
    Einzelphasen-Hochskalierung), die History-Reprojektion traegt nur
    die Objekt-Velocity, geklemmt in die YCoCg-Varianzbox
    (Jimenez-Dehnung), gemischt exponentiell mit Anteil 0.1; statische
    Szenen ohne Velocity bleiben damit konstruktionsbedingt frei von
    Ghosts. Qualitaetstor auf diagonalkantiger Szene: temporaler MAE
    ≈ 0,24 gegen bilineare ≈ 0,26 gegen den nativen Frame
    (48-Frame-Akkumulation; die Schaerfe bleibt moderat bei 2 Blenden
    — harter RCAS-Overshoot straft gegen den ungeschaerften
    Native-Referenzframe).
  * **FSR 2/3** (zeitlich + Frame Generation): AMD liefert
    MIT-lizenzierte Shader; Port nach WGSL für alle Plattformen,
    natives Timing auf Desktop. Bis eine SDK-Anbindung landet melden
    die Hersteller-Slots (`DesktopTier` in `re_render::tupscale`)
    `available() == false` — der temporale Upscaler oben ist der
    ausgelieferte Desktop-Pfad.
  * **FSR 4 / „Redstone“** (ML-Super-Resolution, Ray Regeneration, Frame
    Generation): quelloffen (MIT), aber hardware-seitig an RDNA 4
    gebunden; nur natives Backend.
  * **XeSS**: läuft über mitgelieferten SPIR-V-Dispatcher; nur natives
    Backend, nicht WebGPU. XeSS 2 (Frame Generation) ist an Arc gebunden.
  * **DLSS (Super Resolution, Ray Reconstruction, Frame Generation)**:
    proprietäres NVIDIA-SDK, nur natives Backend (`re-native`),
    optionaler Feature-Build; Lizenzbedingungen des SDK bleiben beim
    Anwender. Aktuelle Generation: DLSS 4/4.5 (RTX, Multi-Frame
    Generation); Referenz-Integration: `dlss_wgpu` (bevyengine) zeigt,
    dass der wgpu-Weg funktioniert.
  * Keine der Adapter-Firmen verlangt eine Freigabe pro Titel — die
    Grenzen sind Lizenztyp, Hardware-Bindung und Plattform. Proprietäre
    Binaries werden nie in diesem Repo gebündelt: das Spiel-Projekt
    stellt den SDK-Pfad selbst bereit (wie UE/Unity es handhaben).
  * Kein Upscaler ist Pflicht: natives 1:1-Rendern bleibt Modus.
* Motion-Vektor- und Tiefenformate von Anfang an kompatibel zu FSR2/3
  gehalten (Reverse-Z-Konvention dokumentiert).
* **Texturkompression ist eine Offline-Entscheidung (Asset-Back):** GPUs lesen nie rohes RGBA — sie lesen blockkomprimierte
  Formate, und welche Block-Familie eine GPU in Hardware dekodiert, ist
  Plattformgesetz: Desktop liefert **BC7/BC3** (die DXT/S3TC-Linie) —
  DXT ist die Desktop-Familie — modernes Mobile liefert **ETC2** in
  Hardware und zusätzlich **ASTC** (nicht überall). Ein Quell-Asset, eine
  zurückgebackene Variante pro Ziel-Tier; **Basis Universal** als
  optionaler Einziquellen-Weg (eine Datei, beim Laden ins Zielformat
  transcodiert). Komprimierte Texturen bleiben in RAM/VRAM komprimiert
  und dekodieren beim Auslesen kostenlos — auf einer bandbreiten-hungrigen
  GPU ist das ein Bildraten-Merkmal, nicht nur ein
  Speicher-Merkmal. Unkomprimierte oder falsch geretargete Texturen
  sind ein Prüf-Befund; die Upscaler-Parung der schwachen Stufe
  ist FSR1 (siehe oben).

## 3. Dynamische GI und Reflexionen (M6) — „Lumen-artig“

Zwei Pfade mit gemeinsamer Anbindung an die Oberflächendaten:

* **Software-Ray-Tracing (Standard, läuft überall):** Mesh-Distance-
  Felder pro Objekt + globales SDF-Clipmap um die Kamera;
  Surface-Cache (Texel-Bindung) hält beleuchtete Oberflächendaten vor.
  Diffuse GI über Raymarch gegen SDFs, Screenspace-Ergänzung für
  nahe Details. Der Kern ist zuerst gelandet (M6): `re_render::sdf` —
  analytische Distanzprimitive (Kugel, achsparalleler Quader, Kapsel,
  Halbraum-Ebene) mit Hüllkugel-Frühausleitung, Sphere-Tracing mit
  Gradientennormalen und Ein-Streuungs-Hemisphärensammlung (Radical-
  Inverse-Richtungen, Selbsttreffer schwarz, Fehlschläge Ambient). Der
  WGSL-Compute-Spiegel `sdf.wgsl` (`re_wgpu::SdfGpu`) wird Tap für Tap
  gegen den CPU-Kern geprüft (`re-wgpu/tests/sdf.rs`) — dieselbe
  Parity-Doktrin wie bei Schatten, FSR1 und Radiance Cascades. Die
  Stufe läuft auch live in der Deferred-Kette: der Compute-Pass
  `d-sdfgi` sammelt pro Rasterzelle eines Niederauflösungs-Gitters
  ein Einfallstrahlungs-Texel — Welt-Position und Normale aus dem
  G-Buffer rekonstruiert, exakt wie im Lighting-Pass, der Ursprung
  entlang der Normalen abgesetzt statt Selbsttreffer je Pixel
  maskiert — und `d-light` mischt das Raster bilinear als
  `Albedo · (1 − Metallic) · Stärke` ein. Der Wanderkern ist
  geteilt: `build.rs` näht `sdf_common.wgsl` in `sdf.wgsl` UND in
  `deferred.wgsl`, das Parity-Tor beglaubigt also genau die Bytes,
  die der Frame läuft (`re-wgpu/tests/sdfgi.rs`; ohne bestellte
  Stufe ist der Term exakt Null und alte Bilder bleiben bitgleich).
  Das Mesh-DF-Backen baut auf diesem Kern: `re_render::meshdf` backt
  eine Dreieckssuppe in einen KD-Ziegel, dessen Knoten eine konservative
  Untergrenze tragen — Hülle aller Dreiecke darunter plus die kleinste
  exakte Distanz vom Zellenmittelpunkt (`max(Distanz(p, Hülle),
  center_d − |p − c|)` verwirft per Dreiecksungleichung, die Suche kann
  also nur Verlierer werfen, und die Feld-Distanz ist das brutale
  Minimum bitgenau) — mit exakter Ericsson-Punkt-Dreiecks-Distanz und
  beidseitigen Möller–Trumbore-Treffern auf den Blättern. Der
  WGSL-Spiegel `meshdf.wgsl` (`re_wgpu::MeshDfGpu`) packt Knoten,
  Blatt-Pool und Dreiecke in EINEN u32-Wortpuffer, um im
  Downlevel-Storage-Budget zu bleiben; das Tor (`re-wgpu/tests/meshdf.rs`)
  prüft Distanz und Strahl Tap für Tap. Weltfeld und Surface-Cache bauen
  darauf auf und sind beide gelandet: `re_render::clipmap` komponiert
  das globale Clipmap um einen auf das feinste Voxel quantisierte Anker —
  je Level ein `res³`-Texturel-Würfel mit verdoppelter Voxelkante,
  toroidal adressiert (Ankerschritte rollen den Inhalt ringweise,
  Streaming braucht keine Kopien) —, der je Texturel-Mittelpunkt das
  konservative Minimum über alle gebackenen Quellen hält; Gleichstand
  gewinnt die kleinere Quellennummer, damit CPU und GPU stets denselben
  Sieger sehen. Jede Index-Quantisierung läuft durch `gi::qidx` (ein
  Rand-Nudge als Zweierpotenz, den weder FMA-Kontraktion noch
  Vendor-Transzendente verschieben können — die BUG-002-Lehre). Der
  Surface-Cache wählt Level-0-Texturel hautnah an einer Fläche als
  Sonden; Ort, Normale und das Richtungsbindel aus `sdf::hemi_dir`
  kommen als Datum in den Spiegel — der Shader leitet nie Richtungen
  neu ab, er marschiert nur: Kugelverfolgung mit halber Voxelkante als
  Schrittsohle wie Trefferschwelle, Ein-Streuungs-Emission des
  Treffers, Himmel beim Ausstieg. Der WGSL-Spiegel `clipmap.wgsl`
  (`re_wgpu::ClipGpu`) näht die konservative Suche aus
  `meshdf_common.wgsl` — einzige Quelle mit dem Mesh-DF-Pfad — und das
  Tor (`re-wgpu/tests/clipmap.rs`) prüft Komposition (Distanz in
  Rechenpfad-Toleranz, Quellen-Id exakt) und Sammelzug Tap für Tap. Für
  die Sammel-Stufe des
  Hardware-Zweigs trägt der Kern zusätzlich `MeshDF::gather` — pro Punkt
  eine Hemisphäre aus `sdf::hemi_dir`-Strahlen, gemittelt über die
  Emissionen der Trefferdreiecke — das CPU-Gegenstück zu
  `re_native::rt::Scene::gather`, damit das Tor zwei Strahl-Rücken auf
  einem Kern vergleicht.
* **Hardware-Strahlverfolgung (optionaler Qualitätsschalter,
  Desktop+RT):** der native Zweig lebt in der eigenen Crate
  `re-native`: ash auf `libvulkan` (zur Laufzeit geladen wie libGL —
  keinSdk-Link, ADR-0004-clean), ein eigenes `VkDevice` auf dem besten
  RT-fähigen Adapter, `VK_KHR_acceleration_structure` +
  `VK_KHR_ray_query` im Compute-Shader. Dreieckssuppen bauen ein
  BLAS/TLAS-Paar; die Kernel (`shaders/rt_cast.glsl`,
  `shaders/rt_render.glsl`) werden vorgebaut als eingechecktes SPIR-V
  (Naga kann keine Ray-Queries — der Build braucht nie einen
  Shader-Compiler). Die Strahl-Semantik folgt der Spec:
  Kandidaten-Treffer müssen committet werden
  (`rayQueryConfirmIntersectionEXT`), sonst fehlt jeder Treffer.
  Austausch mit wgpu über ehrliches CPU-Staging im wirtskoherenten
  Speicher (das Einsammel-Raster ist bewusst niedrigauflösend;
  Zero-Copy-Interop ist Phase-3-Option). In der Deferred-Kette ist der
  Schalter `d-rthw`: die bestellte Stufe reitet auf dem Rastermaß von
  `d-sdfgi`, der Hardware-Zweig sammelt das Raster auf dem eigenen
  Gerät (Richtungs-Kern über `re_render::sdf::hemi_dir` mit den CPU-
  Kernen geteilt), `render_deferred_rthw` lädt das RGBA32F-Raster hoch
  und `cs_sdfgi` tritt zurück (`rt_on`). Ohne bestellte Stufe — oder wo
  `re_native::rt::available()` false meldet (CI, jeder Adapter ohne
  RT) — bleiben alte Bilder bitgenau identisch. Tore:
  `re-native/tests/rt_spike.rs` (BLAS/TLAS, Reflexion, Sonden),
  `re-native/tests/rt_parity.rs` (`RE_RTHW=1`: RT-Treffer Zug für Zug
  gegen `re_render::meshdf::MeshDF::ray_hit`, Toleranz
  `1e-3 + 1e-5·max`), `re-wgpu/tests/rthw.rs` (`RE_RTHW=1`, Feature
  `rthw`: Raster Tap für Tap gegen `MeshDF::gather`, Upload erreicht
  die Kette, Software-Frames bleiben wiederholbar). Wo kein RT-Adapter
  am Bus hängt, melden alle *skip* mit Begründung — nie ein falsches
  Grün.
* Reflexionen: Kette aus Screenspace → SDF/RT-Strahlen →
  Light-Probe-Anteil; jeder Treffer endet im Surface-Cache, damit GI
  und Reflexion dieselbe Energie teilen.
* Volumetrischer Nebel & Lichtschächte: ein Foxel-Raster (eine
  2D-Array-Textur, eine Schicht je Tiefenscheibe), pro Cluster per
  Compute injiziert — Atmosphäre auf jeder Stufe, auf WebGPU in
  niedriger Auflösung. Kern und Live-Stufe sind gelandet:
  `re_render::froxel` spannt quadratische Tiefenscheiben
  (`bound(i) = far·(i/fz)²`, keine Transzendenten auf der Grenzspur),
  dichte exponentielle Höhen-Abnahme, und sammelt pro Zelle Sonne,
  Punktlichter und Ambient mit Henyey-Greenstein-Phase entlang der
  Kamerastrahl-Richtung (die übliche Ein-Richtungs-Näherung der
  Foxel-Verfahren). Der Compute-Pass `d-froxel` spiegelt das Zug für
  Zug (`cs_froxel`), und `d-light` marschiert das Raster pixelweise
  vorn nach hinten (`march_fog`): eine Mitten-Abtastung je geschnittener
  Schicht, `T ← T·exp(−σ·Δ)`, gemischt als `c·T + In-Streuung`;
  Hintergrund-Pixel marschen bis `far`, damit wirkt Atmosphäre auch ohne
  Geometrie, und die optische Dicke (T < 1/255) beendet den Marsch —
  nicht die Pixelzahl. Ohne bestellte Stufe bleibt der Zweig unbetreten
  und alte Bilder bleiben Bit für Bit gleich (`re-wgpu/tests/froxel.rs`).
  Der Kegel-Produzent für Lichtschächte ist drauf: `FogSpot` trägt Achse
  und zwei Rand-Cosinus, seine Blende ist ein Smoothstep um die Achse
  (`fog_cone`), und `cs_froxel` sammelt ihn wie ein Punktlicht mal Blende
  — Frame D des Tors beweist Raster und Marsch mit Kegel Zug für Zug und
  den Schacht, der die Bildmitte aufhellt. Ein temporaler Accumulator
  mischt jede Injektion in den Vorframe auf einem Ping-Pong-Raster
  (`FroxelGrid::accumulate` — hartes Übernehmen beim Reset, Schächte
  geistern beim Ausklingen; Frames E–G des Tors beweisen auch das Zug
  für Zug). Nebel und Wolken teilen sich einen
  Volumetrics-Kern (Dichte-Injektion, ein Ray-Integrator, der temporale
  Accumulator — dieselbe Doktrin wie beim Upscaler: Viertelauflösung,
  die optische Dicke bestimmt die Schritte, nicht die Pixel); die
  Produzenten unterscheiden sich je Merkmal. Die M18-Treppe ist
  jetzt kodifiziert (`re_render::froxel::stufe_fuer`): der Desktop
  erhält das volle Raster, der Browser das halbe mit Vierteldicht-
  Zeitmittelung, und wo Speicher-Textur-Raster nicht erreichbar sind,
  fällt der Boden auf den billigen Screen-Space-God-Rays-Tritt —
  `re_render::godrays` wandert einen Sonnen-Sichtbarkeits-Schirm
  radial (nächster Texel, geometrische Abblendung, nur `+ - * /`),
  Zug für Zug gespiegelt von `cs_glow` (`re-wgpu::GlowGpu`, Parity
  auf dem Software-Adapter grün, darum bleibt auch der Boden
  bit-referenziert). Fünf zustandslose Türen (`nebel.stufe/.feld/
  .strahl/.schacht/.godrays`) adressieren Treppe, Feld, einen
  einzelnen Strahlmarsch, Kegel-Schächte (jeder meldet seinen Gewinn
  gegen das leere Feld) und das Leuchten — und ein Strahl mit
  Weltsekunden leiht sich seine Sonne von der Weltuhr, darum stirbt
  die Sonnen-In-Streuung um Mitternacht auf bitexakte Null. Die
  Kost, per Technik: Injektion ist ein Compute-Dispatch über das
  Raster (Desktop-Stufe 120×68×32; die CPU-Referenz auf einem Kern
  braucht dort 8,0 ms — eine Decke, nicht die GPU-Zahl), der Marsch
  hängt im Licht-Pass, und das Boden-Leuchten ist ein Dispatch mit
  ≤65 Tasten je Pixel; Zeitstempel je Pass bleiben M19-Punkt.
* Wolken als begehbares Volumen (Produzent auf dem geteilten Kern) —
  *live in der Deferred-Kette:* der CPU-Kern `re_render::clouds`
  liefert eine globale Hülle (`CloudLayer`) zwischen `base_y` und
  `top_y` mit weichen Bandrändern; ihre Dichte ist ein bilineares
  Value-Noise-FBM über einem bitgenauen Integer-Gitterhash (drei
  Oktaven, identische u32-Op-Kette in Rust und WGSL), geblendet von
  einer Bewölkungsblende, mit HG-Vorwärtsstreuung und
  Multi-Scatter-Zusatzterm.
  `FroxelGrid::inject_with_clouds` faltet Nebel, Kegel und Wolke in
  eine Injektion — `cs_froxel` spiegelt sie Zug für Zug, und
  `re-wgpu/tests/clouds.rs` beweist Raster-Parity, Marsch-Parity und
  den aufgehellten Himmel (Frame B) sowie den ruhenden Zweig ohne
  Produzent (Frame C). Keine Skybox-Bemalung: die Hülle ist echtes
  Volumen, in das man einfliegen kann; die Schichtparameter kommen als
  reine Frame-Eingaben, also streamt `re-world` sie über Zellen.
* Radiance Cascades (geliefert, 2D): weiche GI und Schatten rein per
  Compute als günstige Stufe neben dem SDF-Pfad — ohne Ray-Tracing,
  browserfähig. Der Referenzkern `re_render::gi` (Li & Eisemann 2023)
  sucht je Kaskaden-Level (Schrittweite verdoppelt sich, Level 0 am
  feinsten) bis zum groben Lookup: Strahlen enden in extinktionsgewichteter
  Grobradianz, das Endlevel in Emission plus Ambient; die Winkelzuordnung
  zum groben Level mischt linear zwischen Nachbarn, Updates laufen
  grob→fein. Der WGSL-Compute-Spiegel `rc.wgsl` (`re_wgpu::RcGpu`) wird
  Tap für Tap gegen den CPU-Kern verifiziert — gleiche Doktrin wie bei
  Schatten, FSR1 und dem GPU-getriebenen Draw-Pfad (`re-wgpu/tests/gi.rs`).
  Herstellerneutral by construction: Der Shader wertet keine eigenen
  Transzendenten aus (Richtungsvektoren kommen als CPU-berechnete
  Tabelle herein), und die Index-Quantisierung nutzt den geteilten
  Rand-Nudge als Zweierpotenz (`qidx`) — weder eine Vendor-`cos`-
  Näherung noch FMA-Kontraktion kann einen Tap damit auf die
  Nachbarzelle kippen (BUG-002).
  Eine geplante Abweichung: Die GPU hält ein gemeinsames flaches
  Kaskadenfeld mit Basis-Offsets je Level, der CPU-Kern je Level einen
  eigenen Vektor. 3D-Welt-GI deckt der Lumen-Pfad oben ab.
* Screen-Space-Glanz (M18): die in `re_render::glanz::stufe_fuer`
  kodifizierte Treppe — der Desktop marschiert Reflexion und
  Ein-Abstrahlung-SSGI über den ganzen Schirm, der Browser behält
  SSGI + Dämpfung bis ein Megapixel und fällt darüber auf die reine
  Dämpfung (der Boden braucht allein das Tiefenfeld). `spiegelung`
  wirft den Reflexionsstrahl durchs Projektionsbild mit Tasten des
  nächsten Texels, vierstufiger binärer Nachlesung am Treffer und
  Winkel-/Rand-/Abstandsblende; `ausleuchtung` nimmt denselben Marsch
  als PCG-gespreizte Abstrahlung mit halbem Gewicht; `dmpfen` ist die
  weiche Stufe — PCG-Scheibentaster auf der Tiefenpur, linearer Rand,
  kein einziger Transzendenter. Alle drei laufen f32 in festgelegter
  Auswertungs-Reihenfolge und werden Zug für Zug von
  `cs_glantz`/`cs_daempfen` gespiegelt (`re-wgpu::GlanzGpu`,
  puffernur, Downlevel-Limits; Parity auf dem Software-Adapter grün,
  `re-wgpu/tests/glanz.rs`), adressiert von fünf zustandslosen Türen
  (`glanz.*`) auf einer kanonischen Szene — Boden plus Kugel,
  analytisch in Sichtkoordinaten, damit Tür, Kern und GPU dieselbe
  Welt betreten.
* Clustered Forward+ in der Skala (M18): der Compute-Cull (`cs_cull`)
  hält sieben Lichter je Cluster — `re_render::clustered` holt diese
  Kappe aus einem Test-Trick in den Kern: `cull_lichter` kappt zug um
  zug wie der Pass (die ersten sieben in Index-Reihenfolge) und
  protokolliert den Schnitt (`gekappte` Cluster, `verworfene` Lichter)
  statt ihn zu verschlucken, `dichte` staffelt die Belegung, und
  `bedeckung` beweist: Das Culling verschiebt nur die Kosten, nie das
  Bild — jedes erreichende Licht steht in der Rohliste, jedes
  gelistete Nicht-Bedecker-Licht steuert exakt null bei. Beide
  Baustufen teilen sich einen Kernel: `faktoren_fuer` antwortet
  Desktop wie Browser Kachel 16 / Scheiben 4 / Kappe 7. Das
  Hunderte-Tor (`re-wgpu/tests/deferred.rs`) treibt 200
  deterministische Lichter durch den Produktionspass und vergleicht
  die GPU-Listen Cluster für Cluster mit dem gekappten CPU-Beleg,
  die geschnittenen Zellen eingeschlossen. Fünf zustandslose Türen
  (`cluster.*`) adressieren Faktoren, Schar, Belegung, Kapp-Protokoll
  und das Pixel-Urteil.
* Virtuelle Schattenkarte (M18): die Nachfolgerin der Kaskaden lebt
  in `re_render::vsm` — eine Seitentabelle über einem physischen
  Kachel-Pool mit deterministischem LRU-Einzug (`einziehen`
  protokolliert jede Vertreibung), kacheladressierter Abruf und
  kachelbegrenzter 3×3-Seiten-PCF. Seiten werden je Objekt gezogen,
  darum bleibt die Texeldichte konstant, wo eine Kaskade mit dem
  Quadrat fällt (`dichte_karte` gegen `dichte_kaskade`); eine
  ungestellte Seite antwortet volle Helligkeit — kein Schatten,
  ehrlich gemeldet. Die zustandslose Hälfte (Adressierung,
  Seiten-PCF) hat einen Zug-für-Zug-WGSL-Spiegel (`cs_vsm`,
  `re-wgpu::VsmGpu`, Parität-Tor `re-wgpu/tests/vsm.rs` grün auf dem
  Software-Adapter: Adressworte wortgetreu gleich, Sicht innerhalb
  der Doktrin-Toleranz); der Einzug bleibt Kern-Sache — die GPU
  malt nur, was der Kern gestellt hat. Die Türen `vsm.stufe/.einzug/
  .sicht` adressieren Maße, das Einzug-Protokoll und das
  Pixel-Urteil.
* Sondenvolumina (M18): das gebackene Geschwister der Offline-Modi
  des M7, `re_render::sonde` — L1-Sonden in einem Raster über der
  kanonischen Halle, je Sonde mit einem Fibonacci-Fächer durch
  denselben SDF-Strahl (`re_render::sdf::trace`) gebacken, den die
  Offline-Modi reiten; die Abfrage gewichtet die acht Nachbarn
  dreifach-linear und wertet L1 in Blickrichtung. Inferenz offline,
  drei Mul je Pixel zur Laufzeit — und wie die Offline-Modi ohne
  WGSL-Spiegel: Backen ist keine Frame-Arbeit. Die Türen
  `sonde.feld/.abfrage` melden die Energie-Statistik des Feldes und
  den Wert an einem Punkt.
* Das Film-Kästchen (M18): der Look der Nach-Kette lebt in
  `re_render::film` — fünf zustandslose Pixel-Pässe über einem
  kanonischen HDR-Bild. Der Bloom ist ein Leuchtpass (Luma gegen
  eine Schwelle) durch ein separables Zeltkreuz, verstärkt aufs
  Original; Schärfentiefe stufelt `|tiefe − fokus| · skala` auf
  einen ganzzahligen Scheibenradius und mittelt ihn im Kasten —
  innerhalb der Fokalebene bleibt jedes Texel bitgleich.
  Bewegungsunschärfe geht `Schritte + 1` gleich schwere bilineare
  Taps entlang der Geschwindigkeit zurück; der Kantenauftritt
  verschiebt die Kanäle radial auseinander (chromatische
  Aberration), dunkelt die Ecken ab (Vignette) und legt ein
  bijektives `hash32`-Korn darüber, das die GPU wortgetreu
  nachspielt. Der Web-Boden ist ein FXAA der Konsolenklasse: fünf
  Luma-Nachbarn messen die Kantenspanne, und wo sie schläft,
  antwortet der Pass bitgleich — geglättet, nie zerflossen.
  `stufe_fuer` ist die redliche Leiter: Desktop fährt das volle
  Kästchen ohne FXAA, der Browser den schmalen Bloom plus den
  Boden — ein Kernel, zwei Stellungen. Jeder Pass hat einen
  Zug-für-Zug-WGSL-Spiegel (`film.wgsl`, `re-wgpu::FilmGpu`;
  Parität-Tor `re-wgpu/tests/film.rs` grün auf dem
  Software-Adapter, Korn-Hash und beide Durchgriffe wortgetreu).
  Die Türen `film.stufe/.bloom/.schaerfe/.zug/.korn/.fxaa`
  adressieren die Leiter, die vier Pässe und das Treppen-Urteil.
* Beläge/Decals (M18): Wurf-Boxen bringen Blut, Ruß und Graffiti
  auf eine G-Buffer-artige Wand. `re_render::belag` rechnet die
  Deckung je Texel als Tschebytscheff-Kantenblende über x, y und
  Tiefe (die Mörtelfugen liegen tiefer als die Steinflächen und
  nehmen messbar weniger Farbe an), mal ein deterministisches
  `hash32`-Muster (Blut-Klecks mit Spritzsaum, Russ-Ring mit
  genarbter Innenkante, Spray-Blöcke mit Overspray), mal die
  Frische `1 − alter/lebensdauer` — abgelaufene Würfe werden
  gelöscht, ehrlich gemeldet. Beide Baustufen fahren denselben
  Kernel; `stufe_fuer` unterscheidet nur Muster-Teilung und die
  Kappe je Wand, die `fuellen` meldet statt zu verschlucken.
  Deckungs-Karte und Albedo-Mischung haben einen
  Zug-für-Zug-WGSL-Spiegel (`belag.wgsl`, `re-wgpu::BelagGpu`;
  Parität-Tor `re-wgpu/tests/belag.rs` grün auf dem
  Software-Adapter — Box-Lokalität und Durchgriff wortgetreu).
  Die Türen `belag.stufe/.kanne/.abdruck/.muster/.alter/.heilen`
  adressieren die Leiter, die Kanne, die Mischung, das
  Drei-Arten-Urteil, die Alterung und die Reparatur des
  kanonischen Neuner-Rings.
* WebGPU-Stufe: Probes + SSAO/SSR, keine Strahlen; identische
  Materialien, weniger Auflösung der Effekte.
* Referenzen: „Unreal Engine 5 Best Practices“ und
  „UE5 Performance Optimization Cookbook“ für Betriebsparameter;
  Paper-Wissen (The Order: Real-time Global Illumination) fließt als
  Verfahren ein.

## 4. Path-Tracing und Ray-Reconstruction (M7)

* **Progressiver Path-Tracer (Box 1 geliefert):** CPU-Referenzkern
  `re_render::pt` über dem SDF-Feld — dieselbe Suchschleife wie der
  GI-Pfad, Albedo als Paralleltabelle je Primitiv, Emission aus den
  Primitiven selbst. Cosine-gewichtete Streurichtungen ohne
  transzendente Funktionen (lowbias32-Strom, Malley-Verwerfung mit
  Verwerfungs-Scheibe; die Schleife ist beidseitig auf 64 Versuche
  gekappt — die Lehre aus BUG-007), Himmelsstrahlung beim Ausstieg,
  hartes Depth-Cap statt Russian Roulette. Der WGSL-Spiegel `pt.wgsl`
  (`re_wgpu::PtGpu`) schiebt je Aufruf einen progressiven Pass und
  führt das laufende Mittel im Storage-Feld fort; er marschiert Zug
  für Zug mit — verifiziert über `re-wgpu/tests/pt.rs` (Serien 1/3/10
  Pässe, gehärtet in den Tiefen 1–6, Szenen-Asserts für Treffer- und
  Streulicht). Kamera, Himmel und Suchkonditionen kommen als Datum ins
  Uniform; die Mittelung dividiert beidseitig durch die Passnummer.
* **Ray-Reconstruction (Box 2 geliefert):** der CPU-Referenzkern
  `re_render::rr` entrauscht im Bilddatenraum — eine
  À-Trous-Wavelet-Kette (fünf Stufen, verdichtete 3×3-Kerne mit
  Schrittweite 1, 2, 4, 8, 16, feste `[1,2,1]⊗[1,2,1]/4`-Glocke) mit
  kantenvermeidenden Gewichten aus einem Führungs-Feld des
  Ersttreffers (Ort, Normale, Ebenabstand,
  Albedo); jedes Range-Gewicht ist rational (`s²/(s² + d²)`), der
  Kern braucht also keine Transzendenten, und die Detail-Schwelle
  skaliert mit `1/sqrt(Pass)` — ein junger Fortschritt wird kräftig
  geglättet, ein konvergierter kaum verändert. Die Führung zieht
  ihren Jitter aus demselben lowbias32-Strom wie der Tracer-Pass,
  sitzt also exakt auf dem Bild, das sie filtert. Der WGSL-Spiegel
  `rr.wgsl` (`re_wgpu::RrGpu`) führt einen Führungs-Kernel plus einen
  Stufen-Kernel über einen Doppel-Puffer in zwei Hälften, genäht an
  denselben SDF-Kern — verifiziert Zug für Zug über
  `re-wgpu/tests/rr.rs` (echter 8-Pass-Fortschritt und harte
  Zwei-Flächen-Kante). Das ist der offene Fallback unten, ganz ohne
  ML-Komponente: jeder Schritt folgt dem Spiegel Zug für Zug.
* **Offline- und Bake-Modi (Box 3 geliefert):** die Standbild-Schiene
  `re_render::offline` fährt den Tracer-Fortschritt (`PtAccum`) bis
  zur Passzahl, entrauscht ihn optional mit dem Rekonstruktor aus
  Box 2 und kodiert über die bekannte HDR-Pipeline (M5) —
  Belichtung, Kurve, sRGB; der Encoder läuft beidseitig auf dem
  Host, die Standbild-Ausgabe hängt also nie an der Spiegelung der
  Tonemap-Kurve. Die GPU-Zusammensetzung `re_wgpu::OfflineGpu`
  schaltet die zwei gelandeten Spiegel aneinander (Tracer, dann
  Rekonstruktor) und ist Zug für Zug verifiziert über
  `re-wgpu/tests/offline.rs`. Der Bake-Kern `re_render::bake`
  backt einfallende Bestrahlungsstärke auf virtuellen ebenen
  Feldern: cosine-gewichtete Primärstrahlen (derselbe
  Malley-Wurf, derselbe lowbias32-Strom), Ersttreffer-Emission
  sonst Himmel, unverzerrter Schätzer `π · Mittel(L)` — zuerst
  direktes Licht; eingestreutes Licht in Lightmaps folgt mit dem
  vollen Pfad-Loop. Der WGSL-Spiegel `bake.wgsl`
  (`re_wgpu::BakeGpu`, an denselben SDF-Kern genäht) hält das fest
  über `re-wgpu/tests/bake.rs`. Das CLI `re-offline` macht aus
  beidem Dateien: `still` rendert ein deterministisches PNG,
  `bake` schreibt little-endian-f32-Tripel aus dem CPU-Referenzkern
  — plattformübergreifend bitgleich, die Grundlage, die die
  Buildfarm unten wiederaufnimmt. Im Spiel läuft weiter der
  M6-Pfad.
* **ReSTIR-ähnliche Wichtigkeitsnachverwendung** und zeitliche
  Accumulation gegen Rauschen; **Ray Reconstruction** als
  Denoiser-Stufe ist mit Box 2 als offener Fallback geliefert:
  * NVIDIA-SDK (DLSS-SR/RR) als optionales natives Backend (offen),
  * Der eigene Rekonstruktor ist der offene Fallback — mit Box 2
    geliefert; die zeitliche Erweiterung folgt mit der
    Nachverwendung oben.
* Bake-Ausgaben im großen Stil (Lightmaps, SDFs, HLODs) erzeugt eine
  Go-Buildfarm (Abschnitt 2 in [architecture.de.md](architecture.de.md)),
  damit die Engine-UI beim Berechnen antwortbar bleibt — sie nutzt
  denselben Bake-Kern, den die Engine liefert; der Bake in der
  Engine (Box 3) ist die Einzelfeld-Vorstufe.

## 5. VFX: Partikel und Effekte (M8)

* GPU-Partikel (Compute): Emission, Kräfte, Kollision gegen SDFs und
  Heightfield, Ribbon- und Mesh-Renderer; Effekte als editierbarer
  Node-Graph im Editor (Niagara-artig, datengetrieben).
* Screen-Space-Effekte-Bibliothek: Distortion, Hitzeflimmern,
  Explosionen, Treffer-Blitze — Rezept-Sammlung aus dem
  „UE5 VFX Cookbook“ auf eigene Renderer-Begriffe übersetzt.
* Budgets pro Effekt-Klasse (Anzahl, VRAM, Fills) laufen über die
  Capability-Registry, damit KI und Tools sie einhalten.

## 6. Audio und SFX (M8)

* Rust-Runtime-Mixer: Busse, Sidechaining, Reverb-Zonen, 3D-
  Ortsbestimmung; Sample-Wiedergabe mit Streaming aus der Asset-DB.
* **SFX als Events, nicht als Dateien:** Events (Tree/Graph) triggern
  Layer, Zufallsvarianten, Pitch-Volumen-Streuung — editierbar wie
  Partikel-Graphen, auslösbar durch Animation-Events und Gameplay-
  Signale.
* **Ausgabe-Layouts und räumlicher Ton:** der Mixer rendert in ein
  angemeldetes Layout — Stereo, 5.1-Bett, Ambisonic erster Ordnung
  (FOA, das offene rotationsfreundliche Format) oder bloße Objekte;
  Kopfhörer bekommen binaurale Panung (HRTF oder die billigere
  vektorbasierte Intensitäts-Panung), Lautsprecher Bett-Panung
  (VBAP), Objekte wandern als Positions-Metadaten. Vendor-Encoder
  (Dolby Atmos, DTS:X) sind lizenzierte SDKs und leben hinter dem
  privaten NDA-Backend-Muster (Aufteilung aus ADR-0002, wie bei
  Konsolen-SDKs) — der offene Kern bleibt bis zuletzt
  lizenzgebührenfrei. Creatives EAX (bis 5) folgt demselben Weg als
  optionaler Effekt-*Sink*: OpenAL Soft liefert bereits eine
  LGPL-Nachbildung (EAX-kompatibel), ein Vendor-/Hardware-Pfad
  würde ans private Backend-Muster andocken — und der Hall-Bus
  führt sein trockenes Send-Signal ohnehin durch, ein EAX-Sink kann
  es anzapfen; die offene Schroeder-Kette bleibt Standard. Die
  Sink-Wahl läuft über Fähigkeiten: Klassische EAX-RDSP-Karten
  (Sound-Blaster-Audigy/X-Fi-Klasse, XP-Ära) machen den Hall
  hardwareseitig über den alten Creative-SDK; aktuelle
  SB-Modelle emulieren EAX als Software-Treiber-DSP, wo der offene
  Software-Pfad der gleichwertige Weg ist. Vendor- wie
  Open-Pfad sind Zapfhähne an demselben trockenen Send — der Mixer
  muss nie wissen, welcher antwortet. Die Kanalzahl ist eine
  Geräte-Fähigkeit, die
  der cpal-Backend beim Start erfragt; das stumme Backend rendert
  denselben Graphen in jedem Layout.
* **KI-Stimmen sind bloß eine weitere Quelle:** eine Stimme ist ein
  Streaming-Sample (TTS-Chunk → Ringbuffer → Stimme); Stimm-Engines —
  lokal oder hinter Provider-Traits — folgen ADR-0004: das
  Engine-Binary kontaktiert nur von Menschen gesetzte Endpunkte.
  Latenz-Budget: erster Chunk bis zum Lautsprecher durch den
  Ringbuffer;
  Lip-Sync und Budget-/Sicherheitsebene reiten mit M11, Box A/B
  schulden nur die Streaming-Quelle, an die sie sich anstöpseln.
* Konsolen/Headless-Tests: Stumm-Backend, das nur Graphen validiert.

## 7. Wasser: Flüsse, Meer und Sturm (M14)

*Wasser, das um die Kurve fließt statt entlang des Zellrasters — und
ein Meer, das bei schlechtem Wetter Dünung aufbaut, deren Kämme
brechen.*

* **Flüsse als Splines, nicht als Zellpfade:** die authorisierte
  Mittellinie (Catmull-Rom, auf gleichmäßige Bogenlänge resampelt)
  trägt je Knoten Breite, Tiefe und Fließgeschwindigkeit; das
  Zellenraster bleibt bloßer Index fürs Streaming (welche Zellen die
  Kurve schneidet). Das Grabenziehen ist kontinuierlich — exakte
  Distanz zum Kurvenzug je Zelle minus Böschungsprofil, daher kein
  90°-Treppenmuster. Die Wasseroberfläche ist ein Band entlang der
  Spline, UV in Fließrichtung; Strömungsrichtung ist überall die
  Tangente. Deterministisch nach der M12-Regel: die Kurvenparameter
  gehören zur Autoren-Beschreibung, der Seed leitet sich daraus ab.
* **Meer als FFT-Spektralsimulation** (Phillips/Tessendorf): ein
  mitschiebendes Spektrals-Feld um die Kamera im Clipmap-Streamer;
  Höhe und Normalen aus der Rücktransformation, Sturm als
  Parametersatz (Windgeschwindigkeit und -richtung, signifikante
  Wellenhöhe `Hs`, Phillips-`k²`- und Kapillarbereich) statt
  eigenem Code-Pfad. *Gelandet 2026-12-12 (M14-Kästen 4a–4c): der
  deterministische Kern hinter den `meer.*`-Türen, `re_render::ocean`
  von `re_wgpu::MeerGpu` tap für tap gespiegelt, die Bildbindung
  opt-in über `--meer`; das gezeigte Blatt steht auf fester 200 m um
  den Weltursprung — der kameralgende Clipmap-Flicken steht noch
  aus.*
* **Brechen, wo die Physik bricht:** Weiße Hauben auf offener See
  lesen die Kammfaltung aus der Spur des Verschiebungs-Jacobians —
  wo er kollabiert, entstehen Schaum und Gischt; die Brandung läuft
  als Flachwasser-Höhenfeld-/Strömungslöser auf einer groben lokalen
  Karte um Küstenlinien, wo Wellen sich aufsteilen und brechen,
  sobald `√(g·h)` unter die Dünungsgeschwindigkeit fällt. Schaum
  speist den M8-Partikelpfad (Gischt, Weißwasser), Nässe speist die
  Materialien. *Hauben-Hälfte gelandet 2026-12-12 (M14-Kasten 5a):
  auf dem Offensee-Blatt faltet die Jacobian-Spur die Kämme zu einer
  Schaumdecke — `meer.brecher` backt sie samt Faltungsgrenzen,
  `meer.schaum` tastet sie ab (Gitternachweis: gebacken == gesampelt),
  `meer.schaumnetz` backt das Netz; der f32-Abtaster teilt sich den
  Geräte-Kern von `re_wgpu::MeerGpu` mit der Höhe, und `--meer-schaum`
  legt das Netz als eigenes weißes Mesh ins Bild (opt-in). Notiz: auf
  den Nyquist-Linien ist das Achsenvorzeichen der Verschiebung nicht
  entscheidbar — dort bleibt die Komponente 0, dokumentiert wie die
  Nyquist-Ecken. Brandungs-Hälfte gelandet 2026-12-12 (M14-Kasten 5b,
  eine Daten-Kiste ehrlich ohne Bild): ein linearer
  Langwellen-Sprungverfahren-Löser auf gestaffeltem Gitter reitet ein
  Spülrinnen-Bett — `meer.flachwasser` backt ihn parametrisch
  (Quell-Buckel, Zeitschritt aus der CFL-Grenze mit Weigerung darüber,
  eta- und Schaumstempel), `meer.kueste` meldet die Ruheküstenlinie,
  `meer.brandung` die Brandungs-Bilanz; Brechen ist ein
  Lesekriterium (Tiefe < 0,78·Kammhöhe) ohne Rückkopplung, die
  Goldstempel sind aus dem ersten echten Lauf genagelt.
  M8-Gischt-Fütterung, Nässe-Materialien und die geländeangebundene
  Küstenlinie (M25) stehen noch aus.*
* **Physik koppelt in zwei Stufen — ein Schiff verdrängt, ein
  Watender nicht:** auf dem Offensee-FFT-Wasser lesen Körper nur
  (Auftrieb aus Überflutungstiefe, Drift aus dem Strömungsfeld) —
  ins Spektralfeld wird nie zurückgeschrieben, die Budgets bleiben
  planbar. Wo Wasser den Flachwasser-/Flusslöser fährt (Ufer,
  Kanäle, Seen, Flussstücke), speisen verdrängungsfähige Körper
  Quellterme ein: überstrichene Rumpffläche mal Geschwindigkeit
  ergänzt Höhe und Impuls — ein Schiff bekommt Kielwelle und
  Nachlauf; die laufen, reflektieren am Ufer und schlagen dagegen.
  Eine watende Figur ist gering in Verdrängung und langsam — sie
  erzeugt nur winzige Kreise, die im Raster zerfallen.
  Quellenergie und Raster bleiben Budget-gekapselt; die schwache Stufe
  fällt auf den reinen Lese-Pfad zurück (Gerstner-Summe ohne FFT,
  ohne Löser). *Gelandet 2026-12-12 (M14-Kiste 5c, eine Daten-Kiste —
  kein Bild, nur Kopplung): vier `schwimmen.*`-Türen laufen die
  Kopplungsschleife außerhalb von `World::step`, `re-physics`
  bitgenau unangetastet — die Lese-Stufe trägt Körper auf dem
  scrollenden FFT-Blatt (lineares Tiefgangsgesetz, Winddrift, das
  Spektralfeld wird nie zurückgeschrieben), die Koppelstufe speist
  Verdrängung als gedeckelte eta-Quelle ins Flachwasser-Blatt aus 5b
  (0,5 m³ je Schritt, Facetten-Mitnahme bei 0,25 m/s gedeckelt,
  Überschreitungen melden `cap_aktiv`); `ufer_max` beweist, dass die
  Bugwelle des Schiffs das Ufer mit zehnfacher Amplitude des
  Watenden-Kreises erreicht — die bloße Ankunftszeit wäre selbst der
  Anfangsanpassung der Rampe gutzuschreiben —, und ein Plantscher
  teilt seine Fall-Energie in einen energieerhaltenden eta-Krater unter
  einer 2-kJ-Kappe, der Rest zählt als Spritzteilchen; ohne Löser gilt
  die Absage, die See bleibt starr. Offen bleiben der
  Gerstner-Downgrade ohne FFT, das Brecher-Ereignis der Schiffswelle
  am Ufer (M25-Küste) sowie die M8-Zuflüsse für Gischt und Nässe.*
* **Wetterintegration:** die M12-Feature-Regeln („Fluss vom Gebirge
  zum südlichen Meer“) und Wetters Karten treiben den
  Sturm-Parametersatz; See und Fluss sind Weltbeschreibung, nicht
  Level-Dekoration.
* **Durchgängig Registry-Werkzeuge (M11):** eine Kurve authorn, ein
  Ufer ziehn, einen Sturm setzen — jede Wasser-Änderung ist ein
  Registry-Werkzeug für Menschen und Agenten (doppelte
  Adressierbarkeit).

## 8. Weltuhr (M18 Kiste 1) — die Welt hält Zeit

* **Eine Funktion, viele Verbraucher:** `re-editor::weltuhr` backt
  aus Weltsekunden Sonnenstrahl (Ost/Oben/Nord, einheitslang),
  Himmelsfarbe, die Zeltgewichte der Jahreszeiten und ein PCG-
  Farbkleid — Haus-Trigonometrie auf f64, ohne Zustand, ohne libm:
  zweimal gleiche Parameter, zweimal bitgleiche Welt. Tages- und
  Jahresphase rollen über `rem_euclid`, darum kehrt das Jahr
  bitgleich auf sich zurück.
* **Fünf zustandslose Türen (`weltuhr.*`):** `abfrage` (die ganze
  Weltlage samt Stempel), `sonnenstand`, `jahreszeit`,
  `himmelsfarbe`, `farbkleid` — Agentin und Maus lesen dieselbe Uhr,
  auf der das Editorfenster läuft (doppelte Adressierbarkeit).
* **Opt-in über das Projekt-Blatt:** der Live-Loop befragt alle 32
  Takte `weltuhr.stellung`; ohne Schlüssel malt der Frame bitgleich
  zur Zeit vor M18 (alle vier Bild-Pins unverändert). Mit Satz malt
  die Uhr die Klarfarbe des Fensters, dreht das Licht
  (`WgpuBackend::set_light_dir` — Richtung plus Tagesphase im freien
  `w` des Kamera-Uniforms) und färbt Farbblatt und Streu-Palette des
  Reliefs im Jahreskleid um, sobald die Jahresphase eine
  1/128-Stufe übertritt.
* **Das Wetter fährt mit:** die Zeit-Kappe der M14-Kiste hob von 30
  Tagen aufs Schaltjahr (366 Tage), darum speist die Uhr ein volles
  Jahr Druckkarten nahtlos durch die Wetter-Türen; ruhige Stunden
  melden jetzt Stille — die Sturm-Eichung bricht nicht mehr dort,
  wo der Wind ins Unterlaufen stirbt.

## 9. Animation und Figur (M8)

* Skelett-Animation (beschleunigt, GPU-Skinning), Blend-Trees und
  State-Machines als Editier-Graphen; „UE5 Character Creation,
  Animation and Cinematics" als Referenz für Workflows.
* Für das Leitfeature: dieselbe Einheit muss als Truppen-Billboard,
  Spiel-Mesh und Ego-Kamera-Träger existieren — die Stufen teilen sich
  Transform und Zustandsmaschine.

## 10. Web-Pfad (M9, fortlaufend testbar)

* wgpu→WebGPU: Pipeline V2 mit SMAA/TAA und räumlichem Upscale,
  GI-Probes statt Strahlen; Target ist ein spielbarer Strategiespiel-
  Prototyp inkl. Kameraflug (Qualitätsstufen laufen auch dort).
* Go-Dienste bleiben Server-seitig; der Browser ist Client wie jeder
  andere.

## 11. Meilensteine dieser Pipeline

| Stufe | Inhalt | Gate |
|---|---|---|
| M5 | Deferred HDR, Schatten 2.0, `re-upscale` (NIS + FSR2/3-Port), Motion/Depth, Render-Graph, GPU-getriebener Draw-Pfad | identische Szene spieltbar auf Deck und Desktop |
| M6 | GI/Reflexionen (SDF+Surface-Cache, HW-RT-Option), volumetrischer Nebel, Licht-Editor | innere Szene ohne Bakes korrekt ausgeleuchtet |
| M7 | Path-Tracer + Rekonstruktion, Bake-Ausgaben | Standbild in Offline-Qualität aus Spiel-Szene |
| M8 | GPU-Partikel + Effekt-Graphen, Audio-Mixer + SFX-Events | Testszene: Beschuss mit Licht, Rauch, Sound |
| M9 | WebGPU-Build des Leitfeatures | Kameraflug Strategie→Ego im Browser |

## 12. Hintergrund-Küche (M30 Kiste 1) — Shimmer simmern

`re_wgpu::kueche` ist Registry und Speisekammer: Ein `Rezept`
beschreibt eine Pipeline als Spezifikation (Name, Shader-Bytes,
Layout-Kennung) und trägt ihre `praegung` — eine handgemachte FNV-1a
über alle Felder, also backt dieselbe Spezifikation bitgleich und die
Kammer ist eine Karte, kein Hash-Glück. `anmelden` legt Rezepte mit
einer `Stufe` in die Warteschlange — Antrittsmenge, Sichtbares,
Vorhergesehenes, Rest — und `abeite` kocht je Aufruf höchstens
`budget` Platten in kanonischer Ordnung (Stufe, dann
Melde-Reihenfolge). Das Kochwerk ist hereingetragen: ein
`FnMut(&Rezept) -> Result<(), String>`, das die Küche nie selbst
erfindet — so fährt die Tor-Welt ohne GPU und ohne Uhr. Ein
missglücktes Kochwerk zählt `gescheitert`, trägt seinen `grund` und
geht nie wieder in die Warteschlange — blindes Wiederholen wäre
Betrug am Takt; ein frisches `anmelden` ist der neue Versuch.

Der Renderpfad fragt mit `waehle`: eine fertige Prägung wird scharf
gezeichnet, alles andere mit der billigen Ersatz-Pipeline — scharf
geschaltet im nächsten Frame, wenn die Küche geliefert hat. `sync`
ist die Pin-Straße: eine gemeldete Prägung kocht sofort, queue hin,
queue her — Pin-Läufe fahren die Küche synchron, und ihre Bild-Stempel
bleiben bitgleich.

`tests/kueche.rs` (8 Tore) nagelt die kanonische Prägung (jedes Feld
trägt bei, auch die Längen-Grenze), die stufen-geordnete Schlange,
Doppel-Meldung als Hebung nie Senkung, das Budget, den Gift-Weg
(gezählt, begründet, draußen), die `sync`-Straße mit ihrem
`fremd`-Fehler und ein Nachfahren, das bitgleiche Küche backt.

Ehrliche Reste der Kiste: die Küche ist der Mechanismus — der
`pipe_graph` des Renderers und die eifrigen Init-Pipelines laufen
noch nicht über sie, kein Hintergrund-Thread treibt `abeite` an, und
die billige Ersatz-Pipeline hat noch keinen eigenen Shader. Das sind
die Folgeschläge; die Doktrin hält: Pin-Läufe bleiben synchron und
bitgleich.

## 13. Zweistufiger Speicher (M30 Kiste 2) — Shader in Dosen

Stufe zwei der Küche ist `re_wgpu::einwecker`: die Übersetzung
(WGSL→SPIR-V) ist hereingetragen wie das Kochwerk — ein `FnMut`, das
das Modul nie selbst erfindet, also fahren die Tore ohne naga, während
der Renderpfad später den echten Übersetzer durchreicht. `hole`
antwortet auf eine Prägung: eine passende Dose in der Kammer liefert
ihren Inhalt ohne einen Gram Übersetzungsarbeit (`treff`), sonst wird
übersetzt und eingeweckt (`arbeit`, `gelegt`).

Das Dosenformat ist streng wie der Rest des Hauses: Magie, Schema,
Marke, Länge, Inhalt, eine FNV-1a-Prüfsumme über den Inhalt. Ein
abgebrochener Schreib, ein zerrütteter Inhalt oder Reste sind immer
ein Wurf — der Einwecker wirft weg, was er nicht beweisen kann, und
backt neu; über seinen Inhalt lügt er nie. Eine fremde Marke (anderer
Übersetzer, anderes Ziel) ist schlicht ein Nicht-Treffer, kein
Verdacht. Eingeweckt wird atomar — erst `.part`, dann `rename` — ein
Start mitten im Schreib sieht nie eine halbe Dose. Und Schreib-Pech
ist nie tödlich: schlägt die Platte (kein Verzeichnis, voll, was auch
immer), zählt `io_fehler` und das Bild bekommt den Inhalt trotzdem —
aus der Hand, nicht aus der Kammer; die Küche darf am Einpacken nicht
scheitern. Dosen über `max_dose` werden übersetzt, aber nie gelegt
(`zu_gross`), ein lügender Übersetzer kostet Arbeit, nicht Platte.

Stufe zwei macht den Treiber-Cache zur bewussten Wahl:
`treiber_caches` nennt die Pfade (Mesa `MESA_SHADER_CACHE_DIR` auf
Linux — dort merken RADV und ANV übersetzte Shader), und
`setze_treiber_caches` biegt sie in die gewählte Wurzel. Ehrlich: der
eigene Wurf prüft nur die eigenen Dosen; was der Treiber intern
darüber hinaus tut, entzieht sich der Kontrolle und bleibt
dokumentiert, nicht behauptet. Auf der ehrlichen Rechnung, was sich
der Treiber merkt: Mesas Platten-Cache überlebt Neustarts und ist an
die Treiber-Version gebunden — ein Treiber-Update leert ihn per
Definition; der NVIDIA-Treiber führt eigene binäre Caches
(`~/.cache/nvidia`), die die Engine weder liest noch ungültig macht;
ein Wischen der gewählten Wurzel ist immer erlaubt und immer sicher —
der nächste Start übersetzt eben wieder.

`tests/einwecker.rs` (8 Tore) nagelt den arbeitsfreien zweiten Start,
die fünf Weisen, eine Dose zu zerstören (jede landet als Wurf), die
fremde Marke ohne Verdacht, die Obergrenze und das nicht-tödliche
Platten-Pech, den atomaren Pfad ohne `.part`-Rest, die fehlgeschlagene
Übersetzung ohne halbe Dose und ein Nachfahren, das in zwei Kammern
bitgleiche Dosen backt.

Ehrliche Reste: der Renderpfad reicht noch keinen echten
naga-Übersetzer durch (die Verkabelung wartet auf den eigenen Schlag
der Küche), und die Hersteller-Pfade jenseits von Mesa sind
dokumentiert, nicht gefahren.

## 14. Die Vorwärm-Tür (M30 Kiste 3) — `grafik.vorwaerme`

Die Küche nimmt Bestellungen durch eine einzige Tür entgegen:
`re_wgpu::vorwaerme`. Das Spiel (oder die Streaming-Schicht) meldet,
was die nächste Zelle braucht — Materialien, Feature-Türen wie
`godrays`, ein Wetter-Kennwort — je Zell-Kennung, und die Küche
bekommt das passende Rezept auf Stufe `Vorhergesehen` zu schmoren,
hinter allem, was Boot-Set und Sichtbares schon verlangen. Vorwärmen
ist nie dringend; es legt nur da.

Eine Tür, ein Befehlsvorrat: Maus wie Agentin drücken dieselben
`Befehl`e — es gibt keinen zweiten Hebel, an dem man heimlich vorbei
kochen könnte. Die Tür ist **opt-in**: zu bis `Ein`, jede Meldung
gegen eine zuere Tür ist eine Abweisung, die nichts außer einem
Zähler ändert. Meldungen werden hart geprüft (Namens- und
Mengengrenzen, eine Zell-Obergrenze): lügende oder überlaufende
Meldungen sind ein `Vorwand`, nie ein Wink.

Meldungen derselben Zelle **verschmelzen**: Materialien und Türen
wachsen als sortierte Mengen zusammen (ein `BTreeSet`, keine
Hash-Lotterie), und das Wetter der letzten Meldung gilt — das
neueste Wort über den Himmel ersetzt das alte. `vorhersage` legt den
Bedarf kanonisch aus (erst Zelle, dann Name), derselbe
Meldungs-Fahrplan ergibt also bitgleiche Vorhersagen; `spüle` trägt
sie in die Küche, und weil jede Zeile eine bestimmte Prägung hat,
spült dieselbe Bedarfsmenge die Küche nie zweimal an. `vergisst`
kappt alte Zellen ab, wenn das Streaming nachrückt; was die Tür
vergisst, bleibt in der Kammer — die Küche wirft nichts zurück.

`tests/vorwaerme.rs` (8 Tore) nagelt den Opt-in-Zwang, die volle
Vorwand-Batterie (kein Abgewiesenes hat je gefüllt), Verschmelzen
mit letztem Wetter, kanonische Vorhersage und Präge-Gleichheit, das
Spülen hinter das Boot-Set ohne doppelte Prägungen, `vergisst` als
Streaming-Kappe, die harte Zell-Grenze (bekannte Zellen melden
weiter), und ein Nachfahren, dessen Tür, Auslage und Küche bitgleich
zeichnen.

Ehrliche Reste: die Tür ist der Mechanismus, noch kein Anrufer —
`re-editor` und die Streaming-Schicht drücken `Melde` noch nicht,
und die Vorhersage speist, wer meldet, nicht der
Terrain-Streamer selbst.

## 15. Realistische Grenzen

* DLSS/XeSS-SDKs sind Hardware- und Lizenz-abhängig — sie sind Adapter,
  nie Grundvoraussetzung; die Engine funktioniert ohne sie vollständig.
* Hardware-RT unter wgpu ist Bewegtes Ziel; der SDF-Pfad ist bewusst
  kein Provisorium, sondern die tragbare Grundlösung.
* Große Szenen kosten Speicher: Die VRAM-Budget-Regeln aus
  [vram.de.md](vram.de.md) gelten auch für GI-Zwischenpuffer.
