# Capabilities & KI

Die zweite Leitidee der Engine: **Jede Funktion, die ein Mensch im
Editor bedienen kann, ist eine benannte, per JSON-Schema beschriebene
Capability, die ein KI-Agent aufrufen kann — derselbe Codepfad,
dieselben Berechtigungen.** Die Roadmap nennt das die Regel der
doppelten Adressierbarkeit.

## Die Registry

Die `re_agent::CapabilityRegistry` hält `ToolSpec` (Name, Beschreibung,
Parameter-Schema) plus eine Runner-Closure. Eine Registry bedient drei
Abnehmer: die Editor-UI, den Agent-Loop im Prozess (`run_agent` mit
einem `AiProvider` — Ollama, llama.cpp, OpenAI-kompatibel, Anthropic)
und einen MCP-Export für externe Clients. Seit Box AG liefert der
Editor zusätzlich eine Assistenten-Tür: `agent.run` treibt den
In-Process-Agenten-Loop über einen Std-only-HTTP-Transport — Ollama
und jeder OpenAI-kompatible Endpunkt (auch llama.cpps Server)
antworten auf localhost, und die Werkzeugrufe des Loops laufen durch
dieselbe Tafel zurück, die über eine Arc-teilbare Registry-Klemme
geöffnet ist. Genehmigung ist Tür-Parameter: ohne `approve: true`
blockt der Freigabe-Hook jeden Aufruf. TLS, Streaming und Anthropics
Wire-Format werden ehrlich abgelehnt, nicht stillgeschwiegen. Der
Provider ist eine einzige zentrale Einstellung für alles:
`agent.config` schreibt die eine Zelle, die Panels, Fenster und
spätere KI-Ketten lesen, `agent.config.get` meldet sie
(Schlüsselvariablen-Name, nie ein Wert), und
`RE_AGENT_KIND`/`RE_AGENT_BASE_URL`/`RE_AGENT_MODEL` booten sie
optional beim Start — kein Baustein merkt sich einen eigenen
Provider. Box AH machte das Bild fertig: zwei zentrale
Einstell-Fenster, eines für die Engine (allgemeine Felder in einer
Engine-Datei — `RE_ENGINE_SETTINGS` benennt sie, XDG/HOME ist der
Fallback — plus der Provider-Abschnitt, Boot erst Datei dann
Umgebung) und eines fürs Projekt (Felder, die im .wbproj
mitwandern). `engine.cfg.*`, `project.cfg.*` und `settings.window`
sind die einzigen Türen; die Fenster sind Overlays, die ausschließlich
durch sie aufgehen — die Agentin kann dasselbe Fenster öffnen wie die
Maus. `audio.ai.generate` und `audio.ai.music` verwandeln eine Idee in
Klang: Der eine Provider antwortet mit einem strengen JSON-Synthese-
Patch, den die Tür genau gegen die Schranken von `audio.event.add`
prüft und als einen undo-sicheren Schritt anwendet — Agentin und
KI-Zeile des Audio-Panels teilen die Tür, Sequenzer-Audiokeys setzen
das Ergebnis auf die Timeline. Der Noten-Patch kennt zusätzlich das
`note`-Feld (Halbton → Hz, 69 = A4 = 440); `audio.ai.music` rastet
Töne optional in eine Skala ein (`skala`) und rundet Längen auf ein
Takt-Raster (`raster`). Das Takt-Dokument des Audio-Dokuments hält
Tempo, Schläge pro Takt und Unterteilung als Daten
(`audio.tempo.set`, `audio.get`); `audio.ai.music` kann deren
Rasterstufe übernehmen (`takt_raster`), und `seq.key.set` reitet
den Takt: `schlag` setzt Keys auf Schlagzahlen, `rastern` hobelt
sie auf die Stufe. Der Effekte-Baukasten macht
Soundeffekte zu Daten: `audio.sfx.list` zeigt den Vorrat (Klick,
Schritt, Schlag, Explosion, Surren, Piep, Platscher, Wischen) und die
eigenen Rezepte des Dokuments, `audio.sfx.set` backt ein Rezept aus
neun klemmenden Zahlen (Ton und Rauschen, gleitende Frequenz,
Dämpfung, Schwank), und `audio.sfx.play` wirft es live ins Spiel —
derselbe Same backt bitgleich. Das Audio-Panel trägt die
Werkbank: Namensfeld und Backen-Knopf ebenso wie der Klick auf eine
Rezept-Zeile gehen durch dieselben Türen. Das Mischpult reicht seine Regler
durch dieselbe Tür: `audio.sfx.play` nimmt `speed` (Tonhöhe und
Tempo), `hall` (Hall-Weg zum startenden Hall-Bus), `bus` (Zielbus
der lebendigen Schiene) und als Versatz `verzoegerung` in Sekunden
oder `schlag` in Taktschlägen; `audio.bus.add` und
`audio.bus.gain.set` spiegeln Busse auf die Live-Schiene. Die Künste reiten auf denselben
Rahmen: `audio.sfx.play` nimmt `ruckwaerts`, `echo` (mit `echo_zeit`
und `echo_ruck`), `sat` (Sättigung) und `pass` (`tief` oder `hoch`)
mit `pass_hz`. Die Stimmung rastet als Daten
durch die Werkbank: `audio.sfx.set` nimmt `stimmton` (0..=1, wie
weit die Rast greift) und `stimmung` (ein Name aus der Skala,
`chromatisch` ist die freie); die Rast wirkt im Rezept, wenn es
backt. Jedes Ereignis kann `hall` (0..=1) tragen — durch
`audio.event.add`, `_set` und den KI-Patch — und der Offline-Mix
`audio.mix` stellt die Hall-Zelle nur auf, wenn ein Ereignis den
Raum wirklich will. Die Schienen ducken auf Zuruf: `audio.bus.duck.set`
setzt Schlüssel (`key`, ein anderer Busname), Schwelle, Ratio und
Hüllkurven auf einer Bus und spiegelt sie auf die Live-Schiene;
`audio.get` meldet das Ducking bei jeder Bus.
Die Tour hat ein Ohr bekommen: `partitur.setze` stellt Stimmungs-**Schichten**
aus Loop-Ereignissen auf (Gewinn, Spiel-Signal, Blende in Sekunden),
`partitur.start` wirft die Anfangsschicht an, `partitur.signal` schlägt
die Stimmung auf ein Gameplay-Signal um — die Rampen malt der Mischer,
bitgleich — und `partitur.stand` meldet ehrlich, welche Schicht klingt.
Wie die Tour exportiert sich die Partitur ins Projekt-Blatt
(`partitur.blatt`, Schlüssel `partitur.schichten`), ein `project.save`
trägt sie in der `.wbproj`.

## Welt-Werkzeuge

`re_agent::register_world_tools` bindet eine lebende `WorldPartition`
hinter einem `Arc<Mutex<…>>` an die Registry — geteilt mit dem Editor:

| Werkzeug | Was es tut |
|---|---|
| `world.stats` | Zeit, Kamera, Zell-Budget, IO-Telemetrie, HLOD, Instanzanzahl |
| `world.cells.resident` / `world.cell.state` | was wird wo gestreamt |
| `world.hlod.list` | Fernfeld-Cluster |
| `world.height` | Relief-Bodenhöhe an einer Weltkoordinate (x, z) |
| `world.cell.at` | in welcher HLOD-Zelle ein Weltpunkt liegt, samt Sichtbarkeit |
| `world.instances.list` / `.spawn` / `.move` / `.remove` | Szenen-Bearbeitung |
| `world.camera.set` / `world.tick` | Standpunkt setzen, Simulation weitertreiben |

```rust
use re_agent::{register_world_tools, CapabilityRegistry, SharedWorld};

let mut reg = CapabilityRegistry::new();
register_world_tools(&mut reg, shared_world);
let stats = reg.call("world.stats", serde_json::json!({})).unwrap();
```

## Die Lauf-Buchhaltung

