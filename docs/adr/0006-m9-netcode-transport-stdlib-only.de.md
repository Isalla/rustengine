# ADR-0006: M9-Spieltransport — nur Standardbibliotheks-Sockets (ändert ADR-0004 Regel 5)

[English](0006-m9-netcode-transport-stdlib-only.md) | Deutsch

- **Status:** Akzeptiert
- **Datum:** 2026-12-04
- **Entscheider:** Waldemar Friesen (Produkt), RE-Engine-Team
- **Bezug:** [ADR-0004](0004-no-telemetry-no-phone-home.md),
  [architecture.md](../architecture.md), [netcode.md](../netcode.md),
  [security.md](../security.md)

## Kontext

M9 bringt den Netcode-Dienst (Go, serverseitiges Interest-Management)
und den Dedicated Server (Rust ohne Renderer). ADR-0004 Regel 5
verlangt vor jedem Transport-Crate in der Abhängigkeitsgraph-Waage
eine ausdrückliche Änderung dieser ADR. Architektur §2 skizziert
Go-Dienste über gRPC/Protobuf; ein frame-orientierter Spieltransport
auf TCP+Protobuf wäre ohnehin das falsche Werkzeug und würde
TLS/HTTP-Stapel in eine Binärdatei ziehen, deren einziges
Netzwerkziel ein von Menschen genannter Server ist.

## Entscheidung

1. **Keine Transport-Crates, in keiner Sprache.** Rust-Client und
   Dedicated Server nutzen `std::net` (UDP für die Frame-Ebene, TCP
   oder Stdio zur Steuerung); der Go-Dienst `netd` ausschließlich die
   Go-Standardbibliothek. `scripts/check-phone-home.sh` prüft den
   Rust-Graphen unverändert weiter; Go erhält einen CI-Job, der mit
   `GOPROXY=off GOTOOLCHAIN=local` baut und testet — der Beweis, dass
   das Modul fürs Übersetzen nie ins Netz greift.
2. **ADR-0004 Regel 1 gilt wortgleich.** Engine-Binärdateien öffnen
   keine Verbindung aus eigenem Antrieb; Endpunkte nennt ein Mensch
   als Schalter oder Konfiguration für diesen Lauf. `netd` bindet
   per Vorgabe `127.0.0.1` und verlässt den Loopback nur auf Ansage.
3. **Der Leitungsvertrag ist ein dokumentiertes Dateiformat, kein
   Bibliotheks-Import.** Schnappschuss- und Delta-Kodierung stehen
   Byte für Byte in [netcode.md](../netcode.md) und werden durch
   sprachübergreifende Golden-Fixtures festgenagelt (Go kodiert, Rust
   dekodiert und rückkodiert; beide Testsuiten lesen dieselben
   eingecheckten Fixtures). Kein Protobuf, keine Codegenerierung,
   keine Abhängigkeit.
4. **gRPC bleibt zurückgestellt.** Die Architektur-Skizze gilt für
   Verwaltungs-Ebenen gehosteter Dienste; M9 braucht keine davon.
   Kommt eine echte Hosted-Fleet, führt eine weitere ADR gRPC für
   diese Ebene ein — nie für die Frame-Ebene.

## Folgen

- Die Abhängigkeitsfreiheits-Doktrin, die schon `re-audio` und die
  Editor-Kerne trägt, gilt nun auch für den Netzweg: der Client
  spielt mit gezogenem Kabel gegen einen lokalen Server.
- Das Interest-Gesetz ist reines Go (`services/netd/internal/
  interest`) mit CPU-Gegenstücken in Rust-Fixtures; Parität ist ein
  Test, kein Versprechen.
- Die CI wächst um einen `go test`-Job für `services/...`; die
  Tore-Hardware fährt dieselben Tore offline.
