package interest

import (
	"fmt"
	"math"
	"math/rand"
	"testing"
)

// musterTabelle: 40 Einheiten auf einem Kreis, gemischte Ebenen,
// Radien und Leben. Bewusst ohne Map-Iteration gebaut.
func musterTabelle() []Entity {
	ents := make([]Entity, 40)
	for i := range ents {
		a := float64(i) * 2 * math.Pi / 40
		ents[i] = Entity{
			ID:     uint64(i),
			Pos:    [3]float64{80.0 + 90.0*math.Cos(a), 0.0, 80.0 + 90.0*math.Sin(a)},
			Radius: float64(i % 3),
			Layer:  1 << (i % 4),
			Team:   uint8(i % 3),
			Alive:  i%7 != 0,
			Kind:   uint16(i),
		}
	}
	return ents
}

func TestGitterFindetWasBruteForceFindet(t *testing.T) {
	rng := rand.New(rand.NewSource(7))
	for round := 0; round < 25; round++ {
		n := 50 + rng.Intn(450)
		ents := make([]Entity, n)
		for i := range ents {
			ents[i] = Entity{
				ID:     uint64(i),
				Pos:    [3]float64{(rng.Float64() - 0.5) * 4000, (rng.Float64() - 0.5) * 200, (rng.Float64() - 0.5) * 4000},
				Radius: rng.Float64() * 20,
				Layer:  1 << uint(rng.Intn(4)),
				Team:   uint8(rng.Intn(4)),
				Alive:  rng.Intn(8) != 0,
			}
		}
		o := Observer{
			ID:         1,
			Pos:        [3]float64{(rng.Float64() - 0.5) * 800, 0, (rng.Float64() - 0.5) * 800},
			Range:      50 + rng.Float64()*450,
			Layers:     uint32(rng.Intn(15) + 1),
			Team:       uint8(rng.Intn(4)),
			TeamVision: rng.Intn(2) == 0,
			Max:        rng.Intn(30),
		}
		if rng.Intn(3) == 0 {
			o.Layers = 0xFFFFFFFF
		}
		want := BruteForce(o, ents)
		for _, cell := range []float64{DefaultCell, 37, 512} {
			got := Compute(o, ents, cell)
			if fmt.Sprint(got) != fmt.Sprint(want) {
				t.Fatalf("runde %d cell %.0f: gitter %v != brute %v", round, cell, got, want)
			}
		}
	}
}

func TestSichtDeterministischUnabhaengigVonBauordnung(t *testing.T) {
	ents := musterTabelle()
	o := Observer{ID: 9, Pos: [3]float64{80, 0, 80}, Range: 120, Layers: 0xFFFFFFFF, TeamVision: true, Max: 11}
	erste := NewWorld(ents, DefaultCell).Visible(o)
	// Rotation der Einfüge-Reihenfolge darf die Sicht nicht ändern.
	rotiert := append(append([]Entity{}, ents[13:]...), ents[:13]...)
	zweite := NewWorld(rotiert, DefaultCell).Visible(o)
	if fmt.Sprint(erste) != fmt.Sprint(zweite) {
		t.Fatalf("Bauordnung verfälscht die Sicht: %v vs %v", erste, zweite)
	}
	if !isSorted(erste) {
		t.Fatalf("Ausgabe nicht ID-sortiert: %v", erste)
	}
	if len(erste) == 0 || len(erste) > 11 {
		t.Fatalf("Klemme verletzt: %v", erste)
	}
}

func TestRegelnEbeneLebenKlemme(t *testing.T) {
	ents := []Entity{
		{ID: 1, Pos: [3]float64{10, 0, 0}, Layer: 1, Alive: true},
		{ID: 2, Pos: [3]float64{20, 0, 0}, Layer: 2, Alive: true},
		{ID: 3, Pos: [3]float64{30, 0, 0}, Layer: 1, Team: 5, Alive: false},
		{ID: 4, Pos: [3]float64{40, 0, 0}, Layer: 1, Team: 9, Alive: false},
		{ID: 5, Pos: [3]float64{9000, 0, 0}, Layer: 1, Alive: true},
		{ID: 6, Pos: [3]float64{500, 0, 0}, Radius: 600, Layer: 1, Alive: true},
	}
	base := Observer{ID: 1, Range: 100, Layers: 1, Team: 5, TeamVision: true}
	// 3: tot, aber verbündet (Geistersicht). 4: tot, fremdes Team.
	// 6: Mittelpunkt jenseits 100, aber Radius 600 überragt — zählt.
	if got := Compute(base, ents, DefaultCell); fmt.Sprint(got) != "[1 3 6]" {
		t.Fatalf("Grundregel: %v, erwartet [1 3 6]", got)
	}
	ohneGeist := base
	ohneGeist.TeamVision = false
	if got := Compute(ohneGeist, ents, DefaultCell); fmt.Sprint(got) != "[1 6]" {
		t.Fatalf("ohne Geistersicht: %v, erwartet [1 6]", got)
	}
	klemme := base
	klemme.Max = 1
	// Ordnung ist Oberflächenabstand: e6 überragt mit Radius 600 aus
	// 500 m und steht ringsum — negative Distanz macht ihn zum Nächsten.
	if got := Compute(klemme, ents, DefaultCell); fmt.Sprint(got) != "[6]" {
		t.Fatalf("Klemme: %v, erwartet [6]", got)
	}
	nurEbene2 := Observer{ID: 2, Range: 100, Layers: 2}
	if got := Compute(nurEbene2, ents, DefaultCell); fmt.Sprint(got) != "[2]" {
		t.Fatalf("Ebenenmaske: %v, erwartet [2]", got)
	}
	leereMaske := Observer{ID: 3, Range: 10000, Layers: 0}
	if got := Compute(leereMaske, musterTabelle(), DefaultCell); len(got) != 0 {
		t.Fatalf("Maske 0 muss nichts sehen: %v", got)
	}
}

func TestUnendlicheWeltNegativerKoordinaten(t *testing.T) {
	ents := []Entity{{ID: 1, Pos: [3]float64{-9_000_000, -40, -7_500_000}, Layer: 1, Alive: true}}
	o := Observer{ID: 1, Pos: [3]float64{-9_000_000, -40, -7_500_000}, Range: 10, Layers: 0xFFFFFFFF}
	if got := Compute(o, ents, DefaultCell); len(got) != 1 || got[0] != 1 {
		t.Fatalf("negative weltkoordinaten: %v", got)
	}
}

func isSorted(ids []uint64) bool {
	for i := 1; i < len(ids); i++ {
		if ids[i-1] >= ids[i] {
			return false
		}
	}
	return true
}