Jeder Schlag durch die Registry und jede Provider-Runde wird in einer
Lauf-Zelle gemessen und gebucht: `telemetry.get` berichtet Deckel,
Summen und die letzten Zeilen, `telemetry.reset` beginnt einen neuen
Lauf (die Politik bleibt stehen), `telemetry.policy` setzt Deckel für
Aufrufzahlen und Latenz je Werkzeug- und Provider-Seite. Ein Schlag
über dem Deckel wird abgelehnt, bevor seine Tür läuft — ehrliche
Ablehnung statt nachträglicher Schönfärberei. Die `telemetry.*`-Türen
selbst bleiben deckelfrei, damit sich ein erschöpfter Lauf noch prüfen
und zurücksetzen kann; im Protokoll stehen sie trotzdem.

## Warum das zählt

Weil Bearbeiten und Abfragen durch eine Tür laufen, kann ein Agent
genau das tun, was der Editor tut — kein zweites Skript-API, das
synchron gehalten werden muss, keine „Automatisierungs-Schicht“, die
von der UI wegdiftet. Der M4-Editor verwendet dieselbe Registry für
seine Panels.

## Die Erweiterungs-Naht (M11)

Seit M11 melden sich Editor-Werkzeuge und Panels über eine einzige
Plugin-Naht (`re-plugin`, ADR-0007): Ein Plugin übergibt dem Gastgeber
einen `PluginDescriptor` (Id, Mindest-API-Version, Eigen-Präfix) und
registriert über die Docks des Gastgebers — `CapabilityDock` für
Werkzeuge, `PanelDock` für Panels; jede Panel-Anmeldung muss die
Capabilities nennen, die sie antreiben. Stufen-1-Plugins (In-Tree)
dürfen `editor.*`/`world.*`-Türen bedienen, dynamische Plugins sind auf
ihr Eigen-Präfix beschränkt. Über diese Naht liefern: VFX, Animation,
der Level-Editor (`level.*`: Snapping, undo-sichere Transforms,
Duplizieren/Reihe mit Gier-Schritt, `level.pick*`-Auswahl über
`PickBox`-Hüllen und die Transform-Gizmos im Viewport —
`level.gizmo.get` samt `level.gizmo.drag/rotate/scale` committen
pixelgezogene Arme und Ringe durch denselben CPU-Kern wie die Maus,
das Fenster schaltet die Art per G), der Sequencer (`seq.*`:
Kamera-/Eigenschafts-/Anim-/FX-/Audio-Spuren, Text-Rezepturen,
CPU-Abtastung) mit seiner Sequenz-Bibliothek (`seq.lib.*`: benannte
Intro-/Kapitel-/Abspann-Dokumente als `sequenzen/<name>.seq.json` im
Workspace — Listen, Neu, Öffnen, Sichern, Umbenennen, Kopieren und
Löschen sind je eigene Türen, die aktive Sequenz ist eine von Panel
und Agentin geteilte Zelle — die Bibliothekszeilen des Panels listen
jede Folge als Klickpunkt und benennen die aktive um oder kopieren
sie durch genau diese Türen) und der Audio-Editor (`audio.*`: Busse, undo-sichere
Klang-Ereignisse über deterministische Sinus-, Sweep-, Rausch- und
Wellen-Synthese (Sägezahn, Rechteck, Dreieck) mit benannter
ADSR-Hüllkurve,
Offline-Mix mit Peak/RMS, Live-Wiedergabe auf virtueller Uhr,
WAV-Ausgabe). Ebenso der Verhaltensgraph-Editor (`behavior.*`: endliche
Zustandsmaschinen — Zustände mit Eintrittswirkungen, überwachte
Übergänge, ein Zahlen-Blackboard — plus ein deterministischer
CPU-Simulator) und der Navigations-Editor (`nav.*`: ein
Begehbarkeits-Raster über der XZ-Ebene mit deterministischem A*-Kern —
Ganzzahl-Kosten, keine Eckensprünge, Sichtlinien-Glättung —,
Kollisions-Hüllen der Welt als Hindernisse, 3D-Hinderungsvolumina
(AABBs, die ihre XZ-Fußspur nur im Gehhöhen-Streifen des Laufers
sperrn — eine Brücke lässt den Grund frei) und Sprunglinks
(zusätzliche A*-Kanten über Mauern, Kosten 14 je Tschebycheff-Zelle)).
Der Terrain-Editor
(`terrain.*`) liefert dazu ein modellierbares Höhenfeld mit
deterministischem Value-Noise-Kern: gleicher Seed, gleiche Landschaft —
und darüber Farblayer (Dichte-Pinsel, gemischte Vorschau-Farben) sowie
PCG-artige Streuregeln, die im Höhenband und unter der Neigungsgrenze
setzen — gewürfelt wird deterministisch, also bleibt jeder Streuflug
byte-gleich.
Das Relief reitet auch in den Szenen-Viewport: Das Fenster spiegelt das
Dokument als Mesh mit Farbblatt aus den Farblayern und Streu-Bündeln —
`terrain.mesh` meldet genau die Scheitel- und Dreieckszahlen, die
gezeichnet werden.
Der Verhaltensgraph greift dabei in die Welt: `behavior.bind`/`go`/`tick`
lassen eine gebundene Entity entlang von Pfaden des Navigations-Rasters
laufen — weiter reine Simulation, nie Historie. Ein rollender Profiler
(`prof.*`) rundet das mit Laufzeit-Telemetrie ab: Frame-Zeiten der
Hauptschleife und benannte Abschnitte, im Ring geführt und vom Panel
als Kurve gezeichnet — Telemetrie, nie Historie. Das Fenster reicht
auch die GPU-eigenen Pass-Dauern (Szenen-Pass, UI-Overlay) durch
dieselbe Tür — wgpu-Timestamp-Queries, einen Frame nachhängend
aufgelöst, auf Treibern ohne diese Fähigkeit ehrlich stumm. Eine
Absturz-Spur (`absturz.*`) lässt Spuren zurück: ein rollender
Letzte-Rahmen-Kringel und ein opt-in-Panic-Haken, der einen lesbaren
Sturzbericht schreibt — Laufzeit-Beweis, nie Dokument.
Der Material-Editor
(`material.*`) entwirft einen Knoten-Graphen, dessen Kanäle ein
deterministischer CPU-Interpreter auswertet — und den ein Generator zu
einem byte-treuen WGSL-Variant kompiliert, Formel für Formel
spiegelgleich. Der Viewport zeichnet diese Kompilate: ist ein Graph
gebunden, reitet jeder leuchtende Mesh-Batch auf seiner
Pipeline-Variante — ohne Bindung oder bei ungültigem Graph bleibt
das Bild bitgleich zum Basispfad. Graphen können auch Texturen
zapfen: Ein Textur-Knoten ertastet die Batch-Albedo am
Oberflächen-uv nahtlos kachelnd — Repeat-Adressierung, hardware-
gemischte Mips, anisotropische Filterung, damit eine parkettierte
Karte keine harte Kante zeigt und keine Kachelgröße verrät (weiß
ohne gebundene Textur) —, ein Kanal-Knoten zapft eine Einzel-
komponente ab; der CPU-Kern spiegelt die Kachel-Regel — linear,
Mip 0, uv über die Naht eingewickelt, sRGB-linearisiert — als
Referenz-Tastwerte (Mip-Mischung und Anisotropie bleiben Hardware)
und verweigert ohne Abtastvorlage ehrlich, statt
Farben zu erfinden. Seit M16 Kiste 4 zapft der Graph auch die Szene
selbst: Eingangs-Knoten für Position, Höhe, Steigung und uv legen
Weltdaten in die Formel, seit Kiste 7 auch die Neigung der
gezeichneten Fläche selbst (`neigung`, `1 − |n · oben|`, flach 0,
Wand 1 — die Haut des Batches, nicht das Reliefblatt); ein
Band-Knoten macht aus einer Zahl eine
Maske — eine Softstep-Rampe um eine Kante, bei Breite 0 ein harter
Sprung, stets expandierte f32-Ketten, keine Builtin-Kurve. Höhe und
Steigung kommen aus dem Reliefblatt: genau dem Raster, das das
Fenster aus der Relief-Funktion der Welt backt und als R32Float-
Textur bindet (`bind_relief`), acht Meter pro Texel, zwei Kilometer
nach jeder Seite. Beide Welten tappen es mit derselben bitgleichen
Ganzzahl-Regel — nächster Texel, Randklemme, kein Filter —, damit
CPU-Referenz und GPU am gleichen Punkt denselben Wert lesen;
außerhalb klemmt die Regel ehrlich an den Rand. Ohne Reliefblatt
verweigert der CPU-Interpreter höhezapfende Eingänge ehrlich wie
schon die Textur-Knoten. Diese Eingänge sind die Voraussetzung, auf
der die Material-Bibliothek (Kiste 5) entworfen wird.
Und seit Kiste 6 kann der Boden splatten: ein `kachelung`-Knoten
zerlegt die Welt-xz-Lage durch eine Meter-Teilung — Terrain-Meshes
tragen keine Mesh-uv — und ein `schicht`-Knoten mischt zwei Karten
eines am Viewport gebundenen Splat-Arrays (`bind_splats`, ein
Rgba8UnormSrgb-2D-Array an der Kamera-Bindung wie das Reliefblatt)
nach einer Maske, beide durch denselben nahtlosen Kachel-Sampler.
Die Mischformel ist die der `mischung`; die CPU-Referenz tappt die
Array-Vorlagen in `Taster::kacheln` mit derselben Wickel-Regel. Ein
Index über dem Set klemmt auf der GPU auf die letzte Schicht und
verweigert auf der CPU ehrlich ohne Vorlage; ohne gebundenes Set
hält eine weisse Schicht die Bindung. Die Basis-Pipeline rührt
nichts davon an — ihr Bild bleibt festgenagelt.

