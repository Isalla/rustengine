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

**Status:** frühe Entwicklung, aber schon breit: M1–M10 sind durch — Kern-Datenmodell, Import/Export, erstes Backend, Fenster-Layer, ECS und World-Streaming ✅, Editor ✅ (M4), Render-Pipeline V2 ✅ (M5), dynamische GI und Reflexionen ✅ (M6), Path-Tracing ✅ (M7), Medien-Stack ✅ (M8), Online-Seite (Go-Netcode, dedizierter Server, Buildfarm, WebGPU-Web-Build) ✅ (M9) und Versand-Werkzeuge ✅ (M10). Baustellen:

- **M11** — KI-nativer Editor ✅: 252 Registry-Tools und 17 Panels hinter einer einzigen Capability-Registry, maschinell geprüft durch `re-editor --registry-audit`; die Plug-in-Architektur ist über alle drei Stufen gelandet (statisch, natives dynamisches Laden, Wasm-Sandkiste)
- **M12** — prozedurale Welten (`pcg.*`) ✅: beschreibungszuerst-Generierung, Biom-Karten, Inpainting, Laufzeit-Zellen-Laden, PCG-Graph-Schedules und der Erzeugen→Nachbearbeiten-Hand-Edit-/Back-Fluss — jeder Kasten gelandet
- **M15** — Zwischensequenzen und Intros durch

Details in der Meilenstein-Liste unten und in [docs/roadmap.de.md](docs/roadmap.de.md); M14 (Wasser) ist in Arbeit — der Fluss-Kern (`wasser.*`) aus Mittellinien, Bandgeometrie, Carven ins live Relief und dem generativen Handschlag mit der PCG-Streuung ist gelandet, und ebenso der Meer-Kern (`meer.*`) aus deterministischen FFT-Kacheln, Oberflächen-Normalen, Sturm-Parametern, dem scrollenden Spektralblatt samt Geräte-Spiegel und der Jacobian-Schaumdecke samt Schaumnetz, dazu der Flachwasser-Löser mit Küstenmaske und Brandungs-Buch (`meer.flachwasser`, `meer.kueste`, `meer.brandung`) und der Kopplungs-Kasten (`schwimmen.*`), der Körper mit beiden Meeren verbindet — die Lese-Stufe trägt sie auf dem scrollenden FFT-Blatt (Auftrieb aus der Eintauchtiefe, Winddrift, ohne je ins Spektralfeld zurückzuschreiben), die Koppelstufe setzt sie als verdrängungsfähige Körper ins Flachwasser mit gedeckelter Quell-Energie: die Bugwelle des Schiffs erreicht das Ufer nachweislich, während ein Watender nur Runzeln sendet), und die Wetterbrücke (`meer.wetter*`): eine gesäte synthetische Druckkarte treibt den Sturm-Kern in geschlossener Form durch drei Türen — die M12-Karte selbst bleibt offen); M13 (Geräte-Profile) ist mit dem Pi-Ziel zurückgezogen (2026-12-09) — und dahinter steht ein Ehrenkasten: eine Demo-Tour durch die ganze Engine. Die NDA-pflichtigen Konsolen-SDK-Backends bleiben in privaten Repos (Konsolen).

**Privatsphäre:** keine Telemetrie, kein Phone-Home, keine
Update-Checks. Engine-Binaries kontaktieren ausschließlich Endpunkte,
die ein Mensch ausdrücklich gesetzt hat; wo in diesem Repo „Telemetrie"
steht, sind lokale Leistungszähler gemeint
([ADR-0004](docs/adr/0004-no-telemetry-no-phone-home.de.md)).

## Crates

