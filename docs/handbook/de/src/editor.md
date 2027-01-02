# Der Editor

Der Editor ist keine zweite Anwendung neben der Engine. Er ist ein
weiterer Verbraucher derselben [`CapabilityRegistry`](./capabilities.md),
die auch die KI-Agentin nutzt — die Regel der doppelten Adressierbarkeit,
konkret gemacht. Alles, was das Fenster später per Knopfdruck tut, ist
heute schon namentlich aufrufbar, und umgekehrt.

## Die Kompositionswurzel

`re_editor::EditorContext` hält alle geteilten Handles, die der Editor
braucht, und vereint sie in einer Registry:

| Handle | Enthält | Adressiert durch |
|---|---|---|
| `state` | Kamera, Selektion, Ansichtsmodus, Zähler | `editor.*` |
| `undo` | den `CommandStack<EditorState>` | `editor.undo` / `.redo` / `.history` |
| `project` | ein `ProjectDoc` (Projekt + Pfad + Dirty-Flag) | `project.*`, `import.*` |
| `world` | die ECS-`World` | `ecs.*` |
| `registry` | welche Components inspizierbar sind | `ecs.entity.*`, `ecs.query`, `ecs.component.*` |

```rust
use glam::Vec3;
use re_editor::EditorContext;
use serde_json::json;

let ctx = EditorContext::new(Vec3::new(0.0, 80.0, 0.0));

// Die Kamera — durch dieselbe Tür wie später das Fenster.
ctx.call("editor.camera.set", json!({ "x": 12.0, "yaw": 0.4 })).unwrap();

// Ein Projekt, per Pfad gespeichert und geladen.
ctx.call("project.new", json!({ "name": "MeineSzene" })).unwrap();
ctx.call("project.save", json!({ "path": "meine_szene.wbproj" })).unwrap();
```

## Undo/Redo als umkehrbare Systeme

Jede Editor-Aktion ist ein `Command`: `apply` führt sie aus, `undo` dreht
sie zurück. Der `CommandStack` hält einen Cursor über die Historie; eine
neue Aktion nach einem Undo verwirft den Redo-Zweig (Standard-Semantik).
Die Befehle sind über ihr Ziel generisch, derselbe Stack bedient also
Editor-Zustand, Szene oder eine Welt-Referenz.

```rust
use re_editor::{CommandStack, EditorState, SetCameraCommand};
use glam::Vec3;

let mut state = EditorState::new(Vec3::ZERO);
let mut stack = CommandStack::new(128);
let old = state.camera.clone();
stack
    .execute(
        Box::new(SetCameraCommand { old, new: re_editor::EditorCamera::new(Vec3::X) }),
        &mut state,
    )
    .unwrap();
stack.undo(&mut state).unwrap(); // zurück zum Ursprung
```

Das Fly-Kamera-Bewegen ist bewusst *nicht* undo-bar — Undo gilt für Szenen-
und Dokument-Änderungen, nicht dafür, wohin du deinen Blickpunkt stellst.

## Outliner & Inspector über der ECS

`re_ecs::World` speichert Components typgelöscht, daher braucht der
Inspector eine `ComponentRegistry`, die weiß, wie sie jeden anzuzeigenden
Typ serialisiert. Einmal registriert, ist der Typ über die
Capability-Schiene lesbar und schreibbar:

```rust
use re_editor::ComponentRegistry;

let mut reg = ComponentRegistry::new();
reg.register::<re_core::transform::Transform>("Transform");
```

| Werkzeug | Wirkung |
|---|---|
| `ecs.entities` | alle lebenden Entities auflisten |
| `ecs.entity.components` | welche Component-Typen eine Entity trägt |
| `ecs.entity.get` | eine Component als JSON lesen |
| `ecs.entity.set` | Component-Felder aus JSON schreiben |
| `ecs.query` | alle Entities, die eine Component eines Typs tragen |
| `ecs.component.add` | eine Component mit ihrer registrierten Vorgabe anlegen |
| `ecs.component.remove` | eine Component von einer Entity lösen (Fehler, wenn sie fehlte) |

`ecs.component.add` funktioniert nur für Typen, die mit Vorgabe
registriert sind (`register_standard`); ein Typ ohne Vorgabe antwortet
mit dem Verweis auf `ecs.entity.set`, das einen vollen JSON-Wert nimmt.

## Import und Projektdateien

`re_editor::import` kapselt die Modell-Leser aus `re_io` (glTF/GLB,
OBJ mit MTL-Material — die Endung entscheidet) hinter drei
Werkzeugen: `import.preview` meldet Zähler für Meshes/Materialien/Knoten/
Animationen, ohne das offene Dokument anzufassen; `import.gltf` und
`import.obj` laden die Datei als aktuelles Projekt und markieren es
dirty. `re_editor::project` hält das Dokument (`ProjectDoc`) mit Pfad
und Dirty-Flag, damit auch Speichern/Laden als Roundtrip adressierbar ist.

## Stand

Heute liefert der Editor die Szenen-Ansicht — eine frei fliegende Kamera
in die streamende Welt, mit Headless-Smoke-Pfad für CI — und ein
vollständiges Bildschirm-Frontend: ein `default`-Preset mit Menüleiste,
Werkzeugleiste, Outliner, Inspektor und Konsole über dem Docking-Layout,
das sich an gegriffenen Splittern umskalieren und per Tab-Ziehen umlagern
lässt. Alle Panels sind datengetrieben (ADR-0001) sprechen die Engine nur
über `EditorContext::call` an, sodass die Agentin genau das kann, was die
Maus kann — bis hin zu den direkt editierbaren Werten im Inspektor:
Zahlenfeld klicken und tippen, oder am Eigenschaftsnamen scrubben
(horizontal, nach UE5-Vorbild: Shift beschleunigt ×10, Strg verfeinert
×10; die Zelle behält während des Zerrns ihren alten Text, der live-Wert
steht in einem Kästchen unter der Zeile); geschrieben wird dabei immer
über `ecs.entity.set`.

