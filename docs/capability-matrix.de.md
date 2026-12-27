# Fähigkeiten-Matrix — was ein modernes Spiel trägt, und was RE schon hat

*Rundgang vom 2026-12-10, vom Autoren gewünscht; aufgefrischt am
2026-12-16 nach M16s Abschluss und dem Kapitel-für-Kapitel-Abgleich
gegen Game Engine Architecture (4. Aufl.): die Wasser-Zeilen melden
M14 als gelandet und den Startkasten als ausgeliefert, und jede Lücke
des Abgleichs nennt jetzt den Meilenstein, der sie trägt — Kurs des
Autoren vom 2026-12-16, in der Roadmap gespiegelt. Bestand aus
Roadmap-Karten und Quelltext — jedes ✅ nennt seinen Ort.*

Marken: ✅ vorhanden (bewiesen) · 🟡 teilweise · ⬜ fehlt · 🔜 auf der
Roadmap verplant · 🅿️ bewusst geparkt/abgelehnt.

## A. Bild und Rendern

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Aufgeschobene Pipeline (G-Puffer) | ✅ | `re-render` V2, Pixelvergleich gegen CPU-Referenz |
| Gebündelte Lichter + GPU-Lichtkegeln (hunderte, von beiden Baustufen geteilt, Kappe 7 je Cluster) | ✅ | `re-render::cluster`, `clustered`, `gdr` |
| Kaskadenschatten; gebündelte Punktlicht-Schatten | ✅ | Schatten 2.0, gespiegelte Pässe |
| HDR + Tonemapping | ✅ | `re-render::hdr` |
| Hochskalierung: räumlich (FSR1) + zeitlich (FSR2-Art) | ✅ | `re-render::fsr`, `tupscale` |
| GPU-gezeichnete Aufrufe, Frustum- + Hi-Z-Verdeckungskegeln | ✅ | `re-render::gdr`, `cull` |
| Software-Raytracing (Lumen-Art, SDF), Hardware-RT wählbar | ✅ | `re-render::sdf`, `pt`; `re-native` (ash) |
| Volumetrischer Nebel + Lichtschächte (Froxels), Treppen-Stufe + God-Rays-Web-Boden | ✅ | `re-render::froxel`, `godrays` |
| Durchfliegbare Volumenwolken | ✅ | `re-render::clouds` |
| GI-Stufen: SDFGI, Radiance-Kaskaden, gebackene Bestrahlung | ✅ | `gi`, `rr`, `bake` |
| Pfadverfolger + Ray-Reconstruction | ✅ | M7 |
| Screen-Space-Reflexionen, SSGI, weiche SSAO-Stufe (mit Browser-Treppe) | ✅ | `re-render::glanz`; Türen `glanz.*` |
| Virtual Shadow Maps | ✅ | `re-render::vsm`; GPU-Spiegel `cs_vsm`; Türen `vsm.*` |
| Sondenvolumina für gebackenes Streulicht | ✅ | `re-render::sonde` (Offline-Geschwister); Türen `sonde.*` |
| **Bloom** | ✅ | `re-render::film`; GPU-Spiegel `cs_bloomh`/`cs_bloomv`; Türen `film.*` |
| **Schärfe-Tiefe (DOF)** | ✅ | `re-render::film`; GPU-Spiegel `cs_schaerfe`; Türen `film.*` |
| **Bewegungsunschärfe** | ✅ | `re-render::film`; GPU-Spiegel `cs_zug`; Türen `film.*` |
| **Randabdunklung / Korn / Farbsäume** | ✅ | `re-render::film`; GPU-Spiegel `cs_korn`; Türen `film.*` |
| Billige Web-AA-Stufe (FXAA-Art) | ✅ | `re-render::film`; GPU-Spiegel `cs_fxaa`; Türen `film.fxaa` |
| Beläge/Decals (Bild-/Weltraumfest) | ✅ | `re-render::belag`; GPU-Spiegel `cs_deckung`/`cs_abzug`; Türen `belag.*` |
| Textur-Streaming / virtuelle Texturierung | ✅ | `re-render::kachelstrom` plus seitenweise gelieferte Karten auf dem Deferred-Pfad (Desktop-Stufe) |
| Meshlet-Pfad (Clustern, GPU-Culling, Indirect-Ruf) | ✅ | `re-render::meshlet`, `d-msl` / `cs_msl` (Desktop-Stufe) |
| Sichtpuffer-Pfad | ✅ | `re-render::sichtpuffer`, `d-vis` / `cs_vis`; Palette-Array + Material-Platte (Desktop-Stufe) |