| Crate | Zweck | Status |
|---|---|---|
| `re-core` | Datenmodell: Szene, Mesh, Material, Animation & Skelett, Terrain, Projekt; dazu der Pose-Kern | fertig |
| `re-io` | Import/Export: glTF 2.0, OBJ, FBX, USD; Texturen PNG/JPEG/TGA/BMP/QOI/DDS/KTX2/EXR | fertig |
| `re-ecs` | Entity-Component-System: Welt, Sparse-Set-Speicher, Schedule | fertig |
| `re-world` | World-Partition: Rasterzellen, Clipmap-Streaming, Quality-Tiers, HLOD, Ego-Übergabe | fertig |
| `re-render` | Backend-neutrale Render-Schicht: CPU-Referenz der Deferred-Pipeline, Render-Graph, UI-Toolkit, GI-Kerne | in Arbeit |
| `re-wgpu` | wgpu-Backend (Vulkan/Metal/WebGPU), pixelgleich gegen die CPU-Referenz; liefert `re-demo`, `stream-demo`, `web-demo` | in Arbeit |
| `re-native` | Natives Vulkan-Backend (ash): Hardware-Raytracing als optionaler Qualitätsschalter; geplant: DLSS-Upscaler | in Arbeit |
| `re-platform` | Fenster, Eingabe, Event-Loop, Zeit (winit; headless für Tests) | fertig |
| `re-audio` | Dependency-freier Runtime-Mischer: Busse, Sidechain, Hall, 3D-Pan, WAV/FLAC, räumliche Layouts (Stereo → 5.1/FOA), KI-Stimmen-Streaming-Schiene; cpal-Geräteausgabe hinter Feature `device` | in Arbeit |
| `re-physics` | Starre Körper: Zwei-Pass-Löser, Schlaf — bitgenaues Replay | in Arbeit |
| `re-vfx` | Deterministische Teilchen-Simulation & Effekt-Graph-Dokumente — CPU-Kern + pixelgenauer GPU-Spiegel | in Arbeit |
| `re-script` | Lua-Skript-Ebene (ADR-0008): vendored Lua 5.4 hinter einer Naht-Tür | fertig (M11) |
| `re-plugin` | Plug-in-Naht (ADR-0007): Stufen-1-Plug-ins; dynamisches Laden hinter Feature `dynamic` (Beispiel: `re-plugin-hello`); Fremd-Sandkiste Wasm hinter Feature `wasm` | fertig (alle drei Stufen) |
| `re-agent` | Capability-Registry + KI-Provider-Anbindung über Std-only-HTTP (Ollama, llama.cpp, OpenAI-kompatibel) + Assistenten-Schleife + Budget | in Arbeit |
| `re-editor` | Editor: alle Panels (Level, Sequenzer, Audio, Verhalten, Nav, Terrain, Profiler, Material, Stimmen …) samt Stimmen- und Mikrofon-Türen als Registry-Capabilities — geprüft 252 Tools / 17 Panels | fertig (M4); Breite wächst (M8/M11) |
| `re-net` | Netcode-Spiegel von `services/netd`: byte-identisch über sprachübergreifende Golden-Tests; liefert den kopflosen dedizierten Server | fertig (M9) |
| `re-pack` | Paket-Dateisystem `RPAK1` (Seek-Tabelle, zstd je Block, Patch-Overlays) + gesiegelte Releases & Zertifizierungs-Helfer | fertig (M10) |

Auf der Go-Seite unter `services/` (M9): `netd`, der Netcode-Dienst
— `re-net` spiegelt seinen Vertrag über eine echte UDP-Leitung —
und `buildkit`, Buildfarm- & Launcher-Werkzeuge mit bytegleichen
Manifesten. Das `web`-Feature baut den Browser-Demo (WEBGPU,
ehrlicher WebGL2-Fallback), dessen Malen in der CI per Pixel
bewiesen wird ([docs/netcode.de.md](docs/netcode.de.md), [docs/buildfarm.de.md](docs/buildfarm.de.md), [docs/web.de.md](docs/web.de.md)).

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

