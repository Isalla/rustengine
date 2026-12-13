# Bug-Jagd — Checkliste, Konventionen, Fund-Log

[English](bugs.md) | Deutsch

Zweck: Bugs in der Engine **absichtlich** finden — systematische Gänge
über die bekannten fragilen Ecken — und eine kuratierte Liste des
Gefundenen führen. GitHub Issues ist der Eingangskanal; diese Datei ist
die Wahrheit der Engine: Jeder bestätigte Bug bekommt hier eine ID, und
kein Fix erscheint ohne Regressionstest im selben Commit.

## Konventionen

- **ID:** `BUG-###`, vergeben bei Bestätigung, nie wiederverwendet.
- **Schwere:** `crash` · `wrong-result` (still — die gefährliche Art) ·
  `perf` · `cosmetic`.
- **Status:** `open` → `fixing` → `fixed(<commit>)` · `wontfix(Grund)`.
- Jede Zeile braucht eine minimale Reproduktion — ein fehlgeschlagener
  Test zählt und ist bevorzugt.

## Jagd-Checkliste (systematische Gänge)

Pro Meilenstein laufen lassen, oder wenn ein Subsystem angefasst wird.
Jede Zeile ist eine Frage an den Code, kein Bauchgefühl.

**Determinismus (`re-world`, `re-render`-Mathe)**
- [ ] Gleiches Input zweimal → byte-identisches Output? (Demo zweimal
      laufen lassen, Artefakte vergleichen)
- [ ] Versteckte Iterationsreihenfolge über `HashMap`/Mengen, die in
      Output oder Draw-Order sickert?

**Streaming & IO**
- [ ] Null-größige Inputs: Render-Target 0×0, leere Zelldatei,
      abgeschnittene Datei mitten in der Tabelle
- [ ] Budget-Erschöpfung: Macht die Verdrängung Fortschritt oder
      thrasht sie?
- [ ] Langsame-Platte-Simulation (Telemetrie-Spike): verschlechtern,
      nie den Render-Loop blockieren

**Renderer**
- [ ] NaN/Inf-Pixel unter Extremwerten: Belichtung 0 und 1e9,
      entartete Dreiecke (Fläche 0), Normalen an den Oktaeder-Polen
- [ ] Resize-Stürme: Fenster mitten im Frame auf 1×1 und zurück — kein
      Panic, keine uralte History (TAA muss zurücksetzen, siehe
      rendering.md-Doktrin)
- [ ] Motion-Vektoren im ersten Frame (keine vorherige View-Proj)

**Editor & Undo**
- [ ] Undo über Grenzen hinweg: Undo nach Import, nach Projektwechsel,
      nach Crash-Recovery-Laden — der Stack muss konsistent bleiben
- [ ] Redo-Abschneiden bei neuer Command nach teilweisem Undo

**Skala & Grenzen**
- [ ] 10k Entitäten, 1k Lichter, 64 Cluster/Scheibe: keine O(n²)-
      Überraschungen in Pro-Frame-Pfaden
- [ ] Große Weltkoordinaten (1e6 m): Float-Präzision — wird irgendwo
      große Position subtrahiert ohne Verankerung?

**API-Missbrauch**
- [ ] Aufrufernfehler sind `Result`, nie Panics im Bibliothekscode;
      Panics nur für Invarianten-Verletzungen mit Meldung

## Fund-Log