Seit Kiste 7 gründet sich der Viewport selbst in diesen Splat-Pfad.
Ein zweiter Materialprogramm-Slot (`bind_terrain_graph`) fährt den
kuratierten Boden-Graphen — `kachelung` kachelt die Welt-xz-Lage,
`neigung` maskiert Gras auf Flächen und Fels an Hängen über ein
`band`, `schicht` mischt die beiden Karten —, und das Fenster leitet
nur Terrain-Batches (`terrain: true`) hindurch, wobei es Gras- und
Felskarte als Bytes einbettet, damit der Browser ohne Platte hochfährt.
Eine Tür (`terrain.splat`) liest und setzt die Regel — Teilung,
Bandkante und -breite, Rauhe und einen Schalter `an`, der den Grund
bei aus auf sein gemaltes Farbblatt-Sprite zurückfallen lässt; das
Panel klickt dieselbe Tür. Das Terrain-Mesh entsteht aus dem eigenen
Raster des Dokuments, während das Reliefblatt der Relief-Funktion der
Welt folgt; die Maskierung nach der Neigung der Fläche selbst hält das
Gras-Fels-Band an den sichtbaren Hängen, auch wo die beiden
auseinandergehen — eine dokumentierte Grenze. Der Headless-Beweislauf
zeigte, dass seine Terrain-Dokumente die vier Goldstempel nie
berührten, darum rückte keiner — die Wache hält sie fest, statt sie
aus Verdacht umzunageln.

Kiste 8 bewies das Grabungs-Versprechen desselben Samplers: eine
GPU-Suite legt eine rot-weiß gestreifte Karte auf flachen Grund und
blickt fast horizontal darüber; direkt unterm Horizont halten die
Streifen vollen Ausschlag, wo isotropes Mip-Steigen sie zu Brei
mitteln müsste — auf der Material-Route wie auf dem kuratierten
Boden-Programm. Meldet ein Adapter kein anisotropes Filtern, gibt
die Suite ihre Erwartung frei, statt zu scheitern, und
`anisotropie_stufe()` meldet, welche Stufe wirklich gilt (8 oder
zurückgeklemmte 1, 0 vor `init`). Die dokumentierten Grenzen: Meer
und Schaum sind rein prozedural, kein Sampler greift dort, und die
Basis-Pipeline bleibt für die CPU-Parität auf Mip 0 festgenagelt;
kein Stempel-Lauf trägt eine texturierte Fläche, darum rückten die
Golde nie.

Der Prop-Kasten (Kiste 9) legt Props hinter Türen auf beiden Seiten:
`scene.grundform` baut eine der neun Grundformen — das Mesh landet in
der Bibliothek und der Knoten reitet genau die Spawn-Maschine von
`scene.spawn`, sodass Bodenregel (auf_boden), vater und
Material-Prüfung sich für beide Spawn-Türen gleich lesen;
`netz.kompose` backt je Teil den Transform in die Vertexen und
vereinigt Bibliotheks-Meshes zu einem komponierten Prop (dokumentierte
Grenze: nur Geometrie — Normalen neu gerechnet, uv und
je-Teil-Material fallen weg; ein Prop trägt ein Material beim Spawn).
Im Einstell-Fenster steht die Zeile „Grundformen": sieben kuratierte
Knöpfe, jeder klickt dieselbe Tür, die die Agentin ruft, und kein
abgelehnter Ruf rückt den Fingerabdruck des Projekts.

Auch die Naht-Buchhaltung ist adressierbar: `editor.registry.audit`
meldet, ob jedes gelebte Panel eine aufrufbare Tür hat und jedes
Preset nur existente Capabilities bindet — `re-editor
--registry-audit` macht denselben Bericht zum CI-Tor. Sein lebender
Stand, Dezember 2026: **306 Tools / 17 Panels / null Probleme**.

## Vorlagen-Ziele (M16)

Ein Projekt erklärt, wohin es shippen will: `project.new` nimmt
`ziel` (`desktop` · `web` · `steamdeck` · `switch-1` · `switch-2` ·
`ps4` · `ps5` · `xbox-one` · `xbox-series`) und `welt` (`leer` oder
`bestueckt`) entgegen, und `project.vorlage.set` schiebt ein offenes
Projekt zwischen Zielen — dieselbe Tür, die das Einstell-Fenster
klickt, also teilen sich Maus und Agentin den einen Schalter. Die
Wahl steht im `.wbproj`-Blatt; alte Dateien bleiben byte-identisch,
weil „Desktop und leer" implizit gilt.

Das Audit hat einen `profile`-Teil bekommen: pro Ziel listet es die
Türen, die das Ziel nicht trägt — kein Lader, kein cpal-Gerät und
kein Mikro für `web`, keine Lader für die Konsolen (die Versprechen
aus `docs/web.md` und `docs/console-porting.md`) —, dazu die
Hardware-Hinweise des Ziels (`hinweise`: eingebaute oder als Zubehör
gangbare Geräte wie die Headset-Klinke am Controller) und die Wahl des
offenen Projekts. Türen verschwinden nie (Paritäts-Doktrin): ein
Gastgeber-Filter an der Werkzeugtafel selbst sagt jede Tür ab, bevor
sie läuft, wenn das offene Projekt auf ein Ziel zielt, das sie nicht
trägt — Fenster, Agentin und wasm-Gast hören dieselbe Absage mit
Grund und Zielnamen. Nur Türen, die dieser Bau gar nicht kennt,
bleiben unbekannt. Ein Mikrofon ist auf keinem Konsolen-Ziel gesperrt
— die Klinke am Controller ist der gängige Zubehörweg, die Tür zählt
ehrlich auf, was angeschlossen ist. Das ist ein
Fähigkeits-Versprechen, keine Qualitätsstufe; M13s verworfene
Downgrade-Leiter bleibt verworfen.

## Bestückte Welt (M16 1c)

`vorlage.bauen {samen?}` ist die Bautür der bestückten Welt — ein
Knopf im Einstell-Fenster, ein Ruf für die Agentin. Sie schreibt das
Ziel-Rezept des offenen Projekts ins Blatt (`einstellungen`, Schlüssel
`vorlage.rezept`): den Samen, das Welt-Budget des Ziels als halbe
Flugstrecke und die Wasserlinie, und setzt `welt` auf `bestueckt`.
Wer die Welt zurück auf `leer` setzt, räumt das Rezept — eine leere
Welt behält keinen Auftrag. Das Budget ist eine Vorlagenwahl (was ein
neues Projekt ehrlich zeigt, gemessen an Display und Speicher des
Ziels), kein Engine-Limit: desktop fliegt die bewiesene 2·3600-m-
Strecke, steam deck und switch 2 fliegen 2·1760 m, ps5 und xbox
series 2·2560 m, ps4 und xbox one 2·1280 m, switch 1 2·960 m, web
2·640 m.

