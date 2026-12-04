// Package wire ist der sprachneutrale Binär-Codec des Netcodes:
// Schnappschüsse und Deltas, Byte für Byte spezifiziert in
// docs/netcode.md. Rust und Go spiegeln einander über eingecheckte
// Golden-Fixtures (ADR-0006) — kein Protobuf, keine Codegenerierung.
//
// Kodierung durchweg: vorzeichenlose LEB128-varints für Ganzzahlen,
// IEEE-754 double little-endian für Koordinaten, Feldreihenfolge wie
// in der Spezifikation. Alle Listen sind aufsteigend nach ID sortiert;
// dieselben Werte ergeben stets dieselben Bytes.
package wire

import (
	"encoding/binary"
	"errors"
	"fmt"
	"math"
	"sort"

	"github.com/Isalla/rustengine/services/netd/internal/interest"
)

// Magier der beiden Rahmen-Typen (4 Bytes, ASCII).
const (
	MagicSnapshot = "WBN1"
	MagicDelta    = "WBD1"
)

// Bit 0 desalive-Flags eines Eintrags.
const flagAlive = 1 << 0

// Fehler der Leitung — bewusst grob: ein Kunden-Parser verwirft den
// Rahmen und wartet auf den nächsten Schnappschuss.
var (
	ErrTruncated   = errors.New("wire: datensatz abgeschnitten")
	ErrMagic       = errors.New("wire: fremde magier")
	ErrTrailing    = errors.New("wire: restbytes nach dem letzten feld")
	ErrDuplicateID = errors.New("wire: doppelte entity-id")
	ErrUnsorted    = errors.New("wire: ids nicht aufsteigend")
)

// Delta beschreibt die Differenz zweier aufeinanderfolgender
// Schnappschüsse: neu sichtbar, unverändert in Sicht, nicht mehr da.
type Delta struct {
	Tick    uint64
	Added   []interest.Entity
	Updated []interest.Entity
	Removed []uint64
}

// EncodeSnapshot kodiert einen Voll-Schnappschuss (docs/netcode.md §S).
func EncodeSnapshot(tick uint64, ents []interest.Entity) []byte {
	sorted := sortedCopy(ents)
	out := make([]byte, 0, 16+len(sorted)*42)
	out = append(out, MagicSnapshot...)
	out = append(out, 0) // flags: reserviert, muss 0 sein
	out = appendUvarint(out, tick)
	out = appendUvarint(out, uint64(len(sorted)))
	for _, e := range sorted {
		out = appendEntity(out, e)
	}
	return out
}

// EncodeDelta kodiert eine Differenz (docs/netcode.md §D).
func EncodeDelta(d Delta) []byte {
	out := make([]byte, 0, 32)
	out = append(out, MagicDelta...)
	out = append(out, 0)
	out = appendUvarint(out, d.Tick)
	for _, list := range [][]interest.Entity{d.Added, d.Updated} {
		sorted := sortedCopy(list)
		out = appendUvarint(out, uint64(len(sorted)))
		for _, e := range sorted {
			out = appendEntity(out, e)
		}
	}
	rem := append([]uint64(nil), d.Removed...)
	sort.Slice(rem, func(i, j int) bool { return rem[i] < rem[j] })
	out = appendUvarint(out, uint64(len(rem)))
	for _, id := range rem {
		out = appendUvarint(out, id)
	}
	return out
}

// DecodeSnapshot liest einen Voll-Schnappschuss und prüft Ordnung.
func DecodeSnapshot(b []byte) (uint64, []interest.Entity, error) {
	r := &reader{buf: b}
	if !r.mag(MagicSnapshot) {
		return 0, nil, ErrMagic
	}
	if r.u8() != 0 {
		return 0, nil, errors.New("wire: reservierte flags gesetzt")
	}
	tick := r.uvarint()
	n := r.uvarint()
	ents := make([]interest.Entity, 0, capOf(n))
	var lastID uint64
	for i := uint64(0); i < n && r.err == nil; i++ {
		e := r.entity()
		if i > 0 {
			if e.ID == lastID {
				return 0, nil, ErrDuplicateID
			}
			if e.ID < lastID {
				return 0, nil, ErrUnsorted
			}
		}
		lastID = e.ID
		ents = append(ents, e)
	}
	if r.err != nil {
		return 0, nil, r.err
	}
	if r.pos != len(r.buf) {
		return 0, nil, ErrTrailing
	}
	return tick, ents, nil
}

