// webproof — Pixelbeweis-Kontrolleur für den Web-Build (M10).
//
// Liest einen Screenshot (PNG) des web-demo-Canvas und meldet, ob
// echte Geometrie zu sehen ist: Seitenhintergrund (#10151c) und
// Himmel (Himmelklar) sind keine Beweise; Ziegel-, Boden- und
// Metalltöne sind es. Ausgabe ist eine Zeile Statistik, Exit 1 bei
// unbeweistendem Bild. Nur Standardbibliothek (ADR-0006).
package main

import (
	"errors"
	"fmt"
	"image"
	_ "image/png"
	"os"
)

// klassifiziere einen Pixel: "hintergrund", "himmel", "geometrie".
func klasse(r, g, b int) string {
	// Der Himmel ist das hellste Blau der Szene (Klargestalt + Licht);
	// alles andere Deutliche wurde von der Szene gemalt.
	if r+g+b < 90 {
		return "hintergrund"
	}
	if b > r+20 && b > g+20 && b > 150 {
		return "himmel"
	}
	return "geometrie"
}

// prüfeDatei ist der Tor-Kern (main und Tests teilen ihn).
func prüfeDatei(pfad string) error {
	f, err := os.Open(pfad)
	if err != nil {
		return fmt.Errorf("öffnen: %w", err)
	}
	defer f.Close()
	img, _, err := image.Decode(f)
	if err != nil {
		return fmt.Errorf("dekodieren: %w", err)
	}
	b := img.Bounds()
	if b.Dx() < 320 || b.Dy() < 200 {
		return fmt.Errorf("bild zu klein: %dx%d", b.Dx(), b.Dy())
	}
	var hin, him, geo, ges int
	for y := b.Min.Y; y < b.Max.Y; y++ {
		for x := b.Min.X; x < b.Max.X; x++ {
			r, g, bl, _ := img.At(x, y).RGBA()
			switch klasse(int(r>>8), int(g>>8), int(bl>>8)) {
			case "hintergrund":
				hin++
			case "himmel":
				him++
			default:
				geo++
			}
			ges++
		}
	}
	anteil := float64(geo) / float64(ges)
	fmt.Printf("bild=%dx%d geometrie=%.1f%% himmel=%.1f%% hintergrund=%.1f%%\n",
		b.Dx(), b.Dy(), 100*anteil, 100*float64(him)/float64(ges), 100*float64(hin)/float64(ges))
	// Der Würfelsaal füllt locker ein Drittel des Bildes; 5 Prozent
	// sind die conservative Schwelle (kleine Fenster, Antialias-Ränder).
	if anteil < 0.05 {
		return errors.New("kein Geometrie-Beweis: zu wenig gemalte Pixel")
	}
	return nil
}

func main() {
	if len(os.Args) != 3 || os.Args[1] != "-png" {
		fmt.Fprintln(os.Stderr, "usage: webproof -png <screenshot.png>")
		os.Exit(2)
	}
	if err := prüfeDatei(os.Args[2]); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