Ein Boot, das ein solches Blatt lädt (`--scene datei.wbproj`, im
Fenster wie headless), folgt dem Auftrag: der Same verschiebt das
Geländerelief deterministisch, das Budget setzt die Streu-Strecke, das
Meer des Rezepts erscheint, wo kein `--meer`-Schalter gegeben war,
und die Kamera tritt ans Westende, blickt über die Welt, die das Ziel
zeigt. Von Hand gesetzte Schalter gewinnen; ohne Rezept bleibt jeder
Pixel wie bewiesen — alle vier Goldstempel (Idle, Baseline, Meer,
Schaum) halten bytegleich. `re-editor --vorlage <ziel> <out.wbproj>
[samen]` schreibt eine Vorlagendatei durch genau die Türen, die auch
die Agentin benutzt (`project.new`, `vorlage.bauen`, `project.save`).
Beweis: alle neun Ziele, je zwei Headless-Läufe mit 120 Rahmen — jedes
Paar bytegleich, die sechs verschiedenen Budgets rendern sechs
verschiedene Welten, und Same 0 gegen Same 1337 rendern auf einem
Ziel zwei.

## Assets und kurierte Szenen (M16 Kiste 2)

Vorlagen booten in Welten, und eine Welt will echte Dinge darin. Vier
additive Türen legen sie hin — Maus und Agentin gehen durch dieselben:
`asset.lade {pfad}` importiert ein `.glb`/`.gltf` additiv in die
Bibliothek, ohne etwas zu ersetzen, und dedupliziert über den
Dateistempel (dasselbe Modell zweimal laden ergibt eine Kopie); die
im Modell eingebetteten Bildtexturen werden neben die Datei geschrieben
und auf ihren Pfad gebogen — eine von Hand nachgearbeitete Datei, die
schon dort liegt, gewinnt. `scene.spawn` setzt eine Maschen-Instanz
mit Ort, Drehung, Skala, optionaler Bewegung (`schaukel`, `welle`,
`schwimm` — zur Zeichenzeit gelesen, darum wehen Wind und Wasser auch
headless) und optional `auf_boden`: die Y-Angabe zählt dann als
Abstand über dem Vorlagen-Relief an dieser Stelle (eine gemeinsame
Wahrheit in `re_world::relief`, aus dem Rezept des Blatts gesät),
darum stehen kurierte Attrappen auf jedem Ziel auf dem Boden.
`scene.bewege` verändert einen Knoten, `scene.despawn` nimmt ihn weg.

Auch der Asset-Speicher ist lesbar. `re-pack` hält den Inhalt in
adressierten Archiven (als Überlagerung eingehängt), und vier
zustandslose Lese-Türen erschließen diese Bibliothek über dieselbe
Registry: `db.liste` listet jeden Pfad über die angegebenen Archive,
`db.suche` filtert diese Pfade nach einem in Groß-/Kleinschreibung
gleichen Teiltext, `db.eintrag` meldet zu einem Pfad Vorhandensein,
SHA-256-Fingerabdruck und Bytegröße, ohne je den Inhalt zu lesen, und
`db.pruefe` liest jeden Eintrag gegen seinen gespeicherten Hash neu und
meldet die fehlerhaften. Alle vier sind reine Lesezugriffe — nichts wird
geschrieben, ausgepackt, erzeugt oder signiert; die Integrität wird
geprüft, nicht geheilt.

Auch die Release-Ebene darüber ist lesbar. Vier weitere zustandslose
Türen unter dem Präfix `paket.` mustern die Auslieferung, die `re-pack`
baut: `paket.stand {pfad}` liest eine release.toml und meldet Name,
Fassung und die Datei-Paare (Quelle -> Ziel); `paket.pruefe {pfad}`
vergleicht ein gesiegeltes Archiv mit seinem Seitenwagen-Manifest (Hash
und Größe müssen passen) und meldet intakt, bei einem Befund dazu den
Grund; `paket.arzt {ordner}` geht einen Auslage-Ordner lesend ab und
listet jede Beanstandung (unlesbares `.rpak`, fehlerhaftes Manifest,
Nicht-UTF-8-Datei); und `paket.rex {pfad}` sieht in eine Datei und meldet,
ob sie ein gültiger ELF64 ist (Typ, Maschine), ob ein `REX1`-Signatursatz
anliegt und seine Schlüsselkennung — ohne je etwas auszuführen oder zu
schreiben. Wie die `db.*`-Türen prüfen diese nur, sie heilen nicht:
Siegeln, Bauen und Signieren bleiben bewusst draußen, und das
Ross-Manifest samt Datei-Katalog (das noch keinen Platten-Lader hat) ist
einer späteren Kiste überlassen.

`vorlage.kur {pfad}` fügt diese Türen zu einem Schnitt: ein Manifest
(JSON mit `modelle` und `instanzen`) beschreibt, welches Asset wo in
welcher Skala steht, und Instanzen mit `ab_ziel` erscheinen nur auf
Zielen, deren Welt-Budget mindestens so groß ist — die web-Vorlage
bekommt die kurierte Auslese, der desktop die volle Szene. In so einer
Szene steckt nur kuratierte Datei: die Maschen kommen über die
Bild-zu-Modell-Kette und eine Nachkur von Hand (Voxel-Remesh-Silhouette,
von Hand gesetzte Farben, wo der gelieferte Atlas verschlissen ist),
nie prozedural. `re-editor --vorlage <ziel> <out.wbproj> [samen]
[--kur <manifest>]` baut ein Vorlagenblatt — Rezept und Kur durch die
Türen oben.

## Import-Türen (M16 Kiste 3)

Was der Editor zeigt, soll durch Türen hineinkommen; darum öffnete
Kiste 3 die vier Medienarten für Rohe-Dateien — und die Maus geht
durch genau dieselben (jede Zeile unten ruft die Tür beim Namen, die
Konsole erreicht sie ohnehin alle):

- **Höhenfelder**: `terrain.raw.lade {path, breite?, hoehe?, seiten?,
  skala?}` liest ein Rohe-Raster u16 little-endian oder ein beliebiges
  Bild (Graustufen-Helligkeit auf den Bereich 0..=65535 gelegt) und
  stanzt es ins Terrain-Dokument; größere Raster decimiert die Tür
  nächster-Nachbar auf `seiten` (1..=128) mit lauter Ganzzahl-Schritten.
  Abgelehnte Rufe lassen das Dokument unberührt.
  `terrain.raw.schreibe {path}` schreibt die Stützpunkte als u16-LE
  zurück — Rohe → Dokument → Rohe ist bytegleich. Das Terrain-Panel
  hat darum ein Pfadfeld mit beiden Knöpfen.
- **Audio-Samples**: `audio.sample.lade {path, spielen?}` dekodiert
  eine WAV-Datei (16-Bit-Pcm oder 32-Bit-Float, mono/stereo —
  derselbe Codec, den der Mix-Export schreibt) und gibt dem Mixer
  eine Sample-Zelle; `spielen` wirft sie als 2D-Stimme auf dem Master
  an. Das Blatt bleibt unangetastet — das Sample lebt in der
  Live-Engine. Die Zeile im Audio-Panel lädt und startet pro Klick
  eine Datei.
- **Raumklang-Kern**: `re_audio::raumklang` entscheidet nach Geometrie,
  nicht nach Autoren-Glück: Hall-Zonen (Kreis, Preset, Anteil),
  Verdeckung durch Scheiben (rationale Sehnen-Dämpfung, freie Sicht =
  bitgenau die Eins) und der Tauch-Mix nach Tiefe — die `Klanglage`
  reicht ihre Hallzeit direkt durch `route_reverb` weiter. Eine
  Editor-Tür zapft ihn noch nicht an; die Szene liefert Geometrie,
  die Anzapfung folgt.
  die Anzapfung folgt.
- **Schaden als Zustand**: `re_physics::schaden` hält Schaden als
  Summe, nicht als Flag — Schwellen je Material (Holz splittert und
  bricht, Stein platzt ab und reißt, Metall verbeult und reißt),
  Glas spröde: ein Schlag unter der Schwelle hinterlässt bitgenau
  nichts; die Energie teilt sich in Schlucken und Durchgang, Reparatur
  senkt die Stufe (bei Glas: Scheiben-Tausch). Der `bericht` liest
  ASCII; eine `schaden.*`-Tür zapft ihn noch nicht an.
