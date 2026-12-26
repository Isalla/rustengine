# Ross-Export — `.rpp`-Install-Pakete und `.rex`-Lasten (re-pack)

Die Engine zielt von Tag 1 an auf das Betriebssystem Ross
(`Projekt/os/ross`, github.com/Isalla/RosS): der Export übernimmt das
Paketformat, das Ross selbst einsetzt. Ross nennt seinen
Install-Container **`.rpp` (Ross Program Package)** — `manifest.toml`
+ Dateien + Signaturblock, Format `RPP1`, auf der Ross-Seite gebaut
von `rossmod::container` und `rossmod::manifest`.

Das ersetzt kein Hausformat: `.rpak` (RPAK1,
[Paket-Dateisystem](packagefs.de.md)) bleibt das montierbare
Spieldaten-Archiv. Das `.rpp` ist das *Install*-Paket darum herum —
eine Ross-Release ist ein `.rpp` mit dem Manifest plus der Auslage aus
`re-pack assemble` (Rpakete, signierte `spiel.rex`, Icon).

## Format-Spiegelung (`re_pack::ross`)

Das Modul spiegelt Ross' Container Byte für Byte (little-endian):

```text
"RPP1" | manifest_len u32 | manifest | n_files u32 |
  [ path_len u16 | path | data_len u32 | data ]* |
  sig_block_len u32 | sig_block
sig_block = key_id_len u16 | key_id | sig
```

Signiert wird alles vor dem Feld `sig_block_len`. Die Kappen sind die
von Ross (1 MiB Manifest, 10 000 Dateien, 4 KiB Signatursatz), die
Pfadregeln ebenso (relatives druckbares ASCII, kein `..`, kein `.`,
kein führendes `/`, ≤ 255 Byte). `inspect` liest streng nach und
verwirft doppelte Pfade; `verify_signature` prüft die Signatur, *bevor*
jemand die Struktur auswertet — Ross hat diese Reihenfolge zur
Sicherheitsentscheidung gemacht, der Export hält sie ein.

## Manifest-Grammatik

Ross' M1-Parser akzeptiert einen strengen, *flachen* TOML-Ausschnitt:
`name`, `version`, `class`, `abi`, optional `capabilities` — keine
`[Sektionen]`, keine unbekannten Schlüssel, keine Doppelungen. Die
Sektionen `[id] [iface] [role] [grant]` aus dem Zielbild (docs/00 §3)
sind künftige Ross-Stufen; sie zu schreiben versiegelte heute ein Bild,
das Ross ablehnt. Darum prüft `Manifest` jedes Feld gegen Ross' exakte
Regeln (umgekehrte Punkt-Notation klein, `x.y.z` ohne führende Nullen,
Capability-Zeichen) und `to_toml` schreibt, was Ross *heute* annimmt.
`manifest_parse` spiegelt dieselbe Grammatik in der Leserichtung. Zwei
ABIs sind bekannt: das Grund-ABI `SUPPORTED_ABI = "ross/1"` (die fünf
flachen Felder) und `ABI_DATEIZWECK = "ross/2"`, das darunter das
Datei-Verzeichnis einführt.

## Datei-Zweck (`ross/2`, Ross M12)

Ross-Stufe M12 (docs/29/30) führte ein signiertes **Datei-Verzeichnis**
ein: jede Datei eines Pakets erklärt im Manifest ihren **Zweck**, und
ein Spiel lädt nach Zweck — nie nach Endung geraten (die §17-Lehre, der
`bild.pdf.rex`-Trick). `re_pack::ross` spiegelt diese ganze Schicht:

* `Dateizweck` spiegelt `rosslib::Dateizweck` (elf Varianten —
  `Einstieg`, `Bibliothek`, `Ressource`, `Modell`, `Shader`,
  `Konfiguration`, `Uebersetzung`, `Icon`, `Lizenz`, `Daten`,
  `Sonstiges`) mit `as_str` / `aus_kennung` / `ist_ausfuehrbar`. Nur die
  bekannte Kleinschreibung parst; sonst `None`, damit ein unbekannter
  Zweck nie still als harmlos gilt.
