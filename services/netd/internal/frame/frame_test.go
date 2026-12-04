package frame

import (
	"bytes"
	"encoding/hex"
	"testing"
)

func TestHelloGolden(t *testing.T) {
	// Handfester Golden-Rahmen: hello, seq 1, ack 0, body "{}".
	f := Frame{Type: TypeHello, Seq: 1, Ack: 0, Body: []byte("{}")}
	got := Encode(f)
	want := "5742010001007b7d"
	if hex.EncodeToString(got) != want {
		t.Fatalf("golden hello: %x, erwartet %s", got, want)
	}
	back, err := Decode(got)
	if err != nil || back.Type != TypeHello || back.Seq != 1 || !bytes.Equal(back.Body, []byte("{}")) {
		t.Fatalf("roundtrip: %+v err=%v", back, err)
	}
}

func TestKurzeRahmen(t *testing.T) {
	if _, err := Decode([]byte("W")); err != ErrShortFrame {
		t.Fatalf("kurz: %v", err)
	}
	if _, err := Decode([]byte("XX01234")); err != ErrBadMagic {
		t.Fatalf("magier: %v", err)
	}
	if _, err := Decode([]byte("WB\x03\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\x7f")); err != ErrBadVarint {
		t.Fatalf("varint: %v", err)
	}
}

func TestSplitUndAssembler(t *testing.T) {
	body := bytes.Repeat([]byte("A"), 5000)
	f := Frame{Type: TypeDelta, Flags: FlagFull, Seq: 9, Ack: 3, Body: body}
	teile := Split(f)
	if len(teile) < 5 {
		t.Fatalf("erwartet mehrere teilstücke, bekam %d", len(teile))
	}
	var a Assembler
	var zusammen []byte
	fertig := false
	for _, te := range teile {
		if len(Encode(te)) > MTUBytes {
			t.Fatalf("teilstück %d B über MTU", len(Encode(te)))
		}
		got, complete, gap := a.Push(te)
		if gap {
			t.Fatal("lückenloser stream darf keine lücke melden")
		}
		if complete {
			zusammen = got
			fertig = true
		}
	}
	if !fertig || !bytes.Equal(zusammen, body) {
		t.Fatalf("reassembly falsch: fertig=%v len=%d", fertig, len(zusammen))
	}
}

func TestAssemblerMeldetLücke(t *testing.T) {
	body := bytes.Repeat([]byte("B"), 5000)
	teile := Split(Frame{Type: TypeDelta, Seq: 5, Body: body})
	var a Assembler
	a.Push(teile[0]) // erstes stück ohne last
	// Nächster Rahmen kommt mit anderer Seq — Stückwerk muss verwerfen.
	_, _, gap := a.Push(Frame{Type: TypeDelta, Seq: 7, Flags: FlagLast, Body: []byte("x")})
	if !gap {
		t.Fatal("lücke nicht erkannt")
	}
}
