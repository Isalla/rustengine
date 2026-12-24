//! # re-net — Netcode-Spiegel (M9)
//!
//! Die Rust-Seite des Leitungsvertrags aus `docs/netcode.md`: dieser
//! Crate ist der sprachgetreue Spiegel des Go-Dienstes `netd`
//! (`services/netd`). Keins der Bytes gehört einer Bibliothek — nur
//! `std::net` und Handarbeit, wie ADR-0006 es vorschreibt: kein
//! Transport-Crate, kein TLS/HTTP/WebSocket, Endpunkte nennt immer
//! ein Mensch.
//!
//! ## Paritäts-Doktrin (wie `re-audio` und `re-physics`)
//!
//! * Der Wire-Codec ([`codec`]) und die Rahmen-Ebene ([`frame`]) sind
//!   Byte-für-Byte-Spiegel der Go-Pakete `internal/wire` und
//!   `internal/frame`. Die Goldenen sitzen sprachübergreifend in
//!   `services/netd/testdata/` — Go beweist, dass es sie schreibt,
//!   Rust, dass es sie identisch liest und zurückschreibt.
//! * Das Interest-Gesetz ([`interest`]) ist die Brute-Force-Referenz;
//!   das Go-Gitter muss Zug um Zug dieselben Mengen liefern
//!   (`testdata/interest.txt` hält die Muster fest).
//! * Determinismus: gleiche Werte ⇒ gleiche Bytes, gleiche Tabellen ⇒
//!   gleiche Sichtmengen. Keine Hash-Reihenfolge, keine Zeitgeber in
//!   der Logik.
//!
//! ## Bausteine
//!
//! * [`codec`] — `WBN1`-Schnappschüsse und `WBD1`-Deltas, strenge
//!   Decoder (Abschneiden, Restbytes, ungeordnete IDs,
//!   Allokationsbomben werden verworfen).
//! * [`frame`] — UDP-Rahmenkopf `"WB"|typ|flags|seq|ack|körper`,
//!   Splitter und Assembler mit Lücken-Erkennung.
//! * [`interest`] — das Brute-Force-Referenzgesetz (docs/netcode.md §4).
//! * [`view`] — die Kunden-Seite: wendet Schnappschüsse und Deltas auf
//!   eine sortierte Lokal-Ansicht an (reine Zustands-Maschine).
//! * [`rollback`] — Vorhersage und Rückspulen (M29 Kiste 1): die
//!   Kunde läuft voraus und rollt spätes nach; Zwilling-Läufe enden
//!   bytegleich.
//! * [`replay`] — Nachspiele (M29 Kiste 3): der Eingabe-Strom als
//!   `RPL1`-Container; wer ihn durch denselben Lauf schickt, bekommt
//!   die Partie zeichengleich zurück.
//! * [`lobby`] — Wartezimmer (M29 Kiste 2): Sitzungen finden,
//!   beitreten, verlassen — sortiert, protokolliert, über JSONL
//!   fahrbar; echte Verschlüsselung bleibt ehrlicher Rest.
//! * [`voice`] — Stimm-Mechanik (M29 Kiste 4): `VoiceFrame`-Draht
//!   und pull-getriebener Jitter-Empfänger mit Verdeckungs-Blenden;
//!   Codec und Aufnahme bleiben ehrlicher Rest.
//! * [`host`] — die Gastgeber-Seite (Spiegel des Go-Hubs): Sitzungen,
//!   Interest-Fächer, Delta-Sendungen; socketfrei gebaut, damit Tore
//!   sie ohne Kernel fahren können. `re-dedicated` hängt nur einen
//!   `UdpSocket` und eine Takt-Schleife dran.
//! * `json` / `varint` — die handgemachten Primitive, die den Crate
//!   frei von Fremd-Crates halten (ADR-0006).

pub mod codec;
pub mod frame;
pub mod host;
pub mod interest;
pub mod json;
pub mod lobby;
pub mod replay;
pub mod rollback;
pub mod varint;
pub mod view;
pub mod voice;

pub use codec::{decode_delta, decode_snapshot, encode_delta, encode_snapshot, Delta, Entity};
pub use frame::{Assembler, Frame};
pub use interest::{visible, Observer};
