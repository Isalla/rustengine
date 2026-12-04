package session

import (
	"encoding/json"
	"fmt"
	"testing"

	"github.com/Isalla/rustengine/services/netd/internal/control"
	"github.com/Isalla/rustengine/services/netd/internal/frame"
	"github.com/Isalla/rustengine/services/netd/internal/interest"
	"github.com/Isalla/rustengine/services/netd/internal/wire"
)

// rahmenLese — Antwortpakete zu Rahmen dekodieren und geteilte
// Körper zusammensetzen (wie ein Kunde es täte).
func rahmenLese(t *testing.T, pkts []Packet) []frame.Frame {
	t.Helper()
	var a frame.Assembler
	var out []frame.Frame
	for _, p := range pkts {
		f, err := frame.Decode(p.Body)
		if err != nil {
			t.Fatalf("rahmendecode: %v", err)
		}
		body, complete, _ := a.Push(f)
		if complete {
			f.Body = body
			out = append(out, f)
		}
	}
	return out
}

func helloNachbau(t *testing.T, body any) []byte {
	t.Helper()
	raw, err := json.Marshal(body)
	if err != nil {
		t.Fatal(err)
	}
	return frame.Encode(frame.Frame{Type: frame.TypeHello, Body: raw})
}

func TestBegrüßungBringtWillkommenUndSchnappschuss(t *testing.T) {
	world := control.NewServer(0)
	world.AddEntity(interest.Entity{ID: 100, Pos: [3]float64{5, 0, 0}, Layer: 1, Alive: true})
	world.AddEntity(interest.Entity{ID: 101, Pos: [3]float64{5000, 0, 0}, Layer: 1, Alive: true})
	h := NewHub(world, 50)
	pkts := h.HandlePacket("127.0.0.1:9", helloNachbau(t, map[string]any{
		"observer": map[string]any{"range": 100.0, "layers": 1, "pos": [3]float64{0, 0, 0}},
		"entity":   map[string]any{"layer": 1, "team": 3},
	}))
	fs := rahmenLese(t, pkts)
	if len(fs) != 2 || fs[0].Type != frame.TypeWelcome || fs[1].Type != frame.TypeSnapshot {
		t.Fatalf("fluss: %+v", types(fs))
	}
	var sess struct {
		Session uint64 `json:"session"`
		TickMs  int    `json:"tick_ms"`
	}
	if json.Unmarshal(fs[0].Body, &sess) != nil || sess.TickMs != 50 {
		t.Fatalf("welcome: %s", fs[0].Body)
	}
	_, ents, err := wire.DecodeSnapshot(fs[1].Body)
	if err != nil {
		t.Fatal(err)
	}
	// Die nächste Einheit ist sichtbar; der eigene Avatar (erste freie
	// ID = 0, sitzt am Beobachter) gehört legitimerweise auch zur Welt —
	// so lernt ein Kunde sein eigenes Ich aus dem ersten Schnappschuss.
	ids := make([]uint64, len(ents))
	for i, e := range ents {
		ids[i] = e.ID
	}
	if fmt.Sprint(ids) != "[0 100]" {
		t.Fatalf("sicht: %v, erwartet [0 100]", ids)
	}
	if h.Clients() != 1 {
		t.Fatalf("sitzungen: %d", h.Clients())
	}
}

func TestDeltaReichtHineinUndWiederHinaus(t *testing.T) {
	world := control.NewServer(0)
	h := NewHub(world, 50)
	pkts := h.HandlePacket("a:1", helloNachbau(t, map[string]any{
		"observer": map[string]any{"range": 100.0, "layers": 1},
	}))
	if fs := rahmenLese(t, pkts); fs[0].Type != frame.TypeWelcome {
		t.Fatal("begrüßung fehlt")
	}
	// Einheit herein.
	world.AddEntity(interest.Entity{ID: 42, Pos: [3]float64{10, 0, 0}, Layer: 1, Alive: true})
	fs := rahmenLese(t, h.Pump())
	if len(fs) != 1 || fs[0].Type != frame.TypeDelta {
		t.Fatalf("tick1: %+v", types(fs))
	}
	d, err := wire.DecodeDelta(fs[0].Body)
	if err != nil || len(d.Added) != 1 || d.Added[0].ID != 42 {
		t.Fatalf("delta1: %+v err=%v", d, err)
	}
	// Stille Welt: kein Rahmen.
	if out := h.Pump(); len(out) != 0 {
		t.Fatalf("stille ticks senden nicht: %d pakete", len(out))
	}
	// Einheit entfernt -> removed-Eintrag.
	world.RemoveEntity(42)
	fs = rahmenLese(t, h.Pump())
	d, err = wire.DecodeDelta(fs[0].Body)
	if err != nil || len(d.Removed) != 1 || d.Removed[0] != 42 {
		t.Fatalf("delta2: %+v err=%v", d, err)
	}
}