## B. Welt und Umwelt

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Clipmap-Streaming, Qualitätsstufen T0..T4, async VRAM-Übergabe | ✅ | `re-world`, `handoff` |
| Relief + Clipmap | ✅ | `terrain` |
| Linien: Kurven, Bänder, Carven, PCG-Abzug | ✅ | M14 Kästen 1–3 |
| FFT-Meer, Brandung, Wasser-Physik (Auftrieb, Schwimmer, Boote) | ✅ | M14 Kästen 4–5, geschlossen 2026-12-13 |
| Wetter-Türen in der Registry; Karten→Schiff-Driftkette | 🟡 | M14s eigene Folge-Arbeiten reiten auf seiner Karte |
| Determinische PCG-Welten, Autorkorrekturen | ✅ | M12 |
| Tag/Nacht + Jahreszeiten (Weltuhr) | ✅ | M18 Kiste 1, geschlossen 2026-12-17 |
| Vegetations-Wind (Feld) | ✅ | `re-fields`; Türen `feld.*` (M17-Kern) |
| Anfangsinhalte (Requisiten, Gras, Bäume, Materialien) | ✅ | M16, vollständig 2026-12-16 |
| Nahtloser Flug Oberfläche↔Orbit | 🅿️ | Riesen-Liste (Anchoring-Umbau) |

## C. Bewegung und Physik

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Deterministische starre Körper (Kugeln, Quader, Ebenen) | ✅ | `re-physics` Kasten A, Zwillingslauf-Beweis |
| Auftrieb, Strömungskraft, Schwimmer/Boote | ✅ | M14 Posten 4 |
| **Gelenk-Fügung (Ragdoll, Türen, Scharniere)** | 🔜 | M22 Stufe II |
| **Figuren-Stepper (Kapsel, Hänge, Stufen)** | 🔜 | M22 Stufe II |
| **Fahrzeuge (Räder, Strahl-Wagen)** | 🔜 | M22 Stufe II; Boote koppeln ans M14 |
| Stoff / weiche Körper | 🔜 | M22s späterer Kasten — eingestellt 2026-12-16 |
| Zerstörung / Bruch | 🔜 | M26 — gebucht 2026-12-12, von der Riesen-Liste abgetreten |

## D. Figuren und Animation

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Clip→Pose-Abtastung, Mischung, Gelenkmasken-Schichten | ✅ | `re-core::anim`, inkl. CCD-IK |
| Skelett-Häutung (aufgeschoben + Ansicht) | ✅ | M8 Kasten B |
| Sequenzer: Kamera-/Eigenschafts-/Anim-/Effekt-/Ton-/Aktions-spuren | ✅ | M15, Text→Schnitt, Bildbackung |
| Lipp-Sync-Kurven zurück in Clips | ✅ | `voice` |
| **Wurzelbewegung (root motion)** | ✅ | M21-9: `re-core::anim` — `root_delta`/`RootTracker` (Drift im Körperrahmen, globale Drehung, Laufnähte rundenweise, teleskopierendes `then`) |
| Zu-Schichten, zielendes Stehen/Nach-Setzen der Schritte | ✅ | M21-9: `AdditiveLayer` (Abweichung gegen Bezug) + `Pose::aim`/`Pose::plant`, reiten auf `Animator::additive` obenauf |
| Bewegungsanpassung (motion matching) | 🅿️ | nicht verplant |