- **Deterministischer Zerbruch**: `re_physics::zerbruch` stückelt
  einen Quader nach Same — Bruchstücke als Schnittmengen von
  Halbräumen, die einander nie überlappen und das Objekt exakt
  füllen; gleicher Schlag, gleicher Same ⇒ bitgleich dieselbe Ruine.
  `wurf` gibt Schwung vom Schlagpunkt weg (rational fallend mit der
  Entfernung), `als_brocken` übergibt massegleiche Quader mit
  Material-Identität an die Löser-Naht. Ehrlich: Trümmer-LOD und
  Formtreue (Convex-Hull-Körper) folgen, keine Tür ruft den Zerbruch
  auf.
- **Bäume fällen**: `re_physics::baum` entscheidet aus Kerbe, Tiefe,
  Rückhöhe und Wind das Schicksal (sauber, Wind, Bock, Stecken),
  wiegt Wurzelhalt gegen das Kipp-Moment und lässt den Stamm in
  einer echten Gelenk-Welt dorthin fallen, wohin die Entscheidung
  zeigt — Zwillinge bitgleich. `explosion` zerschmettert Stamm und
  Krone per Same-Zerbruch. Ehrlich: keine Tür, Quader-Stamm, Bock
  als Kick.
- **Fahrzeug-Schaden**: `re_physics::fahrzeug` wandert von der Delle
  zum Totalschaden — sechs Teile mit eigenen Schaden-Konten,
  abgerissene Türen fahren weiter, krumme Achsen halbieren das Tempo,
  der Tank raucht, zündet und berstet nach linearem Countdown; sein
  Druck ist der nächste Knall der Kette. Ehrlich: Achsen noch ohne
  echte Löser-Gelenke, Türen fliegen nicht ab.
- **Gebäude-Lastpfade**: `re_physics::gebaeude` kennt die Last eines
  jeden Bauteils — Jacobi-Runden teilen sie auf die lebenden Träger;
  `stuerze` prengt eine Wand und lässt nur die Spanne darüber fallen,
  die Stütze weg und der fortlaufende Einsturz geht Geschoss für
  Geschoss. Überlast bricht auch ohne Sprengung. Ehrlich: keine Tür,
  gefallene Elemente sind Zustand statt Trümmerkörper.
- **Sprengung ist eine Tür**: `re_physics::sprengung` trägt die Welle
  — Impuls `wucht/(1+d)`, Schadensradius nach Material skaliert,
  lineare Energie; `detoniere` zählt die Kettenreaktion der Tanks,
  die Naht-Adapter zünden Fahrzeug-Panzer und prengen Träger zum
  Gebäude-Einsturz. Die Editor-Tür `sprengen.krater` gräbt den Krater
  durch dieselbe Schnitz-Maschine wie die Flüsse — undo-sicher,
  zweimal sprengen gräbt tiefer.
- **Trümmer kennen ihr Material**: `re_physics::truemmer` führt das
  Konto der Liegengebliebenen — Steine stapeln sich und setzen sich
  genau einmal (grobe Stufe), Splitter verrotten auf Zeit (Glas 8 s,
  Holz 40 s), Metall bleibt liegen, wo es zum Liegen kam, und was unter
  die Wasserlinie fällt, geht an M25. Ehrlich: ein Konto, kein
  Körperstapel — keine Kontakte, keine Tür.
- **Der Abriss steht als Beweis da**: `re-editor/tests/abriss_beweis.rs`
  verknüpft die Kästen rechenhaft — der Baum fällt zur Säge, das Haus
  geht Geschoss für Geschoss, die Tank-Kette zündet durch und versiegt
  unter der Schwelle, und ein Stein übergibt bei M25, worauf M14 mit
  `FlachKarte::schlag` antwortet: Mulde, die als Welle vom Einschlag
  fort wandert. Sechs Tore, Zwillingssläufe bitgleich, Stempel
  festgenagelt. Ehrlich: die Bild-Szene im Fenster folgt dem
  Bild-Schritt; der Schlag ist eine Volumen-Mulde, kein Splash mit
  Schaum.
- **Die Substanz-Tafel ist eine Quelle**: `re_physics::substanz` führt
  Wasser, Öl, Farbe, Honig und Schlamm — je Viskosität, Dichte,
  Oberflächen­spannung, Anhaften, Trocknungszeit und Farbe. Im Editor
  wohnt die Tafel als eine Zelle hinter zwei Türen: `substanz.lesen`
  meldet das ganze Set samt Stempel, `substanz.setzen` korrigiert ein
  Feld — Muell, unbekannte Stoffe und Felder sagen ab und lassen die
  Tafel unangetastet. Ehrlich: Näherungswerte aus dem Alltag, kein
  Panel, der Shader trinkt erst mit dem Dünnfilm.
- **Der Dünnfilm kriecht, statt zu wellen**: `re_physics::duennfilm`
  breitet eine Schichtdicke über ebenen Grund — pro Naht wandert ein
  Viertel des Gefälles als Kappe, der Anteil wächst mit der Kubik der
  Dicke und fällt mit der Zähigkeit. Keine Kuppe wächst über die
  höchste vorher, die Rauhigkeit fällt Schritt für Schritt, die Menge
  bleibt bitgenau, Zwillinge sind bitgleich; die Zähigkeit ordnet die
  Welt: Wasser > Farbe > Honig. Die Tafel ist die Quelle
  (`Film::aus_substanz`). Ehrlich: Boden nur — Wand, Tür und
  Materialetönung folgen mit den Tropfen.
- **Tropfen kriechen an der Wand**: `re_physics::tropfen` schiebt eine
  Kolonne Reihen abwärts — mit der Kubik der Dicke durch die Zähigkeit,
  höchstens die Hälfte pro Schritt. Die Bahn haftet: ein Zehntel des
  höchsten Standes, mal dem Anhaften der Tafel, bleibt für immer
  stehen. Die Ecke sammelt und übergibt an den Bodenfilm
  (`in_film`, wie bei M25); Ruhe schreibt Häute — was trocken ist,
  fließt nicht mehr und hält still, was man anfasst, bis frischer
  Guss es aufweicht. Gemessen: Wasser 35 s durch 2,4 m Wand, Öl
  1618 s, Honig Stunden, Farbe bleibt stehen. Ehrlich: einspurige
  Kolonne ohne Grundriss; Spritzer und Materialetönung folgen mit
  der Tür in die Szene.
- **Zwei Regime, eine Grenze**: `re_editor::ufer` hält See und Film
  auf demselben Grundriss — der Eimer in den See ist ein Aufschlag mit
  Welle (M14s Schlag), derselbe Eimer auf den Boden ein Film mit Rand
  (Kiste 2s Kriechen). Getauscht wird nur durch zwei Türen, die nur
  Masse kennen: die Quell-Tür (`FlachKarte::giessen` — kein Puls, keine
  Facen, nur der Stand steigt) und die Senken-Tür (`FlachKarte::zapfen`
  — das Bett wird nie durchstossen); `Ufer::abfliessen` und
  `Ufer::schaepfen` führen sie aus, erst klopft der Empfänger. Es gibt
  keinen gemeinsamen Wellen-Fundus: während der See schwällt, führt der
  Film litergenau, was gegossen ward. `Film::leeren` gibt's neu auf der
  Filmseite. Ehrlich: Türen sind explizit, keine automatische Schwemme.
- **Materialien**: `material.export {material, pfad}` schreibt ein
  Bibliotheksmaterial als Engine-JSON, `material.import {pfad}` legt
  ein JSON additiv in die Bibliothek — Dedup über den Dateistempel wie
  bei `asset.lade`: dieselbe Datei zweimal importieren ergibt eine
  Kopie, Feld für Feld gleich. Masken brauchten keine neue Tür:
  `asset.lade` aus Kiste 2 ist der Modell-Import, und das
  Einstell-Fenster legt alle drei in ein Pfadfeld (Modell laden /
  Material rein / Material raus).

## Erste Welt (M16 · Datei → Neues Projekt)

Der Projektstart ist ein Ruf durch eine Tür, und das Datei-Menü geht
durch dieselbe wie jede andere Zeile (Maus == Agentin):