Seit der UE-UI-Serie trägt die Preset-Reihe auch `ue5` — das Unreal-
Kleid als reine Daten (Manifest + Theme, kein Code). Seine Menüleiste
spiegelt die zehnfache UE-Leiste (Datei … Hilfe), reicht per Hover-
Flyout zwei Ebenen tief und stellt gebundenen Einträgen die Kurz-
Spalte rechts bei. Menüpunkte, Werkzeugleisten-Knöpfe und Tasten
adressieren dieselben Capability-Türen, und das Fenster-Menü steuert
das Dock über `editor.tab.aktivieren` — damit holt auch die Agentin
eine Tab-Gruppe nach vorne wie die Maus. Der Outliner folgt dem UE-Vorbild:
ein Suchfeld filtert die Zeilen live am Namen, und ein Auge pro Zeile
schaltet die `Visible`-Component über dieselben `ecs.*`-Türen — eine
ausgeblendete Entity fällt auch im Pick-Pass (`level.pick`) weg, genau
wie sie in der Liste verblasst. Der Inspektor liest sich wie die
UE-Details-Ansicht: eine Entity-Kopfzeile mit der Komponenten-Zahl,
Vektor-Zeilen mit farbcodierten Achsenbuchstaben X/Y/Z und ein
Reset-Pfeil an jeder Zahl, die von der Vorgabe ihres Typs abweicht —
der Pfeil schreibt die Vorgabe über dieselbe `ecs.entity.set`-Tür
zurück, und die Vorgabe selbst holt er aus der neuen Tür
`ecs.component.default`, sodass die Agentin genau das lesen und
wiederherstellen kann, was die Maus zeigt. Die Bodenleiste trägt die
letzten beiden UE-Stammpulte: eine Place-Actors-Palette — eine
suchbare Liste der Grundform-Klassen, die über `scene.grundform`
stellt — und einen Content-Browser, der die Bibliothek des offenen
Blatts durch `asset.liste` liest; ein Klick auf ein Modell stellt es
über `scene.spawn` ins Blatt. Beide benutzen vorhandene Türen, Maus
und Agentin bleiben Seite an Seite. Die Werkzeugleiste trägt
schließlich eine Transport-Gruppe — Play, Stopp, Zum Ende, dahinter
Uhr und Folgenname, live aus `cutscene.status` gelesen — und die
unterste Zeile meldet den Kamera-Stand neben Projekt- und
Selektionsstand, beides wieder nur über vorhandene Türen. Die letzte
Kiste brachte die Status-Marken im Menü — Einträge binden an eine
melkende Tür (`level.snap.get` setzt den Funk auf die aktive
Rasterstufe, `editor.panels` die Häkchen des Dock-Kompasses) — und das
Fenster-Menü verbirgt und holt damit jede Kerntafel über
`editor.panels.sicht`; der Rahmen wirkt den Wunsch im nächsten Takt.
Ein letzter Ausgleich machte beide Presets gleich weit: Die
Menüleiste des `default`-Presets erhielt dieselben Menüs für Ansicht,
Erzeugen, Akteur, Werkzeuge und Fenster (in eigener nüchterner Stimme)
sowie dieselbe Transport-Gruppe, und das Fenster-Menü beider Presets
listet nun jede Fläche des Katalogs mit lebender Marke — Maus und
Agentin treffen in beiden Kleidern auf dieselben 33 Chrome-Türen. Eine
Wächterprüfung (`presets_binden_die_gleiche_funktionsflaeche`) hält
beide Manifeste auf genau eine Mengenbindung; Aussehen und Anordnung
dürfen bleiben, der Umfang darf nicht mehr auseinanderlaufen.

Ein weiterer Durchgang (Kiste UE8) fragte, ob die Presets *jede*
Engine-Funktion nutzbar machen — und die ehrliche Antwort bestimmte die
Arbeit. Die meisten «Look»-Familien (`film.*`, `nebel.*`, `vsm.*`,
`glanz.*`, `meer.*`) sind zustandslose Referenz-Spiegel: sie berechnen
ein CPU-Echo eines Shaders, um ihn Bit für Bit zu beweisen, speichern
aber keine aktuelle Einstellung und rühren den Viewport nicht — Regler
darauf wären eine Fassade. Die einzige Look-Steuerung, die das Bild
wirklich bewegt, ist die **Weltuhr** (`weltuhr.stellung`): Der Host
liest sie nach wenigen Takten und fährt daraus Sonnenrichtung und
Himmelsfarbe. Das neue Panel **Welt & Licht** (`weltuhr`) gibt genau
diesem Hebel ein Gesicht — sechs Zahlenfelder (Tageslänge, Tage im Jahr,
Breite, Neigung, Startzeit, Zeitfaktor), eine lebige Sonnen-/Himmel-
Vorschau über `weltuhr.abfrage` und die Knöpfe Anwenden / Vorgabe / Uhr
aus, die die Einstellung über dieselben `project.cfg.*`-Türen schreiben
und löschen wie die Agentin. Es wurde keine neue Tür angelegt; das Panel
nutzt nur den lebigen Pfad, darum bleibt das Audit ehrlich und die
Idle-Bildstempel bleiben unberührt.

Ein späterer Durchgang (Kiste UE9) machte aus dem **Terrain**-Panel
einen Werkstatttisch statt eines Betrachters. Höhen-Pinsel und
Farb-Pinsel nehmen jetzt eine optionale `bereich`-Maske entgegen — ein
Rechteck (`von`/`bis`) oder ein freies Polygon (ab drei Stützpunkten) —
darum hebt ein Zug nur die markierte Fläche, und ohne Maske rechnet er
bitgleich weiter. Das Panel zeigt den ganzen Werkzeugkasten: eine
Modus-Reihe (Heben / Senken / Glätten) mit Zahlenfeldern, ein
Mal-Ziel-Layer, je Schicht eine Zeile mit Sichtbarkeits-Häkchen,
Leeren- und Entfernen-Knopf (Klick auf den Namen setzt das Mal-Ziel)
sowie die Masken-Wahl — Rechteck-Ecken und Polygon-Punkte setzt man per
Klick auf die Minikarte, die das Gebiet als Overlay zeichnet. Jede Tat
geht weiter durch eine vorhandene `terrain.*`-Tür; die Maske reist als
errechneter Wert in jedem Zug mit, nicht als Auswahl-Zustand des Kerns,
darum entstand keine neue Tür und das Register bleibt bei 398 Tools.

Kiste UE10 legte das Rechtsklick-**Kontextmenü** obendrauf. `UiInput`
bekam ein Feld `right` (ein Rechtsklick beansprucht nichts, die Widgets
bleiben unberührt), und der Fensterrahmen reicht die Rechtsklick-Kante
weiter — nur im Viewport gehört die rechte Taste weiterhin dem
RTS-Befehl. Jede Fläche antwortet auf Rechtsklick mit eigenem Menü:
eine Outliner-Zeile bietet Auswählen, Auswahl aufheben, Ein-/Ausblenden
(denselben `Visible`-Weg wie das Auge) und *Im Inspector bearbeiten*;
ein Content-Netz bietet *In Szene einsetzen* durch `scene.spawn`, eine
Quelldatei *Laden* durch `asset.lade`; die Terrain-Minimap bietet
Rechteck-Ecke und Polygon-Punkt am geklickten Stützpunkt dazu
*Maskierung beenden*, eine Schichtzeile Mal-Ziel, Sichtbarkeit, Leeren
und Entfernen. Das Menü wird zuletzt über allen Panels gemalt; solange
es offen ist, schweigen die Panels — ein Druck im Eintrag feuert beim
Lösen, ein Druck sonstwo schließt es nur. Jeder Eintrag ist entweder
ein Ruf durch eine vorhandene Tür oder eine Zustandsänderung, die der
Links-Klick-Pfad längst tut; darum wuchs das Register um keine Tür und
kein Panel.

Kiste UE11 schloss die größte Lücke zwischen Türen und Schirm: das
Meer. Die Familie `meer.*` — 28 Türen für Wellenblatt, Walzen, Schaum,
Optik und Wetter — war die größte Fähigkeitsgruppe des Kerns ohne ein
einziges Widget. Das neue **Meer-Panel** ist eine Werkbank, keine
Macht: Sein Layout entsteht beim Malen aus den Tür-Schemata selbst —
je Gruppe eine Überschrift, je Schema-Feld eines, je Bool-Feld ein
Schalter, je Tür ein Knopf —, damit keine zweite Liste veralten kann;
ein Paritätstest hält Tabelle und Registry zusammen. Feldtext wird
ehrlich zur Gabe: ein leeres Feld geht nie raus (die Tür behält ihre
Vorgabe), Zahlen bleiben Zahlen (auch die 0), Same-Wörter bleiben
Wörter, Vektorfelder kommen als Zahlenlisten, und ein unlesbares Feld
meldet sich, statt still zu verschwinden; die verschachtelten Segel-,
Steuer-, Windwechsel- und Welt-Blöcke bleiben Agenten-Sache. Ein Klick
ruft seine Tür durch den Kern, die Antwort steht in der Berichtzeile
des Panels. Das Panel meldet sich über fünf repräsentative Türen an
und bleibt standardmäßig versteckt, damit jeder Bildstempel bitgleich
blieb; das Register zählt jetzt 398 Tools und 23 Panels — ein Gesicht,
keine neue Tür.

