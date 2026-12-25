# Absturz-Meldung: ein Sturz, der Spuren hinterlässt

Wenn ein Prozess stirbt, ist der wertvollste Zeuge der Prozess selbst
— vorausgesetzt, er hat Notizen hinterlassen. Die Engine trägt eine
kleine Absturz-Spur (`re-editor`, Modul `absturz`), die aus „es hat
abgestürzt“ macht: „es ist *hier* abgestürzt, bei *diesem*, wegen
*diesem*“.

## Die Spur

`absturz` hält einen rollenden Ring aus 64 Krümeln (etwa eine Sekunde
bei 60 fps). Jeder Krümel trägt eine Nummer und eine Notiz: die
Hauptschleife des Editors setzt pro Rahmen einen (`Rahmen 16.7 ms`),
und jeder Code — Panels, Skripte, Spiele — kann eigene über die Tür
`absturz.notiz` setzen. Der Ring ist reine Laufzeit-Telemetrie: keine
Uhr darin, darum ist die Spur auf ARM und x86 bytegleich, und sie
schreibt niemals Historie.

## Der Haken

`absturz.haken` (opt-in — standardmäßig ist nichts gesetzt) legt
einen Panic-Haken. Bei einem echten Panic schreibt er
`absturz-<epoch>-<pid>.txt` in den gewählten Ordner und reicht dann an
den bisherigen Haken durch. Der Bericht ist reiner Text und liest sich
von oben nach unten:

```
RE1 Absturz-Bericht
Zeit: 1766704123
Meldung: index out of bounds: the len is 3 but the index is 7
Ort: crates/.../sand.rs:412:9
Letzte Spuren (aelteste zuerst):
  #571 Rahmen 16.7 ms
  #572 ebnet die duene
  ...
Rueckverfolgung:
  <std::backtrace::Backtrace — erzwungen, immer da>
```

`absturz.fall` übt denselben Weg ohne Tod: Er baut (und schreibt, wenn
der Haken sitzt) einen Bericht aus der lebenden Spur. So beweist die
Spur in der CI ihr Grün — ein Tor soll nicht sterben müssen, um seine
Arbeit zu zeigen. `absturz.spur` liest den Ring, `absturz.vergess`
leert ihn, `absturz.haken` mit `aus: true` nimmt den Haken wieder ab.

## Was bewusst fehlt

- **Minidumps** — ein echtes `.dmp` braucht eine
  Breakpad/Minidump-Writer-Crate. Das Projekt nimmt keine neuen
  Abhängigkeits-Crates ohne Entscheidung; der Textbericht ist die
  beschlossene Untergrenze. Wieder aufgreifen, wenn das
  Abhängigkeits-Tor öffnet.
- **Harte Abstürze (SIGSEGV, SIGABRT)** — Signale abzufangen heißt
  `unsafe`-Handler in einer undefined Welt; die Doktrin hält das
  draußen. Panics sind die fangbare Hälfte, und die Doku sagt das.
- **`wasm32`** — der Haken lebt nur auf den nativen Zielen.
- **Ross-`.rex`-Spiele** — ausgelieferte Executables sterben auf Ross,
  wo Absturz-Meldung Sache des Betriebssystems ist; diese Spur ist
  der Beweis zur Entwicklungs- und Editor-Zeit.

## Türen

| Tür | Vertrag |
|---|---|
| `absturz.notiz` {notiz} | Krümel anhängen (1..=120 Zeichen), Ring hält 64 |
| `absturz.spur` {} | Ring lesen (ältestes zuerst) + Haken-Zustand |
| `absturz.vergess` {} | Ring leeren (Laufzeit — nie Historie) |
| `absturz.haken` {ordner} / {aus} | Panic-Haken setzen / abnehmen |
| `absturz.fall` {meldung} | Sturz üben; Datei nur, wenn der Haken sitzt |
