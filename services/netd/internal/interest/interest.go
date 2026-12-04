// Package interest ist das serverseitige Sichtbarkeitsgesetz des
// Engine-Netcodes: Wer darf was über wen wissen. Das Gesetz ist rein
// und deterministisch — kein Takt, keine Goroutines, keine
// Karten-Iteration. Der Dedicated Server (Rust) besitzt die Wahrheit
// der Simulation; netd entscheidet, welcher Kunde welchen Ausschnitt
// davon erfährt (docs/netcode.md, ADR-0006).
package interest

import (
	"math"
	"sort"
)

// Entity ist eine simulierte Einheit der Weltwahrheit. Die JSON-Namen
// sind Teil des Leitungsvertrags (docs/netcode.md §5) — dieselbe
// Struktur dekodieren und ausgeben, kein Spiegel-Typ.
type Entity struct {
	ID     uint64     `json:"id"`
	Pos    [3]float64 `json:"pos"`
	Radius float64    `json:"radius"`
	Layer  uint32     `json:"layer"`
	Team   uint8      `json:"team"`
	Alive  bool       `json:"alive"`
	Kind   uint16     `json:"kind"`
}

// Observer ist ein Sichtkanal (ein Kunde) mit eigenem Interest:
// Radius, Ebenenmaske, Teamzugehörigkeit und Größenbegrenzung.
type Observer struct {
	ID     uint64     `json:"id"`
	Pos    [3]float64 `json:"pos"`
	Range  float64    `json:"range"`
	Layers uint32     `json:"layers"`
	Team   uint8      `json:"team"`
	// TeamVision zeigt verbündete Einheiten auch im Tod (Geistersicht).
	// Feinde bleiben trotzdem an Distanz und Ebenenmaske gebunden.
	TeamVision bool `json:"team_vision"`
	// Max begrenzt die Sichtmenge auf die N nächsten Einheiten
	// (0 = unbegrenzt). Das ist das Bandbreiten-Korsett pro Kunde.
	Max int `json:"max"`
}

// DefaultCell ist die Standard-Kantenlänge des Interest-Gitters.
// Sie passt zur untersten Clipmap-Stufe der Welt (re-world): 64 m.
const DefaultCell = 64.0

// Regeln des Gesetzes (docs/netcode.md §Interest):
//
//  1. Ebenenmaske: entity.Layer & observer.Layers != 0, sonst unsichtbar.
//  2. Leben: tote Einheiten sind unsichtbar — außer Geistersicht für
//     die eigene Teamfarbe (observer.TeamVision).
//  3. Distanz: Kugel-Zentrum minus Entity-Radius muss in den
//     Interest-Radius reichen (eine große Haut durchschaut die Welt
//     nicht, aber ihre Ausdehnung zählt).
//  4. Klemme: bleiben mehr als observer.Max Einheiten übrig, gewinnt
//     die Ordnung (Distanz aufsteigend, ID aufsteigend).
//
// Die Ausgabe ist stets aufsteigend nach ID sortiert — die
// Nachrichtenreihenfolge darf nie von der Einfüge-Reihenfolge oder
// der Hash-Zufälligkeit der Karten abhängen.

// World ist die indizierte Entity-Tabelle: einmal gebaut, von vielen
// Beobachtern befragt. Alle Iterationen laufen über sortierte Keys,
// darum ist Visible eine reine Funktion des Inhalts.
type World struct {
	cell    float64
	buckets map[cellKey][]*Entity
	all     []*Entity // sortiert nach ID — einzige Iterationsquelle
	maxR    float64   // größter Radius, für konservative Gitter-Suche
}

type cellKey struct{ x, y, z int64 }

// NewWorld baut das Gitter. Die Reihenfolge von ents ist gleichgültig.
func NewWorld(ents []Entity, cell float64) *World {
	if cell <= 0 {
		cell = DefaultCell
	}
	w := &World{cell: cell, buckets: make(map[cellKey][]*Entity)}
	w.all = make([]*Entity, 0, len(ents))
	for i := range ents {
		e := ents[i]
		w.all = append(w.all, &e)
	}
	sort.Slice(w.all, func(i, j int) bool { return w.all[i].ID < w.all[j].ID })
	for _, e := range w.all {
		k := w.key(e.Pos)
		w.buckets[k] = append(w.buckets[k], e)
		if e.Radius > w.maxR {
			w.maxR = e.Radius
		}
	}
	return w
}