- **`project.start {ziel, name?, samen?}`** — neues Blatt mit dem
  Rezept des Ziels (Same, halbe Strecke aus dem Welt-Budget, Meer),
  dem kuratierten Starter-Ensemble: sechs Engine-Primitive
  (`re_core::primitives`, von Hand gestellt, nie generiert), aufs
  Relief eingebacken wie bei `scene.spawn` mit `auf_boden` — und dem
  Anblick vom Westrand (`state.camera`, ab nächstem Tick live im
  Fenster). Der Relief-Gleichklang springt auf den Samen des Rezepts;
  das schon gebackene Höhenfeld eines laufenden Fensters behält bis
  zum nächsten Boot den Boot-Samen.
- **`scene.neu`** — die leere Karte: Knoten, Bibliothek und Rezept
  weg, Name und Ziel bleiben — im offenen Projekt.

Das Datei-Menü wuchs um eine Zeile `project.start` je Ziel (neun)
plus `Neue Scene`; der Standard-Boot bleibt der bewiesene leere
Editor — der Idle-Stempel hält unangetastet.

## Das Regal seit der Medien-Ära

Vier Ären sind nach den Grundlagen oben dazugekommen:

- **Prozedurale Welten (`pcg.*`)** — Generierung mit der Beschreibung
  zuerst: Biom-Karten mit Dichte-Rezepten und maschinell bewiesenem
  Inpainting-Versprechen, Laufzeit-Chunk-Generierung durch genau
  dieselbe `CellSource`-Naht wie Datei-Zellen, PCG-Graphen, die zu
  ECS-Schedules compilieren, Hand-Edits als mergebare Deltas und
  Kapitel-Backen (`pcg.backe`), je Zelle bewiesen: gebacken ==
  gestreamt.
- **Wasser (`wasser.*`, `meer.*`, `schwimmen.*`, `gischt.*`)** — authorte
  Fluss-Mittellinien, die das live Relief carven; ein deterministisches
  FFT-Meer (Sturm-Parametersätze, das scrollende Spektralblatt samt
  Geräte-Spiegel, Hauben aus der Kamm-Faltung, ein Flachwasser-Löser
  mit Küstenmaske und Brandungs-Buch) und zwei Physik-Kopplungs-Stufen:
  Körper schwimmen auf der Kachel oder verdrängen das Flachwasser-Blatt
  — mit ehrlicher Absage, wo kein Löser dahintersteht. Die
  Verbraucher-Naht `gischt.*` holt die beiden Lesetüren der Kiste 5c
  ab: `gischt.stoss` übergibt das Spritzwasser des Aufschlag-Falts
  an den M8-Partikelpfad (eine lebende Effektwelt, deren Bursts
  sich stapeln, über `gischt.rollt` altern und in `gischt.stand`
  ein Buch führen), `gischt.wirkung` führt die Nässe der
  Lesetür durch denselben Kern wie `meer.befeuchtung` — bitgleiche
  Parität, und ein trockener Körper bleibt unbewegt — und
  `gischt.schaum` streut den Schaumwert der Lesetür in dieselbe Welt
  (`floor(schaum · körner)` Körnchen je Aufruf, die Budget-Kappe meldet
  `ueberlauf` ehrlich; ein Ort ohne Schaum setzt keinen Burst). Die
  Sammlung liegt als Griff am Editor-Kontext (`ctx.gischt`), und
  `gischt::tafeln` faltet ihre lebende Charge zu kamera-zugewandten
  Billboard-Batches, die die Ansicht zeichnet — ein Burst erscheint als
  Schaumflocken, eine leere Welt (jeder Referenz-Pin) setzt nichts dazu.
  `meer.wetter*`
  treibt den Sturm aus einer gesäten synthetischen Druckkarte — und
  mit `meer.wetter_drift` steuert es einen schwimmenden Körper: Wind
  je Intervall am Schiff gelesen, das Blatt dazu neu verbacken; mit
  `segl`-Block fährt das Schiff aus dem Wind selbst (Segelpolare,
  No-Go-Zone, Kiel und Wasserwiderstand) — und mit `autosteur`-Block
  ein Zweck auf der Karte: der Kurs wird Zustand, das Ruder kreuzt in
  Schlägen hoch am Wind, und die Meldung zählt die Wenden. Mit dem
  `wind_wechsel`-Block dreht der Wind selbst langsam mit der Weltuhr —
  langsam genug zum Reagieren — und bläst mit der Höhe zu
  (Grundschicht bis Grenzhöhe, Verdrehung); die reine Tür
  `meer.wetter_wind` ist der Windmesser, der Wind, Winkel, Faktor und
  Höhe-Tafel meldet, bevor eine Kette läuft. Mit optionalem
  `welt`-Block liest die Karte ihr Klima aus der
  Feature-Regel der erzeugten Welt statt aus der gesäten Synthetik.
  `meer.brechung` blickt unters Wasser: Brechungsversatz im Schirmraum
  aus der Oberflächen-Normalen, Schlick-Fresnel und ein Tiefen-Fade
  je Kanal, in dem Rot zuerst stirbt — auf Wunsch grund- und
  spiegelungsgemischt zur fertigen Farbe. Und die Sonne tanzt auf dem
  Grund: `meer.kaustik` ballt die Krümmung des scrollenden
  Spektralblatts zum paraxialen Fokus — Kämme werfen helle Adern,
  Mulden reißen das Netz auf, und derselbe Beer-Fade lässt das Muster
  mit der Tiefe sterben; Kern `re_render::kaustik`, sein WGSL-Spiegel
  und die Tür melden Kurve, rohen Fokus, Helligkeit und Farbe
  tapgenau — ehrlich als Echtzeit-Näherung, nicht als getracktes
  Licht. Und tief unten wird es finster: `meer.tiefenlicht` dämpft
  den Blickweg zum Grund und bläut die Welt auf Kameratiefe —
  Rot weicht zuerst, Trübung dunkelt alles — und legt im
  Snell-Fenster um das Lot (Kosinus 0.75) die helle Haut der
  Oberfläche frei, jenseits bleibt sie gespiegelt finster; Kern
  `re_render::tiefenlicht`, sein WGSL-Spiegel und die Tür melden
  Dämpfung, Umgebung, Fenster und Haut tapgenau. Und das Wasser wirft
  sein Kleid: `meer.truebung` meldet die Klarheit als Sicht-Tiefe je
  Kanal — die rationale Beer-Form exakt umgestellt, Rot stirbt zuerst,
  und bei Klarheit halbieren sich die Säulen bitgenau; `meer.befeuchtung`
  dunkelt den trockenen Grund, mischt kühles Pfützenlicht bei und legt
  ihm nassen Glanz obendrauf — der Kern `re_render::benetzt` lässt die
  trockene Welt bei Nässe null bitgenau unbewegt, Fütterung für M16s
  Material-Zeit. Und der Wind formt die
  Wolken: `meer.wetter_wolken` zieht die Hülle mit der Weltuhr, walzt
  Raumwind quer zu Strassen und reisst Löcher in die Decke; ein
  `wirbel`-Block dreht sie zur Spiralarme-Zyklone mit blankem Auge,
  und ab hohem Drall steht der Tornadowolken-Trichter im Kern —
  melden doch der Kern `re_render::wolkenform`, sein WGSL-Spiegel und
  die Tür Feldpunkt, Blenden und Dichte tapgenau. Und die See strömt:
  `meer.stroemung` meldet an der Stelle die Oberflächen-Drift aus Wind
  und Stokes-Schub, den seewärtigen Riss an der Brandung und einen Sog,
  der mit dem Fetch wächst — in der ruhigen Welt bitgenau still, ehrlich
  als erster Schlag ohne Verbraucher. Und wo die Welle auf Mauer trifft,
  schlägt sie an: `meer.anschlag` meldet Kamm-Ankunft, Einfall, Schlag,
  Sprunghöhe, Treffer und Schaumzahl für dieselbe Matte wie den
  Brecher-Schaum — glatte See schlägt bitgenau nicht an. Und an der
  Brandung steht die Walze: `meer.walze` meldet den Brecher-Typ aus
  der relativen Tiefe — spuelend, rollend, stossend — samt Wölbung und
  Röhrenmaß als Autor-Zahlen für Kamera, Silhouette und
  Surfer-Station — glatte See steht bitgenau ohne Walze. Und was die
  Strömung trifft, nimmt sie mit: `meer.treiber` setzt ein Stück
  Treibgut aus (Weltstelle, Tiefe, Dichte), treibt es durch dasselbe
  Stromfeld wie `meer.stroemung` und meldet neuen Zustand,
  Geschwindigkeit, Sinkrate und Status — ein Blatt schwimmt und zieht
  ab, ein Körnchen sackt und liegt auf, ruhiges Feld bei Dichte 1
  rührt sich bitgenau nicht. Und was die Brandung über Sand aufwirbelt,
  trübt dasselbe Wasser: `meer.sediment` meldet Grundlast, Resuspension
  und Ablagerung und daraus die Konzentration — ihre Klarheit
  `1−konz` ist genau die Zahl, die `meer.truebung` nimmt, eine
  Wahrheit, nicht zwei Regler; glatte See und Felsboden bleiben
  bitgenau klar. Und die Beweis-Szenen rechnen headless nach:
  `re_render::beweis` lässt den M14-Schwall den gestreiften Topfboden
  durch das Wasser schwimmen (ruhige Fläche zeigt ihn bitgenau nackt)
  und führt die Sediment-Fahne durch die Zeit — Flut trübt, Ebbe klärt
  bitgenau je Schritt, die Stempel-Kette bleibt von Lauf zu Lauf gleich.
  Und im Pfadtracer-Kern `re_render::pt` bricht das Glas jetzt selbst:
  Snell, Totalreflexion und Schlick-Fresnel an einer IOR-Tabelle — ohne
  Tabelle bleibt jeder diffuse Pfad bitgenau der alte, und eine
  Glaskugel bündelt an ihrem Brennpunkt über das Zehnfache der nackten
  Stelle.
