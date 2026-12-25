# Paket-Dateisystem (M10)

`crates/re-pack` ist das montierbare, komprimierte Spieldaten-Archiv —
die MPQE/.pak-Idee in einem ehrlichen Dateiformat namens **RPAK1**.
Ein Archiv legt einen ganzen Baum als einzigen Blob ab, mit einer
Seek-Tabelle obendrauf: Loader lesen eine Datei — oder einen
Bytebereich einer Datei — ohne sonst irgendetwas zu entpacken.
Patches sind einfach weitere Archive: ein Mount stapelt sie, das
oberste gewinnt.

Das Crate liefert die Bibliothek und das Werkzeug `re-pack`
(`create|list|extract|verify|patch|delta|falte`).

## Dateiaufbau

```
[ Datenregion ][ Seek-Tabelle ][ Footer (64 B) ]
```

Alle Ganzzahlen little-endian. Keine Zeitstempel irgendwo: derselbe
Baum packt byte-identisch (Paritäts-Doktrin).

### Footer (genau 64 Bytes, am Dateiende)

| Off | Größe | Bedeutung |
|----:|------:|-----------|
| 0   | 8     | Magie `RPAK1\0\0\0` |
| 8   | 4     | Formatversion, aktuell `1` |
| 12  | 4     | `block_size` (klare Bytes je Block; 0 = ein Block pro Datei) |
| 16  | 8     | `entry_count` |
| 24  | 8     | `index_offset` |
| 32  | 8     | `index_len` |
| 40  | 8     | `data_end` (muss `index_offset` sein) |
| 48  | 8     | reserviert, muss 0 sein |
| 56  | 8     | Auffüllung, muss 0 sein |

### Seek-Tabelle-Datensatz (pro Datei, nach Pfad sortiert, byteweise)

| Größe | Feld |
|------:|------|
| 2     | `path_len` (u16) |
| n     | `path` — UTF-8, Schrägstrich-getrennt, relativ, kein führender `/` |
| 1     | `method`: `0` = unkomprimiert, `1` = zstd |
| 1     | Flaggen, reserviert, muss 0 sein |
| 2     | reserviert, muss 0 sein |
| 8     | `size` (klare Bytes; muss der Summe der Blockgrößen gleichen) |
| 4     | `block_count` (≥ 1; eine leere Datei hat einen Block der Größe 0) |
| 12·n  | je Block: `comp` (u64), `plain` (u32) |
| 32    | SHA-256 des kompletten Klartextinhalts |

Die Blockdaten liegen in Tabellenordnung hintereinander in der
Datenregion; der Datenanfang einer Datei ist die aufsummierte
vorangehender `comp`-Werte.

## Leser-Vertrag

`Archive::open` prüft Magie, Version, Footer-Arithmetik
(`index_offset + index_len == len − 64`, `data_end == index_offset`,
reservierte Bytes null), Selbstwiderspruchsfreiheit der Datensätze
(size = Σ Blockgrößen), vollständigen Tabellenverbrauch und die
Sortierung. Ein lügendes Archiv wird beim Öffnen verworfen, nie als
Hinweis vertraut.

Jede Lesung prüft die SHA-256 des zusammengesetzten Inhalts.
`read_range(path, off, len)` entpackt nur die vom Bereich
berührten Blöcke — das ist das Zufallsgriff-Versprechen. Der Leser
ist `ruzstd` (reines Rust, derselbe Decoder wie in `re-io`); der
Schreiber ist `zstd` Stufe 3, einseitig.

## Mounts und Patches

`Mount::open([basis, patch1, patch2])` stapelt Archive; bei
gleichen Pfaden gewinnt das zuletzt montierte. `Mount::extract`
schreibt die sichtbare Vereinigung. Löschungen stecken nicht in
Patches: der Launcher entscheidet die endgültige Dateimenge aus
`buildkit diff`-Manifesten (`docs/buildfarm.de.md`) und montiert
entsprechend.

`re-pack patch <baum> -base <basis.rpak> -o <patch.rpak>` packt nur
Dateien, die neu sind oder deren SHA-256 von der Basis abweicht —
ein Patch trägt keine unveränderte Last.

## Werkzeug

