# Buildfarm & Launcher-Werkzeuge (M9)

`services/buildkit` ist die Go-Seite von Asset-Buildfarm und
Launcher-Aktualisierung. Es liefert keinen Server, keine Warteschlange
und keine Netzaufrufe — das wäre erfundene Infrastruktur. Es liefert
einen ehrlichen Vertrag, die Manifest-JSONL, den jede Werkzeugseite
(Farm-Planer heute, Rust-Import und Launcher morgen) deterministisch
lesen kann.

## Der Vertrag: Manifest-JSONL

Ein Manifest beschreibt einen Verzeichnisbaum (typisch: der
Projekt-Asset-Cache, Hash → Datei, nach `docs/architecture.de.md` §4).
Es ist UTF-8-JSONL mit LF-Endungen:

1. Eine Datensatzzeile je regulärer Datei, sortiert nach `path`
   (Byteordnung): `{"path":"<rel/pfad>","sha256":"<hex>","size":<bytes>}`
   Die Feldreihenfolge ist Teil des Vertrags. Pfade sind
   schrägstrich-getrennt und relativ zum Baum; nur reguläre Dateien
   sind Einträge.
2. Eine Fußzeile, die sich nach oben verpflichtet:
   `{"kind":"manifest","version":1,"count":<n>,"digest":"<hex>"}`
   `digest` = SHA-256 über jede Datensatzzeile plus je einem LF am
   Ende, in Reihenfolge aneinandergereiht; `count` = Anzahl der
   Datensatzzeilen.

Ein Leser MUSS `count` und `digest` aus den Datensätzen neu bilden und
ein Manifest verwerfen, dessen Fußzeile nicht passt: ein lügendes
Manifest ist ein Fehler, nie ein Hinweis.

## Werkzeuge

```
buildkit manifest <dir> [-o out.jsonl]        # Baum hashen
buildkit verify   <dir> <manifest.jsonl>      # Baum nachprüfen (Exit 1 bei Drift)
buildkit plan     <dir> [-stamp last.jsonl]   # Farm-Plan: überspringen/neu bauen
buildkit diff     <a.jsonl> <b.jsonl>         # Launcher-Update-Liste
```

- `plan` schreibt je Datei eine Zeile `{"path","sha256","size",
  "action"}`, `action` ∈ `skip|rebuild`. Ohne `-stamp` wird alles
  neu gebaut. Gelöschte Dateien fehlen im Plan — die Farm bekommt
  keine Arbeit für sie; Aufräumen kommt aus `diff`.
- `verify` schreibt `{"path","problem"}`-Zeilen
  (`missing|not-a-file|size|sha256`) und geht mit Exit 1, wenn eine
  läuft; eine zusätzliche Datei im Baum ist kein Problem
  (Zugänge sind Plan-/Diff-Sache).
- `diff` schreibt `{"path","change"}`-Zeilen
  (`added|removed|changed`), Unverändertes bleibt stumm.

Alles ist deterministisch: derselbe Baum erzeugt immer byte-identische
Ausgabe, auf jedem Rechner, in jedem Lauf (Paritäts-Doktrin — Spiegel
müssen Schritt für Schritt nachbaubar sein, ein Golden-Test nagelt die
exakten Bytes fest).

## Rollen

- **Buildfarm (Go, später):** ein Arbeiterpool plant mit
  `buildkit plan -stamp last-good.jsonl`, importiert die
  `rebuild`-Zeilen durch die Rust-Importpipeline (der Engine-Kern
  bleibt die Referenz, ADR-0001-Capability-Aufrufe) und schreibt ein
  frisches Manifest als Baubeweis. Der Stempel ist das vorige Manifest
  — keine Datenbank zwischen Prozessen (`docs/architecture.de.md` §4).
- **Launcher (Verbraucher):** vor dem Start `verify` gegen
  Beschädigung oder unvollständige Installation; `diff alt.jsonl
  neu.jsonl` als Update-Liste. Telemetrie, falls je gewünscht, hängt
  JSONL-Zeilen an — gleicher Stil, weiter kein Phone-Home (ADR-0004).

## Tore

`go test ./...` (nur Standardbibliothek, offline, `GOPROXY=off`):
Walk-Reihenfolge, goldene Manifest-Bytes (der Vertrag, festgenagelt),
Verwerfen manipulierter Fußzeilen, alle Drift-Arten der Prüfung,
Plan-Überspringen/-Neubau, Diff-Klassifikation und
Determinismus über Läufe hinweg. Die CI fährt jedes Modul unter
`services/` im Job `go`.