Kiste UE12 gab dem generativen Kern ein eigenes Gesicht. Die vierzehn
Türen der Familie `pcg.*` — Welten-ID, Schichtströme, Kapitelstreuung,
Clipmap-Zellen, Streamer-Märsche, Karten, Inpaint, Backen, Graphen und
Hand-Edit-Authorkennung — hatten eines gemeinsam: keine hatte ein
Widget, und doch las jede aus demselben Parameters-Dokument. Das neue
**Prozedural-Panel** ist eine Werkbank auf genau diesem Dokument: Sein
Textfeld ist der einzige Eingang, ein Vorlagen-Knopf reicht dem Kern
ein Startdokument mit zwei Schichten, und der Plan — Überschriften, je
Schema-Feld eines, Schalter fürs Bool, Knopf je Tür — entsteht wieder
aus den Tür-Schemata selbst, damit er nicht veralten kann.
Zusammengesetzte Gestalten werden ehrlich aufgespalten: Zahlenpaare
bekommen zwei Felder (beide oder Meldung), Knotenketten und Edit-Listen
werden JSON-Textfelder, und ganze Zahlen gehen als Ganzzahlen hinaus,
weil mehrere Türen welche verlangen. Eine Tür, die ein `dokument_neu`
meldet — den Graphenbau, die Übermal-Setzung —, hält es zum Übernehmen
bereit; die Werkbank arbeitet auf der zurückgemeldeten Welt weiter.
Leere Felder gehen nie raus — die Tür behält ihre Vorgabe, und ihre
Absage über eine fehlende bleibt eine ehrliche Berichtzeile. Das Panel
meldet sich über fünf repräsentative Türen an und bleibt
standardmäßig versteckt, damit jeder Bildstempel bitgleich blieb; das
Register zählt jetzt 398 Tools und 24 Panels — ein Gesicht, keine neue
Tür.

Kiste UE13 setzte das Mischpult auf den Schirm. Das Audio-Panel hatte
längst ein Gesicht — Demo, Mischen, Stop, ein gespielter Ton, ein
gebackener Effekt —, aber es ging nur zehn der vierundzwanzig Türen der
Familie `audio.*`; zwölf hatten gar kein Widget: die Busliste, ihre
Verstärkung, ihre Sidechain, die zwei restlichen Verben des
Ereignistisches, das Laden und Sichern des Dokuments, der WAV-Auswurf,
der Takt, der Vorrat des Baukastens und das Gerät. Unter die Werkbank
setzte sich ein Pult: eine Takt-Zeile, die in Fünferschlägen durch
`audio.tempo.set` hin oder her rückt, eine Datei-Zeile, deren
Pfad-Feld `audio.load`, `audio.save` und `audio.wav` füttert, eine
Bus-Zeile, die über `audio.bus.add` einen benannten Bus öffnet und über
`audio.sfx.list` die Ware des Baukastens zeigt, eine Geräte-Zeile
(`audio.geraet.an`, `audio.geraet.aus`), die ohne gebaute Ton-Kiste
eine ehrliche Absage meldet, und ein Bus-Streifen, dessen Zeilen die
Verstärkung in Viertel-Schritten durch `audio.bus.gain.set` führen und
mit „D" die Sidechain durch `audio.bus.duck.set` schalten — Schlüssel
`master`, ein leerer schaltet aus. Die Ereignis-Zeilen tragen jetzt zwei
kleine Knöpfe: „S" schaltet die Schleife durch `audio.event.set`, „x"
entfernt durch `audio.event.remove`, und die Werkbank-Zeile bekam einen
zweiten Knopf, der denselben Namen durch `audio.event.add` anlegt. Einen
Schiebe-Regler gibt es im Widget-Satz nicht, darum ist jeder Schritt ein
Tür-Ruf und kein Ziehen — ein Truth pro Druck und kein Zustand, an dem
ein Stempel driften könnte. Der Katalog-Eintrag des Panels bindet jetzt
genau die dreiundzwanzig Türen, die es geht, und ein Deckungstest hält
Tabelle, Registry und Katalog zusammen; die eine bleibende `audio.*`-Tür
`audio.tick` ist die Uhr des Editors und bleibt außerhalb der
Reichweite des Panels. Labels kamen nur in das ue5-Thema — der Rückfall
zeigt die rohe Kennung, wie es das schlichte Preset seit je hält. Weil
das schlichte Preset kein Audio-Panel setzt, blieb jeder Bildstempel
bitgleich; das Register zählt weiter 398 Tools und 24 Panels, und die
Türen ohne Widget fielen von 228 auf 216 — ein Gesicht, keine neue Tür.

Kiste UE14 setzte das Klang-Pult auf den Schirm. Die Aufnahme-Familie
(`mikro.*`, fünf Türen) und die Akustik-Familie (`schall.*`, fünf
Türen) teilten ein Schicksal: in jedem Profil registriert, von keinem
einzigen Gesicht gesehen. Jetzt deckt ein Panel beide — die Aufnahme
hält den Lebenslauf-Halter, die Raum-Lektüre bedient dieselbe Kappe —,
und so trägt das Pult unter der Kennung `klang` die zehn Türen: eine
scrollende Zeile je Feld des Schemas, ein Knopf je Tür und ein
Meldefeld, das das Ergebnis oder die Absage aufnimmt. Zusammengesetzte
Gestalt bekommt zusammengesetzte Widgets: ein Paar für Quelle, Hörer,
Blick oder Rechts öffnet zwei Zahlenfelder und sendet erst, wenn beide
gefüllt sind, und die Zonen- und Wände-Listen nehmen JSON in einer
Zeile. Leere Felder werden nie gesandt, und ganze Zahlen bleiben
welche — `mikro.start` zählt Geräte in Ganzzahlen, nicht in
Fließkommata. Die fünf Akustik-Türen lesen reine Zahlen, darum melden
auch headless Läufe Pan, Betten und Hall; `mikro.status` antwortet
selbst ohne Ton-Kiste — es nennt die Blende `gebaut:false` —, und die
Aufnahme-Türen sagen ehrlich, was ihnen fehlt. Der Katalog bindet genau
die zehn Türen, ein Deckungstest hält Tabelle, Registry und Katalog
zusammen, und ein Treibtest drückt jede von ihnen. Die Anmeldung wohnt
im Mikrofon-Plugin, und das Pult startet unsichtbar, darum blieb jeder
Bildstempel bitgleich; das Register zählt jetzt 398 Tools und 25
Panels, und die Türen ohne Widget fielen von 216 auf 206 — ein Gesicht,
keine neue Tür.