- **Weltuhr (`weltuhr.*`)** — eine deterministische Zeitfunktion für
  die ganze Welt: aus Weltsekunden backt sie Sonnenstrahl,
  Himmelsfarbe, die Zeltgewichte der Jahreszeiten und ein PCG-Farbkleid
  auf Haus-Trigonometrie — zustandslos und bitgleich; das Jahr rollt
  auf sich zurück, und die Wetter-Türen tragen die Uhr durch ein volles
  Schaltjahr. Opt-in über den Projekt-Schlüssel `weltuhr.stellung`;
  ohne ihn bleibt der Frame exakt, wie er war.
- **Nebel-Treppe (`nebel.*`)** — die Volumetrics-Treppe in einer
  Antwort: `nebel.stufe` kodifiziert volles Raster auf dem Desktop,
  halbes Raster mit Zeitmittelung im Browser, Screen-Space-God-Rays
  als Boden; `nebel.strahl` und `nebel.schacht` marschieren die
  CPU-Referenz des Foxel-Rasters (der Spiegel `cs_froxel` läuft
  dieselbe Spur auf der GPU) und melden den Gewinn eines Lichtschachts
  — mit Weltsekunden leiht sich der Strahl die Sonne von der Weltuhr;
  `nebel.godrays` rechnet den Radial-Tritt des Bodens, den `cs_glow`
  Zug für Zug spiegelt.
- **Screen-Space-Glanz (`glanz.*`)** — Reflexion, Beleuchtung und die
  weiche Umgebungsverdeckung auf einer kanonischen Szene:
  `glanz.stufe` kodifiziert die Treppe (voller Marsch auf dem
  Desktop, SSGI + Dämpfung bis ein Browser-Megapixel, darüber nur
  Dämpfung — der Boden braucht allein das Tiefenfeld);
  `glanz.kabinett` echoed die Referenz-Szene (Boden plus Kugel,
  analytisch in Sichtkoordinaten); `glanz.spiegel` marschiert den
  Reflexionsstrahl, `glanz.streu` die PCG-gespreizte Ein-Abstrahlung
  und meldet ihr Energie-Verhältnis zur Spiegelung, `glanz.dampf`
  tastet die Dämpfungs-Scheiben — alle Zug für Zug gespiegelt von
  `cs_glantz` und `cs_daempfen`.
- **Clustered Forward+ (`cluster.*`)** — hunderte dynamische Lichter
  durch den Produktions-Compute-Cull, von beiden Baustufen redlich
  geteilt: `cluster.stufe` meldet die Rasterfaktoren (Kachel 16 /
  Scheiben 4 / Kappe 7 — für Desktop und Browser gleich, und sie
  sagt es über `geteilt`); `cluster.schwarm` echoed die kanonische
  Schar deterministischer Lichter; `cluster.aufnahme` staffelt die
  Belegung (belegt, voll, mittlere, höchste) und zählt die rohe
  Kugel-Prüfungs-Währung; `cluster.ueberlauf` legt offen, was die
  Sieben-Lichter-Kappe schnitt — gekappte Cluster und verworfene
  Lichter; `cluster.pixel` spricht das Pixel-Urteil (Liste,
  Bedeckung, gestutzt), das `cs_cull` in dieselben Zellen schreibt.
- **Virtuelle Schattenkarte (`vsm.*`)** — die Nachfolgerin der
  Kaskaden, adressierbar: `vsm.stufe` meldet die Maße der Karte und
  das Nachfolger-Maß selbst (konstante Texel/m² der Seiten gegen
  die quadratisch fallende Kaskade); `vsm.einzug` treibt die volle
  Seiten-Schar durch den LRU-Einzug und meldet jeden Nachzug und
  jede Vertreibung offen; `vsm.sicht` spricht das Pixel-Urteil
  (gestellt oder verletzt, welcher Kachel-Texel, wie viel Sicht) —
  Zug für Zug dieselbe Rechnung, die der GPU-Spiegel `cs_vsm` in
  dieselben Zellen schreibt.
- **Sondenvolumina (`sonde.*`)** — gebackenes Streulicht, das
  laufzeitbillige Geschwister des Offline-Pfadverfolgers:
  `sonde.feld` backt das L1-Sondenfeld über der kanonischen Halle
  (Fibonacci-Fächer auf dem Offline-SDF-Strahl) mit
  Energie-Statistik; `sonde.abfrage` meldet die dreifach-linear
  gewichtete, in die Richtung ausgewertete Farbe an einem Punkt —
  und sagt außerhalb `innen: false`, ohne jedes Raten.
- **Film-Kästchen (`film.*`)** — der Look der Nach-Kette, adressiert
  von sechs zustandslosen Türen: `film.stufe` meldet die redliche
  Stufenleiter (Desktop das volle Kästchen, der Browser schmalen
  Bloom plus FXAA-Boden — ein geteilter Kernel, `geteilt` bezeugt
  ihn); `film.bloom` geht das Leucht-Zeltkreuz über dem
  kanonischen Nachtgrund mit Energie-Statistik; `film.schaerfe`
  rundet die Tiefenrampe (die Fokalebene bleibt bitgleich);
  `film.zug` verschmiert das Scherfeld entlang der Geschwindigkeit;
  `film.korn` mischt Vignette, das bijektive Kornwort und
  Farbsäume; und `film.fxaa` spricht das Urteil über der
  Schwarz-Weiß-Treppe — wo nur Schwarz und Weiß war, entstehen
  Zwischenwerte, und glatter Grund bleibt unberührt. Jeder Pass hat
  einen Zug-für-Zug-WGSL-Spiegel in `re-wgpu::FilmGpu`; der
  Korn-Hash sitzt auf der GPU wortgetreu.
- **Beläge (`belag.*`)** — Blut, Ruß und Graffiti auf der
  Deferred-Wand: `belag.stufe` meldet die redliche Stufenleiter
  (texelfeine gegen halbzollige Muster, 64 gegen 16 Würfe je Wand —
  ein geteilter Kernel, die Kappe offen gemeldet); `belag.kanne`
  projiziert einen Wurf auf die kanonische Ziegelmauer,
  tiefenbewusst (Mörtelfugen nehmen messbar weniger Farbe an) und
  kastenlokal (außerhalb rubert nichts); `belag.abdruck` mischt ihn
  in die Albedo mit Energie-Statistik; `belag.muster` beweist, dass
  die drei Arten verschieden treffen; `belag.alter` altern die
  Frische und löscht abgelaufene Würfe ehrlich; und `belag.heilen`
  repariert den kanonischen Neuner-Ring durch einen Heilkreis.
  Beide Kernpfade spiegeln in `re-wgpu::BelagGpu`, wortgetreu auf
  den Durchgriffen.
 - **Windfelder (`feld.*`)** — der Strömungs-Kern aus M17, Assistent
   wie Entwickler durch fünf zustandslose Türen erreichbar:
   `feld.stapel` baut aus seinen Parametern (Ebenen, Zellenweite,
   Takt, Wind, Turbulenz, Wirbelkraft, Same, Kamera) einen
   Clipmap-Stapel, setzt Hindernisse, Wirbel und Schübe, taktet ihn
   und meldet die Kennzahlen samt bitgenauer Geschwindigkeitsspur;
   `feld.wirbel` und `feld.schub` zeigen, wie eine Wirkung die Spur
   ändert (ein Wirbel dreht, ohne aufzublähen; ein Schub hebt die
   Divergenz); `feld.abfrage` tastet Geschwindigkeit und Feststoff an
   Weltkoordinaten ab; und `feld.paritaet` beweist, dass Serien- und
   Parallel-Takt bitgleich gehen — die Paritäts-Doktrin von
   `re-fields` als aufrufbare Fähigkeit. Dasselbe Feld zapfen Meer,
   Wasser und Schwimmer schon an.
