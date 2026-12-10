# Fähigkeiten-Matrix — was ein modernes Spiel trägt, und was RE schon hat

*Rundgang vom 2026-12-10, vom Autoren gewünscht: die Merkmalen, die
ein Spiel heute mitzubringen hat, durchgehen und ehrlich markieren, was
da ist, was halbvoll, was fehlt und was bewusst geparkt wurde.
Bestand aus Roadmap-Karte und Quelltext — jedes ✅ nennt seinen Ort.
Nur Statusmarken; Nachrüstungen wandern erst durch die Beschlüsse des
Autoren auf die Karte (siehe Schlussabschnitt).*

Marken: ✅ vorhanden (bewiesen) · 🟡 teilweise · ⬜ fehlt · 🔜 auf der
Roadmap verplant · 🅿️ bewusst geparkt/abgelehnt.

## A. Bild und Rendern

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Aufgeschobene Pipeline (G-Puffer) | ✅ | `re-render` V2, Pixelvergleich gegen CPU-Referenz |
| Gebündelte Lichter + GPU-Lichtkegeln | ✅ | `re-render::cluster`, `gdr` |
| Kaskadenschatten; gebündelte Punktlicht-Schatten | ✅ | Schatten 2.0, gespiegelte Pässe |
| HDR + Tonemapping | ✅ | `re-render::hdr` |
| Hochskalierung: räumlich (FSR1) + zeitlich (FSR2-Art) | ✅ | `re-render::fsr`, `tupscale` |
| GPU-gezeichnete Aufrufe, Frustum- + Hi-Z-Verdeckungskegeln | ✅ | `re-render::gdr`, `cull` |
| Software-Raytracing (Lumen-Art, SDF), Hardware-RT wählbar | ✅ | `re-render::sdf`, `pt`; `re-native` (ash) |
| Volumetrischer Nebel + Lichtschächte (Froxels) | ✅ | `re-render::froxel` |
| Durchfliegbare Volumenwolken | ✅ | `re-render::clouds` |
| GI-Stufen: SDFGI, Radiance-Kaskaden, gebackene Bestrahlung | ✅ | `gi`, `rr`, `bake` |
| Pfadverfolger + Ray-Reconstruction | ✅ | M7 |
| Screen-Space-Reflexionen, SSAO-Stufe, Virtual Shadow Maps | 🔜 | M19-Posten |
| **Bloom** | 🔜 | M19 Film-Kästchen — Nachrüst-Beschluss 2026-12-10 |
| **Schärfe-Tiefe (DOF)** | 🔜 | M19 Film-Kästchen |
| **Bewegungsunschärfe** | 🔜 | M19 Film-Kästchen |
| **Randabdunklung / Korn / Farbsäume** | 🔜 | M19 Film-Kästchen |
| Billige Web-AA-Stufe (FXAA-Art) | 🔜 | M19, der Web-Boden der Glättungs-Stufe |
| Beläge/Decals (Bild-/Weltraumfest) | ⬜ | die Blut-/Ruß-/Graffiti-Klasse |
| Textur-Streaming / virtuelle Texturierung | ⬜ | Zellen streamen ja; Textur-Virtualisierung nein |
| Meshlet-/Sichtpuffer-Pfad | 🔜 | M20 (Desktop-Stufe) |

## B. Welt und Umwelt

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Clipmap-Streaming, Qualitätsstufen T0..T4, async VRAM-Übergabe | ✅ | `re-world`, `handoff` |
| Relief + Clipmap | ✅ | `terrain` |
| Linien: Kurven, Bänder, Carven, PCG-Abzug | ✅ | M14 Kästen 1–3 |
| FFT-Meer, Brandung, Wasser-Physik, Wetter | 🔜 | M14 Kästen 4–5 |
| Determinische PCG-Welten, Autorkorrekturen | ✅ | M12 |
| Tag/Nacht + Jahreszeiten (Weltuhr) | 🔜 | M19 |
| Vegetations-Wind (Feld) | 🔜 | M18 |
| Anfangsinhalte (Requisiten, Gras, Bäume, Materialien) | 🔜 | M17 |
| Nahtloser Flug Oberfläche↔Orbit | 🅿️ | Riesen-Liste (Anchoring-Umbau) |