func (w *World) key(p [3]float64) cellKey {
	return cellKey{
		x: int64(math.Floor(p[0] / w.cell)),
		y: int64(math.Floor(p[1] / w.cell)),
		z: int64(math.Floor(p[2] / w.cell)),
	}
}

// sees prüft Regel 1–3 gegen eine einzelne Einheit.
func (o Observer) sees(e *Entity) bool {
	if e.Layer&o.Layers == 0 {
		return false
	}
	if !e.Alive && !(o.TeamVision && e.Team == o.Team) {
		return false
	}
	return dist(e.Pos, o.Pos)-e.Radius <= o.Range
}

// Visible liefert die IDs der sichtbaren Einheiten, aufsteigend,
// geordnet nach Regel 4 geklemmt.
func (w *World) Visible(o Observer) []uint64 {
	type hit struct {
		d  float64
		id uint64
	}
	r := o.Range + w.maxR
	lo := [3]int64{
		int64(math.Floor((o.Pos[0] - r) / w.cell)),
		int64(math.Floor((o.Pos[1] - r) / w.cell)),
		int64(math.Floor((o.Pos[2] - r) / w.cell)),
	}
	hi := [3]int64{
		int64(math.Floor((o.Pos[0] + r) / w.cell)),
		int64(math.Floor((o.Pos[1] + r) / w.cell)),
		int64(math.Floor((o.Pos[2] + r) / w.cell)),
	}
	var hits []hit
	for x := lo[0]; x <= hi[0]; x++ {
		for y := lo[1]; y <= hi[1]; y++ {
			for z := lo[2]; z <= hi[2]; z++ {
				for _, e := range w.buckets[cellKey{x, y, z}] {
					if o.sees(e) {
						hits = append(hits, hit{d: dist(e.Pos, o.Pos) - e.Radius, id: e.ID})
					}
				}
			}
		}
	}
	sort.Slice(hits, func(i, j int) bool {
		if hits[i].d != hits[j].d {
			return hits[i].d < hits[j].d
		}
		return hits[i].id < hits[j].id
	})
	if o.Max > 0 && len(hits) > o.Max {
		hits = hits[:o.Max]
	}
	ids := make([]uint64, len(hits))
	for i, h := range hits {
		ids[i] = h.id
	}
	// Regel 4 erfüllt, Rückgabe wieder ID-geordnet (Nachrichtenstabilität).
	sort.Slice(ids, func(i, j int) bool { return ids[i] < ids[j] })
	return ids
}

// Compute ist der reine Einmal-Aufruf: Tabelle bauen, ein Beobachter.
func Compute(obs Observer, ents []Entity, cell float64) []uint64 {
	return NewWorld(ents, cell).Visible(obs)
}

// BruteForce ist das Referenzgesetz ohne Gitter — dieselben Regeln,
// lineare Suche. Die Äquivalenz-Tore vergleichen beide Wege Zug um Zug.
func BruteForce(obs Observer, ents []Entity) []uint64 {
	type hit struct {
		d  float64
		id uint64
	}
	var hits []hit
	for i := range ents {
		e := ents[i]
		if obs.sees(&e) {
			hits = append(hits, hit{d: dist(e.Pos, obs.Pos) - e.Radius, id: e.ID})
		}
	}
	sort.Slice(hits, func(i, j int) bool {
		if hits[i].d != hits[j].d {
			return hits[i].d < hits[j].d
		}
		return hits[i].id < hits[j].id
	})
	if obs.Max > 0 && len(hits) > obs.Max {
		hits = hits[:obs.Max]
	}
	ids := make([]uint64, len(hits))
	for i, h := range hits {
		ids[i] = h.id
	}
	sort.Slice(ids, func(i, j int) bool { return ids[i] < ids[j] })
	return ids
}

func dist(a, b [3]float64) float64 {
	dx, dy, dz := a[0]-b[0], a[1]-b[1], a[2]-b[2]
	return math.Sqrt(dx*dx + dy*dy + dz*dz)
}
