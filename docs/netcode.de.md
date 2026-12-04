# Netcode — der Leitungsvertrag (M9)

[English](netcode.md) | Deutsch

Der Netzwerkweg von M9 ist ein **dokumentiertes Dateiformat**, keine
Bibliothek: der Go-Dienst `netd` (serverseitiges
Interest-Management) und Rust-Dedicated-Server/-Client sprechen die
unten stehende Byte-Ordnung. Sprachübergreifende Golden-Fixtures
nageln sie fest (ADR-0006): `services/netd/testdata/*.hex` lesen
beide Testsuiten — Go beweist, dass es sie schreibt, Rust, dass es
sie identisch liest und zurückgeschrieben bekommt.

Grundregeln (siehe [ADR-0004](adr/0004-no-telemetry-no-phone-home.md),
[ADR-0006](adr/0006-m9-netcode-transport-stdlib-only.md)):

* Keine Transport-Crates oder -Module: `std::net` in Rust,
  Standardbibliothek in Go, kein TLS/HTTP/WebSocket auf der
  Frame-Ebene.
* Endpunkte nennt immer ein Mensch für diesen Lauf; `netd` bindet
  per Vorgabe `127.0.0.1`.
* Determinismus zuerst: gleiche Werte → gleiche Bytes, gleiche
  Tabellen → gleiche Sichtmengen, unabhängig von Einfüge- oder
  Kartenreihenfolge.

## 1. Primitiven

| Element | Kodierung |
|---|---|
| Ganzzahlen | vorzeichenloser LEB128-Varint |
| Koordinaten, Radius | IEEE-754 double, **Little Endian**, 8 B |
| `team`, Flags | je 1 B |
| Listen | Varint-Anzahl, dann Elemente, **aufsteigend nach ID** |

Ein Decoder muss verwerfen: abgeschnittene Rahmen, Restbytes,
gesetzte reservierte Flag-Bits, nicht aufsteigende oder doppelte
IDs. Mehr als 65 536 Einträge vorzuhalten, bevor die Bytes da sind,
ist verboten (ein Rahmen darf seine Längenfelder nicht in eine
Allokationsbombe verwandeln).

## 2. Schnappschuss-Rahmen `WBN1`

```
"WBN1" | flags u8=0 | tick varint | anzahl varint | entity ×anzahl
```

## 3. Delta-Rahmen `WBD1`

```
"WBD1" | flags u8=0 | tick varint
       | added:   anzahl varint | entity ×anzahl
       | updated: anzahl varint | entity ×anzahl
       | removed: anzahl varint | id varint ×anzahl
```

`updated` wiederholt den vollständigen Eintrag — es gibt kein
Patchen einzelner Felder; einfacher und prüfbar schlägt clever.

### Entity-Datensatz

```
id varint | art varint | team u8 | flags u8 (Bit0 = lebt)
pos 3 × f64le | radius f64le | ebene varint
```

## 4. Interest-Gesetz (serverseitig)

Ein Beobachter (ein Sichtkanal eines Kunden) sieht eine Einheit
genau dann, wenn:

1. **Ebenenmaske:** `entity.ebene & observer.ebenenmaske ≠ 0`
   (Maske `0` sieht nichts — Sicht muss eingetragen werden).
2. **Leben:** tote Einheiten sind verborgen, außer **Geistersicht**
   für die eigene Teamfarbe, wenn `team_vision` an ist.
3. **Distanz:** `Mittelpunktdistanz − entity.radius ≤ observer.range`
   — Ausdehnung zählt: Die Reichweite eines Riesen ist wichtig, sein
   Mittelpunkt darf fern sein.
4. **Klemme:** bleiben mehr als `observer.max` Einheiten übrig,
   gewinnen die nächsten, geordnet nach (Oberflächendistanz, ID);
   `max = 0` bedeutet unbegrenzt.

Die Sichtmenge wird nach ID sortiert ausgeliefert. Das Gitter
(Standardzelle 64 m, passend zur untersten Clipmap-Stufe der Welt)
ist nur eine Optimierung — Brute-Force und Gitter müssen Zug um Zug
übereinstimmen, und ein Go-Tor beweist das auf Zufallstabellen.

## 5. Steuer-Ebene: JSONL

`netd` auf Stdio spricht ein JSON-Objekt pro Zeile (Werkzeuge und
KI-Agenten bedienen ihn genauso — Capability-Doktrin):

Kommandos: `hello`, `entity_add {entity}`, `entity_move {id,pos}`,
`entity_remove {id}`, `observer_add {observer}`,
`observer_remove {id}`, `tick`, `reset`, `state`.

Ereignisse: `hello`, `ok`, `view {observer,tick,visible}`,
`state {entities,observers,tick}`, `error {why}`. Jede Zeile trägt
einen monotonen `seq`. Eine fehlerhafte Zeile beantwortet mit
`error`, der Kanal bleibt offen.

Entity-JSON: `{"id":1,"pos":[x,y,z],"radius":0,"layer":1,"team":0,
"alive":true,"kind":0}`; Beobachter-JSON ergänzt
`"range","layers","team_vision","max"`.

## 6. Frame-Ebene (Schachtel B)

UDP, ein Socket pro Sitzung, längenvorbelegte Rahmen um §2/§3.
Die Schachtel-B-Ergänzung dokumentiert Handshake, Sequenznummern,
Fragment-Zusammensetzung und den Tick-Fächer (Schnappschuss beim
Beitreten, danach Deltas, pro Beobachter nach dem §4-Gesetz
berechnet). Bis dahin spezifiziert diese Datei nur die Ebenen 1–5.