```
re-pack create   <baum> -o <out.rpak> [-stored] [-block <bytes>]
re-pack list     <archiv.rpak>...
re-pack extract  <archiv.rpak>... -o <verzeichnis>
re-pack verify   <archiv.rpak>...          # Exit 1 bei jedem Schaden
re-pack patch    <baum> -base <basis.rpak> -o <patch.rpak> [-stored] [-block <bytes>]
re-pack seal     <archiv.rpak>...          # Seitenwagen-Manifest
re-pack check    <archiv.rpak>...          # Seitenwagen nachprüfen (Exit 1 bei Drift)
re-pack assemble <release.toml> -o <auslage> # Release-Auslage bauen
re-pack doctor   <auslage> [-strict]       # Abnahme-Hygieneprüfung
re-pack update   plan|apply|check <auslage> [-from http://…] [-max <bytes>]  # M24
re-pack kette    pruefe|zeige|weg <kette.jsonl> [-stand <hex>|-auslage <dir>] [-nach <hex>|-version x.y.z]  # M24
```

Mehrere Archive bei `list`/`extract`/`verify` sind ein
Overlay-Stapel (das letzte gewinnt). `-stored` schreibt Methode 0
(Golden-Tests, Kleinstdaten), `-block` setzt die klare Blockgröße
(Standard 1 MiB).

## Zertifizierungs-Helfer & Veröffentlichungs-Pipeline (M10)

Der NDA-Pflichtteil der Konsolen-Zertifizierung (SDK-vorgegebene
TRCs, Kit-Ablieferung) liegt in privaten Repos. Alles, was kein NDA
braucht, landet hier:

**Gesiegelte Pakete.** `re-pack seal` schreibt den Seitenwagen
`<name>.rpak.manifest.jsonl` — eine Datensatzzeile plus Fußzeile,
exakt der Manifest-JSONL-Vertrag aus `docs/buildfarm.de.md`, sodass
`buildkit verify` ihn unverändert akzeptiert (Werkzeugübergreifendes
Tor: Go verifiziert die Rust-Auslagenmanifeste). `re-pack check`
liest den Seitenwagen erneut und verlässt mit 1, wenn das Archiv
gedriftet oder getauscht ist. Der Launcher prüft ein Paket vor dem
Mount; der Mount selbst prüft danach ohnehin Datei für Datei.

**Release-Auslage.** Eine `release.toml` beschreibt den
Auslieferungs-Baum flach:

```toml
name = "unser-spiel"        # klein [a-z0-9.-], Segmente auf . und -
version = "1.4.2-rc.1"      # Semver 2.0, keine führenden Nullen
file = readme.txt -> readme.txt
file = core.rpak -> packages/core.rpak
```

`re-pack assemble` kopiert jede Quelle an ihr Ziel (Ziele müssen
relativ, Schrägstrich-getrennt, ausstiegfrei und ohne Duplikate
sein), siegelt jede `.rpak`, schreibt `release.info`
(`<name> <version>`) und legt `launcher.manifest.jsonl` über den
sichtbaren Dateibestand (nicht das Manifest selbst, nicht die
Seitenwagen). Der Bau ist deterministisch: gleiche Quellen,
byte-identische Auslage.

**Arzt.** `re-pack doctor` prüft die Auslage so, wie der
Abnahmetag prüft: jede Datei muss UTF-8-Text sein außer `.rpak`,
keine Datei darf absolute Baumaschinen-Pfade verraten
(NAS-Laufwerkswurzeln, `nas/`-Projektwurzeln, Unix- oder
Windows-Heimverzeichnisse — die Muster werden zur Laufzeit
zusammengebaut, damit dieses Repository sie nie trägt), Manifeste
müssen dem Leser-Vertrag standhalten, Archive müssen verifizieren.
Befunde erscheinen als `<pfad>: <grund>`; `-strict` verlässt mit 1
bei jedem Befund.

## Update-Seite (M24)

Der Auslieferungs-Kreislauf lebt in `re-pack::update` und ist
Launcher-Seite, nicht Engine-Lauf: die Engine öffnet nur Stapel.
Vier Stücke:

- **Diff als Plan.** `update::diff(alt, neu)` stellt zwei
  Manifest-Stände (gegen die Fußzeile geprüft — ein lügendes
  Manifest ist ein Fehler, nie ein Hinweis) und klassifiziert jede
  Zeile mit denselben drei Worten wie `buildkit diff`:
  hinzugekommen, gelöscht, geändert. Der Plan nennt die zu ladenden
  Bytes — das ist die ehrliche Patch-Größe.
- **Abruf.** `update::hole` spricht HTTP/1.1 mit der
  Standard-Bibliothek (dasselbe Muster wie `re-agent/src/http.rs`):
  nur `http://`, nur gesetzte Endpunkte, kein Chunked-Streaming,
  eine ehrliche Obergrenze. ADR-0004 lässt hier keine andere Wahl —
  Update-Checks, die irgendwohin phonen, sind verboten; die Quelle
  setzt ein Mensch.
