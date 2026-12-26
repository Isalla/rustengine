#!/usr/bin/env bash
# Bild-Tor (lokale Kette): die vier Bild-Tabus tragen ein Lauf-Budget.
#
# Die CPU-Haelfe der Lauf-Budgets laeuft als CI-Job `perf-budgets`
# (perflauf gegen scripts/ci/lauf-sollbild.txt). Der Bildpfad haengt am
# Rasteriser und bleibt darum in der lokalen Kette (docs/ci.md): dieses
# Tor baut die debug-Binaeren, misst jeden Schuss best-of-drei gegen
# denselben Kalibrierungs-Zirkel wie das CPU-Tor und prueft zuerst den
# Stempel — ein Bewegtbild ist ein Befund, kein Nachziehen.
#
# Gebrauch:  scripts/ci/bild-tore.sh [arbeitsverzeichnis]
#            RUST_ENV=<pfad/zu/env.sh>   (Standard: die Rust-Kette unter
#            $HOME/Projekt/.share/toolchain/rust — nur holen, nichts installieren)
#
# Exit 0 = alle vier Zeilen gruen; Exit 1 = Abweichung (Stempel oder Riss).
set -u

REPO=$(cd "$(dirname "$0")/../.." && pwd)
cd "$REPO" || exit 1
WERK="${1:-}"
if [ -z "$WERK" ]; then WERK=$(mktemp -d); fi
mkdir -p "$WERK"

UMGEBUNG="${RUST_ENV:-$HOME/Projekt/.share/toolchain/rust/env.sh}"
if [ -f "$UMGEBUNG" ]; then
  # shellcheck disable=SC1090
  source "$UMGEBUNG"
fi

cargo build -q -p re-editor --bin re-editor --bin perflauf -j 6 || { echo "BAU-FEHLER"; exit 1; }
B=target/debug/re-editor

# Kalibrierung: derselbe Zirkel wie das CPU-Tor (erste BERICHT-Zeile).
KAL=$(target/debug/perflauf 2>/dev/null | grep -o 'kal=[0-9.]*' | head -1 | cut -d= -f2)
if [ -z "$KAL" ]; then echo "KEINE KALIBRIERUNG — perflauf lief nicht"; exit 1; fi
echo "kalibrierung=${KAL} ms · werk=$WERK"

FEHLER=0
SOLL="${2:-scripts/ci/bild-sollbild.txt}"
while read -r name stempel grenze; do
  case "$name" in ''|'#'*|name) continue ;; esac
  case "$name" in
    idle)     set -- --ui-png "$WERK/$name.png" 1280 720 ;;
    baseline) set -- --headless 1 "$WERK/$name.png" "$WERK/zellen_$name" ;;
    meer)     set -- --headless 1 "$WERK/$name.png" "$WERK/zellen_$name" --meer 8 --meer-hoehe 64 ;;
    schaum)   set -- --headless 1 "$WERK/$name.png" "$WERK/zellen_$name" --meer 8 --meer-hoehe 64 --meer-schaum ;;
    *) echo "  $name: UNBEKANNTES BILD"; FEHLER=$((FEHLER+1)); continue ;;
  esac
  best=-1
  for lauf in 1 2 3; do
    t0=$(date +%s%N)
    if ! "$B" "$@" > "$WERK/log_$name.txt" 2>&1; then
      echo "  $name: SCHUSS FEHLGESCHLAGEN (log: $WERK/log_$name.txt)"
      best=-1; break
    fi
    ms=$(( ($(date +%s%N) - t0) / 1000000 ))
    if [ "$best" -lt 0 ] || [ "$ms" -lt "$best" ]; then best=$ms; fi
  done
  [ "$best" -lt 0 ] && { FEHLER=$((FEHLER+1)); continue; }
  if [ ! -f "$WERK/$name.png" ]; then
    echo "  $name: KEIN BILD geschrieben"; FEHLER=$((FEHLER+1)); continue
  fi
  md5=$(md5sum "$WERK/$name.png" | awk '{print $1}')
  # LC_ALL=C: die Zahl muss in jedem Locale mit Punkt gelesen werden,
  # sonst wird aus "0,82" eine Null und das Tor winkt alles durch.
  ratio=$(LC_ALL=C awk -v b="$best" -v k="$KAL" 'BEGIN{printf "%.4f", b/k}')
  if [ "$md5" != "$stempel" ]; then
    echo "  $name: STEMPEL ABWEICHEND md5=$md5 statt $stempel"
    FEHLER=$((FEHLER+1)); continue
  fi
  if LC_ALL=C awk -v r="$ratio" -v g="$grenze" 'BEGIN{exit !(r<=g)}'; then
    echo "  $name: SOLLBILD stempel ok ratio=$ratio grenze=$grenze ms=$best"
  else
    echo "  $name: ABWEICHUNG ratio=$ratio statt <= $grenze (ms=$best)"
    FEHLER=$((FEHLER+1))
  fi
done < "$SOLL"

if [ "$FEHLER" = "0" ]; then
  echo "BILD-TOR GRUEN — vier Stempel bitgleich, vier Budgete gehalten"
  exit 0
fi
echo "BILD-TOR ROT — $FEHLER Abweichung(en)"
exit 1
