# Ross-Anbindung — Mitgabe an Engine & Engine-KI

Status: **Design-Vorlauf, noch keine Implementierung.** Ross (das OS,
`/home/artak/Projekt/os/ross`, Spec v14 §22) wird einen System-KI-Dienst
(`ai.inference`) mit zwei Andockformen haben. Dieses Dokument sagt der
RustEngine (und jeder KI, die an ihr arbeitet), was das **heute schon für den
Code bedeutet** — damit die Kopplung später ohne Umbau funktioniert.

## Der Vertrag in Kurzform

1. **Ein Vertrag, zwei Formen.** Ross' `ai.inference` bietet:
   - einen **OpenAI-kompatiblen Loopback-Endpunkt** (wie `llama-server` heute), und
   - einen **Ross-nativen Broker-Socket** (mit Peer-Identität, Quota, Log).
   bestehender `re-agent`-Code spricht ohnehin OpenAI-kompatible Semantik.
2. **Standard = `system`.** Ein Engine-Spiel auf Ross nutzt per Voreinstellung
   das Modell des Nutzers — kein Modell-Management, keine API-Keys, kein
   Download. Ein eigenes Backend ist erlaubt, aber dann explizit konfiguriert
   und auf eigener Quota.
3. **Andocken ≠ Rechte.** Über den Endpunkt fließt nur Inferenz. Keine
   Dateisystem-, Netzwerk- oder Systemrechte „mitgeliehen“ — wer welche
   Capability hat, entscheidet der Broker pro Identität.

## Was die Engine HEUTE schon richtig macht (nicht ändern!)

- Provider-Trait in `re-agent` (`Ollama` / `LlamaCpp` / `OpenAiCompatible` /
  `Anthropic`): genau diese Abstraktion ist die Andockstelle. Neue Backends
  heißen später hier, nicht im Agent-Loop.
- Keys nur als **Env-Var-Name** in `ProviderConfig` — auf Ross gibt es dann
  schlicht **keinen Key**, der Provider heißt „system“ und findet seinen
  Endpunkt selbst.
- `re-agent`-`mcp_bridge` bleibt der Notfallpfad; die Ross-Kopplung ersetzt
  ihn nicht, sie ergänzt ihn.

## Was die Engine beim Schreiben von KI-Code BEACHTEN soll

- **Capabilities, keine Modellnamen.** Spiel- und Engine-Code fragt
  „klein/local/tts/embedding“-artige Fähigkeiten nach (Trait-Semantik),
  nie „Modell XY v3“. Modellwechsel des Nutzers dürfen nichts brechen.
- **KI-Antwort = Daten, niemals Befehl.** Wie bei Texturen/Netzwerk-Bytes:
  Inhalt wird nicht ausgeführt, Tools werden nur über die freigegebene
  Capability-Registry gerufen.
- **Latenz realistisch einplanen.** Bis Ross M5 (`gpu.compute`) erreicht ist,
  ist der System-Endpunkt CPU-only: gut für Dialog/Assistent, nicht für
  Echtzeit-Streaming pro Frame. Engine-APIs sollten Inferenz deshalb asynchron
  und abbrechbar halten (heute schon gute Praxis — festhalten).
- **Keine Modell-Dateien im Spiel.** Spiele verweisen auf Capabilities; das
  System lädt. Ein GGUF im Spiel-Paket wäre auf Ross ein Anti-Pattern
  (doppelter RAM/VRAM, kein zentrales Update).

## Andock-Mechanismus (Engine-Seite gelandet, OS-Seite offen)

- **Engine-Seite — fertig.** `re-agent` hat ein `ProviderKind::System`, das
  am OpenAI-kompatiblen Endpunkt andockt (`/v1/chat/completions`, für
  Sprache `/v1/audio/*`) — **ohne Key**. `ProviderConfig::system()` liest
  `ROSS_AI_BASE_URL` (sonst Loopback-Default) und `ROSS_AI_MODEL` (sonst
  wählt das System das Modell des Nutzers). Es ist eine dünne Alias-Route zum
  `OpenAiCompatible`-Transport, bleibt also an der Provider-Abstraktion und
  nicht im Agent-Loop. Des Editors Provider-Tür nimmt `system`/`ross` an.
- **Noch offen:** die Broker-Socket-Form (Peer-Identität, Quota, Log) und ein
  konfigurationsfreier Editor-Boot, der `base_url`/`model` leer lässt und
  `ai.inference` vom System auflösen lässt. Bis dahin nimmt die Tür eine
  ausdrückliche URL.
- Auf Linux unverändert: `LlamaCpp`/`Ollama` zeigen auf localhost-Dienste.
  Derselbe Spiel-Code läuft auf beiden Systemen — ein Spiel fragt die
  Capability ab, nie einen Modellnamen.

## Sprache & Screenreader (dieselbe Schiene, Ross-Spec §22.3)

- **Sprachbefehle mappen auf die Capability-Registry.** Der Aktionsraum der
  Engine existiert bereits als `ToolSpec`-Namen — eine Sprachschicht braucht
  nur „gehörter Satz -> Werkzeug + Argumente". Keine zweite Befehlstabelle
  bauen; die Registry bleibt die eine Wahrheit (Maus/Tastatur/Sprache/
  Controller treffen dieselben Aktionen).
- **STT/TTS kommen später vom System** (andocken), Modelldateien gehören in
  keine Spiele. Sprachpipeline asynchron und abbrechbar halten.
- **A11y-Baum: einmal veröffentlichen, doppelt ernten.** AccessKit im
  `re-editor` macht den Editor auf Linux **heute schon für Orca lesbar** —
  und auf Ross speist derselbe Baum den System-Screenreader. Custom-Renderer
  veröffentlichen den Baum nicht automatisch; das ist die Voraussetzung für
  „geschenkten" Screenreader, kein Nice-to-have.

Referenz: Ross-Spec `os/ross/docs/00-zielbild-de.md` §22 (und `-en`);
Repo: https://github.com/Isalla/RosS