- **Lauf.** `update::anwende` holt das Ziel-Manifest
  (`launcher.manifest.jsonl`), diffet gegen den lokalen Stand, lädt
  jede Hinzu-/Geändert-Datei und schreibt sie erst nach gelungener
  SHA-256-Prüfung. Das neue Manifest kommt zuletzt: bricht der Lauf
  fehl, bleibt der alte Stand unangetastet und der Rückfall auf ihn
  ist sauber.
- **Lösch-Semantik.** Was aus dem Ziel-Manifest verschwindet,
  löscht der Lauf aus der Auslage — Patches tragen Löschungen
  bewusst nicht, das Manifest entscheidet. `update::pruefe_auslage`
  prüft den Bestand gegen das Manifest (SHA je Datei),
  `update::pruefe_stapel` wirft denselben Blick in einen
  Mount-Stapel, ohne ihn auszupacken (SHA aus der Seek-Tabelle);
  ein Pfad, den das Manifest nicht mehr kennt, ist dort ein Befund.

Das Werkzeug zeigt es:

```
re-pack update plan  <auslage> -from http://host/pfad   # nur anzeigen
re-pack update apply <auslage> -from http://host/pfad [-deltas]  # laden, prüfen, löschen
re-pack update check <auslage>                          # Auslage gegen ihr Manifest
```

## Binär-Delta (RDIF1, M24)

Die Update-Kette denkt in Datei-Körnung: `geändert` heißt die
ganze neue Datei holen. Bei einem Mesh-Blob von mehreren
Megabytes macht das eine einzige umgezogene Zeile Vertexdaten zu
einem vollen Download — messend zu grob (siehe unten).
`re_pack::delta` ist der feinere Weg. Sein Behälter **RDIF1**
trägt einen festen Kopf und zwei komprimierte Ströme:

| Größe | Feld |
|------:|------|
| 8 | Magie `RDEL1\0\0\0` |
| 8 | Länge der neuen Datei |
| 8 | Länge des Kontroll-Stroms (komprimiert) |
| 8 | Länge des Daten-Stroms (komprimiert) |
| 32 | SHA-256 der Basis-Datei |
| 32 | SHA-256 der Ziel-Datei |

- **Kontroll-Strom.** LEB128-Anweisungen, je ein
  Operations-Byte voran: `0 laenge` holt `laenge` Literal-Bytes
  aus dem Daten-Strom; `1 laenge off` kopiert `laenge` Bytes aus
  der alten Datei ab `off` — und der Daten-Strom trägt dazu die
  *Differenz* auf diese Basis-Bytes, unveränderte Läufe werden zu
  lauter Nullen.
- **Beide Ströme** laufen durch zstd Stufe 3, dieselbe Stufe wie
  die Archiv-Blöcke.
- **Die Treffer** sucht eine Suffix-Tafel über der Basis
  (Präfix-Verdopplung mit stabilen Zähl-Sortierungen —
  Gleichstände lösen ohne Datenvergleich, also ist die Tafel und
  mit ihr das Delta bitgleich, so oft man nachbackt). Gierige
  Deckung: längster Treffer an der jetzigen Stelle, sonst ein
  Literal-Byte mehr.
- **Beide Enden sind geprüft.** `delta::anwende` verwirft eine
  Basis, deren SHA nicht zum Kopf passt, verwirft ein Ergebnis
  dessen SHA nicht passt, und übersteht zerrissene oder lügende
  Ströme als Fehler — ein falsches Delta wird nie ein halbes
  Bild.

Auslieferung als side-by-side-Angebot: Das Delta liegt bei
`<pfad>.rdif` neben der Datei. `update::anwende_deltas` (Werkzeug:
`update apply … -deltas`) versucht es je geänderter Datei gegen
die lokal gehaltene alte Datei und fällt auf die ganze Datei
zurück, sobald das Angebot fehlt, auf einer andern Basis backt
oder beim Falten scheitert — `Lauf::gezogene_bytes` zählt, was
wirklich über die Leitung ging. Das nackte `update::anwende`
kennt kein Delta: die Default-Pfade der Kisten 1–4 bleiben
bitgleich. Ein Delta bindet genau eine Basis; längere Wege gehen
weiter die Kette Schritt für Schritt.
Die Publikationsseite legt die Angebote selbst: `assemble … -vorher
<alte-auslage>` (Bibliothek: `release::lege_delta_angebote`) backt
ein `<pfad>.rdif` neben jede Datei, die es in der vorherigen
Auslage schon gab und die sich geändert hat — neue, unveränderte
und Meta-Dateien bekommen keins, und das Manifest nennt Angebote
bewusst nicht. Der `doctor` prüft am Angebot, was eine Auslage
beweisen kann: Magie, Kopf und die versprochene Ziel-Summe gegen
die Nachbar-Datei.

