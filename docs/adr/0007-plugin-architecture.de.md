# ADR-0007: Plugin-Architektur — Engine- und Editor-Funktionen als Erweiterungen über einer beständigen Naht

[English](0007-plugin-architecture.md) | Deutsch

- **Status:** Angenommen
- **Datum:** 2026-12-05
- **Entscheider:** Waldemar Friesen (Produkt), RE-Engine-Team
- **Bezug:** [architecture.de.md](../architecture.de.md),
  [ki-integration.de.md](../ki-integration.de.md) (Regel der doppelten
  Adressierbarkeit), [ADR-0001](0001-modular-editor-frontend.de.md)
  (modulares Editor-Frontend), Roadmap M11

## Kontext

M11 zielt auf die funktionale Breite eines UE5-klassen Editors —
Landscape, Sequenzer, VFX, Audio, visuelles Skripting, Profiling —
ausgeliefert als *Plugins* über einer einzigen Capability-Registry,
damit jedes Fenster, das ein Mensch öffnet, auch ein Werkzeug ist, das
ein Agent aufrufen kann. Heute sind die Funktionen direkt in ihre
Crates kompiliert: `register_editor_tools` legt Closure für Closure in
die `CapabilityRegistry`, die Panels wohnen in `re-editor`, und die
Layout-Presets (`LayoutManifest`) binden Panels bereits an
Capability-Namen und können diese Bindungen prüfen
(`validate_against`). Die offene Frage: Wie werden Funktionen zu
Plugins, ohne die Regel der doppelten Adressierbarkeit aufzuweichen —
und ohne eine instabile ABI einzufrieren, bevor es die Breite überhaupt gibt?

## Entscheidung

1. **Eine Naht: `re-plugin`.** Ein kleiner, abhängigkeitsarmer Crate
   definiert die Erweiterungs-API: ein `PluginDescriptor` (Id,
   Version, minimale API-Version, deklarierter Werkzeug-Präfix) und
   ein Registrierungs-Kontext (`PluginHost`), der fünf Docks öffnet —
   Capability-Registry, Panel-Registry, ECS-Schedule, Importer,
   Render-Pässe. Jedes Dock ist ein Trait-Objekt hinter der Naht. Die
   bestehenden Registrierungsfunktionen wandern Zug um Zug in Plugins,
   Verhalten und Leitungsformate bleiben unangetastet.
2. **Die API ist ein Versionsvertrag.** Eine Konstante
   `PLUGIN_API_VERSION` plus deklarierte Mindestversion je Plugin; der
   Gastgeber weist eine Major-Diskrepanz beim Start hart ab — mit
   einer Meldung, die sagt, was zu tun ist — und warnt bei
   Minor-Abweichung. Innen-Crates dürfen sich frei ändern; die Naht
   folgt der Semver-Disziplin.
3. **Statisch zuerst, dynamisch später — zwei Stufen.** Stufe 1
   (Standard): Plugins sind Rust-Crates, statisch in
   Editor/Engine eingebunden und über eine explizite Plugin-Liste
   registriert — null ABI-Risiko, läuft überall, wo die Engine läuft,
   auch auf wasm. Stufe 2 (Opt-in): dynamisches Laden — natives
   `.so`/`.dll` hinter Feature `dynamic` für Heiß-Iteration in der
   Ersten Entwicklung, Wasm für die Sandboxung Dritter; ein
   dynamisches Plugin erhält nur den
   `PluginHost`, niemals Engine-Interna.
4. **Doppelte Adressierbarkeit wird ein maschinengeprüftes Tor.**
   Jedes Panel, das ein Plugin einbringt, muss im Layout-Manifest
   mindestens einen Capability-Namen binden. Ein Registry-Audit
   (`editor.registry.audit`, plus CI-Tor) geht die Panel-Registry und
   alle Presets durch und scheitert, wenn ein Panel keine aufrufbare
   Tür hat oder ein Manifest eine unbekannte Capability nennt. Die
   eigenen Panels der Engine bestehen dasselbe Audit — keine
   Ausnahmen.
5. **Berechtigungen bleiben unangetastet.** Plugin-Werkzeuge laufen
   durch dieselbe Erlaubnis-Einhängung wie eingebaute. Ein Plugin
   registriert Werkzeuge unter eigenem Präfix (`<plugin-id>.*`);
   reservierte Namensräume (`editor.*`, `world.*`) verlangen
   Stufe-1-In-Tree-Code.

## Konsequenzen

- (+) Jeder M11-Breitenpunkt landet als additiver Plugin-Crate; der
  Editor-Kern wächst nicht mehr mit jeder Funktion.
- (+) Das Audit-Tor macht die zentrale Doktrin des Repos zu einem
  Test statt zu Prosa.
- (−) Die Naht ist jetzt Pflegefläche: neue Docks und Schema-Änderungen
  brauchen Überprüfung und eine Versionsanhebung.
- (−) Natives dynamisches Laden ist unsicher per Bauart; darum Opt-in
  und als Werkzeug der Ersten Entwicklung dokumentiert.
  Dritt-Sandboxung ist nur
  Wasm, und Stufe 2 entfällt im Web-Bau (kein dlopen).

## Phasung

Box J landet den Crate `re-plugin` (Naht, Deskriptor, Host-Docks),
wandert die VFX- und Animations-Panels als Stufe-1-Referenz-Plugins um
und liefert `editor.registry.audit` als Werkzeug. Box K landet das
CI-Tor über dem Audit und schließt die Regel „kein Panel ohne Tür“.
Der Skripting-Layer ist separat in
[ADR-0008](0008-scripting-layer.de.md) entschieden.

## Gelandet (2026-12-09)

- Stufe 1 kam mit den Boxen J/K (Naht, In-Tree-Plugins, Audit, CI-Tor).
- Stufe 2 kam als Opt-in-Feature `dynamic`: der Lader
  `re-plugin::dynamic` (zuerst der reine Integer-Versions-Handshake,
  vom Gastgeber gestempelte Stufe, resident bleibende halb geladene
  Bibliotheken), die Türen `plugin.load` / `plugin.list`, der
  `--plugin`-Audit-Kanal und die Beispiel-`cdylib` `re-plugin-hello`.
- Stufe 3 — die Sandkiste für Dritte — kam als Opt-in-Feature `wasm`
  über dieselbe Naht: `re_plugin::wasm` läuft Fremd-Module auf einer
  Wasmtime-Maschine mit Treibstoff-Budget je Anruf, harten Kappen für
  Modulgröße und linearen Speicher und genau einer Host-Brücke (ein
  Protokoll, das der Gastgeber mitliest) — kein Dateisystem, kein
  Netz, keine Uhr. Gäste sind **Rechner, keine Stimmen**: sie melden
  keine Registry-Türen an; die einzige Stimme ist der immer
  angemeldete Türsatz `plugin.wasm.status/list/load/call/unload`
  (Paritäts-Doktrin: ohne Feature sagen sie ehrlich ab). Pfade gehen
  durch das Workspace-Gatter wie `plugin.load`; `--wasm-plugin` füttert
  den Audit-Kanal. Der Gast-Vertrag ist bewusst winzig: `memory`,
  `re_alloc` und `re_run` exportieren und `re_run("__info__", …)` mit
  einer Selbstauskunft beantworten, die den
  Deskriptor-Namenregeln genügt — wer sich nicht ehrlich nennen kann,
  kommt nicht hinein.
