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

## 6. Frame-Ebene (UDP)

Ein Socket pro Sitzung; Vorgabe-Bind `127.0.0.1`, den Endpunkt nennt
immer ein Mensch (ADR-0004). Jeder Datagramm-Inhalt ist ein Rahmen:

```
"W" "B" | typ u8 | flags u8 | seq varint | ack varint | körper
```

`seq` durchnummeriert die eigene Sende-Richtung; `ack` ist die
höchste lückenlos gehaltene seq der Gegenrichtung. Körper sind die
Rahmen aus §2/§3 oder kleines JSON (hello/move). Ein Datagramm
überschreitet nie **1200 B**; größere Körper werden in Teilstücke mit
derselben seq zerlegt — alle außer dem letzten lassen Flag `1`
(„last") aus, und ein Empfänger, der zu einer neuen seq Stückwerk
öffnet, während noch Teilstücke fehlen, meldet eine **Lücke**.

| typ | name | richtung | körper |
|---|---|---|---|
| 0x01 | hello | kunde → dienst | JSON `{observer, entity?}` (Felder wie §5; `entity` erbittet einen eigenen Avatar an der Beobachterposition) |
| 0x02 | welcome | dienst → kunde | JSON `{session, tick_ms}` — die Sitzungs-ID ist zugleich Beobachter- und Avatar-ID |
| 0x03 | schnappschuss | dienst → kunde | §2-Rahmen, Flag `2` (voll) gesetzt |
| 0x04 | delta | dienst → kunde | §3-Rahmen |
| 0x05 | move | kunde → dienst | JSON `{pos}` — nur der eigene Avatar darf wandern |
| 0x06 / 0x07 | ping / pong | beide | körper wird zurückgespiegelt |
| 0x08 | bye | kunde → dienst | schließt die Sitzung, räumt beobachter & avatar |
| 0x09 | fullreq | kunde → dienst | „meine sicht ist veraltet" — der nächste rahmen ist ein voller schnappschuss |

Ablauf: `hello → welcome | schnappschuss`, danach pro Dienst-Tick ein
Delta (oder Schnappschuss), sobald sich die Sichtmenge des
Beobachters ändert; in einer stillen Welt geht nichts raus.
Verlorene Datagramme werden nicht wiederholt — eine Lücke oder ein
`fullreq` kostet genau einen zusätzlichen Schnappschuss. Ein Kunde,
der 600 Ticks schweigt, fällt. Rahmen, die beim Dekodieren scheitern,
und alles vor dem `hello` werden ohne Antwort verworfen (kein
Reflexionsverstärker).

## 7. Rust-Anschluss

`crates/re-net` spiegelt diesen Vertrag auf Kunden- und Gastgeberseite,
nur mit der Standardbibliothek (ADR-0006 — keine Transport-Crates):
`varint`/`codec` bauen §1–§3 Byte für Byte nach, `frame` spiegelt §6
 samt Teilen und Zusammensetzen, `interest` ist das
BruteForce-Referenzgesetz aus §4, und `host` spiegelt den socketfreien
Sitzungs-Hub. Die Paritäts-Tore spielen die gemeinsamen Golden-Fixtures
unter `services/netd/testdata/` (`snapshot.hex`, `delta.hex`,
`interest.txt`) ab — eine Drift zwischen den Sprachen fällt dort laut
auf.

Die End-zu-End-Tore (`tests/e2e_netd.rs`, `tests/e2e_dedicated.rs`)
treiben einen echten `re_net`-Kunden über UDP gegen einen echten
`netd`-Prozess und gegen den kopflosen `re-dedicated`-Server:
Begrüßungstanz, Bewegungs-Deltas, Ping/Pong, MTU-Aufteilung eines
großen Schnappschusses und die Lücken-Heilung über `fullreq`. Die
`netd`-Tore brauchen `NETD_BIN` (der CI-Job baut ihn vorher); ohne
diese Variable skippen sie sauber — skippen ist nie fälschen.

## 8. Rückspulen (M29 Kiste 1)

Die Latenz versteckt sich vor dem Spieler, die Deterministik bleibt
hinter ihm — das ist die Doktrin von `re_net::rollback`. Das Modul
trägt einen Takt-Raster-Schritt über einen fremden Schritt-Mechanismus
`FnMut(Takt, &[Eingabe], &Z) -> Z`: re-net bleibt crate-frei und
erfindet kein Spiel (ADR-0006). Die Kunde läuft mit
`advance` voraus — je bekanntem Spieler steht dessen letzte bekannte
Eingabe als Schätzung ein, und jeder geschätzte Takt wird gezählt —
und rollt späten Eingaben hinterher: `note` schreitet ab dem Takt der
Eingabe bis zur Spitze nach, mit demselben Mechanismus, also zwingend
derselben Bahn. `confirm` ist der Blick auf den Gastgeber: ein Takt,
dessen Stand nicht stimmt, bekommt den echten und wird aufwärts
nachgespielt; ein Takt jenseits der Spitze versiegelt den Lauf nach
vorn und wirft die alte Geschichte. Das Fenster ist ehrlich:
Korrekturen, die älter sind als `window` Takte, zählen `stale` und
warten auf ein neues Siegel — ein Lauf panikt nie über einer
verjährten Korrektur. Die Wahrheitstafel ist ein `BTreeMap` nach
`(Takt, Spieler)`: sortierte Ordnung statt Hash-Glück, also backt ein
Nachfahren bitgleich (die Determinismus-Doktrin, unangetastet).

Der Eingabe-Strom selbst reitet dieselben Primitive wie §1: ein
Varint-Zähler, dann je Eingabe `Spieler, Takt, Länge, Bits`, vor dem
Kodieren kanonisch nach `(Spieler, Takt)` sortiert — gleiche Mengen
schreiben gleiche Bytes. Die Decoder sind so streng wie der Rest des
Crates: Abschnitt, Reste und Allokationsbomben sind Fehler, nie
Winke.

`tests/rollback.rs` fährt als Beweis-Stoff einen zweidimensionalen
Kugel-Verkehr: ein Gastgeber-Zwilling, der den ganzen Strom ohne
eine Schätzung schreitet, und ein Kunden-Zwilling, der vorausläuft
und zurückspult, müssen an der Spitze bytegleich enden; derselbe
Fahrplan, zweimal gefahren, hinterlässt bitgleiche Stand-Spuren;
verjährte Korrekturen und die Vorwärts-Siegelung haben eigene Tore.

## 9. Nachspiele (RPL1, M29 Kiste 3)

Ein Nachspiel ist der Eingabe-Strom einer Partie und nichts weiter:
Wer eine Aufzeichnung durch denselben Schritt-Mechanismus schickt
wie die Live-Partie (§8), bekommt die Partie zurück — Takt für
Takt, zeichengleich; die Determinismus-Doktrin als Speicherformat.
`re_net::replay` trägt den Behälter **RPL1**: Magie
`RPL1\0\0\0\0`, ein Varint-vorlängiger Spielname, eine
Varint-Taktrate (Anzeige-Metadaten), der Eingabe-Strom in der
Kodierung aus §8 (kanonisch nach `(Spieler, Takt)` sortiert —
gleiche Mengen backen bitgleiche Bytes), und am Ende eine
FNV-1a-Prüfsumme über alles Vorherige. Die Prüfsumme ist
handgemacht und ehrlich: sie fängt Korruption und Riss, nicht
einen entschlossenen Fälscher — eine Unterschrift trägt das
Format nicht.

Die Decoder bleiben so streng wie der Rest des Crates: fremde
Magie, Abschnitte, Reste, lügende Längenfelder, doppelte
`(Spieler, Takt)`-Zeilen und Takt Null sind Fehler, nie Winke.
`replay::fahren` schiebt eine gelesene Folge taktrein durch einen
`Replica`: je Takt erst notieren, dann schreiten — pünktlich wie
beim Gastgeber, ohne Schätzung und ohne Rückspul.

`tests/replay.rs` (6 Tore) nagelt Gold-Bytes fürs Layout fest,
bitgleiches Nachbacken, eine Flip-jedes-Byte- und
Abschnitt-überall-Beschädigungs-Prüfung, die stets im Fehler
enden muss, und den Beweis, dass der aufgezeichnete Strom die
volle Stand-Spur der Live-Partie nachspielt — Takt für Takt,
nicht erst am Ende.

## 10. Wartezimmer (M29 Kiste 2)

`re_net::lobby` ist die Wartezimmer-Mechanik: `erzeugen` öffnet eine
Sitzung (der Erzeuger ist Besitzer und erstes Mitglied), `beitreten`
und `verlassen` bewegen die Spieler, `suchen` legt die offenen
Sitzungen aus — kanonisch sortiert nach `(name, id)`, also backt
derselbe Befehls-Fahrplan bitgleiche Antworten (die
Determinismus-Doktrin, unangetastet). Ein Protokoll nummeriert jede
Stand-Änderung mit monotonem `seq`; abgewiesene Versuche machen es
nicht dreckig. Geht der Besitzer, schließt die Sitzung — eine
Warteschlange ohne Türsteher ist keine.

Sitzungen dürfen einen Schlüssel (`secret`) tragen; ein Beitritt muss
ihn treffen, verglichen in Konstantzeit über den Inhalt. Das ist
eine Türschwelle, keine Verschlüsselung: auf der Leitung steht der
Schlüssel im Klartext. Echte Sitzung-Verschlüsselung braucht Krypto,
und dieses Crate macht Krypto nicht handgemacht und nimmt kein Crate
(ADR-0006) — sie bleibt ehrlicher Rest der Kiste. Die Auslage trägt
nie den Schlüssel, nur ein `privat`-Feld.

Die JSONL-Haut (derselbe Stil wie §5, ein Objekt pro Zeile) zerlegt
`lobby_create`, `lobby_join`, `lobby_leave` und `lobby_list` (mit
`prefix`, `region`, `public_only`, `limit`), und `Lobby::anwenden`
antwortet eine Zeile mit sortierten Schlüsseln, wie `json.Marshal`
sie schreiben würde — Fehler antworten
`{"ereignis":"error","seq":…,"why":…}`, der Strom läuft weiter. Die
Grenzen sind hart: Namen ≤ 64 Bytes, Region ≤ 32, Spieler ≤ 256,
Schlüssel ≤ 64; lügende Felder sind Fehler, nie Winke.

`tests/lobby.rs` (8 Tore) geht den Glücklichweg mit seiner
Protokoll-Spur, nagelt die Abweisungs-Batterie (unbekannt, voll,
doppelt, falscher Schlüssel, Namens- und Mengen-Grenzen), die
kanonische `(name, id)`-Auslage, das Filter- und Cap-Verhalten,
Gold-Antworten als JSONL, die Regel „kein Schlüssel auf die Leitung“
und ein Nachfahren, das bitgleiche Antworten und Protokolle backt.

## 11. Stimm-Mechanik (M29 Kiste 4)

`re_net::voice` ist die Mechanik, die jeder Stimmdienst braucht —
und bewusst kein Codec: Audio-Codecs macht man hier nicht
handgemacht (ADR-0006), also reitet nacktes PCM16 auf der Leitung,
und wer später einen Codec einspielt, tauscht Samples, nicht
Mechanik. Ein `VoiceFrame` ist eine `seq` plus Samples;
`kodieren`/`dekodieren` reiten die crate-eigenen Varinte mit der
üblichen Strenge (Abschnitt, Reste und lügende Längen sind Fehler).

Der Empfänger `Empfang` ist pull-getrieben: der Verbraucher zupft
Frame für Frame heraus — keine Uhr, kein Thread, also backt ein
Nachfahren bitgleich (die Determinismus-Doktrin, unangetastet).
`einlegen` sortiert Zuspäte, Doppelgänger und Fernschüsse an einem
`BTreeMap`-Fenster aus: zu spät zählt `spaet`, ein Doppelgänger im
Puffer zählt `doppel`, ein Sprung übers Fenster zählt `rand`. Eine
fehlende Karte wartet `geduld` Zupfe, dann wird verdeckt — eine
Auslauf-Blende aus dem letzten echten Ton, und der erste echte Ton
danach steigt eingeblendet ein, damit es nicht knackt; zwei
Verdeckungen hintereinander sind Stille. Der Lauf startet an der
kleinsten ankommenden `seq`, ein Strom darf also überall beginnen,
nicht nur bei null. Die Zähler (`gespielt`, `verdeckt`, `spaet`,
`doppel`, `rand`) sind genau das, was ein Tor nagelt.

`tests/voice.rs` (9 Tore) nagelt Gold-Bytes des Drahtes, die strenge
Decoder-Batterie, unblendiges Abspielen in Ordnung,
Wiederhol-Heilung im Fenster mit Geduld, die
Verdeckungs-Einblend-Spur mit genauen Blenden-Werten, die
Verwurf-Zähler, Doppel-Verdeckung als Stille, einen Start bei hoher
`seq` und ein Nachfahren mit bitgleicher Ausgabe-Spur.

## 12. Live-Flächen: Lobby auf der Leitung, Recorder im Gastgeber (M29-Folgeschläge)

Beide Lesetüren aus M29 haben einen Verbraucher bekommen, der im
laufenden Gastgeber lebt — kein neuer Dienst, keine zweite Physik.

**Lobby-Steuerfläche (`TYPE_LOBBY = 0x0A`).** Der Rust-`Host` besitzt
eine `lobby::Lobby`; ein Kunde, der hello gesagt hat, darf die
JSONL-Haut der Kiste 2 über die Rahmen-Ebene reiten: ein
Befehlsobjekt je Rahmenkörper, eine Antwortzeile auf demselben Typ
zurück. Die Antwort ist mit der monotonen `folge` der Lobby gestempelt,
also schmutzen abgewiesene Versuche das Journal nie, und dieselbe
Befehlsfolge in zwei frische Gastgeber backt bitgleiche Antworten
(Tore: `tests/live.rs`). Das ist eine **Rust-Gastgeber-Erweiterung**:
`netd` sendet den Typ nie und ignoriert einen eingehenden still
(unbekannte Typen wurden immer verworfen) — der geteilte Vertrag aus §6
steht unverändert, keine Go-Paritätsbytes bewegen sich.
Lobby-Verkehr vor hello wird nicht bedient — die alte Hausordnung
gilt: *ohne Begrüßung wird nichts bedient*.

**Live-Recorder.** Der Gastgeber schreibt seinen Eingabe-Strom mit:
jede angenommene Avatar-Bewegung bleibt als `(sitzung, takt)` →
Rahmenkörper erhalten; der Takt ist der, den die Bewegung treibt (der
nächste pump fächert sie auf), also beginnen Einträge stets bei 1,
und die letzte Bewegung eines Taktes gewinnt — exakt was die
autoritative Welt tut. `Host::aufnahme` liefert den kanonisch
sortierten Strom, `Host::nachspiel(spiel)` backt ihn als
`RPL1`-Container (Kopf, Eingabe-Zeilen aus §8, FNV-Schwanz) — und
wer diese Aufnahme durch den `rollback::Replica` schickt, bekommt die
Partie Takt für Takt zurück (das Tor spielt zwei Avatare auf die
exakten Endstellen des Gastgebers nach). `re-dedicated --record PFAD`
schreibt die Datei beim Laufende und meldet
`{"event":"ded_record",…}` mit der Bytezahl.

Ehrliche Reste: Die echte Sitzungs-Verschlüsselung wartet weiter auf
eine Krypto-Entscheidung (ADR-0006, §10); der Go-`netd` hat noch
keine Lobby-Befehle auf seinem stdin; der Rückspul-Eingabe-Strom
reitet noch nicht echte `frame`-Pakete rein und raus aus einer
lebenden Sitzung (§8); und eine Aufzeichnung trägt keine
Partieergebnisse — die Melde-Nähte aus M21 sind nicht eingehängt.