## E. Ton

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Mischpult-Kern: Schienen, Dämpfung, Effekte-Naht | ✅ | `re-audio`; die Mathematik darunter ist eine geteilte Lese-Tür `schall.*` (`schall.ort`, `schall.lage`, `schall.betten`, `schall.bett`, `schall.hall` — Kiste F) |
| SFX-Ereigniswesen, räumlicher Ausgang (mehrere Muster) | ✅ | M8 |
| KI-Stimmen-Strom; Mikrofon-Aufnahme | ✅ | `VoiceStream`, `mikro` |
| **Hall-/Verdeckungszonen** | 🔜 | M25 — Raum und Tauch-Mix; `route_reverb` (M8) ist die Naht |
| Angepasste Musik (Schichten, Um-Spielen) | 🔜 | M28 — die Partitur der Tour — eingestellt 2026-12-16 |
| Sprechen unter Spielern (VoIP) | 🟡 | M29, der Online-Ausbau; die Aufnahme lebt schon in `mikro`; die PCM16-Rahmen und der Ruckel-Puffer aus `re-net` lesen durch `draht.stimme` (Kiste G) — Leitung und Geräte warten noch |

## F. Fläche und Schrift

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Zeichen-Rasterung + Glyphen-Atlas | ✅ | `re-render::ui` (ab_glyph) |
| Editor-Panels, Inspektor, Knotengraphen | ✅ | `re-editor` |
| **Spiel-HUD / Widget-Kasten (Knöpfe, Listen, Ziehen)** | ✅ | M21-7: `re-hud` — Plattform-Ereignisse (Maus, Touch, Gamepad) in das eigene `Ui` des Editors gegossen; Anker, Fortschritts-Balken, scrollende Listen; Kreuz/Stick schreiten den Tab-Ring ab, Süd zündet; die Anker-Layout-Mathematik ist eine geteilte Lese-Tür `hud.*` (`hud.anker`, `hud.anker_liste` — Kiste E) |
| **Übersetzungs-Tabellen, RTL/CJK-Setzung** | 🟡 | M21-8: `re-platform::l10n` (CLDR-Mehrzahl, Regionen-Ketten, Zeichenvorrat) + `ui::script`-Richtung und -Umschlag stehen; die arabische OpenType-Shaping wartet auf ihre Tabellen |
| Reiche Text-Setzung | 🟡 | Läufe für Panels da; der Umschlag-/Richtungs-Kasten lieferte M21-8 (`re-render::ui::script`) |

## G. Der Spiel-Kreislauf

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Tastatur-Eingabe, layout-unabhängig | ✅ | `re-platform::input` |
| **Gamepad, Touch, Tasten-Belegung, Haptik** | 🟡 | M21-1/2: Aktions-Naht (`re-platform::actions`) + Linux-evdev-Pads, Touch und Ruckeln (`re-platform::haptics`) stehen; Konsolen-Dialekte warten auf ihre SDKs |
| **Spielstände: Plätze, Auto-Rettung, Versionierung** | 🟡 | M21-3: `re-platform::saves` — Hülle RSAV1, atomare Plätze, Auto-Retter-Ring, Zwilling bytegleich in der CI; Web-/Konsolen-Wurzeln warten auf ihre Backends |
| Pause / Zeitlupe | ✅ | M21-4: `re-platform::pace` — Bildstill + Zeitlupe auf dem Tick-`dt`; der schritt-feste Kern bleibt unberührt |
| Optionen-Menü im Spiel | ✅ | M21-5 + M21-7: `re-platform::options` liest/schreibt die eigene engine.json des Editors, typed Ansicht für Grafik/Ton/Steuerung, resteerhaltend; die Menü-Widgets selbst reiten in `re-hud` |
| geteilte Fläche (Split-Screen) | ✅ | M21-10: `re-render::camera` (`Viewport`, `split_views`, `view_at`) + `re-wgpu::WgpuBackend::render_splits` (Kamera-Slots je Ansicht, Vorwärtsstufe; Verzögerung bleibt ganzrahmig) |
| Bild-Aufnahme / Foto-Modus | 🟡 | M21-6: `re-platform::photo` + `WgpuBackend::shoot_png` — echtes PNG auf der Software-GPU in der CI bewiesen; Web-/Konsolen-Ziele warten auf ihre Backends |
| Erfolge, Statistiken | ✅ | M21-6: `re-platform::achievements` — einmalige Freigabe-Ereignisse, Stats-gespeiste Balken, deterministische RACH/RSTA-Zustände; Konsolen-SDK-Adapter sind deren eigene Tür |
| Lade-Bilder | 🟡 | async-Streaming mindert die Not; keins da |