- **HUD-Anker-Layout (`hud.*`)** — die eine headless lesbare Fläche von
  `re-hud`, über zwei zustandslose Türen: `hud.anker` legt ein Rechteck
  fester Größe an einem von neun Bildschirm-Ankern mit einem Rand fest
  und meldet x/y/Breite/Höhe mit genau der auflösungsunabhängigen
  Mathematik, mit der ein Spiel sein HUD verankert (ein Anker-Name ist
  nachgiebig gegen Groß-/Kleinschreibung und Unterstriche —
  `bottom_right` und `bottomright` sind gleich); `hud.anker_liste` nennt
  die neun Anker. Alles übrige in `re-hud` — Fortschritts-Balken,
  scrollende Listen, das Rahmen-Malen — ist Zeichnen hinter einem
  Schrift-Atlas und einem Fenster, nicht Lesen, und bleibt darum
  bewusst außerhalb der Registry.
- **Raum-Akustik (`schall.*`)** — die Mathematik *unter* dem Mischer von
  `re-audio`, über fünf zustandslose Türen geöffnet: `schall.ort` meldet
  Pan, Kanalgewichte, hörer-relative Richtung, Abstand und quadratische
  Abstandsdämpfung, die der Live-Mischer pro Stimme anwendet
  (`spatial::pan_of`, `pan_weights`, `attenuate`); `schall.lage` bündelt
  das `raumklang`-Regal — Zonen-Hall, Wandverdeckung, Tauch-Mix — zu
  einer Akustik-Lage für Hörer und Quelle; `schall.betten` nennt die
  vier Ausgabebasen (stereo, binaural, surround51, foa2d) und
  `schall.bett` zerlegt eine Richtung nach den Gesetzen des Mixers in
  ein Bett (VBAP-Gewichte, FOA-Kodierung und -Rückgewinnung, das
  Binaural-Gesetz); `schall.hall` zeigt die drei EAX-Presets und wohin
  die Hall-Weiche sie schickt (EAX-Senke gegen offene Kette). Durchweg
  reine Lektüre: kein Gerät öffnet sich, nichts spielt, nichts mischt.
- **Netcode-Leitungsvertrag (`draht.*`)** — die Maschinen aus `re-net`,
  die eigener Rechner und Kunde zusammen fahren, über acht
  zustandslose Türen geöffnet: `draht.kodex` kodiert und liest die
  WBN1-Schnappschüsse und WBD1-Änderungs-Blocks bytegleich wie die
  Leitung und fährt die Gleichlauf-Maschine (`schnitt`: ein
  Schnappschuss plus eine Delta-Folge, Takt für Takt);
  `draht.varint` liest und schreibt die Go-kompatible LEB128-Stufe;
  `draht.rahmen` kennt die zehn Rahmen-Typen, zerlegt einen großen
  Koerper MTU-freundlich und spielt einen Rahmen-Strom durch den
  Stück-Sammler (jede Lücke gemeldet, Parität zu Go's Fixtures);
  `draht.sicht` wendet das Interest-Gesetz an — Weite,
  Schichten-Maske, Geistersicht für verbündete Tote, das
  Bandbreiten-Korsett — und meldet, welche Einheiten ein Kanal sähe;
  `draht.rolle` fährt Vorhersage und Rückspulung (späte Eingaben
  spulen die Zwillingsspur zurück, Siegel heilen sie) und ihr
  `zwilling` beweist den Gleichlauf, indem er denselben Eingabe-Strom
  pünktlich und verspätet auf denselben Stand führt;
  `draht.nachspiel` backt und liest RPL1-Nachspiele;
  `draht.wartezimmer` schiebt einen Befehls-Strom durch das
  Wartezimmer (kanonische Ordnung, derselbe Strom backt also
  bitgleiche Spuren wie Go) und meldet Antworten, Stand-Protokoll und
  nächste Folge; `draht.stimme` rahmt PCM16-Stimmen und fährt den
  Ruckel-Puffer durch ein Verlust-Szenario (echter Ton gegen
  verdecktes Ersatz-Fragment, mit den Verwurf-Zählern). Durchweg
  reine Lektüre: kein Socket, kein Datagramm, kein Lauscher.
- **Kino (`seq.*`, `cutscene.*`, `signal.*`)** — eine
  Sequenz-Bibliothek, ein Laufzeit-Spieler, der die Projekt-Intro
  bootet, Text→Zwischensequenz durch die Assistenten-Tür
  (`seq.ai.direct`), Signal-Spuren, die Kapitelwechsel ans Gameplay
  übergeben (`signal.poll` verzehrt jedes Ereignis genau einmal), und
  ein deterministischer Rahmen-Back (`seq.bake` — dieselbe Tür wie der
  CLI-Zweig `re-offline frames`) und eine Kamera-Schicht darüber:
  `spur <name> camera weich` fährt eine Catmull-Rom-Kurve durch die
  Keys, Keys halten `blick` (Blickpunkt) und `fov` (Crash-Zoom,
  Radiant) bereit, und `cutscene.play` nimmt `bis` für einen
  Schleifen-Bereich sowie `schwebe`, um einen Sprung in die
  Folgenmitte zu überblenden.
- **Stimmen und Hören (`voice.convert`, `mikro.*`)** — KI-Stimmen auf
  der Mischer-Schiene; Mikrofon-Aufnahme, WAV-Export und Transkript,
  alles hinter Türen.
- **Skripte und Plug-ins (`script.*`, `plugin.*`)** — Lua durch eine
  einzige Naht-Tür; die ADR-0007-Stufen: statisch immer, dynamische
  `.so`/`.dll` hinter Feature `dynamic`, eine wasmtime-Sandkiste hinter
  `wasm`, in der Gäste rechnen, aber nie sprechen.
- **API-Browser (`api.*`)** — die dritte Wiki-Stufe im Editor:
  `api.laden` hebt einen rustdoc-JSON-Auswurf (das nächtliche
  `rustdoc-json`-Artefakt des Docs-Workflows) in einen Katalog,
  `api.suche` findet Namen quer durch alle geladenen Kisten
  (Groß-/Kleinschreibung egal, Art- und Kisten-Filter, sortiert,
  mit Kappe; leerer Text meldet ehrlich alles), `api.blatt` öffnet den vollen Eintrag — Doku, Quelle,
  Elternstück, Kinder — und `api.leeren` beginnt von vorn.
  Das Browser-Panel (ue5-Preset, als Tab angedockt) spricht nur
  durch diese vier Türen — es hält Feldtexte und die Auswahl,
  sonst nichts.
  Dieselben Dateien in frischer Welt melden bitgleich; die Tür
  antwortet oder lehnt ab, sie vertraut der Datei nie.

Und seit der Sicherheitsphase (geschlossen 2026-12-13) eine
Dauerwache: die feindliche Türen-Fuzz-Batterie (`tueren_fuzz`) bearbeitet
jede registrierte Tür mit feindlichen Argumenten — tausende Anrufe pro
Lauf. Eine Tür antwortet oder lehnt ab, sie panikt nie; Funde stehen
mitsamt ihrem festnagelnden Regressionstest in
[`docs/bugs.de.md`](https://github.com/Isalla/rustengine/blob/main/docs/bugs.de.md).

Rustdoc: [`re_agent`](../../rustdoc/re_agent/index.html).
