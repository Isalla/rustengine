# ADR-0008: Skripting-Ebene — Lua auf der Capability-Naht, nie daneben

- Status: Angenommen
- Datum: 2026-12-05
- Verwandt: [ADR-0001](0001-modular-editor-frontend.md),
  [ADR-0007](0007-plugin-architecture.md)

## Kontext

M11 hat eine Skripting-Ebene versprochen — „für Spiellogik und
Editor-Automatisierung, ebenso als Werkzeuge exponiert“. Seit ADR-0007
hat der Editor genau eine Erweiterungs-Naht, und seit dem Audit-Tor ist
die Regel der doppelten Adressierbarkeit maschinengeprüft. Eine
Skripting-Ebene hat damit exakt einen ehrlichen Platz: **auf der
Capability-Registry**, derselbe Eingang wie für UI, Agentin und MCP.
Alles, was die Registry umgeht — eine zweite API-Fläche, direkter
Weltzugriff, „Bequemlichkeits“-Globale — würde den Drift wiederaufleben
lassen, den ADR-0001 und ADR-0007 abgeschafft haben.

Der Layer beantwortet vier offene Fragen:

1. Sprache: Lua (bewährt in Engines), eine Rust-gebürtige Einbettung
   (z. B. rhai) oder JavaScript — MIT-tauglich lizenziert und headless
   baubar (die headlose CI hat kein Display).
2. Reichweite: Was darf ein Skript anfassen, und wem vertraut es?
3. Ende: Ein Panel darf den Editor nie aufhängen.
4. Verhältnis zu Plugins (ADR-0007): Sind Skripte Plugins?

## Entscheidung

1. **Lua über `mlua` (vendierter Lua 5.4).** Ausgereift, winzig, MIT,
   und die in Engines erprobte Sprache der Editor-Automatisierung.
   `mlua` baut aus Quellen headless (C-VM, keine Systempakete), damit
   die headlosen CI-Tore erhalten bleiben. Rust-Hot-Load bleibt, wo
   ADR-0007 es verortet: Stufe-2-dynamische Plugins, keine
   Skriptingsprache. JavaScript ist einstweilen verworfen — schwerer,
   und es würde zu Web-Laufzeit-Gelüsten verführen, bevor die
   Web-Meilensteine sie brauchen.

2. **Skripte sind keine Plugins.** Ein Plugin erweitert die Engine
   (Docks, Deskriptoren, Stufenregeln); ein Skript *benutzt* die Engine
   — heute Editor-Makro, später Spiellogik. Die Skripting-Funktion
   erscheint **als Stufe-1-Plugin** (`re-script`, Präfix `script.`)
   über die bestehende Naht und unterwirft sich damit demselben Audit
   wie jedes Panel und jedes Werkzeug.

3. **Die eine Tür: `editor.call`.** Die VM kennt keine
   Engine-Eingeweide. Ein Skript erhält genau einen Griff —
   `editor.call(werkzeug, tabelle)` reicht den Aufruf an
   `CapabilityRegistry::call` durch (JSON hinein, JSON heraus), dazu
   `editor.log` und Auskunft nur lesend (`editor.tools()`). Stapel-Undo,
   Agentenzugriff und das Audit gelten für Skripte von selbst, weil
   es schlicht nichts anderes anzurufen gibt.

4. **Vertrauender Autor, begrenzte Laufzeit.** Editor-Skripte sind
   Nutzerinhalt (wie Szenendateien), kein feindlicher Drittcode — aber
   jeder Lauf endet trotzdem: Luas Debug-Hook bricht das Skript nach
   einem Schritt-Budget ab (Timeouts, Endlosschleifen), und die
   geöffneten Bibliotheken sind ein abgespeckter Sockel (kein `os`,
   kein `io`, kein Laden von C-Modulen). Die Sandbox-Frage für
   fremden Code bleibt beim dynamischen Zweig aus ADR-0007 (Wasm), wo
   Drittcode tatsächlich ankommt.

5. **Zwei Werkzeuge, mehr nicht.** `script.run` (Code im Text,
   sofortige Rückmeldung für Konsole und Agentin) und
   `script.run_file` (Pfad relativ zum Projektarbeitsverzeichnis —
   Skripte sind Projektdateien, vom Nutzer versioniert, von der
   Agentin nachspielbar). Beide über die Naht angemeldet wie jedes
   andere Capability.

6. **Spiellogik später, dieselbe VM.** Skripting zur Laufzeit
   (Entitätsverhalten in ausgelieferten Spielen) nutzt den
   Crate `re-script` hinter einer Laufzeit-Gastgeber-Implementierung
   weiter; das ist ein eigener Meilenstein und braucht keine zweite
   Sprachentscheidung.

## Folgerungen

* Eine Abhängigkeit wächst: `mlua` (vendierter Lua 5.4, MIT). Kein
  System-Lua, keine Paketinstallation — die VM baut im Baum.
* `re-script` hängt nur an `re-agent` (Registry-Typen); der Editor
  stellt eine kleine Gastgeber-Eigenschaft bereit. Der Crate bleibt
  headless testbar.
* Das Audit deckt die neuen Werkzeuge bereits ab: ein `script.`-Panel
  oder -Werkzeug ohne Tür kann nicht landen.
* Von Agentinnen geschriebene Automatisierung und vom Menschen
  geschriebene Makros wachsen zusammen: Beide senden dieselben
  Capability-Aufrufe, darum kann die Agentin ein Nutzer-Skript lesen,
  ausbessern und nachspielen.
* Die Web-Bauten bleiben unberührt — `re-script` ist editorseitig,
  kein wasm-Ziel.

## Phasung

Box L landet den Crate `re-script` (VM, Gastgeber-Eigenschaft,
Schritt-Budget, Bibliothekssockel) mit `script.run` und
`script.run_file` als Stufe-1-Naht-Plugin, dazu die Einheits-Tore:
Capability-Umlauf durch `editor.call`, Schleifen-Abbruch, fehlendes
`os`/`io`, doppelte Anmeldung. Eine Komfort-Konsole (letzten Lauf neu
starten) und der Laufzeit-Gastgeber für die Spiellogik sind bewusst
spätere Meilensteine.
