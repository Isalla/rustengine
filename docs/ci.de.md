# CI — welches Tor wo läuft

Die Engine hat zwei Übungsplätze. GitHub Actions ist der schnelle,
wegwerfbare: Er beweist, dass Code baut, Tests grün sind und das
Register in jedem Merkmalsprofil die Wahrheit sagt — auf sauberem
x86. Der lokale Build-Rechner ist der langsame, zustandsbehaftete: Er
beweist das, was kein Runner kann — bytegenaue Bilder, die
Idle-Rahmen, ARM-Parität, GPU-Türen am echten Treiber.

Die Werkbank-Kiste (Roadmap) hat die Profil-Kombis und die Audit-Serie
aus der lokalen Pi-Endkette in parallele GitHub-Jobs geholt: dieselben
Tore, dieselben Zahlen, auf x86 bewiesen. Die Kette ist damit auf die
Hardware-Beweise geschrumpft.

## GitHub-Jobs (`.github/workflows/ci.yml`)

| Job | Tor |
|---|---|
| `test` | Workspace-Bau + Tests, warnungsfreies Rustdoc, Registry-Audit im Standardprofil, Headless-Bau des Backends, Phone-Home-Prüfung (ADR-0004) |
| `profile-tests` | `cargo test -p re-editor --lib` in fünf Merkmalsprofilen (Standard, `sound`, `dynamic`, `wasm`, `dynamic,wasm`), dazu der Release-Bau der vier Profile, die die Kette ausliefert |
| `registry-audits` | die Audit-Serie: dieselben acht Profile, verglichen mit dem Sollbild; die Varianten mit `+gast` beweisen zusätzlich, dass die Wasm-Sandkiste nicht spricht (ADR-0007) |
| `windows` | das zweite Betriebssystem: Workspace-Bau + Tests auf MSVC, und das Audit gegen dasselbe Sollbild — der Winit-Pfad ist ein stehendes Tor, keine Dorf-Weisheit |
| `lauf-budgets` | die Lauf-Budgets: vier CPU-Laende (Rauschfeld, Relief, Nav-A*, Sequenzer) gegen `scripts/ci/lauf-sollbild.txt` — eine Verlangsamung reißt ein Tor, statt mitzulaufen ([docs/perf.de.md](perf.de.md)) |
| `go` | gofmt + `go vet`/`go test` mit `GOPROXY=off` — jedes Go-Modul bleibt stdlib-only (ADR-0006) |
| `e2e-netcode` | echtes `netd` gegen echte Rust-Clients |

## Das zweite Betriebssystem

Der Windows-Job läuft, was der Code von sich behauptet: Der
Winit-Fensterpfad ist plattformübergreifend, das evdev-Gamepad-Modul
ist Linux-gedeckt, der Symlink-Weigerungs-Test ist `cfg(unix)`, und
die Netcode-End-to-End-Suiten überspringen sich ohne `NETD_BIN`
selbst. Tür-Registrierung ist nirgends betriebssystemabhängig — das
Audit muss auf MSVC dasselbe Sollbild treffen wie auf Linux; wenn es
je abweicht, hat das Tor just einen echten Fehler gefunden. Der
Audit-Schritt erzwingt `shell: bash`, weil das `>` von PowerShell
UTF-16 schreiben würde und der Vergleich UTF-8 liest.

Wie die Profil-Matrix ist dieser Job nach dem Wort des Codes
geschrieben, nicht nach einem lokalen Lauf (es gibt keinen lokalen
Windows-Rechner): Er beweist sich mit dem nächsten Push, und ein
ehrliches erstes Rot verengt seinen Umfang, statt das Sollbild zum
Lügen zu erziehen.

## Das Sollbild

`scripts/ci/profil-sollbild.txt` nennt je Audit-Profil die erwartete
Werkzeugzahl, Panelzahl und Problemliste.
`scripts/ci/profil-vergleich.py` liest einen Audit-Bericht
(`--registry-audit`, Tür `editor.registry.audit`) und bricht bei jeder
Abweichung ab.

Eine neue Capability-Tür **soll** dieses Tor rot machen, bis die Zahl
nachgezogen ist. Genau das ist der Sinn: Die Zahl ist der Beweis, dass
die Tür auch auf x86 angekommen ist — und sie zu vergessen heißt, dass
niemand nachgesehen hat. Die Abstände bleiben ehrlich: Die Doktrin der
Kette ist, dass sich die Profile um feste Beträge unterscheiden
(`dynamic` bringt eigene Türen mit, `sound` keine, ein Wasm-Gast keine,
weil Gaste nie sprechen).

`scripts/ci/gast.wat` ist der Sandkasten-Gast, den das Audit durch
`--wasm-plugin` bekommt. Er liegt im Repo, damit CI und lokale Kette
denselben Gast fahren und nicht je eine Scratch-Datei des Rechners.

Testzahlen stehen bewusst **nicht** im Sollbild. Die Lib-Tests jedes
Profils müssen einfach grün sein — das ist schon das Tor. Feste Zahlen
zu pinsen würde eine Zahl zum Nachjagen bei jedem neuen Test
hinzufügen, ohne etwas zu beweisen, das der Lauf nicht selbst beweist.
Die treuen Abstände bleiben in den Laufprotokollen sichtbar: `dynamic`
trägt vier Extra-Lib-Tests, `wasm` zwei, zusammen sechs.

## Was lokal bleibt

- **Idle-md5 und die Headless-Bild-Pins** — bis auf das Byte
  deterministisch, aber an einen Rasteriser-Bau gebunden (hier: der
  Selbstbau-llvmpipe-Prefix). Ein Runner würde anders rendern und ohne
  Anlass schreien. Seit 2026-12-26 tragen sie auch ein Lauf-Budget:
  das lokale Tor `scripts/ci/bild-tore.sh` misst die vier Schüsse
  gegen denselben Kalibrierungs-Zirkel wie das CPU-Tor
  (`scripts/ci/bild-sollbild.txt`) — erst der Stempel, dann die Zeit.
- **GPU-Türen am echten Treiber** — die Vulkan-Beweise der
  Stabilitätsphase brauchen Hardware, keinen Software-Rasteriser.
- **ARM-Paritäts-Zwillingsläufe** — der ganze Grund, dass es den Pi
  noch gibt.
- **Lange Ketten und Release-Zeitmessungen** — Kettenminuten sind eine
  Doktrin-Kostenfrage; ausgegeben wird sie nur, wo der Beweis sitzt.

Die lokalen Ketten-Skripte liegen in der Werkstatt (`kette_*.sh`) und
sind bewusst keine CI: Sie warten auf eine ruhige Maschine, verankern
eigene Arbeitsverzeichnisse und brechen ab, statt zu raten.
