package main

import (
	"bytes"
	"image"
	"image/color"
	"image/png"
	"os"
	"path/filepath"
	"testing"
)

// Himmel- und Hintergrundtöne zählen nicht, Szenetöne tun es.
func TestKlassifikation(t *testing.T) {
	faelle := []struct {
		name    string
		r, g, b int
		want    string
	}{
		{"himmel", 132, 173, 217, "himmel"},
		{"seitenhintergrund", 16, 21, 28, "hintergrund"},
		{"schwarz", 0, 0, 0, "hintergrund"},
		{"ziegel", 183, 84, 63, "geometrie"},
		{"boden", 63, 140, 76, "geometrie"},
		{"metall", 140, 158, 178, "geometrie"},
	}
	for _, f := range faelle {
		if got := klasse(f.r, f.g, f.b); got != f.want {
			t.Errorf("%s (%d,%d,%d): %s != %s", f.name, f.r, f.g, f.b, got, f.want)
		}
	}
}

// synthetisches Bild malen: Sockel, darauf ein Ziegel-/Boden-Feld.
func bild(t *testing.T, mitSzene bool) string {
	t.Helper()
	img := image.NewRGBA(image.Rect(0, 0, 640, 360))
	for y := 0; y < 360; y++ {
		for x := 0; x < 640; x++ {
			c := color.NRGBA{132, 173, 217, 255}
			if mitSzene && x >= 120 && x < 520 && y >= 150 && y < 330 {
				if (x+y)%7 == 0 {
					c = color.NRGBA{63, 140, 76, 255}
				} else {
					c = color.NRGBA{183, 84, 63, 255}
				}
			}
			img.Set(x, y, c)
		}
	}
	var buf bytes.Buffer
	if err := png.Encode(&buf, img); err != nil {
		t.Fatal(err)
	}
	pfad := filepath.Join(t.TempDir(), "screenshot.png")
	if err := os.WriteFile(pfad, buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	return pfad
}

func TestBeweisUndGegenprobe(t *testing.T) {
	if err := prüfeDatei(bild(t, true)); err != nil {
		t.Errorf("Szenenbild muss beweisen: %v", err)
	}
	if err := prüfeDatei(bild(t, false)); err == nil {
		t.Error("Himmel+Sockel darf nicht beweisen")
	}
}
