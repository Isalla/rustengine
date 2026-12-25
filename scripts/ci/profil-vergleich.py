#!/usr/bin/env python3
"""Sollbild-Vergleich fuer die Werkbank-Matrix (CI wie lokale Kette).

Liest den Registry-Audit-Bericht (JSON, Tuer `editor.registry.audit`)
und vergleicht ihn gegen die Sollbilddatei `profil-sollbild.txt`:

    profil-vergleich.py <profil> <audit.json> [sollbilddatei]

Das Sollbild traegt je Profil die Werkzeugzahl, die Panelzahl und die
erlaubte Problemliste (meist 0). Eine neue Capability-Tuer aendert die
Werkzeugzahl eines Profils — dann ist das Sollbild nachzuziehen, sonst
bleibt der Lauf rot. Das ist Absicht: die Zahl ist der Beweis, dass
dieselbe Tuerfolge auf x86 dasselbe Register bauen wie lokal.

Zusaetzlich gilt fuer Gaeste (Profile mit `+gast`/`+voll`): der
Sandbox-Gast darf im Register nirgends auftauchen — Gaste rechnen, sie
sprechen nie (ADR-0007). Der Name der Gast-Datei (`gast`) ist das
Erkennungszeichen.

Exit 0 = Sollbild getroffen, 1 = Abweichung, 2 = Bedienfehler.
"""
import json
import os
import sys

GRUND = os.path.dirname(os.path.abspath(__file__))


def sollbild(pfad, profil):
    with open(pfad, encoding="utf-8") as quelle:
        for zeile in quelle:
            zeile = zeile.split("#", 1)[0].strip()
            if not zeile:
                continue
            teile = zeile.split()
            if len(teile) != 4:
                raise SystemExit(f"Sollbild-Zeile unbrauchbar: {zeile!r}")
            if teile[0] == profil:
                return int(teile[1]), int(teile[2]), int(teile[3])
    raise SystemExit(
        f"Profil '{profil}' fehlt im Sollbild — Matrix oder Sollbild nachziehen"
    )


def main(argv):
    if len(argv) < 3:
        print(__doc__)
        return 2
    profil, bericht_pfad = argv[1], argv[2]
    bild_pfad = argv[3] if len(argv) > 3 else os.path.join(GRUND, "profil-sollbild.txt")
    with open(bericht_pfad, encoding="utf-8") as quelle:
        bericht = json.load(quelle)
    werkzeuge = bericht["werkzeuge"]
    panels = len(bericht["panels"])
    probleme = len(bericht["probleme"])
    ok = bericht["ok"] is True
    soll_w, soll_p, soll_f = sollbild(bild_pfad, profil)
    fehlerr = []
    if werkzeuge != soll_w:
        fehlerr.append(f"werkzeuge {werkzeuge} statt {soll_w}")
    if panels != soll_p:
        fehlerr.append(f"panels {panels} statt {soll_p}")
    if probleme != soll_f:
        fehlerr.append(f"probleme {probleme} statt {soll_f}")
        for grund in bericht["probleme"][:5]:
            fehlerr.append(f"  - {grund}")
    if not ok:
        fehlerr.append("ok != true")
    if "+gast" in profil or "+voll" in profil:
        with open(bericht_pfad, encoding="utf-8") as quelle:
            treffer = quelle.read().count("gast")
        if treffer:
            fehlerr.append(f"Gast taucht im Register auf ({treffer} Treffer)")
    if fehlerr:
        print(f"ABWEICHUNG [{profil}]: " + "; ".join(fehlerr))
        return 1
    print(
        "SOLLBILD [{p}]: werkzeuge={w} panels={pa} probleme={f} ok=True".format(
            p=profil, w=werkzeuge, pa=panels, f=probleme
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