Kiste UE15 gab dem Relief-Panel die Terrain-Papiere in die Hand. Neun
`terrain.*`-Türen — anlegen, sichern, laden, Höhe, Mischfarbe, Prüfen,
der Meshing-Beweis und die beiden Streu-Pfleger — waren seit der ersten
Kiste des Panels registriert, hatten aber nie eine Maus getroffen. Sie
brauchten kein neues Gesicht: Das Terrain-Panel gehört die Familie
schon, also schob sich ein Dokument-Deck zwischen seine Statuszeile und
seine Pinsel. Fünf Zeilen: ein Pfadfeld mit anlegen, laden und sichern
daneben; fünf Zahlenfelder für den Bauplan des Reliefs (Seiten, Masche,
Seed, Okaven, Höhe); eine Meß-Zeile, die die Höhe am Welt-Punkt und die
gemischte Farbe am Stützpunkt-Index abliest; eine Prüf-Zeile mit
Validate, Meshing-Beweis und Streuung leeren; und ein Regelname samt
ihrer Entfernen-Taste. Wie im Klang-Pult sind die rohen Tür-IDs die
Knopfbeschriftungen, damit das Audit genau das sieht, was die Maus
drückt. Leere Zahlenfelder fallen auf ihre Vorgabe zurück, und leere
Pflichtgaben (ein Pfad, ein Regelname) sagen es schlicht, statt eine
Tür durch eine hohle Argumentation zu schleifen. Drei Tests halten die
Kiste: die Tabelle gegen die Registry, volle Gaben formfest gegen jede
Tür, und ein Treibtest, der alle neun durch eine echte Workspace-Datei
drückt. Kein Panel kam hinzu, darum zählt das Register weiter 398
Tools und 25 Panels — die Türen ohne Widget fielen von 206 auf 197,
ein Gesicht bedient nun neun Türen mehr.

