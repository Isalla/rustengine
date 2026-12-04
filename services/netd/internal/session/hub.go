// Package session ist die UDP-Sitzungs-Ebene von netd
// (docs/netcode.md §6). Der Hub ist bewusst socket-frei:
// HandlePacket(addr, datagramm) und Pump() liefern die zu sendenden
// Datagramme als Liste zurück — die Hauptschleife hängt ein
// net.UDPConn dran, die Tore fahren dieselbe Logik loopback-frei
// durch. Serielle Zustandsänderung (ein Actor in main) hält die
// Welt deterministisch.
//
// Protokollfluss (Gaffer-artige Delta-Snapshots):
//
//	hello ──▶ welcome | snapshot(needs_full gesetzt oder erster Tick)
//	          tick    ─▶ delta (added/updated/removed) oder snapshot
//	Lücke im Assembler oder fullreq ─▶ nächster Rahmen wird ein
//	Voll-Schnappschuss; verlorene Pakete kosten eine Runde.
package session

import (
	"encoding/json"
	"sort"

	"github.com/Isalla/rustengine/services/netd/internal/control"
	"github.com/Isalla/rustengine/services/netd/internal/frame"
	"github.com/Isalla/rustengine/services/netd/internal/interest"
	"github.com/Isalla/rustengine/services/netd/internal/wire"
)

// IdleTicks, bevor ein stummer Kunde fallengelassen wird
// (50 ms Tick ⇒ 600 Ticks ≈ 30 s).
const IdleTicks = 600

// Packet ist ein Absender/Empfänger-Paar für die Auster.
type Packet struct {
	To   string // "host:port"
	Body []byte
}

type client struct {
	addr      string
	sessionID uint64 // == observer-ID == eigene entity-ID
	ownEntity bool
	seqOut    uint64
	lastSeen  uint64
	needsFull bool
	asm       frame.Assembler
	lastSent  map[uint64]interest.Entity
	helloSeen bool
	lastAckIn uint64
}

// Hub verbindet Steuerwelt (control.Server) und Frames.
type Hub struct {
	World    *control.Server
	TickMs   int
	tick     uint64
	clients  map[string]*client
	nextSess uint64
}

// NewHub baut einen Dienst um die gegebene Welt.
func NewHub(world *control.Server, tickMs int) *Hub {
	if tickMs <= 0 {
		tickMs = 50
	}
	return &Hub{World: world, TickMs: tickMs, clients: map[string]*client{}}
}

type helloBody struct {
	Observer *struct {
		Range      float64    `json:"range"`
		Layers     uint32     `json:"layers"`
		Team       uint8      `json:"team"`
		TeamVision bool       `json:"team_vision"`
		Max        int        `json:"max"`
		Pos        [3]float64 `json:"pos"`
	} `json:"observer"`
	Entity *struct {
		Radius float64 `json:"radius"`
		Layer  uint32  `json:"layer"`
		Team   uint8   `json:"team"`
		Kind   uint16  `json:"kind"`
	} `json:"entity"`
}

// HandlePacket verarbeitet einen eingegangenen Datagramm und gibt
// die Antwort-Datagramme zurück.
func (h *Hub) HandlePacket(addr string, data []byte) []Packet {
	f, err := frame.Decode(data)
	if err != nil {
		return nil // Rahmenmüll: schweigend verwerfen (kein Amplification-Bait)
	}
	c := h.clients[addr]
	if f.Type == frame.TypeHello {
		return h.onHello(addr, f)
	}
	if c == nil || !c.helloSeen {
		return nil // ohne Begrüßung wird nichts bedient
	}
	c.lastSeen = h.tick
	if f.Ack > c.lastAckIn {
		c.lastAckIn = f.Ack
	}
	switch f.Type {
	case frame.TypeMove:
		var pos struct {
			Pos [3]float64 `json:"pos"`
		}
		if json.Unmarshal(f.Body, &pos) == nil && c.ownEntity {
			h.World.MoveEntity(c.sessionID, pos.Pos)
		}
	case frame.TypePing:
		return h.send(c, frame.Frame{Type: frame.TypePong, Body: f.Body})
	case frame.TypeFullReq:
		c.needsFull = true
	case frame.TypeBye:
		h.drop(c)
	}
	return nil
}