| ID | Datum | Bereich | Schwere | Symptom | Ursache | Status |
|----|-------|---------|---------|---------|---------|--------|
| BUG-001 | 2026-11-29 | re-wgpu Deferred (`d-hiz`) | crash | Deferred-Init schlägt bei nicht-zweierpotenten Größen fehl: `create_texture 'd-hiz': mip level count 11 is invalid` (640×360 auf llvmpipe); bei 512×288 läuft der Hiz-Sentinel-Upload über die Mip-Kante (`write_texture` Y 0..5 gegen Höhe 4) | Die Hiz-Levelkette und ihre Init-Kopien halbieren per Ceil; wgpu bemisst Mips nach Floor-Halbierung (Maximum `floor(log2(max(w,h)))+1`) — Achsen wie 360/288 ergeben eine Stufe/eine Zeile zu viel. Behebung: die gesamte GPU-Kette halbiert jetzt per Floor — Stufenzahl, Sentinel-Kopien, Dispatch-Ränder und das WGSL-`hiz_level_dim` folgen exakt den Maßen, die wgpu wirklich zuteilt (Speicher-Schreibziele können nie mehr über eine Levelkante landen); bei Zweierpotenzen fallen beide Regeln zusammen, alle bestehenden Golden blieben bitgleich. Der CPU-Spiegel `HiZPyramid` bleibt bei ceil (eigener Speicher; wo die Floor-Pyramide eine Randzeile verliert, greift das Cull daneben und bleibt konservativ sichtbar) | fixed (Test `hiz_kette_laeuft_in_nicht_potenz_formaten`) |
| BUG-002 | 2026-11-30 | re-wgpu GI Radiance-Cache (`rc.wgsl`) | wrong-result | `rc_gpu_spiegelt_den_cpu_kern_tap_fuer_tap` fällt auf einem NVIDIA-RTX-3080-Ti-ICD (grün auf lavapipe und dem Pi): Fernfeld-Taps quantisieren auf den unteren Texelwert (`cpu [20.1, 20.2, 20.3] gpu [20.0, 20.0, 20.0]`) | Ursache: Der WGSL-Spiegel rechnete `cos`/`sin` selbst — Vendor-Approximationen weichen von Rust um einige ulp ab, und die Gitterindex-Quantisierung springt damit an einer exakten Ganzzahlgrenze auf die Nachbarzelle (also doch ulp-Rauschen — lavapipe rundete nur zufällig wie Rust). Behebung: `gi::direction` ist die einzige Quelle für beide Seiten, der Treiber spielt die (cos,sin)-Tabelle ein (Binding 3); alle Index-Quantisierungen laufen durch `qidx` — ein Rand-Nudge als Zweierpotenz (2^-18), den keine FMA-Kontraktion verschieben kann, in Kern und Spiegel identisch. Tor grün auf llvmpipe/Pi; NVIDIA-Neutest auf dem Bank-RTX-3080-Ti grün (2026-12-01) — die Richtungstabellenlösung ist herstellerneutral | fixed |
| BUG-003 | 2026-11-30 | re-wgpu UI-Pass (`ui.wgsl`) | wrong-result | `gpu_ui_pass_spiegelt_die_cpu_referenz` fällt auf demselben NVIDIA-ICD (grün auf lavapipe): Glyphen-Deckungszeilen rendern dunkler (`cpu 30 gpu 22` an festen Pixeln) | Ursache: Der Texturpass sampelte mit rasterizer-interpolierten UVs — Vendor-Hardware quantisiert die Interpolationsgewichte (gröber als jedes ulp) und schiebt den bilinearen Glyphen-Tap aufs Nachbar-Texel, während der CPU-Referenzraster das UV je Pixelmittelpunkt analytisch rechnet. Behebung: Der Fragment-Shader rekonstruiert das UV aus `@builtin(position)` (garantiert exakter Pixelmittelpunkt) plus flach interpolierter `rect`/`span`-Quad-Geometrie je Vertex (neue `UiVertex`-Felder, bitgleich zur Ableitung in `rasterize`, per Debug-Assert gesichert); der CPU-Pfad bleibt Bit für Bit unangetastet. Nachtrag nach dem NVIDIA-Neutest (2026-12-01): Der Bank-Fall war tatsächlich BUG-006 — fehlende Solid-Panels unter dem Text ließen die Glyphenreihen dunkler lesen; die UV-Rekonstruktion bleibt als berechtigte herstellerneutrale Härtung bestehen, und das Tor wurde mit beiden Behebungen auf NVIDIA grün | fixed |
| BUG-004 | 2026-11-30 | re-wgpu Wolken-Tor (`tests/clouds.rs`) | wrong-result | Das Tap-für-Tap-Tor fiel auf NVIDIA-Hardware in drei fernen Zellen (Kanal 3, ~320–440 m): GPU und CPU rekonstruieren den Zellmittelpunkt dort unterschiedlich, das Rauschfeld macht Prozente daraus | Die Tiefen-Kancellation (zn ≈ 1) trägt in der fernen Band Zentimeter bis Dezimeter in den Mittelpunkt — der Tor-Kopf kannte die Grenze, die Szene lag auf llvmpipe nur zufällig innerhalb; das Tor prüft jetzt in der Nahband eng zug-für-zug und in der fernen Band mit dokumentierter 5-%-Kappe | fixed |
| BUG-005 | 2026-12-01 | Vulkan-RT-Stapel (`re-native`, `tests/rthw.rs`) | crash | Mit `RE_RTHW=1` auf dem Raspberry Pi (aarch64, Mesa 26.2.7-rpt1) stürzt lavapipe innerhalb seines LLVM-JIT bei den Ray-Query-Compute-Kerneln ab — derselbe Code besteht auf der NVIDIA RTX 3080 Ti und auf lavapipe x86_64 (Mesa 26.0.8); keine Validations-Befunde bei beiden Anbietern | Treiber-Fehler außerhalb der unterstützten RT-Testmatrix ([ADR-0005](adr/0005-primary-target-desktop.de.md)): die Opt-in-RT-Tore laufen auf Vendor-Hardware und dem Software-Adapter der Bank-PC, nie auf dem Pi (Features default aus, der 41-Suiten-Workspace-Lauf des Pi ist grün); Neutest, wenn das Pi OS eine neuere Mesa ausliefert | wontfix (Pi-Tier) |
| BUG-006 | 2026-12-01 | re-wgpu UI-Pass (`src/ui.rs`) | wrong-result | NVIDIA-Neutest der BUG-003-Behebung: komplette SOLID-Batches (Panels, Blend-Stapel, Linien) fehlen auf dem GPU-Bild, sobald zuvor ein texturierter Batch gezeichnet hat (164.651 Pixel über Toleranz, max 208/255) — das Tor bleibt auf llvmpipe grün | `layout_solid` deklarierte Gruppe 0 als leeren Slot (`bind_group_layouts: &[None, …]`), während die Atlas-Bind-Group dort gebunden blieb — eine Descriptor-Signatur-Fehlstelle am Draw ist Undefined Behaviour; NVIDIA verwirft solche Draws stillschweigend, llvmpipe ignoriert sie, und die wgpu-Validierung sieht es nicht (der Solid-Shader referenziert Slot 0 nie). Behebung: Beide Pipelines teilen die Atlas-Layout-Signatur, der Solid-Pass bindet einen 1×1-Dummy-Atlas, und Pipeline + Gruppe 0 werden je Batch gesetzt (die Wechsel-Optimierung `last_textured` hatte das UB-Fenster geöffnet). Gefunden und behoben von der Bank-PC-Instanz beim NVIDIA-Neutest. Vermutlich auch der wahre Urheber des ursprünglichen BUG-003-Befunds — fehlende Solid-Panels unter dem Text ließen die Glyphenreihen dunkler lesen | fixed (NVIDIA- + llvmpipe-Neutest grün) |
| BUG-007 | 2026-12-01 | re-wgpu Path-Tracer (`pt.wgsl`) | wrong-result | Parity-Tor des Path-Tracers (`tests/pt.rs`): der GPU-Spiegel sammelt ab dem ersten Streuschritt andere Farben als der CPU-Kern (~20 von 256 Pixeln weich, z. B. `gpu 0.12 cpu 3.6`) — bei `max_depth = 1` grün; Primärstrahl, Treffer, Normalen und der Zufallsstrom stimmen bitgenau. Lokalisiert mit einem Diagnose-Kern, der Strom, Scheibenpunkte und Richtung je Stufe ausschrieb | Ursache: die ungebundene `loop` mit `break` in der Malley-Verwerfung von `cos_dir` — eine Funktion, deren Abbruchbedingung Schleifenvariablen aus seiteneffektbehafteten Aufrufen liest, führte Naga/Mesa so zusammen, dass der erste Scheibenpunkt aus einem Voraus-Lesestatus des Stroms kam (ein Hashzug zu viel), obwohl der Strom selbst korrekt lief. Weder Zeiger-Parameter noch private Raste für den Strom änderten das; eine inline duplizierte Zugfolge marschierte fehlerfrei. Behebung: beidseitig auf 64 Versuche gekappte `for`-Schleife (die Kette bricht statistisch nie aus — höchstens (1−π/4)⁶⁴ ≈ 3·10⁻¹² je Aufruf) plus `z = sqrt(max(0, …))`, damit die Kappe beidseitig definiert läuft; Zugfolge unverändert | fixed (NVIDIA + llvmpipe retest green — Pi/llvmpipe: Tore grün in Tiefe 1, 2, 3, 4, 6; RTX 3080 Ti 2026-12-02: grün in Tiefe 2, 3, 4, 6, Zug für Zug) |
| BUG-008 | 2026-12-13 | re-pack (`lib.rs` Leser) | wrong-result | Sicherheits-Rundgang: `Mount::extract` schreibt Seek-Tabellen-Pfade ungesäubert ins Zielverzeichnis — ein präpariertes `.rpak` schreibt überall hin, was der Prozess erreichen kann (`..`-Komponenten, absolute Pfade über `join`); zudem vertraut `Vec::with_capacity(count)` blind dem Footer-`u64` (eine Lüge beendet den Prozess schon bei der Allokation, ehe die Tabelle prüfen könnte) | Der Leser prüfte Struktur (Magie, Version, Offsets, SHA, Summen), aber nie Namen oder Mengen — der Schreiber hatte genau diese Regeln (`release.rs`-Zielregeln), ehrliche Archive liefen nie hinein (Guete-Asymmetrie, der Lehrbuch-Bypass). Behebung: gemeinsame Sperre `pfad_zulaessig` (relative Slash-Pfade, keine `.`/`..`/leeren Komponenten, kein `\` oder `:`) beim Öffnen erzwungen und in `create` gespiegelt; Menge vor jeder Allokation durch `index_len / 51` gedeckelt (ein Tabellen-Eintrag wiegt ≥ 51 Bytes); Ganzlesung reserviert gegen die echte Datei (32 MiB Kappe, Endprüfung unverändert) | fixed (Tests: `ausbrech_pfade_werden_beim_oeffnen_abgewiesen`, `count_luege_stoppt_vor_der_allokation`, `unpackbare_namen_erreichen_die_tabelle_nicht`) |
| BUG-009 | 2026-12-13 | re-pack (`lib.rs` Zufallslesung) | crash | `read_range` zersägt nach den behaupteten `plain`-Größen der Tabelle, ein Stored-Block trägt aber nur `comp` Bytes — eine präparierte Datei mit `comp < plain` panikt beim ersten Zufallslesen aus dem Bereich (die Ganzlesung merkt es nur später über die Summenprüfung als Fehler) | Der Parser erzwang die Bytegleichheit von Stored-Blöcken nie, und die Leseroutine vertraute der Tabelle mehr als den Daten. Behebung: Öffnen verwirft `Stored` mit `comp != plain`; `read_range` klemmt die Ränder zusätzlich auf die echte Blocklänge; die Zstd-Seite bekam dieselbe Kur (Reservierung auf 8 MiB gedeckelt, Verhältnismäßigkeits-Bremse `plain ≤ 1 MiB + 1024·comp` weist Entpack-Bomben schon beim Öffnen ab) | fixed (Tests: `stored_widerspruch_wird_abgewiesen`, `zstd_bremse_wird_abgewiesen`, `sauberes_roharchiv_offnet_und_liefert`) |
| BUG-010 | 2026-12-13 | re-editor-Tür (`level.array`) | crash | Türen-Fuzz (neu: `tueren_fuzz` — alle 252 Registry-Türen × Batterie bösartiger Gaben: Müll als Ganzes, falsche Typen Feld für Feld, Randzahlen): `level.array` panikt bei Nicht-Objekt-Argumenten (`cannot access key "anzahl" in JSON array/string/number/boolean`) | Der Runner klont die Argumente der Aufruferin und schreibt seine Vorgabe mit `args["anzahl"] = json!(2)` vor die Weitergabe — serde_jsons `IndexMut` panikt auf Nicht-Objekten, und das `None` von `.get()` hatte den Fall verdeckt (Argumente sind unbewiesen: eine Agentin spricht dieselbe Tür wie die Maus). Behebung: Nicht-Objekte sauber mit Err abweisen; die Mutationssenken der Nachbarn (`script.rs`, `panels.rs`) geprüft — sie schreiben nur in Literale, sicher | fixed (Test `array_verweigert_nicht_objekte`) |
| BUG-011 | 2026-12-13 | re-editor-Tür (`schwimmen.auftrieb`) | crash | `schritte: 0` — ein dokumentierter Wert (0..=4096) — panikt (`index out of bounds: the len is 0 but the index is 0`) | Der Schwanz der Lesestufe baut `end` aus den letzten drei Zahlen der Spur über `saturating_sub`, was bei nie gelaufenen Schritten trotzdem Index 0 in einen leeren Vektor liefert — „saturating" hatte die Annahme verdeckt statt sie zu behandeln. Behebung: leere Spur heißt Ruhezustand — `end` meldet die Anfangslage des Körpers (so, wie `schwimmen.aufschlag` ohnehin endet); die beiden Schwester-Kerne geprüft, keiner greift unbedingt in seine Spur. Die 10.509 Fuzz-Anrufe laufen nun panikfrei über alle Türen | fixed (Test `auftrieb_null_schritte_ist_ruhe`) |
| BUG-012 | 2026-12-13 | re-editor-Test (`audio::geraet_tueren_melden_die_wahrheit`) | wrong-result | Mit Feature `sound` auf einer Geräte-VM wurde die Suite rot: `Absage ohne Grund: Werkzeug 'audio.geraet.an' fehlgeschlagen: device: Grundkonfiguration: …` — die Tür lehnte ehrlich ab, der Test wollte es nicht sehen | Die Prüfung verlangte `starts_with("device:")`, aber die Registry umhüllt jeden Runner-Fehler (`Werkzeug '…' fehlgeschlagen: …`) — der Tür-Grund steht nie am Anfang des geprüften Texts; der Test lief nur durch, wo ein Gerät sich öffnete (Ok-Zweig) oder das Feature fehlte. Behebung: Prüfung auf Enthaltensein des Grunds (`device:` oder `sound`), genau die Zusicherung, die der Registry-Vertrag gibt; die Tür selbst geprüft und ehrlich | fixed (Suite grün 372/372 mit `--features sound` auf der headlosen VM) |
| BUG-013 | 2026-12-13 | re-io-Texturdekoder (`tex.rs` dds/ktx2, `etc1s.rs`) | wrong-result | Härtungsrundgang (Allokationsklasse, funden auf der Lies-nach-dem-Rundgang-Spur): die Mip-Schleifen übersprangen das Längen-Gatter für Stufe 0 (`if i > 0 && off + need > b.len()`), ein 128/80-Byte-Kopf, der 16384×16384 behauptet, lief deshalb bis `vec![0u8; pixels * 4]` — bis zu 1 GiB alloziert aus einer briefmarkengroßen Datei, ehe die interne Datenprüfung bailed (Import-Türen nehmen beliebige Dateien; die 16384er-Maßkappe begrenzte die Verstärkung, hob sie aber nicht auf) | Die Schreiber-Formate sind ehrlich, nur Präparaturen liefen hinein — dasselbe Muster der Guete-Asymmetrie wie bei BUG-008. Behebung: Stufe 0 muss vor jedem Decodieren (und Allokieren) in die Datei passen (klare Absage; abgeschnittene Ketten bleiben ab Stufe 1 mild); `etc1s::transcode` holt und prüft beide Scheibenfenster, ehe der Blockpuffer gewidmet wird. `decode_exr` geprüft — kappt Maße und rechnet kontrolliert | fixed (Tests: `dds_stufe0_luege_bailed_vor_der_allokation`, `ktx2_stufe0_luege_bailed_vor_der_allokation`; re-io 48/48 grün) |
| BUG-014 | 2026-12-13 | re-native-Rt-Spike (`ops.rs` render) | crash | `let px = (width * height) as usize` rechnete in u32: 65536×65537 wrappt auf einen winzigen Wert, der Bildpuffer wurde zu klein gewidmet, während der Dispatch 16×16 Pixel je Faden schrieb — Schreibzugriffe über die Wirtssicht-Geräteallokation hinaus (nur Betreiber-Maße, keine Tür erreicht ihn, darum niedrige Stufe, aber real) | Die Bequemlichkeitsarithmetik eines Spike-Crates hielt das Produkt zweier Betreiber-u32 in u32. Behebung: px in usize, Nullformat (eine Kante 0) ist dokumentierte Ruhe mit `Ok(vec![])`, und über 2^28 Pixel wird klar abgesagt, ehe irgendwas auf dem Gerät gewidmet wird | fixed (Test `phasengroessen_unmoeglicher_formate`, rt-Suite grün unter Feature `rt`) |

*Das Log bleibt ehrlich: `fixed`-Zeilen behalten ihre Ursache — der
Jagd-Gang des nächsten Meilensteins liest sie als Muster-Kandidaten.*