```
re-pack delta <alt> <neu> -o <out.rdif>   # backen, deterministisch
re-pack falte <alt> <in.rdif> -o <neu>    # anwenden, beide Enden geprüft
```

Die Messung, die diesen Abschnitt verdient, steht selbst unter
Toren: `tests/koernung.rs` mißt auf echten Bytes — ein 2-MB-Blob
mit je einem geänderten Byte alle 20.000 bewegt über die Kette
2.097.152 B, über das Delta 1.018 B; zwei Änderungen in einem
577-KB-Blob: 179 B; 100 KB vor einen 622-KB-Blob gesetzt: 84 %
weniger.

## Versions-Kette (M24)

Welcher Patch auf welchen Stand passt, ist eine Landkarte, kein
Raten, und die Landkarte lebt in `re-pack::kette`: ein Buch aus
JSONL, eine Kante pro Zeile. Jede Kante trägt beide Enden als
Ketten-Hashe — den Manifest-Stand, auf dem sie zieht (`from`), und
den Stand, der danach dasteht (`to`). Die Versions-Nummer ist ein
Schild; zwei Auslagen können dieselbe Number tragen und doch
verschiedene Stände sein, also entscheidet nur die Hash-Klammer.

```
{"patch":"1.1.0","base":"1.0.0","archive":"patches/spiel-1.1.0.rpak","from":"<64 Hex>","to":"<64 Hex>"}
```

`base` ist die Nummer, für die der Patch verkauft wurde; `"*"` heißt
„jede Nummer" — das `from`-Hash entscheidet trotzdem. `kette::weg`
sucht die kürzeste Kantenfolge von Stand zu Stand,
`kette::weg_nach_version` zu dem Stand, den eine Version herstellt.
Mehrere Kanten dürfen dieselbe Version bauen (Gabeln kommen vor):
der kürzeste Weg gewinnt, bei Gleichstand der lexikografisch
kleinere Ziel-Stand, damit die Antwort fest ist. Kein Weg ist ein
Fehler, der die bekannte Landkarte nennt — es gibt keinen stillen
Rückfall auf eine Nummer in der Nähe. `kette::folge` vergleicht Nummern
durch dasselbe Semver-Tor wie die `release.toml`: Vorab-Ausgaben
liegen vor der Veröffentlichung, Build-Metadaten sind gleich.

```
re-pack kette pruefe <kette.jsonl>                                  # Vertragsprüfung
re-pack kette zeige  <kette.jsonl>                                  # die Landkarte als Text
re-pack kette weg    <kette.jsonl> -stand <hex> -version 1.2.0      # Weg auflösen
re-pack kette weg    <kette.jsonl> -auslage <ordner> -nach <hex>    # Stand aus Auslage
```

Herunterladen und Anwenden jedes Wegschritts ist Sache von `update`
(der Abschnitt oben); das Ketten-Buch beantwortet nur, welche Kante
auf dem jetzigen Stand überhaupt zieht.

## Was die Tore festnageln

`crates/re-pack/tests/packagefs.rs`: Goldene Bytes für ein
unkomprimiertes Archiv (Layout-Änderungen rutschen nicht durch),
byte-identisches Doppelpacken, Bereichslesungen über Block- und
Dateiende-Grenzen, Overlay-Vorrang, SHA-Fund bei gedrehtem
Datenbyte, abgewehrte Footer-Manipulation, leere Bäume.

`crates/re-pack/tests/release.rs`: der von Hand aus dem
Vertragstext nachgerechnete Ketten-Hash (sprachneutrales Golden),
ein Manifest-Leser der lügende Fußzeilen und Datensätze verwirft,
Siegeln/Prüfen-Rundgang samt Tausch-Erkennung, deterministische
Auslage deren Datensätze und Fußzeile die Byte-für-Byte-Bäume
treffen, release.toml das falsche Namen, falsches Semver und
aussteigende Ziele abwehrt, und der Arzt der Pfad-Lecks,
Binär-Eindringlinge und manipulierte Manifeste findet.

`crates/re-pack/tests/delta.rs`: der RDIF1-Rundgang durch die
sperrigen Fälle (leere Enden, fremde Daten, umgezogene Läufe),
bitgleiches Nachbacken, verworfene fremde Basis, und eine
Beschädigungs-Prüfung, die immer im Fehler endet — nie in einem
halben Bild; `tests/koernung.rs` nagelt die Körnungs-Messung
selbst auf echten Bytes fest.

Verwandt: [Ross-Export](ross-export.de.md) · [Buildfarm](buildfarm.de.md) · [Console-Portierung](console-porting.de.md)
