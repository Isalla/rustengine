// Kommando interest-corpus: schreibt das sprachübergreifende
// Interest-Golden (testdata/interest.txt) — eine Zeile pro Musterfall,
// JSON mit Beobachter, Entitätstabelle und erwarteter Sichtmenge.
//
// Die erwarteten Mengen kommen aus BruteForce, dem Referenzgesetz;
// das Gitter wird im Tor (interest_golden_test.go) gegen dasselbe
// Goldene geprüft. Rust liest dieselbe Datei (crates/re-net/tests).
//
// Nutzung:
//
//	go run ./cmd/interest-corpus > testdata/interest.txt
package main

import (
	"encoding/json"
	"fmt"
	"os"

	"github.com/Isalla/rustengine/services/netd/internal/interest"
)

type musterFall struct {
	Name     string            `json:"name"`
	Obs      interest.Observer `json:"observer"`
	Entities []interest.Entity `json:"entities"`
	Expected []uint64          `json:"expected"`
}

func e(id uint64, x, y, z, r float64, layer uint32, team uint8, alive bool, kind uint16) interest.Entity {
	return interest.Entity{ID: id, Pos: [3]float64{x, y, z}, Radius: r, Layer: layer, Team: team, Alive: alive, Kind: kind}
}

func fälle() []musterFall {
	return []musterFall{
		{
			Name: "ebenenmaske-grundfall",
			Obs:  interest.Observer{Pos: [3]float64{0, 0, 0}, Range: 100, Layers: 0b101},
			Entities: []interest.Entity{
				e(1, 10, 0, 0, 0, 0b001, 0, true, 0),
				e(2, 0, 10, 0, 0, 0b010, 0, true, 0), // Ebene außerhalb der Maske
				e(3, 0, 0, 10, 0, 0b100, 0, true, 0),
			},
		},
		{
			Name: "nullmaske-sieht-nichts",
			Obs:  interest.Observer{Pos: [3]float64{0, 0, 0}, Range: 100, Layers: 0},
			Entities: []interest.Entity{
				e(1, 0, 0, 0, 0, 0b1, 0, true, 0),
				e(2, 5, 5, 5, 1, 0b111, 3, true, 0),
			},
		},
		{
			Name: "tote-ohne-geistsicht",
			Obs:  interest.Observer{Pos: [3]float64{0, 0, 0}, Range: 100, Layers: 0b1, Team: 2},
			Entities: []interest.Entity{
				e(1, 0, 0, 0, 0, 0b1, 2, false, 0), // tot, eigene Farbe, keine Geistersicht
				e(2, 3, 0, 0, 0, 0b1, 1, true, 0),  // lebend, fremde Farbe
			},
		},
		{
			Name: "geistsicht-nur-fuer-die-eigene-farbe",
			Obs:  interest.Observer{Pos: [3]float64{0, 0, 0}, Range: 100, Layers: 0b1, Team: 2, TeamVision: true},
			Entities: []interest.Entity{
				e(1, 0, 0, 0, 0, 0b1, 2, false, 0), // verbündeter Geist
				e(2, 3, 0, 0, 0, 0b1, 1, false, 0), // gefallener Feind: weiter unsichtbar
				e(3, 6, 0, 0, 0, 0b1, 2, true, 0),  // lebender Verbündeter
			},
		},
		{
			Name: "radiuszaehlt-mit",
			Obs:  interest.Observer{Pos: [3]float64{0, 0, 0}, Range: 10, Layers: 0b1},
			Entities: []interest.Entity{
				e(1, 12, 0, 0, 3, 0b1, 0, true, 0), // Zentrum 12 > 10, aber Hülle reicht heran
				e(2, 14, 0, 0, 3, 0b1, 0, true, 0), // 14-3 = 11 > 10
				e(3, 0, 0, 0, 0, 0b1, 0, true, 0),
			},
		},
		{
			Name: "klemme-auf-die-naechsten",
			Obs:  interest.Observer{Pos: [3]float64{0, 0, 0}, Range: 1000, Layers: 0b1, Max: 3},
			Entities: []interest.Entity{
				e(11, 5, 0, 0, 0, 0b1, 0, true, 0),
				e(12, 7, 0, 0, 0, 0b1, 0, true, 0),
				e(13, 9, 0, 0, 0, 0b1, 0, true, 0),
				e(14, 400, 0, 0, 0, 0b1, 0, true, 0),
				e(15, 40, 0, 0, 0, 0b1, 0, true, 0),
			},
		},
		{
			Name: "klemme-gleichstand-nach-id",
			Obs:  interest.Observer{Pos: [3]float64{0, 0, 0}, Range: 1000, Layers: 0b1, Max: 2},
			Entities: []interest.Entity{
				e(9, 5, 0, 0, 0, 0b1, 0, true, 0),
				e(4, -5, 0, 0, 0, 0b1, 0, true, 0), // gleicher Abstand, kleinere ID gewinnt
				e(7, 0, 5, 0, 0, 0b1, 0, true, 0),  // gleicher Abstand, verliert gegen 4 und 9
			},
		},
		{
			Name: "negative-weltkoordinaten",
			Obs:  interest.Observer{Pos: [3]float64{-3000, -1, -700}, Range: 70, Layers: 0b11},
			Entities: []interest.Entity{
				e(21, -3020, -1, -720, 0, 0b11, 0, true, 0),
				e(22, -2900, -1, -700, 0, 0b11, 0, true, 0), // 100 > 70
				e(23, -3001, -2, -701, 0.5, 0b10, 5, true, 9),
			},
		},
		{
			Name: "riesige-huelle-drei-zellen-weg",
			Obs:  interest.Observer{Pos: [3]float64{0, 0, 0}, Range: 10, Layers: 0b1},
			Entities: []interest.Entity{
				e(31, 500, 0, 0, 600, 0b1, 0, true, 0), // Riese drei Zellen entfernt, Hülle trifft
				e(32, 3, 0, 0, 0, 0b1, 0, true, 0),
			},
		},
		{
			Name: "max-hoher-als-angebot",
			Obs:  interest.Observer{Pos: [3]float64{0, 0, 0}, Range: 50, Layers: 0b1, Max: 64},
			Entities: []interest.Entity{
				e(41, 0, 0, 0, 0, 0b1, 0, true, 0),
				e(42, 10, 10, 10, 0, 0b1, 0, true, 0),
			},
		},
	}
}

func main() {
	enc := json.NewEncoder(os.Stdout)
	for i := range fälle() {
		f := fälle()[i]
		f.Expected = interest.BruteForce(f.Obs, f.Entities)
		if f.Expected == nil {
			f.Expected = []uint64{}
		}
		if err := enc.Encode(f); err != nil {
			fmt.Fprintln(os.Stderr, "interest-corpus:", err)
			os.Exit(1)
		}
	}
}