## C. Bewegung und Physik

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Deterministische starre Körper (Kugeln, Quader, Ebenen) | ✅ | `re-physics` Kasten A, Zwillingslauf-Beweis |
| Auftrieb, Strömungskraft, Schwimmer/Boote | 🔜 | M14 Posten 4 |
| **Gelenk-Fügung (Ragdoll, Türen, Scharniere)** | 🔜 | M23 Stufe II |
| **Figuren-Stepper (Kapsel, Hänge, Stufen)** | 🔜 | M23 Stufe II |
| **Fahrzeuge (Räder, Strahl-Wagen)** | 🔜 | M23 Stufe II; Boote koppeln ans M14 |
| Stoff / weiche Körper | ⬜ | fehlt |
| Zerstörung / Bruch | 🅿️ | Riesen-Liste |

## D. Figuren und Animation

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Clip→Pose-Abtastung, Mischung, Gelenkmasken-Schichten | ✅ | `re-core::anim`, inkl. CCD-IK |
| Skelett-Häutung (aufgeschoben + Ansicht) | ✅ | M8 Kasten B |
| Sequenzer: Kamera-/Eigenschafts-/Anim-/Effekt-/Ton-/Aktions-spuren | ✅ | M15, Text→Schnitt, Bildbackung |
| Lipp-Sync-Kurven zurück in Clips | ✅ | `voice` |
| **Wurzelbewegung (root motion)** | ⬜ | nur Abspielwelle; Spiel-Bewegung fehlt |
| Zu-Schichten, zielendes Stehen/Nach-Setzen der Schritte | ⬜ | fehlt |
| Bewegungsanpassung (motion matching) | 🅿️ | nicht verplant |

## E. Ton

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Mischpult-Kern: Schienen, Dämpfung, Effekte-Naht | ✅ | `re-audio` |
| SFX-Ereigniswesen, räumlicher Ausgang (mehrere Muster) | ✅ | M8 |
| KI-Stimmen-Strom; Mikrofon-Aufnahme | ✅ | `VoiceStream`, `mikro` |
| **Hall-/Verdeckungszonen** | ⬜ | Höhle vs. Feld ist heute Autor-Glück |
| Angepasste Musik (Schichten, Um-Spielen) | ⬜ | fehlt |
| Sprechen unter Spielern (VoIP) | ⬜ | nicht verplant; gehört zum Netz-Folge-Kasten |

## F. Fläche und Schrift

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Zeichen-Rasterung + Glyphen-Atlas | ✅ | `re-render::ui` (ab_glyph) |
| Editor-Panels, Inspektor, Knotengraphen | ✅ | `re-editor` |
| **Spiel-HUD / Widget-Kasten (Knöpfe, Listen, Ziehen)** | ⬜ | Editor-Fläche ist keine Spieler-Fläche |
| **Übersetzungs-Tabellen, RTL/CJK-Setzung** | ⬜ | gar keine Übersetzungs-Tür |
| Reiche Text-Setzung | 🟡 | Läufe für Panels da; kein Umschlag-/Richtungskasten |

## G. Der Spiel-Kreislauf

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Tastatur-Eingabe, layout-unabhängig | ✅ | `re-platform::input` |
| **Gamepad, Touch, Tasten-Belegung, Haptik** | 🔜 | M22 Spiel-Kreislauf-Kasten |
| **Spielstände: Plätze, Auto-Rettung, Versionierung** | 🔜 | M22 Spiel-Kreislauf-Kasten |
| Pause / Zeitlupe | 🔜 | M22; die Fester-Schritt-Naht da |
| Optionen-Menü im Spiel | 🔜 | M22 |
| geteilte Fläche (Split-Screen) | ⬜ | fehlt |
| Bild-Aufnahme / Foto-Modus | 🔜 | M22 |
| Erfolge, Statistiken | 🔜 | M22-Nähte |
| Lade-Bilder | 🟡 | async-Streaming mindert die Not; keins da |