func TestLückeErzwingtVollSchnappschuss(t *testing.T) {
	world := control.NewServer(0)
	world.AddEntity(interest.Entity{ID: 7, Pos: [3]float64{1, 0, 0}, Layer: 1, Alive: true})
	h := NewHub(world, 50)
	h.HandlePacket("a:1", helloNachbau(t, map[string]any{
		"observer": map[string]any{"range": 100.0, "layers": 1},
	}))
	h.Pump() // etabliert lastSent
	// fullreq wie nach verlorenem Rahmen.
	req := frame.Encode(frame.Frame{Type: frame.TypeFullReq})
	h.HandlePacket("a:1", req)
	fs := rahmenLese(t, h.Pump())
	if len(fs) != 1 || fs[0].Type != frame.TypeSnapshot {
		t.Fatalf("nach fullreq: %+v", types(fs))
	}
	if _, ents, _ := wire.DecodeSnapshot(fs[0].Body); len(ents) != 1 || ents[0].ID != 7 {
		t.Fatalf("schnappshot: %v", ents)
	}
}

func TestEigeneBewegungNurFürEigeneEinheit(t *testing.T) {
	world := control.NewServer(0)
	world.AddEntity(interest.Entity{ID: 500, Pos: [3]float64{0, 0, 0}, Layer: 1, Alive: true})
	h := NewHub(world, 50)
	h.HandlePacket("a:1", helloNachbau(t, map[string]any{
		"observer": map[string]any{"range": 10, "layers": 1},
		"entity":   map[string]any{"layer": 1},
	}))
	// Der Kunde ist Einheit 0 (erste freie ID); 500 gehört ihm nicht.
	move := func(id uint64, pos [3]float64) []byte {
		raw, _ := json.Marshal(map[string]any{"pos": pos})
		return frame.Encode(frame.Frame{Type: frame.TypeMove, Body: raw})
	}
	h.HandlePacket("a:1", move(0, [3]float64{9, 9, 9}))
	if e := world.Entities(); len(e) > 0 {
		for _, ent := range e {
			if ent.ID != 500 && ent.Pos != [3]float64{9, 9, 9} {
				t.Fatalf("eigene bewegung kam nicht an: %+v", ent)
			}
		}
	}
	// 500 darf durch move nicht wanderbar sein: Position unverändert.
	for _, ent := range world.Entities() {
		if ent.ID == 500 && ent.Pos != [3]float64{0, 0, 0} {
			t.Fatalf("fremde einheit verschoben: %+v", ent)
		}
	}
}

func TestTrennungRäumtWeltAuf(t *testing.T) {
	world := control.NewServer(0)
	h := NewHub(world, 50)
	h.HandlePacket("a:1", helloNachbau(t, map[string]any{
		"observer": map[string]any{"range": 10, "layers": 1},
		"entity":   map[string]any{"layer": 1},
	}))
	h.HandlePacket("a:1", frame.Encode(frame.Frame{Type: frame.TypeBye}))
	if h.Clients() != 0 || len(world.Observers()) != 0 || len(world.Entities()) != 0 {
		t.Fatalf("Aufräumen unvollständig: clients=%d obs=%d ents=%d",
			h.Clients(), len(world.Observers()), len(world.Entities()))
	}
}

func TestStummerRahmenOhneBegrüßung(t *testing.T) {
	h := NewHub(control.NewServer(0), 50)
	if out := h.HandlePacket("x:1", frame.Encode(frame.Frame{Type: frame.TypePing})); out != nil {
		t.Fatal("ping vor hello darf nichts beantworten")
	}
	if out := h.HandlePacket("x:1", []byte("quatsch")); out != nil {
		t.Fatal("müll darf nichts beantworten")
	}
}

func types(fs []frame.Frame) []uint8 {
	out := make([]uint8, len(fs))
	for i, f := range fs {
		out[i] = f.Type
	}
	return out
}
