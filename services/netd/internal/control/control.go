// Package control ist der JSONL-Steuerkanal von netd: eine Zeile pro
// Kommando, eine Zeile pro Ereignis (CLI + JSON wie in architecture.md
// §2 für Werkzeuge vorgesehen).UDP kommt in Box B dazu — dieser Kanal
// bleibt auch dann der Ort für Bedienung und Beweise.
//
// Kommandos:
//
//	{"cmd":"hello"}
//	{"cmd":"entity_add","entity":{...}}
//	{"cmd":"entity_move","id":7,"pos":[1,2,3]}
//	{"cmd":"entity_remove","id":7}
//	{"cmd":"observer_add","observer":{...}}
//	{"cmd":"observer_remove","id":3}
//	{"cmd":"tick"}                 -> view-Ereignisse pro Beobachter
//	{"cmd":"reset"}
//	{"cmd":"state"}                -> dump {entities, observers, tick}
//
// Entitäten und Beobachter sind JSON-Objekte nach docs/netcode.md;
// fehlende Felder zählen als 0/false.
package control

import (
	"bufio"
	"encoding/json"
	"io"
	"sort"

	"github.com/Isalla/rustengine/services/netd/internal/interest"
)

// Version des Dienstvertrags.
const Version = "0.1"

// Server hält die Zustände: Entity-Tabelle, Beobachter, Tick-Zähler.
type Server struct {
	Cell float64
	ents map[uint64]interest.Entity
	obs  map[uint64]interest.Observer
	tick uint64
	seq  uint64
}

// NewServer baut einen frischen Dienst; cell <= 0 nimmt DefaultCell.
func NewServer(cell float64) *Server {
	if cell <= 0 {
		cell = interest.DefaultCell
	}
	return &Server{Cell: cell, ents: map[uint64]interest.Entity{}, obs: map[uint64]interest.Observer{}}
}

// Die Kernstrukturen des interest-Pakets tragen die JSON-Namen des
// Vertrags (docs/netcode.md §5) — Steuerebene, Zustandsdump und
// Weltmodell teilen exakt einen Typ, keine Spiegel.
type command struct {
	Cmd      string             `json:"cmd"`
	ID       uint64             `json:"id"`
	Pos      [3]float64         `json:"pos"`
	Entity   *interest.Entity   `json:"entity"`
	Observer *interest.Observer `json:"observer"`
}

// Run bedient den Stream, bis er endet. Fehler in einer Zeile
// beantworten nur diese Zeile — der Kanal bleibt offen.
func (s *Server) Run(r io.Reader, w io.Writer) error {
	sc := bufio.NewScanner(r)
	sc.Buffer(make([]byte, 0, 64*1024), 4*1024*1024)
	for sc.Scan() {
		line := sc.Bytes()
		if len(line) == 0 {
			continue
		}
		if err := s.HandleLine(line, w); err != nil {
			return err
		}
	}
	return sc.Err()
}

// HandleLine verarbeitet eine einzelne Steuerzeile und antwortet nach
// w. Der UDP-Hub und der Stdio-Modus teilen sich genau diesen Weg —
// ein Weltzustand, eine Serialisierung (ADR: doppelte Adressierbarkeit).
func (s *Server) HandleLine(line []byte, w io.Writer) error {
	enc := json.NewEncoder(w)
	emit := func(v any) error { return enc.Encode(v) }
	var c command
	if err := json.Unmarshal(line, &c); err != nil {
		return emit(map[string]any{"event": "error", "why": "ungültiges json: " + err.Error(), "seq": s.seq})
	}
	return s.handle(&c, emit)
}

// ── Öffentliche Zustands-Operationen (vom UDP-Hub genutzt) ──────────

// Entities liefert die Tabelle aufsteigend nach ID.
func (s *Server) Entities() []interest.Entity { return s.entityList() }

// Observers liefert die Beobachter aufsteigend nach ID.
func (s *Server) Observers() []interest.Observer { return s.observerList() }

// AddEntity setzt oder überschreibt eine Einheit.
func (s *Server) AddEntity(e interest.Entity) { s.ents[e.ID] = e }

// RemoveEntity nimmt eine Einheit aus der Welt.
func (s *Server) RemoveEntity(id uint64) { delete(s.ents, id) }