## H. Online

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Go-Netz-Werk + Interessens-Waltung | ✅ | M9, `services` |
| Draht-Kodex-Spiegel, UDP, eigener Rechner | ✅ | `re-net`; der ganze Leitungsvertrag liest durch Türen: `draht.kodex` (WBN1/WBD1 + die Gleichlauf-Maschine), `draht.varint`, `draht.rahmen`, `draht.sicht` (Kiste G) |
| Bau-Hof + Starter-Werkzeug; Web-Bau + CI-Bildbeweis | ✅ | `buildkit`, Web-Merkmal |
| Vorhersage / Rückspulung des Clients | ✅ | M29, `re-net`; die Zwilling-Maschine und der Gleichlauf-Beweis lesen durch `draht.rolle` (Kiste G) |
| Paarung / Wartezimmer; Sitzungs-Verschlüsselung | 🟡 | M29 — der Befehls-Strom des Wartezimmers liest durch `draht.wartezimmer` (Kiste G); die Sitzungs-Verschlüsselung wartet noch |
| Nachspiel-/Wiederholungs-Aufzeichnung des Spiels | ✅ | M29 — die RPL1-Aufzeichnung in `re-net`, lesbar durch `draht.nachspiel` (Kiste G); die Bildbackung deckt auch Schnitte |
| Wolken-Spielstände | 🅿️ | Plattform-Arbeit, nicht verplant |

## I. Skript und Mod-Pflege

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Lua auf der Fähigkeits-Naht (Parität: gleiche Türen wie die Maus) | ✅ | `re-script`, M11 |
| Geborene + Wasm-Steckdosen, warmes Nachladen, Agenten-Werk | ✅ | `dynplugin`, `wasmplug`, `re-agent` |
| Einhängbare, gepackte Archive | ✅ | M10 |
| Mod-Verteilungs-Format (Prägel, Abhängigkeiten) | 🟡 | Archive hängt man ein; kein Prägel-/Abhängigkeits-Wesen |

## J. Werkzeuge und Betrieb

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Render-Graph, Profiler-Panel, Bild-Budget | ✅ | M4/M5 |
| GPU-Zeitstempel je Pass | ✅ | `re-wgpu::passclock` — benannte Millisekunden je Pass, Panel und Agent lesen dieselben Zahlen |
| Deterministisches paralleles Task-System | ✅ | `re-tasks` (M20) — feste Join-Reihenfolge; Bake-Farm, Feldlöser und KTX2-Streaming-Dekompression bytegleich zu ihren sequentiellen Wegen |
| Absturz-Meldung / Minidumps | 🔜 | Werkbank — eingestellt 2026-12-16 |
| Fernmessung / Mitwirkungsauswertung | ⬜ | fehlt — und erst die Datenschutz-Doktrin klären |
| Beglaubigungs-Helfer, Pack-Straße | ✅ | `re-pack`; geteilte Lese-Türen `db.*` (Asset-Speicher) und `paket.*` (release.toml, Siegelpruefung, Arzt-Rundgang, `.rex`-Blick) — M10 Kiste D |
| Ross-Export `.rpp` + `.rex` (Ziel-Betriebssystem ab Tag 1) | ✅ | `re-pack::ross` (RPP1-Spiegel von `rossmod::container`, strenger Manifest-Parser) + `re-pack::rex` (ELF64-Tor + `REX1`-Signatur-Schweif, §17) — CLI `ross`/`ross-check`/`rex` — docs/ross-export.de.md |
| Mess-Szene / automatische Lauf-Gänge | 🟡 | Demo-Szenen da; das Lauf-Rücktritts-Tor reitet auf der Werkbank |

