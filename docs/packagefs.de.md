# Paket-Dateisystem (M10)

`crates/re-pack` ist das montierbare, komprimierte Spieldaten-Archiv —
die MPQE/.pak-Idee in einem ehrlichen Dateiformat namens **RPAK1**.
Ein Archiv legt einen ganzen Baum als einzigen Blob ab, mit einer
Seek-Tabelle obendrauf: Loader lesen eine Datei — oder einen
Bytebereich einer Datei — ohne sonst irgendetwas zu entpacken.
Patches sind einfach weitere Archive: ein Mount stapelt sie, das
oberste gewinnt.

Das Crate liefert die Bibliothek und das Werkzeug `re-pack`
(`create|list|extract|verify|patch`).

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
re-pack create  <baum> -o <out.rpak> [-stored] [-block <bytes>]
re-pack list    <archiv.rpak>...
re-pack extract <archiv.rpak>... -o <verzeichnis>
re-pack verify  <archiv.rpak>...          # Exit 1 bei jedem Schaden
re-pack patch   <baum> -base <basis.rpak> -o <patch.rpak> [-stored] [-block <bytes>]
```

Mehrere Archive bei `list`/`extract`/`verify` sind ein
Overlay-Stapel (das letzte gewinnt). `-stored` schreibt Methode 0
(Golden-Tests, Kleinstdaten), `-block` setzt die klare Blockgröße
(Standard 1 MiB).

## Was die Tore festnageln

`crates/re-pack/tests/packagefs.rs`: Goldene Bytes für ein
unkomprimiertes Archiv (Layout-Änderungen rutschen nicht durch),
byte-identisches Doppelpacken, Bereichslesungen über Block- und
Dateiende-Grenzen, Overlay-Vorrang, SHA-Fund bei gedrehtem
Datenbyte, abgewehrte Footer-Manipulation, leere Bäume.
