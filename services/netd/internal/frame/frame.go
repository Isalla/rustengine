// Package frame ist die UDP-Frame-Ebene des Netcodes
// (docs/netcode.md §6). Jeder Datagramm-Inhalt ist ein Rahmen:
//
//	"WB" | typ u8 | flags u8 | seq varint | ack varint | körper
//
// Seq durchnummeriert die eigene Sende-Richtung, ack bestätigt die
// höchste lückenlos gehaltene Seq der Gegenrichtung. Große Delta- und
// Schnappschuss-Rahmen werden in Teilstücke von höchstens MTUBytes
// Bytes gesplittet; das letzte Teilstück trägt FlagLast. Ein Empfänger,
// der eine Lücke in den Rahmen-Seqs sieht, setzt needs_full und der
// nächste volle Zustand kommt als frischer Schnappschuss — verlorene
// Pakete kosten also eine Runde, keine Desynchronisation.
package frame

import (
	"encoding/binary"
	"errors"
)

// Rahmentypen (docs/netcode.md §6.1).
const (
	TypeHello    uint8 = 0x01 // kunde -> dienst: {observer, entity?}
	TypeWelcome  uint8 = 0x02 // dienst -> kunde: {session, tick_ms}
	TypeSnapshot uint8 = 0x03 // WBN1 (evtl. geteilt)
	TypeDelta    uint8 = 0x04 // WBD1 (evtl. geteilt)
	TypeMove     uint8 = 0x05 // kunde -> dienst: eigene position
	TypePing     uint8 = 0x06
	TypePong     uint8 = 0x07
	TypeBye      uint8 = 0x08
	TypeFullReq  uint8 = 0x09 // kunde verlangt neuen schnappschuss
)

// Flags-Bits.
const (
	FlagLast uint8 = 1 << 0 // letztes teilstück
	FlagFull uint8 = 1 << 1 // ramt gehört zu einem schnappschuss
)

// MTUBytes ist die harte Obergrenze für den Rahmeninhalt (Body plus
// Kopf) — unter der typischen Fragmentierungsschwelle von 1500 B.
const MTUBytes = 1200

var (
	ErrShortFrame = errors.New("frame: zu kurz")
	ErrBadMagic   = errors.New("frame: fremde magier")
	ErrBadVarint  = errors.New("frame: kaputter varint")
)

// Frame ist eindecodeder Rahmeninhalt.
type Frame struct {
	Type  uint8
	Flags uint8
	Seq   uint64
	Ack   uint64
	Body  []byte
}

// Encode schreibt den Rahmen als einen zusammenhängenden Puffer.
func Encode(f Frame) []byte {
	out := make([]byte, 0, 6+len(f.Body))
	out = append(out, 'W', 'B', f.Type, f.Flags)
	out = appendUvarint(out, f.Seq)
	out = appendUvarint(out, f.Ack)
	out = append(out, f.Body...)
	return out
}

// Decode liest einen Rahmen; Restbytes im Kopf sind erlaubt (Body),
// ein zu kurzer Datagramm ist ein Fehler.
func Decode(b []byte) (Frame, error) {
	if len(b) < 4 {
		return Frame{}, ErrShortFrame
	}
	if b[0] != 'W' || b[1] != 'B' {
		return Frame{}, ErrBadMagic
	}
	f := Frame{Type: b[2], Flags: b[3]}
	var n int
	f.Seq, n = binary.Uvarint(b[4:])
	if n <= 0 {
		return Frame{}, ErrBadVarint
	}
	rest := b[4+n:]
	f.Ack, n = binary.Uvarint(rest)
	if n <= 0 {
		return Frame{}, ErrBadVarint
	}
	f.Body = rest[n:]
	return f, nil
}

// Split zerlegt einen großen Rahmen-Inhalt in Teilstücke, deren
// Datagramme zusammen höchstens MTUBytes messen. Die Seq bleibt über
// alle Teilstücke gleich — der Empfänger setzt sie zu einem Body
// zusammen (Assembler) und zählt Lücken pro Seq.
func Split(f Frame) []Frame {
	head := 4 + uvarintLen(f.Seq) + uvarintLen(f.Ack)
	maxBody := MTUBytes - head
	if maxBody <= 0 || len(f.Body) <= maxBody {
		out := make([]byte, len(f.Body))
		copy(out, f.Body)
		f.Flags |= FlagLast
		f.Body = out
		return []Frame{f}
	}
	var out []Frame
	for i := 0; i < len(f.Body); i += maxBody {
		end := i + maxBody
		if end > len(f.Body) {
			end = len(f.Body)
		}
		part := Frame{Type: f.Type, Flags: f.Flags, Seq: f.Seq, Ack: f.Ack}
		part.Body = f.Body[i:end] // gemeinsam genutzter Speicher: nur lesen
		if end == len(f.Body) {
			part.Flags |= FlagLast
		}
		out = append(out, part)
	}
	return out
}

// Assembler setzt geteilte Rahmen wieder zusammen und meldet
// Lücken: Push gibt (vollständigen body, fertig, lückenlos) zurück.
// Ein Rahmen mit neuer Seq, während noch ein Teilstück fehlte,
// überwirft das Stückwerk und meldet lückenlos=false.
type Assembler struct {
	seq   uint64
	have  bool
	parts []byte
}

func (a *Assembler) Push(f Frame) (body []byte, complete bool, gap bool) {
	if a.have && f.Seq != a.seq {
		// Lücke: das alte Stückwerk ist wertlos.
		*a = Assembler{}
		gap = true
	}
	if f.Flags&FlagLast != 0 {
		if a.have && f.Seq == a.seq {
			out := append(append([]byte(nil), a.parts...), f.Body...)
			*a = Assembler{}
			return out, true, gap
		}
		if !a.have {
			return append([]byte(nil), f.Body...), true, gap
		}
		*a = Assembler{}
		return nil, false, true // letztes stück ohne anfang
	}
	a.parts = append(a.parts, f.Body...)
	a.seq = f.Seq
	a.have = true
	return nil, false, gap
}

func appendUvarint(out []byte, v uint64) []byte {
	var tmp [binary.MaxVarintLen64]byte
	n := binary.PutUvarint(tmp[:], v)
	return append(out, tmp[:n]...)
}

func uvarintLen(v uint64) int {
	var tmp [binary.MaxVarintLen64]byte
	return binary.PutUvarint(tmp[:], v)
}