- **M0** — Repo, Workspace, Kern-Datenmodell, glTF-Pipeline ✅
- **M1** — Offscreen-Rendering von glTF-Szenen (`re-render` + `re-wgpu`) ✅
- **M2** — Plattform-Layer: Fenster, Eingabe, Delta-Time (`re-platform`) ✅
- **M3** — ECS & Welt-Streaming ✅ — Raster, Clipmap, Tiers, asynchrone IO, GPU-Handoff, HLOD, Ego-Übergabe im Flug
- **Wiki** — Doku in drei Stufen 🟡 — Rustdoc ✅, Nutzer-Handbuch EN/DE ✅, API-Browser im Editor (offen)
- **M4** — Editor ✅ — dockbare Panels, Live-Inspector, Import-Pipelines, Undo/Redo, Capability-Konsole + RPC-Brücke
- **M5** — Render-Pipeline V2 ✅ — Deferred HDR, kaskadierte Schatten, temporales Upscaling, GPU-getriebene Draws ([docs/rendering.de.md](docs/rendering.de.md))
- **M6** — dynamische GI & Reflexionen ✅ — Lumen-artiger Software-Raytracing-Pfad, Hardware-RT als optionaler Qualitätsschalter
- **M7** — Path-Tracing & Ray-Reconstruction ✅ — progressiver Tracer, Denoiser, Offline- und Bake-Modi (`re-offline`)
- **M8** — Medien-Stack ✅ — Audio (räumliche Ausgabe, KI-Stimmen-Schiene), VFX, Physik, Animation
- **M9** — Online-Seite ✅ — Go-Netcode `netd` + Rust-Spiegel `re-net` über eine echte UDP-Leitung, dedizierter Server, Buildfarm, WebGPU-Web-Build mit Pixelbeweis in der CI ([docs/netcode.de.md](docs/netcode.de.md), [docs/web.de.md](docs/web.de.md))
- **M10** — Konsolen & Versand 🟡 — Paket-Dateisystem `RPAK1` ✅, gesiegelte Releases + Zertifizierung ✅; NDA-pflichtige Konsolen-SDK-Backends bleiben in privaten Repos ([docs/packagefs.de.md](docs/packagefs.de.md))
- **M11** — KI-nativer Editor ✅ — Assistenten-Panel (Passiv/Live/Chat) ✅, jede Fähigkeit eine Registry-Tür für Maus und Agentin gleichermaßen ✅ — geprüft: 252 Tools, 17 Panels (`re-editor --registry-audit`); Lua-Skripte ✅, dynamische Plug-ins ✅, KI-Stimmen ✅, Ton am Gerät ✅, Mikrofon: Aufnahme & Hören ✅ (`mikro.*` — Aufnahme → WAV → Text, `voice.convert` als Andockplatz), Wasm-Sandkiste ✅ (Opt-in-Feature `wasm`: Wasmtime-Kafig mit Treibstoff- und Speicher-Kappen — Gäste rechnen, aber melden sich nie zu Wort, `--wasm-plugin` beweist es im Audit-Kanal) ([docs/ki-integration.de.md](docs/ki-integration.de.md))
- **M12** — prozedurale Welten ✅ — Keim-Ableitung & Generator-Kern `pcg.*` gelandet: die Beschreibung wandert, nicht die Geometrie; Steuer-Bitmap-Karten (Biom-Karten) mit Dichte-Rezepten und maschinell bewiesenem Inpainting-Versprechen (`pcg.karte`/`pcg.wert`/`pcg.inpaint`); Laufzeit-Chunk-Generierung — generierte Zellen laufen durch dieselbe `CellSource`-Naht und dasselbe Budget-, Prioritäts- und LRU-Regelwerk wie Datei-Zellen (`pcg.zelle`/`pcg.stream`, Beweis über Wiederholungsbein `wiederholung_gleich`); PCG-Graphen als ECS-Schedules — Knotenketten (Wurzel-Schluessel `graphen`) compilieren zu einem echten `re_ecs::Schedule`, ein System je Knoten: Streuung ≡ `pcg.chip` (wortgleich), Biom-Filter und -Taufen, WFC-artiger Kachel-Kollaps mit ehrlichem Widerspruchs-Bericht (`pcg.graph`/`pcg.erzeuge`, dasselbe Wiederholungsbein); und Erzeugen→Nachbearbeiten — Hand-Edits als Deltas (Wurzel-Schluessel `uebermalt`, Weltkoordinaten) mischen sich hinter `pcg.chip`, damit Streamer-Zellen und Graph-Streuung sie erben, während alle Keime ruhen (`pcg.ueber`); `pcg.backe` gefriert Kapitel zu statischen Zellen, je Zelle bewiesen: gebacken == gestreamt (`stromgleich`)
- **M15** — Zwischensequenzen & Intros ✅ — Sequenz-Bibliothek, Laufzeit-Spieler, Boot-Intro, Text → Cutscene, Signal-Spur, deterministisches Frame-Backen ([docs/cinema.de.md](docs/cinema.de.md))
- **M14** — Wasser 🟡 in Arbeit — Flüsse als Splines, FFT-Meer, Physik-Kopplung in zwei Stufen ([docs/rendering.de.md](docs/rendering.de.md) §7); erster Kasten gelandet: authorte Fluss-Mittellinien als Steuerdaten (`wasser.*`) — Catmull-Rom mit gesteckten Ecken, bogenlängliches Resampling, Ätzprofil über exakte Distanz zur Kurve, konservativer Streaming-Zell-Index, deterministisch nach den M12-Regeln; zweiter Kasten gelandet: Bandgeometrie (`wasser.band`) — zwei Schienen in halber Uferbreite mit UV in Fliessrichtung — und Carven ins live Relief (`wasser.carve`) — das Ätzprofil durch die Undo-Historie, derselbe Weg wie der Terrain-Pinsel, Parität mit `wasser.tief` gemessen; dritter Kasten gelandet: der generative Handschlag — jedes Gewässer im Dokument räumt generierte Chipts aus seinem Flussbett, im einen Streuungs-Kernel (`pcg.chip`), sodass Streamer-Zellen, gebackene Kapitel und Graph-Streuung mit dem Carve-Maßstab übereinstimmen und der stromgleich-Beweis (gebacken == gestreamt) auch mit Flüssen im Dokument hält; vierter Kasten gelandet: das Meer wird adressierbar — fünf Registry-Türen (`meer.*`) über dem deterministischen Kern: Spektral-Höhenkacheln mit Stempel und `Hs`, gewickelte Oberflächen-Normalen, der Sturm-Parametersatz (Ziel-`Hs` → Phillips-Stärke geschlossen gelöst, nach dem zweiten Back nachgemessen) und der scrollende Blatt-Abtaster in Weltkoordinaten, dessen Gitterpunkte den Backwert bitgenau zurückgeben (gebacken == gesampelt, ohne Toleranz); der f32-Abtaster wohnt allein in `re_render::ocean` und wird auf dem Gerät von `re_wgpu::MeerGpu` gespiegelt — das Parity-Tor `re-wgpu/tests/meer.rs` beweist es tap für tap (headless llvmpipe, browser-tauglich); der Abschluss-Kasten ist gelandet: `--meer [Stärke] [--meer-höhe m]` bindet das Blatt opt-in ins gestreamte und ins Fensterbild — ohne Flag bleibt das Headless-Beweisbild bitgleich, kein ungebetener Eingriff bewegt ein Pixel — und die sechste Tür `meer.flaeche` backt die sichtbare Oberfläche als Netz, dessen Gitterpunkte den Backwert bitgenau zurückgeben; danach ist der Hauben-Kasten gelandet: die Spur des Verschiebungs-Jacobians faltet Kämme zu einer Schaumdecke auf demselben scrollenden Blatt (`meer.brecher` meldet Feld und Faltungsgrenzen, `meer.schaum` tastet sie mit Gitternachweis ab, `meer.schaumnetz` backt das Marching-Squares-Netz) — der f32-Schaum-Abtaster läuft durch genau denselben Geräte-Kern wie die Höhe (Parität tap für tap), und `--meer-schaum [Schwelle]` bindet das Netz als eigenes weißes Mesh ins Bild, opt-in wie seine Geschwister: jedes unbetroffene Beweisbild bleibt bitgleich; danach ist der Brandungs-Kasten gelandet — ehrlich als Daten-Kiste ohne Bild: ein linearer Langwellen-Löser auf gestaffeltem Gitter (`meer.flachwasser`, Sprungverfahren, Zeitschritt aus der CFL-Grenze mit Weigerung darüber), die Küstenmaske seines Spülrinnen-Betts im Ruhezustand (`meer.kueste`) und die Brandungs-Bilanz (`meer.brandung`: Zellen, die je bei Tiefe < 0,78·Kammhöhe brechen, erster Brecher mit Zeit, Tiefe und Kammlänge, die Bedingung nachweislich erfüllend); deterministisches f64 mit Goldstempeln aus dem ersten echten Lauf, Gelände-Anbindung und Bild reisen mit M26; danach ist der Kopplungs-Kasten gelandet — Physik-Körper treffen beide Meere durch vier Türen (`schwimmen.*`) außerhalb von `World::step`, `re-physics` selbst unangetastet: die Lese-Stufe setzt einen Körper aufs scrollende FFT-Blatt — Auftrieb nach linearem Tiefgangsgesetz (bei halber Wasserdichte sitzt die Mitte exakt auf der Wasserlinie), Winddrift am Hausfaktor, das Spektralfeld wird nie zurückgeschrieben (`schwimmen.auftrieb`); die Koppelstufe setzt Körper ins Flachwasser-Blatt aus 5b, ihr Verdrängungsvolumen fließt als gedeckelte eta-Quelle zurück (0,5 m³ je Schritt, Facetten-Mitnahme bei 0,25 m/s gedeckelt, Überschreitungen melden `cap_aktiv`) — die Bugwelle des Schiffs erreicht das Ufer mit zehnfacher Amplitude der Rampen-eigenen Anfangsanpassung (0,32 m gegen 0,031 m beim Watenden, gemessen an `ufer_max`, weil die Ankunftszeit selbst dem stillen Blatt gutgeschrieben würde), ein Plantscher teilt seine Fall-Energie in einen energieerhaltenden eta-Krater bis zur 2-kJ-Kappe und zählt den Rest als Spritzteilchen (`schwimmen.aufschlag`), und `schwimmen.naesse` liest Nässe und Schaum für M8; ohne Löser gilt die ehrliche Absage — die See bleibt starr, statt einen Platscher zu heucheln; ehrliche Schranken: die Lese-Stufe reitet die FFT-Kachel (der analytische Gerstner-Rückbau ist noch nicht entworfen), der Ufer-Nachweis ist die Amplitude an den Uferreihen — ein Schiffswellen-Brecher im Brandungs-Buch reist mit M26-Küste, und die Wat-Doktrin vergleicht Mengen statt binärer Erkennung, denn die flache Rampe schickt jedem Lauf eine gemeinsame Anfangsanpassung; die Wetterbrücke landete danach — eine gesäte synthetische Druckkarte (zweioktaviges Wert-Rauschen, in −x driftend), deren geostrophische Kurzfassung den bestehenden Sturm-Kern in geschlossener Form durch drei Türen treibt: `meer.wetterkarte` meldet Druck, Wind, Ziel-`Hs` und den Sturm-Satz an einer Weltstelle (mit Feld-`Hs`-Grenzen und Kartenstempel über dem gesampelten Raster), `meer.wetter_koppel` backt die Parametersatz-Historie über einen Tag mit streng monotonem Stärkegesetz (Eichung am Standardwind, ein Nach-Back der letzten Satzstelle) und `meer.wetter_sturm` setzt eine Gauß-Tiefdruckzelle, deren Amplitude die Gradienten-Kette gegen den Hintergrundwind in geschlossener Form löst (Quadratwurzel, keine Iteration) — mit ehrlicher Absage, wo der Hintergrundwind das Ziel schon übersteigt; ehrlich eine Brücke, nicht die Box: eine M12-Wetterkarte gibt es noch nicht, Atlas als Weltbeschreibung und Karte→Schiff-Driftkette reisen als registrierte Folge-Boxen
- **M13** — Geräte-Profile & Auto-Downgrade 🚫 zurückgezogen — Pi-Ziel am 2026-12-09 kassiert; die Engine liefert fürs Desktop-Tier ([ADR-0005](docs/adr/0005-primary-target-desktop.de.md))
- **Leitfeature** — Strategie↔Ego: Kameraflug in die Einheit ohne Ladebildschirm; die Übergabe selbst funktioniert schon mitten im Flug ([docs/cinema.de.md](docs/cinema.de.md))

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