Kiste UE16 gab die Verhaltens-Papierarbeit dem Verhalten-Panel. Zehn
Dokument-Türen der Familie — Zustand anlegen und entfernen, Kante
setzen und tilgen, Eintrittswirkung anhängen, Blackboard-Variable
deklarieren, Takte laufen lassen, sichern, laden, Demo — standen seit
der ersten Kiste des Panels im Register, und neun von ihnen hatte nie
eine Maus gesehen. Das Panel existierte längst; seine Knöpfe „Los" und
„Takt" treiben die Simulation schon. Das Deck setzte fünf Reihen unter
die Zustandsliste, nicht eine neue Fläche: ein Namensfeld mit
`behavior.state.add` und `behavior.state.remove` daneben; eine
Wächter-Zeile, in der von, nach, Variable, Op und Wert eine Kante
werden („Kante+") oder getilgt werden („Kante-"); eine Wirkungs-Zeile,
deren Aktion bestimmt, ob die letzten beiden Felder Variable plus Wert
bzw. Delta heißen oder Token („Wirkung+"); eine Blackboard-Zeile mit
Name, Wert, Takten und ihren Türen; und eine Datei-Zeile, die sichert,
lädt und die Demo holt. Wo eine Tür einen Wächter verlangt und das
Feld leer steht, setzt das Deck ehrbare Vorgaben ein — alarm über 1,
emit mit Token „gesehen" —; wo eine Pflichtgabe (ein Name, ein Pfad)
fehlt, scheitert die Tat offen im Protokoll. Drei Tests halten die
Kiste: die Tabelle der zehn Türen gegen die Registry, volle Gaben
formfest gegen jede Tür und ein Treibtest, der das ganze Deck durch
eine echte Workspace-Datei drückt. Kein Panel kam hinzu, es zählt
weiter 398 Tools und 25 Panels, und die Türen ohne Widget fielen von
197 auf 188.

Kiste UE17 gab den systemeigenen Türen ein Gesicht. Vierzehn Türen —
sieben `editor.*` (Kamera holen und setzen, Verlauf, Rück, Vor, der
Flächen-Kompass und sein Sicht-Schalter) und sieben `plugin.*` (die
fünf Wasm-Sandkisten-Türen samt Liste und Laden des nativen Laders) —
hatten nie eine Maus gesehen, und keine von ihnen gehört einer Fläche,
die ihre Familie besäße. Die Kiste legte darum eine sechsundzwanzigste
Fläche an, statt eine zu borgen: ein System-Panel, das nie vorgegeben
sichtbar ist und über das Fenster-Menü oder über `editor.panels.sicht`
selbst geholt wird. Seine Reihen folgen den Türen: fünf Zahlenfelder
mit Holen und Setzen für die Kamera — leere Felder werden nie
gesandt, ein Setzen bewegt also nur das Verlangte —; eine
Verlauf-Zeile; eine Dock-Zeile, deren Namensfeld Zeigen, Verbergen und
Umschalten treibt; und die Plugin-Reihen: Kisten-Status und
Modulliste, ein Workspace-Pfad in die Sandkiste, Modul-, Funktions-
und Gabenfeld mit Ruf und Entladen — und in Bauten mit dem Feature
`dynamic` eine Native-Zeile, die die geladenen Plugins meldet und eine
`.so` aus dem Workspace holt. Die beiden Lader-Türen stehen bewusst
nicht im Katalogeintrag des Panels, denn das Audit verlangt jede
angerufene Fähigkeit in jedem Bau lebendig. Drei Tests halten die
Kiste: die Tabelle gegen die Registry, volle Gaben formfest gegen jede
Tür und ein Treibtest, der das Deck durchdrückt — mit Feature `wasm`
wandert er ein echtes Gast-Modul durch Laden, Rufen und Entladen. Die
Fläche versteckt sich beim Boot, darum blieben alle Bild-Pins
bitgleich; das Register zählt nun in jedem Profil 398 Tools und 26
Panels, und die Türen ohne Widget fielen von 188 auf 174 — ein
Gesicht, keine neue Tür.

Kiste UE18 gab dem Material-Panel seine restlichen Dokument-Türen.
Acht der dreizehn `material.*`-Türen hatten nie eine Maus gesehen:
den leeren Graphen anlegen und zu WGSL kompilieren, einen Knoten
entfernen und einen konstanten umschreiben, einen Eingang auf eine
Quelle verketten, einen Kanal-Ausgang setzen und wieder lösen, dazu
sichern und laden durch den Workspace. Das Panel besaß die Familie und
seine fünf Lese-Türen längst, darum setzte ein Dokument-Deck zwischen
die Farbflecken und die Knotenliste, nicht eine neue Fläche: eine
Pfad-Zeile mit Sichern, Laden und Neu; eine Knoten-IDs-Zeile mit
Entfernen und dem WGSL-Kompilieren; eine Wert-Zeile, die eine Zahl in
den konstanten Knoten schreibt; eine Verkett-Zeile, in der
Eingangsname und Quellen-ID zur Kante werden (eine leere Quelle fällt
auf den Default des Eingangs zurück); und eine Ausgangs-Zeile mit
Kanal, Knoten-ID, Setzen und Loesen. Wieder sind die rohen Tür-IDs die
Knopfschlüssel, damit das Audit genau sieht, was die Maus drückt, und
eine fehlende Pflichtgabe (ein Pfad, ein Knoten, ein Kanal) scheitert
offen im Protokoll. Drei Tests halten die Kiste: die Tabelle gegen die
Registry, volle Gaben formfest gegen jede Tür und ein Treibtest, der
einen echten Graphen baut — verkettet, umschreibt, entfernt, setzt,
kompiliert und als Workspace-Datei sichert, löscht und zurückholt.
Kein Panel kam hinzu, darum zählt das Register weiter 398 Tools und
26 Panels — die Türen ohne Widget fielen von 174 auf 166.

Kiste UE19 gab dem Navigations-Panel sein Dokument-Deck. Acht
`nav.*`-Türen hatten nie eine Maus gesehen: ein frisches Raster aus
Spalten, Reihen und Masche anlegen und es prüfen, ein Rechteck aus
Zellen blockieren und wieder lösen, ein Hindernisvolumen und einen
Sprunglink tilgen, dazu sichern und laden durch den Workspace. Das
Panel besaß die Familie und ihre lebenden Knöpfe — Demo, Bauen, Pfad,
Volumen, Link, Leeren — längst, darum setzte ein Dokument-Deck zwischen
die Statuszeile und die Karte, nicht eine neue Fläche: eine Raster-Zeile,
die anlegt (`nav.new`) und prüft (`nav.validate`); eine Sperr-Zeile, in
der zwei ganzzahlige Paare „x,y" Zellen mauern oder wieder freimachen;
eine Hindernis-Zeile, die ein Volumen beim Namen nennt und tilgt; eine
Sprunglink-Zeile, die zwei Weltkoordinaten paarweise verlinkt und die
Kante dazwischen entfernt; und eine Datei-Zeile, die nach Pfad sichert
und lädt. Wieder sind die rohen Tür-IDs die Knopfschlüssel, damit das
Audit genau sieht, was die Maus drückt, und ein leer gelassenes
Pflichtfeld patcht nichts — eine ehrbare Vorgabe wäre hier eine Lüge,
darum scheitert die Tat offen im Protokoll. Drei Tests halten die
Kiste: die Tabelle gegen die Registry, volle Gaben formfest gegen jede
Tür (nur `nav.validate` ist ehrlich leer) und ein Treibtest, der auf
der Meer-Welt ein echtes Raster anlegt, ein Rechteck mauert und den
Prüfer das melden läßt, das Raster als Workspace-Datei sichert und
zurückholt und die Mauer wieder freilegt, bis der Pfad offen läuft.
Kein Panel kam hinzu, darum zählt das Register weiter 398 Tools und 26
Panels, alle Bild-Pins blieben bitgleich, und die Türen ohne Widget
fielen von 166 auf 158.

Kiste UE20 gab dem Sequenzer-Panel sein Dokument-Deck. Sieben
`seq.*`-Türen hatten nie eine Maus gesehen: eine Spur anlegen und
tilgen, einen Key setzen und entfernen, eine Spur zu einer Zeit
abtasten, eine ganze Text-Rezeptur übernehmen und Bilder backen. Das
Panel besaß die Familie und ihre lebenden Knöpfe — Spur, Key, Taster,
Backen, Transport — längst, darum setzte ein Dokument-Deck zwischen
Titel und Spurliste, nicht eine neue Fläche: eine Spur-Zeile, die eine
Spur beim Namen nennt und sie anlegt oder tilgt; eine Key-Zeile, in
der eine Zeit und ein Wert (JSON, oder schlichter Text als Wert) einen
Key setzen, messen und entfernen; eine Rezeptur-Zeile, die das ganze
Dokument gegen eine als Zeilen mit literalem `\n` geschriebene Folge
tauscht; und eine Back-Zeile, die die Folge in einen Ordner des
Workspaces rendert, Bilder pro Sekunde optional. Wieder sind die rohen
Tür-IDs die Knopfschlüssel, damit das Audit genau sieht, was die Maus
drückt, und ein leer gelassenes Pflichtfeld scheitert offen im
Protokoll statt mit einer Vorgabe zuzupflastern. Drei Tests halten die
Kiste: die Tabelle gegen die Registry, volle Gaben formfest gegen jede
Tür und ein Treibtest, der auf der Meer-Welt eine echte Folge baut —
eine Kamera-Spur, Keys, eine Messung dazwischen, die als Text
übernommene Rezeptur, gebackene Bilder im Workspace-Ordner und die
wieder getilgte Spur — samt der ehrlichen Absagen: leere Pflichtgabe,
krumme Zeit, krumme Bildrate. Kein Panel kam hinzu, darum zählt das
Register weiter 398 Tools und 26 Panels, alle Bild-Pins blieben
bitgleich, und die Türen ohne Widget fielen von 158 auf 151.

Kiste UE21 gab dem Rts-Schau-Panel sein Dokument-Deck. Sieben `rts.*`-Türen
des Strategiebretts — auswählen, anhalten, Marschbefehl, Takt gehen, den
Übergabe-Faden spinnen, in eine Einheit tauchen, zurück zum Überblick — hatten
nie eine Maus gesehen. Das Panel besaß die Familie und ihre lebenden Knöpfe —
Transport, Takt, Roster — längst, darum setzte ein Dokument-Deck zwischen
Statuszeile und Roster, nicht eine neue Fläche: eine Auswahl-Zeile, die eine
Liste von Kennungen, einen Punkt oder eine Gruppennummer annimmt, neben einem
Halt-Knopf — Rechteck und Radius bleiben Gaben des Skripts, da die Maus ihren
Wahlkasten ohnehin durchs Viewport zieht; eine Marsch-Zeile, die die aktuelle
Auswahl zu einem Ziel schickt — über eine per Semikolon getrennte Wegfolge und
mit einem Formations-Schalter, beides optional; eine Zeit-Zeile, in der ein
Takt-Feld (0..2 Sekunden) beide Zeit-Türen treibt, den nackten Takt wie den
Übergabe-Faden; und eine Kamera-Zeile, die in eine Einheit taucht und zum
Überblick zurückkehrt — die Blende spinnt der Faden-Knopf eine Zeile höher
aus. Wieder sind die rohen Tür-IDs die Knopfschlüssel, damit das Audit genau
sieht, was die Maus drückt, und eine leer gelassene Pflichtgabe oder eine
krumme Zahl scheitert offen im Protokoll statt mit einer Vorgabe
zuzupflastern. Drei Tests halten die Kiste: die Tabelle gegen die Registry,
volle Gaben formfest gegen jede Tür und ein Treibtest auf der Muster-Scheibe —
Einheiten ausgewählt, über das Feld marschiert und mitten auf dem Weg
angehalten, die Kamera in eine Einheit getaucht, die Übergabe ausgesponnen und
zurück zum Überblick — samt der ehrlichen Absagen: leere Auswahl, krummer
Takt, eine Kennung neben dem Roster. Kein Panel kam hinzu, darum zählt das
Register weiter 398 Tools und 26 Panels, alle Bild-Pins blieben bitgleich, und
die Türen ohne Widget fielen von 151 auf 144.

Kiste UE22 gab dem Audio-Panel sein Stimmen-Deck. Sieben `voice.*`-Türen
der Stimmen-Schiene — den Stimmkern berichten, Endpunkt, Modell und
Zielstimme stellen, einen Text synthetisieren und sprechen, eine
Lippenöffnungs-Kurve gewinnen, sie als Kiefer-Drehung in einen
Animations-Clip backen, über das Sprachmodell der Agentin einen
NPC-Satz schreiben und gesprochene Wellen in die Zielstimme wandeln —
hatten nie eine Maus gesehen. Das Panel besaß längst den Live-Mischer,
durch den jede Stimme horcht, darum setzte das Stimmen-Deck unter den
Bus-Streifen, nicht eine neue Fläche: eine Kern-Zeile, die den
laufenden Kern berichtet und Basis, Modell und Stimme stellt — eine
leere Basis heißt ehrlich lokal; eine Sprech-Zeile, die den Text durch
den Mischer schickt, optional mit Spiel-Wort und Tempo; eine
Sync-Zeile, deren Paarliste `zeit,offnung; …` die Lipsync-Tür als JSON
sichert, während ein Knopf weiter die Back-Tür dieselbe Kurve in den
aktiven Clip schreiben lässt; und eine Satz-Zeile, die den NPC-Satz
generiert und die gesprochene Datei wandelt — beide sagen offen ab, wo
kein Sprachmodell gestellt ist. Wieder sind die rohen Tür-IDs die
Knopfschlüssel, damit das Audit genau sieht, was die Maus drückt, und
eine leer gelassene Pflichtgabe oder eine krumme Zahl scheitert offen
im Protokoll statt mit einer Vorgabe zuzupflastern. Drei Tests halten
die Kiste: die Tabelle gegen die Registry, volle Gaben formfest gegen
jede Tür und ein Treibtest auf der echten Schiene — Kern berichtet,
Zielstimme gesetzt, Text stumm gesprochen, Kurve gewonnen und in einen
frischen Clip gebacken — samt der ehrlichen Absagen: kein Provider
hinter dem Satz, eine leere Wellen-Datei, ein krummes Ja/Nein. Kein
Panel kam hinzu, darum zählt das Register weiter 398 Tools und 26
Panels, alle Bild-Pins blieben bitgleich, und die Türen ohne Widget
fielen von 144 auf 137.

Kiste UE23 hing das Gischt-Deck unter die Meer-Werkbank. Fünf
`gischt.*`-Türen der Nässe-Speisung — der Aufschlag gibt sein
Spritzwasser ab, die Teilchen altern lassen, das Buch lesen, Nässe
aufs Kleid legen, Schaum zu Körnern streuen — hatten nie eine Maus
gesehen. Das Panel besaß längst die Werkbank, durch die jeder Tropfen
läuft, darum setzte das Deck in deren Rollen, nicht eine neue Fläche:
eine Aufschlag-Zeile mit Masche, Anlauf und Masse neben dem
Spritzer-Knopf, eine Nässe-Zeile mit Stärke, Länge und Schub, eine
Schaum-Zeile, die Körner auf eine Weltstelle setzt, und eine
Takt-Zeile, deren Paar Zeitfelder sowohl die Alterungs-Tür als auch
das Buch treibt. Jede Gabe ist ein Zahlfeld, und ein leeres Feld heißt
ehrlich: die Tür behält ihre Vorgabe. Wieder sind die rohen Tür-IDs
die Knopfschlüssel, damit das Audit genau sieht, was die Maus drückt,
und eine krumme Zahl scheitert offen im Protokoll, bevor eine Gabe die
Tür erreicht. Drei Tests halten die Kiste: die Tabelle gegen die
Registry, volle Gaben formfest gegen jede Tür und ein Treibtest auf
der echten Speisung — Buch gelesen, ein Default-Stoß mit lebenden
Teilchen, Altern, das Buch bezeugt den einen Stoß, Nässe und Schaum
auf Vorgaben — samt der ehrlichen Absage einer krummen Masse. Die
Pins `meer` und `schaum` rendern die Szene headless, nie dieses Panel,
darum blieben alle vier Bild-Pins bitgleich, das Register zählt weiter
398 Tools und 26 Panels, und die Türen ohne Widget fielen von 137 auf
132.

Kiste UE24 hing das Partitur-Deck unter das Klang-Pult. Fünf
`partitur.*`-Türen der antwortenden Musik — die Schichten aufstellen,
eine Stimme anwerfen, die Stimmung über ein Spiel-Signal umschlagen,
den ehrlichen Stand lesen, die Partitur ins Projekt-Blatt schreiben —
hatten nie eine Maus gesehen. Das Panel besaß längst den Live-Mischer,
über den die Partitur gelegt wird, darum setzte das Deck in deren
Rollen, nicht eine neue Fläche: eine Schichten-Zeile, deren Paarliste
`name=…,ereignis=…;…` das Deck in die Schicht-Objekte der Tür zerlegt,
eine Start-Zeile mit Schichtname und Sanft-Wort, eine Signal-Zeile,
die Stimmung und Stand nebeneinander treibt, und eine Blatt-Zeile, die
ins geladene Projekt exportiert — und offen abweist, solange kein
Projekt offen ist. Wieder sind die rohen Tür-IDs die Knopfschlüssel,
damit das Audit genau sieht, was die Maus drückt, und eine leer
gelassene Pflichtliste, eine krumme Zahl oder ein krummes Ja/Nein
scheitert offen im Protokoll, bevor eine Gabe die Tür erreicht. Drei
Tests halten die Kiste: die Tabelle gegen die Registry, volle Gaben
formfest gegen jede Tür und ein Treibtest auf der echten Partitur —
zwei Ereignisse ins Audio-Dokument, Schichten gestellt, der harte
Start gerufen, die Stimmung über ihr gebundenes Signal geschlagen,
der Stand gelesen, das Blatt in ein frisches Projekt geschrieben —
samt der ehrlichen Absagen: leere Schichtliste, krummer Gewinn,
krummes Ja/Nein. Kein Panel kam hinzu, darum zählt das Register
weiter 398 Tools und 26 Panels, alle Bild-Pins blieben bitgleich, und
die Türen ohne Widget fielen von 132 auf 127.

Kiste UE25 schraubte die Streaming-Welt unter die PCG-Werkbank. Die
zwölf `world.*`-Türen der Agent-Streaming-Welt (M3) gab es längst —
`re_agent` meldet sie für jeden Wirt an, der eine `WorldSession`
besitzt —, doch nur das Test-Revers des Agenten hatte sie je gerufen.
Diese Kiste montiert sie: Der Editor bootet eine echte Welt-Sitzung
(`crate::welt_strom`) und meldet die Türen über genau diese bestehende
Anmeldung an — keine einzige Tür wird erfunden. Die Sitzung streamt
denselben Grund wie das Viewport-Relief: Jede Zelle trägt die
Bodenhöhe aus `re_world::relief` in ihrer Mitte, kehrt ein Projekt den
Weltgleichklang-Samen um, kehren die gestreamten Zellen mit. Ein
Clipmap über drei Ebenen (64-m-Zellen, Radius zwei) mit 8 MiB Budget
lädt Zellen deterministisch und sofort — Budget-, Prioritäts- und
LRU-Regelwerk des Streamers unberührt — und die HLOD-Liste meldet
ehrlich null Cluster, bis ein Backofen sie füllt. Das Deck hängt in
vier Zeilen unter dem Werkbank-Plan: eine Kamera-Zeile (Welt-x/z), die
den Anker setzt und die Welt antreibt, eine Takt-Zeile (dt), die
Bodenhöhe und die Zelle unter einem Punkt liest, eine Zell-Adress-
Zeile (Ebene, Zell-x/z), die residente Zellen und den Zustand einer
Zelle meldet, und eine Instanz-Zeile, die Instanzen gebären, umsetzen,
auflisten und begraben lässt, nebens dem Cluster- und Überblicks-Lesen.
Wieder sind die rohen Tür-IDs die Knopfschlüssel; eine fehlende
Pflichtgabe scheitert mit der offenen Absage der Tür selbst, eine
krumme Zahl oder krumme Ganzzahl scheitert im Deck, bevor eine Gabe
die Tür erreicht. Drei Tests halten die Kiste: die Zwölfertür-Tabelle
gegen die Registry, volle Gaben formfest gegen jede Tür und ein
Treibtest auf der echten Welt — Kamera auf 400/0, zwei Takte machen
eine Zelle resident im Zustand `ready`, Höhe und Zelle gelesen, eine
Instanz geboren, umgesetzt, aufgelistet und begraben — samt der
ehrlichen Absagen: fehlendes x, krummes x, negativer Takt, krumme
Ebene. Zwölf Türen einzogen ins Register (398 → 410 Tools, 26 Panels
unverändert), jeder Bild-Pin blieb bitgleich, und die Türen ohne
Widget fielen von 127 auf 115.

Kiste UE26 hing das Leitungs-Deck unter die RTS-Scheibe. Die acht
`draht.*`-Türen des Netcode-Leitungsvertrags (Kiste G) — Kodex,
Varint, Rahmen, Interest, Rückspulung, Nachspiel, Wartezimmer,
Stimme — sind reine Rechentüren, und keine hatte je ein Gesicht
gehabt. Das Deck hängt unmittelbar unter der Mehrspieler-Roster, deren
Leitung es prüft. Jeder Knopf baut aus den Feldern seiner Zeile die
Argumente und schiebt sie durch die bestehende Tür: Ein leeres Feld
lässt der Tür ihre eigene Pflicht (was keine Pflicht haben darf,
meldet die Tür offen), krumme Zahlen und krummes JSON scheitern im
Deck, bevor eine Tür etwas hört. Die Paarung ist der Kern der Kiste:
Was eine Tür als `hex` meldet, legt das Deck ins gemeinsame
`bytes`-Feld, sodass der nächste Lese-Knopf denselben Block in
dieselbe Tür zurückreicht (`knoten_lesen`, `lies`, `schnitt`) — die
Leitung antwortet aus einer Wahrheit. Vorlagen machen jede Zeile auf
einen Blick nützlich: eine Zwei-Einheiten-Saat für Schnappschuss und
Interest-Liste, ein lückenloser Drei-Rahmen-Strom für den Assembler,
ein Vorhersage/Gabe/Siegel-Drehbuch für den Rückspul-Lauf, ein
voller Umlauf Create/Beitritt/Abweisung/Liste fürs Wartezimmer. Drei
Tests halten die Kiste: die Acht-Türen-Tabelle gegen die Registry,
volle Gaben formfest gegen jede Tür und ein Treibtest durch die
echte Registry — Schreib-Opern melden ihren Hex ins bytes-Feld und
Lese-Knöpfe geben ihn zurück (der WBN1-Block kommt als 2 Einheiten
wieder, 300 kodiert zu `AC02` und liest sich als „300" zurück, der
Zwilling beweist die Doktrin, der Nachspiel-Strom beginnt mit seiner
RPL1-Marke) — samt der ehrlichen Absagen: den fehlenden Wert mahnt
die Tür offen an (ihre Pflicht), krumme ganze Zahl und krummes JSON
scheitern im Deck (seine Pflicht). Die Toolzahl bleibt 410, die
Panelzahl 26, jeder Bild-Pin blieb bitgleich, und die Türen ohne
Widget fielen von 115 auf 107.

Kiste UE27 hing das Belag-Deck unter das Material-Panel. Die sechs
`belag.*`-Türen des Decal-Kästchens (M18, Kiste 7) — Treppe,
Projektor, Abdruck, Muster, Alter, Heilung — sind zustandslose
Rechentüren, und keine hatte je ein Gesicht gehabt. Zum
Material-Panel passen sie, weil jeder Wurf an der Albedo der Wand
rubert — genau dem Boden, den das Panel editiert. Hinter jedem Feld
steht die Vorgabe seiner Tür: was leer bleibt, ist der Tür eigene
Wahl; nicht-numerischer Text scheitert im Deck, bevor eine Tür etwas
hört (anders als beim Leitungsvertrag verwechseln die Belag-Türen
krumme Zahlen nie mit fehlenden und melden offen, was krumm ist).
Die Paarung ist hier der Stempel: Jede Tür antwortet mit einem
`stempel` über ihren Ergebniszahlen, und das Deck legt ihn ins
gemeinsame `stempel`-Feld — derselbe Knopf, noch einmal gedrückt,
muss denselben Stempel zurückgeben, zustandslos heißt bitgleich, und
die Maus kann es nachprüfen. Drei Tests halten die Kiste: die
Sechs-Türen-Tabelle gegen die echte Registry, leere und volle Gaben
formfest gegen jede Tür und ein Treibtest durch die echte Registry —
der Stempel der Treppe wiederholt sich, die Deckung der Kanne
sickert nie aus ihrer Box, Stärke 0 lässt jeden Texel heilig, Alter
über der Lebensdauer heißt ehrlich verschwunden, der Heilkreis nimmt
fünf Würfe und verschont die vier Ecken — samt der ehrlichen
Absagen: ein halber Browser und ein x außerhalb des Bereichs sind
der Türen offene Worte, `abc` im Zahlenfeld Sache des Decks. Die
Toolzahl bleibt 410, die Panelzahl 26, jeder Bild-Pin blieb
bitgleich, und die Türen ohne Widget fielen von 107 auf 101.

Kiste UE28 hing das Film-Deck unter die Weltuhr. Die sechs
`film.*`-Türen des Nach-Kästchens (M18, Kiste 6) — die Treppe, Blüte,
Tiefenunschärfe, Bewegungsunschärfe, Korn und der FXAA-Boden — sind
zustandslose Rechentüren, und keine hatte je ein Gesicht gehabt. Zur
Uhr passen sie, weil jeder Paß über dem Nachtgrund rubert — genau
dem Nachthimmel, dessen Farbe die Uhr im Farbfeld zeigt. Wie beim
Belag-Deck steht hinter jedem Feld die Vorgabe seiner Tür, und
nicht-numerischer Text scheitert im Deck, bevor eine Tür etwas hört;
krumme oder sprungige Ganzzahlen melden die Türen selbst offen. Eine
Namensehrlichkeit: Das Körnungsfeld heißt `koernung`, damit sein
Rahmen-Key nie die Tür `film.korn` verkörpert. Die Paarung ist wieder
der Stempel — jede Tür antwortet mit einem `stempel`, und das Deck
legt ihn ins gemeinsame Feld: derselbe Knopf zweimal, derselbe
Stempel. Drei Tests halten die Kiste: die Sechs-Türen-Tabelle gegen
die echte Registry, leere und volle Gaben formfest, und ein Treibtest
durch die echte Registry — die Desktop-Stufe fährt das volle Kästchen
ohne FXAA und die Browser-Stufe verschiebt den Stempel ehrlich, die
Blüte wächst nur (gewachsene plus heilige Texel machen das Bild
voll), Stärke 0 und eine zu Scheibe rundet nichts, ohne Störung
bleibt jeder Ton, dieselbe Saat schreibt dasselbe Kornwort, der Zug
mindert die Scherungsachse messbar, und glatte Flächen gehen
bitgleich durch den FXAA-Boden. Die Toolzahl bleibt 410, die
Panelzahl 26, jeder Bild-Pin blieb bitgleich, und die Türen ohne
Widget fielen von 101 auf 95.

Kiste UE29 hing das Cluster-Deck unter das Level-Panel. Die fünf
`cluster.*`-Türen des Beleuchtungs-Kästchens (M18, Kiste 4) — Treppe,
Schwarm, Aufnahme, Überlauf, Pixel — sind zustandslose Rechentüren,
und keine hatte je ein Gesicht gehabt. Zum Level-Panel passen sie, weil
das Panel Szenenobjekte zählt und das Raster stellt, während das
Kästchen zählt, welche von hunderten Lichtern den Schirm wirklich
treffen. Dieses Deck trägt die erste logische Gabe der Serie: `browser`
ist ein Ja/Nein-Feld (die geteilten `voice_janein`-Worte), und alles
andere weist das Deck ab, bevor eine Tür etwas hört — Bereiche und
Ganzzahligkeit bleiben der Türen offene Worte. Die ehrlichen
Kernfakten stehen im Treibtest: Beide Baustufen melden denselben
Treppen-Stempel, nur der Name wechselt zwischen `voll` und `halb` —
ein Kernel, geteilt statt verschwiegen; die Druse in der Mitte drückt
über die Kappe; die Aufnahme listet je Cluster nie mehr als die Kappe;
der Überlauf legt offen, was die Kappe verwirft, statt es zu
verschlucken; und am Mittel-Pixel stutzt die Kappe sichtbar (Bedeckung
weit über dem, was bleibt). Die Paarung ist wieder das gemeinsame
Stempel-Feld. Drei Tests halten die Kiste: die Fünf-Türen-Tabelle gegen
die echte Registry, leere und volle Gaben formfest und der Treibtest
mit den ehrlichen Absagen (`vielleicht` im Ja/Nein-Feld ist Sache des
Decks, `16` für die Schirmbreite und `1.5` für die Lichterzahl sind
der Türen). Die Toolzahl bleibt 410, die Panelzahl 26, jeder Bild-Pin
blieb bitgleich, und die Türen ohne Widget fielen von 95 auf 90.

Kiste UE30 hing das Feld-Deck unter die Meer-Werkbank. Die fünf
`feld.*`-Türen des Strömungsfeld-Kerns (M17, Kiste A) — der
Clipmap-Stapel, Wirbel, Schub, Abfrage und die Parität seriell gegen
den Pool — sind zustandslose Rechentüren, und keine hatte je ein
Gesicht gehabt. Zur Meer-Werkbank passen sie, weil Meer, Wasser und
Schwimmen dasselbe Windfeld anzapfen, dessen Seele diese Türen
rechnen. Das Deck bringt neben den schlichten Zahlen die ersten
gegliederten Gaben der Serie: Paare (`wind`, `kamera`) als `x,z`
gelesen und Tupellisten als `a,b,c`-Zeilen durch `;` getrennt —
Wirbel (`x,z,gamma`), Schübe (`x,z,sx,sz`), Punkte (`x,z`) und
Hindernisse (`x0,z0,x1,z1`); eine Zeile mit zu wenigen oder zu vielen
Zahlen und jeder nicht-numerische Text scheitern im Deck, bevor eine
Tür etwas hört, während Ganzzahligkeit und Hüterbereiche der Türen
offene Worte bleiben. Eine Namensehrlichkeit: Das Wirbelfeld heißt
`wirbel_liste`, damit sein Rahmen-Key nie die Tür `feld.wirbel`
verkörpert. Die Paarung ist wieder das gemeinsame Stempel-Feld. Drei
Tests halten die Kiste: die Fünf-Türen-Tabelle gegen die echte
Registry, leere und volle Gaben formfest (mit leeren Feldern antworten
Stapel und Parität mit ihren Vorgaben, während Wirbel, Schub und
Abfrage offen nach ihrer Pflichtliste fragen) und ein Treibtest durch
die echte Registry — die Parität läuft seriell und über den Pool
bitgleich und trägt für dieselben Gaben dieselbe Spur und denselben
Stempel wie der Stapel (ein Kernel, geteilt statt verschwiegen), ein
Wirbel dreht die Spur, ohne aufzublähen (seine Divergenz fällt), ein
Schub bläht auf (die Divergenz steigt messbar), die Abfrage liest den
Grundwind, und ein Hindernis macht den Punkt fest; samt der ehrlichen
Absagen — krumme `1.5` für die Ebenenzahl, `0` für die Zellenweite,
ein ungerades Paar, eine kurze Tupelzeile und nicht-numerischer Text
in der Liste fängt das Deck oder die Tür ab. Die Toolzahl bleibt 410,
die Panelzahl 26, jeder Bild-Pin blieb bitgleich, und die Türen ohne
Widget fielen von 90 auf 85.

Kiste UE31 hing das Gewässer-Deck unter das Terrain-Panel. Die fünf
`wasser.*`-Türen des Gewässer-Kästchens (M14) — Kurve, Tief, Zellen,
Band, Carve — rechnen und schnitzen am Relief, das das Panel zeigt:
`wasser.carve` senkt dasselbe live Relief über dasselbe Aetzprofil,
durch dieselbe Historie wie der Pinsel des Panels. Die Türen nehmen
ihr Gewässer inline als Dokument, und das Deck baut ihm dies aus
seinen Feldern — Stützpunkte als `x,z;…`-Zeilen, Breite, Tiefe, und
nur zur Autorschaft das Zierrat Fliessen, Spannung, Richtung; der
Kern wird ganz oder gar nicht genommen, halbe Autorschaft wie Zierrat
ohne Leib scheitern im Deck, bevor eine Tür etwas hört, und leere
Felder bleiben Vorgabe der Tür. Eine Namensehrlichkeit: Die Schalter
schreiben in dieselbe Feldkarte, ihre Rahmen-Keys heißen
`wasser/schalter.{gabe}` — kein Deck-Feld verkörpert je eine Tür. Die
Paarung ist wieder das gemeinsame Stempel-Feld. Drei Tests halten die
Kiste: die Fünf-Türen-Tabelle gegen die echte Registry, leere und
volle Gaben formfest (ohne Name wird gar nichts gebaut, die Carve-Tür
wehrt offen, wo kein Relief lebt, und Text in den Zahlenfeldern wie
ungerade Paare und krumme Stützpunktzeilen scheitern im Deck) und ein
Treibtest durch die echte Registry — die Kurve authored und meldet 41
Proben und Viertel-Millimeter-Quant-Länge für den 400-m-Bach, die
Tief-Tür mißt die exakte Distanz zur Polyline (mittig naß auf voller
Sohle, 5 m Abstand trocken), die Zellen indexieren die nassen
Clipmap-Zellen an der 64-m-Kante, das Band bringt seinen Goldstempel
mit 82 Scheiteln und 80 Dreiecken, und zwei Stiche senken das Relief
tiefer, nur damit zwei Rück es auf den unversehrten Grund zurückheben
— derselbe Weg wie der Pinsel des Panels. Die Toolzahl bleibt 410,
die Panelzahl 26, jeder Bild-Pin blieb bitgleich, und die Türen ohne
Widget fielen von 85 auf 80.

Seit M4 ist das Regal um dieselbe Wurzel gewachsen: Panels für Level,
Terrain, Sequenzer, Audio, Verhalten, Navigation, Material, VFX,
Profiler, Stimmen, die Assistentin und das System — jeder Knopf eine
Tür, jede Tür prüfbar (`editor.registry.audit`: 410 Tools / 26 Panels
/ null Probleme, Januar 2027). Der Editor bootet sogar seine eigene Intro:
nennt die Sequenz-Bibliothek des Projekts eine Folge, spielt der
Zwischensequenz-Spieler die ersten Frames — und bleibt sonst stumm.

Rustdoc: [`re_editor`](../../rustdoc/re_editor/index.html).