// DecodeDelta liest eine Differenz und prüft Ordnung.
func DecodeDelta(b []byte) (Delta, error) {
	r := &reader{buf: b}
	var d Delta
	if !r.mag(MagicDelta) {
		return d, ErrMagic
	}
	if r.u8() != 0 {
		return d, errors.New("wire: reservierte flags gesetzt")
	}
	d.Tick = r.uvarint()
	d.Added = r.entities()
	d.Updated = r.entities()
	n := r.uvarint()
	d.Removed = make([]uint64, 0, capOf(n))
	for i := uint64(0); i < n && r.err == nil; i++ {
		d.Removed = append(d.Removed, r.uvarint())
	}
	if r.err == nil && !sortedIDs(d.Removed) {
		r.err = ErrUnsorted
	}
	if r.err != nil {
		return d, r.err
	}
	if r.pos != len(r.buf) {
		return d, ErrTrailing
	}
	return d, nil
}

func sortedIDs(ids []uint64) bool {
	for i := 1; i < len(ids); i++ {
		if ids[i-1] >= ids[i] {
			return false
		}
	}
	return true
}

func sortedCopy(list []interest.Entity) []interest.Entity {
	out := append([]interest.Entity(nil), list...)
	sort.Slice(out, func(i, j int) bool { return out[i].ID < out[j].ID })
	return out
}

func appendEntity(out []byte, e interest.Entity) []byte {
	out = appendUvarint(out, e.ID)
	out = appendUvarint(out, uint64(e.Kind))
	out = append(out, e.Team)
	alive := byte(0)
	if e.Alive {
		alive = flagAlive
	}
	out = append(out, alive)
	for _, v := range e.Pos {
		out = appendFloat(out, v)
	}
	out = appendFloat(out, e.Radius)
	out = appendUvarint(out, uint64(e.Layer))
	return out
}

// ── primitives ──────────────────────────────────────────────────────

func appendUvarint(out []byte, v uint64) []byte {
	var tmp [binary.MaxVarintLen64]byte
	n := binary.PutUvarint(tmp[:], v)
	return append(out, tmp[:n]...)
}

func appendFloat(out []byte, f float64) []byte {
	var tmp [8]byte
	binary.LittleEndian.PutUint64(tmp[:], math.Float64bits(f))
	return append(out, tmp[:]...)
}

type reader struct {
	buf []byte
	pos int
	err error
}

func (r *reader) take(n int) []byte {
	if r.err != nil {
		return nil
	}
	if r.pos+n > len(r.buf) {
		r.err = ErrTruncated
		return nil
	}
	b := r.buf[r.pos : r.pos+n]
	r.pos += n
	return b
}

func (r *reader) mag(m string) bool {
	return r.err == nil && string(r.take(4)) == m
}

func (r *reader) u8() byte {
	b := r.take(1)
	if b == nil {
		return 0
	}
	return b[0]
}

func (r *reader) uvarint() uint64 {
	if r.err != nil {
		return 0
	}
	v, n := binary.Uvarint(r.buf[r.pos:])
	if n <= 0 {
		r.err = fmt.Errorf("%w: varint an byte %d", ErrTruncated, r.pos)
		return 0
	}
	r.pos += n
	return v
}

func (r *reader) float64() float64 {
	b := r.take(8)
	if b == nil {
		return 0
	}
	return math.Float64frombits(binary.LittleEndian.Uint64(b))
}

func (r *reader) entity() interest.Entity {
	var e interest.Entity
	e.ID = r.uvarint()
	e.Kind = uint16(r.uvarint())
	e.Team = r.u8()
	e.Alive = r.u8()&flagAlive != 0
	e.Pos[0], e.Pos[1], e.Pos[2] = r.float64(), r.float64(), r.float64()
	e.Radius = r.float64()
	e.Layer = uint32(r.uvarint())
	return e
}

func (r *reader) entities() []interest.Entity {
	n := r.uvarint()
	list := make([]interest.Entity, 0, capOf(n))
	var lastID uint64
	for i := uint64(0); i < n && r.err == nil; i++ {
		e := r.entity()
		if i > 0 && e.ID <= lastID {
			r.err = ErrUnsorted
			return nil
		}
		lastID = e.ID
		list = append(list, e)
	}
	return list
}

// capOf begrenzt die Vorreservierung gegen präparierte Rahmen — ein
// Rahmen kündigt höchstens 65 536 Einträge an (eine volle Region),
// mehr zu allokieren als Bytes da sein können, darf kein Client tun.
func capOf(n uint64) int {
	const limit = 1 << 16
	if n > limit {
		return limit
	}
	return int(n)
}