// MoveEntity verschiebt eine vorhandene Einheit; ok, wenn sie existierte.
func (s *Server) MoveEntity(id uint64, pos [3]float64) bool {
	e, ok := s.ents[id]
	if !ok {
		return false
	}
	e.Pos = pos
	s.ents[id] = e
	return true
}

// AddObserver setzt oder überschreibt einen Sichtkanal.
func (s *Server) AddObserver(o interest.Observer) { s.obs[o.ID] = o }

// RemoveObserver schließt einen Sichtkanal.
func (s *Server) RemoveObserver(id uint64) { delete(s.obs, id) }

// Tick schiebt den Weltzähler und gibt ihn zurück.
func (s *Server) Tick() uint64 { s.tick++; return s.tick }

// NextID reserviert die nächste freie ID für Sitzungen.
func (s *Server) NextID() uint64 {
	var id uint64
	for {
		if _, ok := s.ents[id]; !ok {
			if _, ok := s.obs[id]; !ok {
				return id
			}
		}
		id++
	}
}

func (s *Server) handle(c *command, emit func(any) error) error {
	s.seq++
	switch c.Cmd {
	case "hello":
		return emit(map[string]any{
			"event": "hello", "service": "netd", "version": Version,
			"planes": []string{"jsonl"}, "interest": "grid", "cell": s.Cell, "seq": s.seq,
		})
	case "entity_add":
		if c.Entity == nil {
			return emit(map[string]any{"event": "error", "why": "entity fehlt", "seq": s.seq})
		}
		e := *c.Entity
		s.ents[e.ID] = e
		return emit(map[string]any{"event": "ok", "cmd": c.Cmd, "id": e.ID, "seq": s.seq})
	case "entity_move":
		e, ok := s.ents[c.ID]
		if !ok {
			return emit(map[string]any{"event": "error", "why": "unbekannte entity", "id": c.ID, "seq": s.seq})
		}
		e.Pos = c.Pos
		s.ents[c.ID] = e
		return emit(map[string]any{"event": "ok", "cmd": c.Cmd, "id": c.ID, "seq": s.seq})
	case "entity_remove":
		delete(s.ents, c.ID)
		return emit(map[string]any{"event": "ok", "cmd": c.Cmd, "id": c.ID, "seq": s.seq})
	case "observer_add":
		if c.Observer == nil {
			return emit(map[string]any{"event": "error", "why": "observer fehlt", "seq": s.seq})
		}
		o := *c.Observer
		s.obs[o.ID] = o
		return emit(map[string]any{"event": "ok", "cmd": c.Cmd, "id": o.ID, "seq": s.seq})
	case "observer_remove":
		delete(s.obs, c.ID)
		return emit(map[string]any{"event": "ok", "cmd": c.Cmd, "id": c.ID, "seq": s.seq})
	case "tick":
		s.tick++
		w := interest.NewWorld(s.entityList(), s.Cell)
		ids := make([]uint64, 0, len(s.obs))
		for id := range s.obs {
			ids = append(ids, id)
		}
		sort.Slice(ids, func(i, j int) bool { return ids[i] < ids[j] })
		for _, id := range ids {
			if err := emit(map[string]any{
				"event": "view", "observer": id, "tick": s.tick,
				"visible": w.Visible(s.obs[id]), "seq": s.seq,
			}); err != nil {
				return err
			}
		}
		return emit(map[string]any{"event": "ok", "cmd": c.Cmd, "tick": s.tick, "seq": s.seq})
	case "reset":
		s.ents = map[uint64]interest.Entity{}
		s.obs = map[uint64]interest.Observer{}
		s.tick = 0
		return emit(map[string]any{"event": "ok", "cmd": c.Cmd, "seq": s.seq})
	case "state":
		return emit(map[string]any{
			"event": "state", "tick": s.tick,
			"entities": s.entityList(), "observers": s.observerList(), "seq": s.seq,
		})
	default:
		return emit(map[string]any{"event": "error", "why": "unbekanntes kommando: " + c.Cmd, "seq": s.seq})
	}
}

func (s *Server) entityList() []interest.Entity {
	out := make([]interest.Entity, 0, len(s.ents))
	for _, e := range s.ents {
		out = append(out, e)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].ID < out[j].ID })
	return out
}

func (s *Server) observerList() []interest.Observer {
	out := make([]interest.Observer, 0, len(s.obs))
	for _, o := range s.obs {
		out = append(out, o)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].ID < out[j].ID })
	return out
}