## K. Plattformen

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Linux x86 erstklassig; WebGPU-Browser-Bau | ✅ | CI-bewiesen |
| Windows-Desktop | 🟡 | winit-Weg da; ein stehendes CI-Tor reitet auf der Werkbank |
| Konsolen (NDA-SDKs) | 🟡 | private Zweige, angehängte Merkmale |
| Mobile (Android/iOS): Touch-Eingabe, Akku-Stufe | ⬜ | Touch-Naht seit M21-1 da; die Backends fehlen weiter |
| VR / XR (OpenXR) | 🔜 | M23 — der Letzte im Urteil 2026-12-10; M24–M29 sind seitdem dahinter gefallen |

## Nachrüst-Vorschläge — Urteil des Autoren vom 2026-12-10

1. **Spiel-Kreislauf-Kasten** (Gamepad/Touch/Belegung/Haptik,
   Spiel-Plätze, Pausen-Naht, Options-Menü, Bild-Aufnahme) — ein
   runder eigener Meilenstein macht die Engine nachweisbar *spielbar*;
   stärkster Kandidat.
2. **Nach-Kette** (zuerst Bloom, dann Schärfe-Tiefe + Bewegungs-
   unschärfe + Film-Kästchen, Web-Boden FXAA-Art) — passt zu M18s
   Licht-Arbeit.
3. **Sprache und HUD** (Übersetzungs-Tabellen, Widget-Kasten) — passt
   in die M16-Ära, denn Anfangsinhalte wollen sprechbar ausgeliefert
   werden.
4. **Physik-Stufe II** (Gelenke → Figuren-Stepper → Fahrzeuge; Stoff
   später) — nach dem M14-Wasserphysik-Kasten, der die Löser-Naht
   bewiesen hat.
5. **Netz-Folge-Kasten** (Vorhersage/Rückspulung, Wartezimmer, VoIP,
   Nachspiele) — eigener Meilenstein, wenn Inhaltsnachfrage da ist.
6. **VR/XR** — Meilenstein mit Termin oder auf die Riesen-Liste;
   braucht ein ausdrückliches Urteil.

*Urteil 2026-12-10: 1 → **M21** (Spiel-Kreislauf-Kasten, läuft nach
M16); 2 → **M18** (Film-Kästchen-Posten in der Licht-Ära); 4 →
**M22** (Physik-Stufe II, nach M21); 6 → **M23** (VR/XR). Urteil
2026-12-16 (der Lücken-Abgleich gegen Game Engine Architecture): der
Rest fand Häuser — 3 → **M21** (HUD, Widget-Kasten, Übersetzung,
Wurzelbewegung, Zu-Schichten, geteilte Fläche); Beläge → **M18**;
Textur-Streaming und virtuelle Texturierung → **M19**; Raumklang
(Hall, Verdeckung, Tauch-Mix) → **M25**; angepasste Musik → **M28**
(die Partitur der Tour); 5 → **M29** (der Online-Ausbau, der neue
Schwanz der Ära); Absturz-Meldung, Lauf-Rücktritts-Tor und
Windows-CI-Tor → die **Werkbank**; Stoff reitet auf M22s
Später-Kasten-Posten. Nur die Fernmessung bleibt ohne Platz, bis die
Datenschutz-Doktrin steht; Wolken-Spielstände und Bewegungsanpassung
bleiben bewusst geparkt.*
