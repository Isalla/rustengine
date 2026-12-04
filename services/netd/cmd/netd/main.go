// netd — der Netcode-Dienst des Engine-Netzes (M9, ADR-0006).
//
// Schachtel A (diese Fassung): reine CPU-Dienste über JSONL-Stdio —
// Interest-Gesetz, Entity-Tabelle, Beobachter, Tick. Kein Netzwerk,
// kein Telefonat nach außen (ADR-0004). Schachtel B ergänzt die
// UDP-Frame-Ebene auf einer von Menschen genannten Adresse.
//
// Benutzng:
//
//	netd [-cell meter] < befehle.jsonl > ereignisse.jsonl
package main

import (
	"flag"
	"os"

	"github.com/Isalla/rustengine/services/netd/internal/control"
)

func main() {
	cell := flag.Float64("cell", 64.0, "Kantenlänge des Interest-Gitters (Meter)")
	flag.Parse()
	srv := control.NewServer(*cell)
	if err := srv.Run(os.Stdin, os.Stdout); err != nil {
		os.Stderr.WriteString("netd: " + err.Error() + "\n")
		os.Exit(1)
	}
}