func (h *Hub) onHello(addr string, f frame.Frame) []Packet {
	var body helloBody
	if len(f.Body) > 0 {
		if err := json.Unmarshal(f.Body, &body); err != nil || body.Observer == nil {
			return nil
		}
	} else {
		return nil
	}
	// Rebind: derselbe Absender darf erneut grüßen — die alte Sitzung
	// unter dieser Adresse wird dabei fallen gelassen.
	if old, ok := h.clients[addr]; ok {
		h.drop(old)
	}
	id := h.World.NextID()
	c := &client{
		addr: addr, sessionID: id, lastSeen: h.tick, needsFull: true,
		helloSeen: true, lastSent: map[uint64]interest.Entity{},
	}
	h.World.AddObserver(interest.Observer{
		ID: id, Range: body.Observer.Range, Layers: body.Observer.Layers,
		Team: body.Observer.Team, TeamVision: body.Observer.TeamVision,
		Max: body.Observer.Max, Pos: body.Observer.Pos,
	})
	if body.Entity != nil {
		c.ownEntity = true
		h.World.AddEntity(interest.Entity{
			ID: id, Pos: body.Observer.Pos, Radius: body.Entity.Radius,
			Layer: body.Entity.Layer, Team: body.Entity.Team, Alive: true,
			Kind: body.Entity.Kind,
		})
	}
	h.clients[addr] = c
	welcome, _ := json.Marshal(map[string]any{"session": id, "tick_ms": h.TickMs})
	out := h.send(c, frame.Frame{Type: frame.TypeWelcome, Body: welcome})
	return append(out, h.emitSnapshot(c)...)
}

// Pump rückt die Welt um einen Tick vor und fächert die Deltas auf.
func (h *Hub) Pump() []Packet {
	h.tick = h.World.Tick()
	var out []Packet
	ids := make([]string, 0, len(h.clients))
	for addr := range h.clients {
		ids = append(ids, addr)
	}
	sort.Strings(ids) // Sitzungsreihenfolge fest — Nachrichtenstabilität
	w := interest.NewWorld(h.World.Entities(), h.World.Cell)
	for _, addr := range ids {
		c := h.clients[addr]
		if h.tick-c.lastSeen > IdleTicks {
			h.drop(c)
			continue
		}
		obs, ok := h.observerByID(c.sessionID)
		if !ok {
			h.drop(c)
			continue
		}
		if c.needsFull {
			out = append(out, h.emitSnapshotWith(c, w, obs)...)
			continue
		}
		out = append(out, h.emitDeltaWith(c, w, obs)...)
	}
	return out
}

func (h *Hub) observerByID(id uint64) (interest.Observer, bool) {
	for _, o := range h.World.Observers() {
		if o.ID == id {
			return o, true
		}
	}
	return interest.Observer{}, false
}

func (h *Hub) emitSnapshot(c *client) []Packet {
	w := interest.NewWorld(h.World.Entities(), h.World.Cell)
	obs, ok := h.observerByID(c.sessionID)
	if !ok {
		return nil
	}
	return h.emitSnapshotWith(c, w, obs)
}

func (h *Hub) emitSnapshotWith(c *client, w *interest.World, obs interest.Observer) []Packet {
	visible := h.visibleEntities(w, obs)
	body := wire.EncodeSnapshot(h.tick, visible)
	c.lastSent = indexByID(visible)
	c.needsFull = false
	return h.send(c, frame.Frame{Type: frame.TypeSnapshot, Flags: frame.FlagFull, Body: body})
}

func (h *Hub) emitDeltaWith(c *client, w *interest.World, obs interest.Observer) []Packet {
	visible := h.visibleEntities(w, obs)
	now := indexByID(visible)
	var d wire.Delta
	d.Tick = h.tick
	for id, e := range now {
		old, ok := c.lastSent[id]
		if !ok {
			d.Added = append(d.Added, e)
		} else if old != e {
			d.Updated = append(d.Updated, e)
		}
	}
	for id := range c.lastSent {
		if _, ok := now[id]; !ok {
			d.Removed = append(d.Removed, id)
		}
	}
	if len(d.Added) == 0 && len(d.Updated) == 0 && len(d.Removed) == 0 {
		return nil // stille Welt: kein Rahmen, keine Seq
	}
	c.lastSent = now
	return h.send(c, frame.Frame{Type: frame.TypeDelta, Body: wire.EncodeDelta(d)})
}

func (h *Hub) visibleEntities(w *interest.World, obs interest.Observer) []interest.Entity {
	byID := indexByID(h.World.Entities())
	ids := w.Visible(obs)
	out := make([]interest.Entity, 0, len(ids))
	for _, id := range ids {
		if e, ok := byID[id]; ok {
			out = append(out, e)
		}
	}
	return out
}

// send rahmt einen Rahmen (mit laufender Seq), splittet ihn und
// sammelt die Datagramme ein.
func (h *Hub) send(c *client, f frame.Frame) []Packet {
	f.Seq = c.seqOut
	f.Ack = c.lastAckIn
	c.seqOut++
	var out []Packet
	for _, part := range frame.Split(f) {
		out = append(out, Packet{To: c.addr, Body: frame.Encode(part)})
	}
	return out
}

func (h *Hub) drop(c *client) {
	h.World.RemoveObserver(c.sessionID)
	if c.ownEntity {
		h.World.RemoveEntity(c.sessionID)
	}
	delete(h.clients, c.addr)
}

// Clients meldet die aktive Sitzungsanzahl (für Beweise und Status).
func (h *Hub) Clients() int { return len(h.clients) }

func indexByID(ents []interest.Entity) map[uint64]interest.Entity {
	m := make(map[uint64]interest.Entity, len(ents))
	for _, e := range ents {
		m[e.ID] = e
	}
	return m
}