## H. Online

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Go-Netz-Werk + Interessens-Waltung | ✅ | M9, `services` |
| Draht-Kodex-Spiegel, UDP, eigener Rechner | ✅ | `re-net` |
| Bau-Hof + Starter-Werkzeug; Web-Bau + CI-Bildbeweis | ✅ | `buildkit`, Web-Merkmal |
| Vorhersage / Rückspulung des Clients | ⬜ | fehlt |
| Paarung / Wartezimmer; Sitzungs-Verschlüsselung | ⬜ | fehlt |
| Nachspiel-/Wiederholungs-Aufzeichnung des Spiels | ⬜ | Bildbackung deckt nur Schnitte |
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
| GPU-Zeitstempel je Pass | 🔜 | M20 |
| Absturz-Meldung / Minidumps | ⬜ | fehlt |
| Fernmessung / Mitwirkungsauswertung | ⬜ | fehlt — und erst die Datenschutz-Doktrin klären |
| Beglaubigungs-Helfer, Pack-Straße | ✅ | `re-pack` |
| Mess-Szene / automatische Lauf-Gänge | 🟡 | Demo-Szenen da; kein Lauf-Rücktritts-Tor |

## K. Plattformen

| Fähigkeit | Marke | Wo / Anmerkung |
|---|---|---|
| Linux x86 erstklassig; WebGPU-Browser-Bau | ✅ | CI-bewiesen |
| Windows-Desktop | 🟡 | winit-Weg da; noch kein CI-Tor |
| Konsolen (NDA-SDKs) | 🟡 | private Zweige, angehängte Merkmale |
| Mobile (Android/iOS): Touch-Eingabe, Akku-Stufe | ⬜ | Touch-Naht kommt mit M22; die Backends fehlen weiter |
| VR / XR (OpenXR) | 🔜 | M24 — der LETZTE Meilenstein (Autoren-Urteil 2026-12-10) |

## Nachrüst-Vorschläge — Urteil des Autoren vom 2026-12-10

1. **Spiel-Kreislauf-Kasten** (Gamepad/Touch/Belegung/Haptik,
   Spiel-Plätze, Pausen-Naht, Options-Menü, Bild-Aufnahme) — ein
   runder eigener Meilenstein macht die Engine nachweisbar *spielbar*;
   stärkster Kandidat.
2. **Nach-Kette** (zuerst Bloom, dann Schärfe-Tiefe + Bewegungs-
   unschärfe + Film-Kästchen, Web-Boden FXAA-Art) — passt zu M19s
   Licht-Arbeit.
3. **Sprache und HUD** (Übersetzungs-Tabellen, Widget-Kasten) — passt
   in die M17-Ära, denn Anfangsinhalte wollen sprechbar ausgeliefert
   werden.
4. **Physik-Stufe II** (Gelenke → Figuren-Stepper → Fahrzeuge; Stoff
   später) — nach dem M14-Wasserphysik-Kasten, der die Löser-Naht
   bewiesen hat.
5. **Netz-Folge-Kasten** (Vorhersage/Rückspulung, Wartezimmer, VoIP,
   Nachspiele) — eigener Meilenstein, wenn Inhaltsnachfrage da ist.
6. **VR/XR** — Meilenstein mit Termin oder auf die Riesen-Liste;
   braucht ein ausdrückliches Urteil.

*Urteil 2026-12-10: 1 → **M22** (Spiel-Kreislauf-Kasten, läuft nach
M17); 2 → **M19** (Film-Kästchen-Posten in der Licht-Ära); 4 →
**M23** (Physik-Stufe II, nach M22); 6 → **M24** (VR/XR, wird als
letzter angepackt). Noch OHNE Platz: 3 (Sprache und HUD), 5
(Netz-Folge-Kasten), Split-Screen und angepasste Musik — der Rundgang
hält sie sichtbar, bis der Kurs des Autoren sie setzt.*