* `Manifest` wächst um `einstieg: Option<String>` und
  `dateien: Vec<Datei>` (`Datei { pfad, zweck, sha256 }`). `to_toml`
  schreibt die Top-Level-Felder vor den wiederholten `[[datei]]`-Blöcken
  — genau die Ordnung, die Ross' Parser verlangt — und `manifest_parse`
  liest sie zum Fixpunkt zurück. Strenge ABI-Trennung: die Zweck-Felder
  gehören nur zu `ross/2`; ein `ross/1`-Manifest mit ihnen wird
  abgelehnt (`FeldNichtInAbi`), und `ross/2` ohne `einstieg` oder ohne
  jedes `[[datei]]` ebenfalls. Pfade bleiben im Paket (kein `/`, `..`,
  `\`, `//`), sha256 ist 64-stelliger Kleinbuchstaben-Hex, und kein Pfad
  darf zweimal deklariert sein.
* `DateiKatalog::aus_manifest` ist die Laufzeit-Leseansicht:
  `was_ist(pfad)`, `dateien_mit_zweck(zweck)`, `einstieg()`,
  `ist_ausfuehrbar(pfad)`, `alle()`. Sie baut nur aus dem signierten
  Manifest, nie aus dem Dateisystem — darum bleiben nicht deklarierte
  Reste unsichtbar und nie ausführbar. Ein Zweck erteilt kein Recht
  (das bleiben `capabilities` + Konsent); `ist_ausfuehrbar` meldet genau
  den deklarierten `Einstieg` und sonst nichts.
* `pruefe_verzeichnis(manifest, container_pfade)` ist die fail-closed-
  Prüfung über die Manifest-Grenze (M12-2): genau ein `Einstieg`-Eintrag,
  das Feld `einstieg` zeigt auf denselben Pfad, der Pfad ist als echte
  Datei im Container, und Deckung nach beiden Seiten — kein Geisterpfad,
  keine blind mitgeführte Datei. Jeder Verstoß gibt einen `ZweckFehler`
  und lehnt das Paket ab. `ross/1` geht unverändert durch, damit ältere
  Pakete bitgenau weiter funktionieren.

`export` läuft diese Prüfung vor dem Verpacken: ein `ross/2`-Manifest
wird nur geschrieben, wenn sein deklariertes Verzeichnis den
Auslage-Baum exakt deckt.

Der Autoren-Weg: die CLI `re-pack ross` schreibt weiterhin das flache
`ross/1`, und schaltet nur mit einer Deklarationsdatei via `-zwecke
<verzeichnis.toml>` auf `ross/2` um. Diese Datei trägt `einstieg` plus
die `[[datei]]`-Zwecke, geparst von derselben strengen Grammatik wie das
Manifest (`verzeichnis_parse`) — die Zwecke kommen also aus der
Deklaration und werden *nie* aus Dateiendungen geraten; die §17-Regel
gilt auch auf der Kommandozeile. Blinde Dateien und unbekannte Zwecke
lassen den Export fail-closed scheitern. Des Editors Exportpfad benutzt
dieselben Primitiven (`Verzeichnis`/`Manifest::mit_verzeichnis`).


## Verleger-Beglaubigung

`PublisherList` spiegelt Ross' `Verlegerliste`: Schlüssel sind 1..=32 Bytes
druckbares ASCII, Herausgeber-Namen 1..=48 Bytes druckbares ASCII, ein
Doppelschlüssel wird abgelehnt. `publisher(key_id)` liefert einen Namen nur
für einen exakt beglaubigten Schlüssel; ein unbekannter Schlüssel bleibt
`None`. `PublisherVerifier` umhüllt einen anderen `SignatureVerifier`,
prüft zuerst diese Beglaubigung und ruft erst danach das Krypto-Backend
auf. Das gilt für RPP1 und den Engine-REX1-Schweif.

Für die CLI liest `-publishers <datei>` eine bewusst lokale, strenge
Textkonfiguration — kein Feld im Ross-Paket:

```text
key_id<TAB>Herausgeber-Name
```

Pro Zeile steht ein Eintrag; leere Zeilen werden ignoriert, CRLF wird
akzeptiert. Es gibt keine Kommentare, kein Quoting und kein Trimmen: Der
Tabulator ist der einzige Trenner, alle übrigen Zeichen müssen die obigen
Grenzen erfüllen. Die Datei ist eine Engine-seitige Vertrauenskonfiguration
und muss vom Bediener geschützt/authentifiziert werden; sie wird niemals
aus dem zu prüfenden Paket gelesen.

## Krypto-Haken

Wie Ross selbst ist der Container krypto-Backend-frei: `Digester`,
`Signer` und `SignatureVerifier` sind Traits. Ross läuft mit
Platzhalter-Backends bis zur Krypto-Freigabe (docs/08: ed25519 +
BLAKE3); die Engine liefert passende Platzhalter — `Sha256` als
Digest, `DevSigner` gibt den Digest als Signatur zurück. Das ist
*mechanisch echt ohne Vertrauen*: `ross-check` meldet fremde Schlüssel
redlich als „fremd oder offen — die Verlegerliste entscheidet". Mit
`-publishers` prüft `DevEchoVerifier` nur das Echo und
`PublisherVerifier` liefert das Beglaubigungs-Gate; weder das eine noch
das andere macht den Platzhalter zu einer Produktions-Signatur. Der
Produktions-Backend ist ein impl-Block, sobald Ross seine Krypto
einfriert.

## Die `.rex`-Last (Ross §17)

Das `.rpp` ist das Install-Paket — die startbare Datei darin ist
`.rex`: **ELF64 + Signatur**, immer 64-Bit (Ross hat keinen
32-Bit-Loader), und die Endung ist Anzeige und Assoziation, nie
Vertrauensanker (`bild.pdf.rex`-Trick). Das Zielbild definiert das,
Ross' Lader-Code existiert noch nicht — darum baut `re_pack::rex` die
Herstellerseite und bleibt redlich, was eingefroren ist:

* `elf64_pruefen` erzwingt die Startregeln exakt: ELF-Magie, Klasse
  64, little-endian, EV_VERSION 1, `ET_EXEC` oder `ET_DYN` (PIE),
  Maschine x86_64, Programmtabelle im Bild. Eine Last, die Ross nie
  starten könnte, verlässt den Export nicht.
* `signiere` hängt einen Signatursatz an, der die RPP1-Konventionen
  spiegelt (dieselben Kappen, dieselbe Regel „signiert wird alles vor
  dem Satz"), rückwärts lesbar und verlustfrei abtrennbar:

  ```text
  rex = elf | sig | key_id | key_id_len u16 | sig_len u32 | "REX1"
  ```

  Der Digest gilt dem ELF allein. Der Satz sitzt hinter allem — ein
  ELF-Lader mappt über Programm-Header und bemerkt ihn nie; eine
  signierte `.rex` startet bytegleich wie das nackte ELF (mit dem
  Engine-eigenen Binär geprüft, einem x86_64-`ET_DYN`-PIE).
* Die Krypto-Haken sind dieselben Traits wie beim Container — ein
  Produktions-Backend deckt beide Formate ab.

Freeze-Ehrlichkeit: Das `REX1`-Schema ist ein dokumentierter
Engine-Vorschlag, kein Ross-Standard. Wenn Ross seinen Lader
einfriert, tauscht der Schweif die Kleider; Prüflogik und Traits
bleiben.

## Das Werkzeug

```text
re-pack rex sign <elf> -o spiel.rex [-key-id k]
re-pack rex check <spiel.rex>... [-key-id k] [-publishers datei]
re-pack ross <baum> -name game.raider -version 0.1.0 \
        [-o paket.rpp] [-class optional] [-cap display]... [-key-id k]
re-pack ross-check <paket.rpp>... [-key-id k] [-publishers datei]
```

Die volle Ross-Kette: das Spiel bauen (`x86_64-unknown-linux-gnu` ist
das Hauptziel der Engine — sein Ausgang ist ein gültiger
`.rex`-Kandidat), mit `rex sign` besiegeln, als `spiel.rex` in die
`assemble`-Auslage legen, und `ross` wickelt die ganze Auslage in ein
installierbares `.rpp`.

`ross` verpackt einen Baum deterministisch (dieselbe Sortier-Disziplin
wie `.rpak`: kein Zeitstempel, feste Reihenfolge — zwei Läufe sind
bytegleich). `ross-check` liest Struktur und Manifest und meldet den
Signaturstand redlich. Schlüsselkennung ohne `-key-id`: `re-pack-dev`.
Mit `-publishers` nennen beide Prüfbefehle den Herausgeber-Namen aus dem
beglaubigten Schlüssel und weisen einen unbeglaubigten Schlüssel ab, bevor
der Platzhalter-Verifier aufgerufen wird. In diesem ausdrücklichen
Trust-Modus endet der Befehl mit Status 1, wenn eine Signatur ungültig,
unbeglaubigt oder fehlt (nach Prüfung aller übergebenen Dateien). Ohne
`-publishers` bleiben die Befehle reine Informationsmeldungen.

## Abgleich-Beweis

`crates/re-pack/tests/ross.rs` nagelt das Layout an ein von Hand
gebautes `RPP1`-Goldbild (Feldbreiten und -reihenfolge können nicht
fortlaufen), schickt ein gezerrtes Byte durch die Abwehrkette und
prüft die Manifest-Grammatik gegen Ross' Annahme- und
Ablehnungsfälle. Die `ross/2`-Datei-Verzeichnis-Schicht ist ebenso
genagelt: der `to_toml`/`manifest_parse`-Fixpunkt, die strenge
ABI-Trennung (Zweck-Felder unter `ross/1` abgelehnt), der §17-Katalog-
Lesung (eine `.rex`-*Bibliothek* ist nie ausführbar), die fail-closed-
`pruefe_verzeichnis` (Geisterpfad, blinde Datei, mehrdeutiger oder
zwieträchtiger Einstieg) und ein `ross/2`-End-zu-End-Export, dessen
deklarierte Zwecke den Auslage-Baum decken müssen.
`crates/re-pack/tests/rex.rs` tut dasselbe für
`.rex`: Goldbild des Schweifs, die volle Form-Ablehnungskette
(32-Bit, Big-Endian, falsche Version, `ET_REL`, `ET_CORE`, fremde
Maschine, ragende Programmtabelle) und der lebende Rundlauf am
Engine-eigenen Testbinär — ein echtes x86_64-`ET_DYN`-PIE wird
signiert, geprüft und bytegleich wieder entkleidet. Gegen einen
lebenden Ross-Auszug wurden beide Richtungen je einmal verifiziert
(2026-12-20): ein engine-gepacktes `.rpp` (mit signierter
`spiel.rex` darin) lief durch
`rossmod::container::Package::inspect` und `rossmod::manifest::parse`
— angenommen; ein `Package::pack`-Bild von Ross lief durch
`ross::inspect` und `manifest_parse` — angenommen, seine
Toy-Signatur redlich als fremd gemeldet. Dieser Abgleich wohnt in
`.tmp` (er pfad-abhängt vom Ross-Auszug) und ist nicht Teil der CI,
die die Engine allein baut.

## Ehrliche Ränder

Ross' `verify_signature` erwartet *seinen* Digest-Backend; mit dem
Engine-`Sha256` kreuzen sich die Echo-Signaturen nur innerhalb der
Engine-Seite. Ross' Laufzeit-Tor — Signatur + Hash (§15) +
Erststart-Consent (§17) — ist Sache des Betriebssystems; der Export
erzeugt die *Form und die Signatur*, nichts, was den Consent
vorwegnimmt. Der `REX1`-Schweif ist ein Engine-Vorschlag, bis Ross
seinen Lader einfriert (siehe oben). Und die eigene Ausgabedatei eines
Pakets darf nicht im eingepackten Baum liegen — `doctor` wacht über
die Auslage-Hygiene.

Verwandt: [Paket-Dateisystem](packagefs.de.md) ·
[Console-Portierung](console-porting.de.md) ·
[Ross-Anbindung](ross-docking.de.md)
