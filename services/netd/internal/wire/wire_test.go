package wire

import (
	"bytes"
	"encoding/hex"
	"os"
	"strings"
	"testing"

	"github.com/Isalla/rustengine/services/netd/internal/interest"
)

// goldenMust — das eingecheckte Golden-Fixture (liest auch Rust für
// sein Paritätstor; docs/netcode.md hält die Spezifikation fest).
func goldenMust(t *testing.T, name string) []byte {
	t.Helper()
	raw, err := os.ReadFile("../../testdata/" + name)
	if err != nil {
		t.Fatalf("fixture %s: %v", name, err)
	}
	b, err := hex.DecodeString(strings.TrimSpace(string(raw)))
	if err != nil {
		t.Fatalf("fixture %s hex: %v", name, err)
	}
	return b
}

func goldenEntity() interest.Entity {
	return interest.Entity{ID: 7, Pos: [3]float64{1, 2, 3}, Radius: 0.5, Layer: 3, Team: 2, Alive: true, Kind: 1}
}

func TestSchnappschussGolden(t *testing.T) {
	want := goldenMust(t, "snapshot.hex")
	got := EncodeSnapshot(42, []interest.Entity{goldenEntity()})
	if !bytes.Equal(got, want) {
		t.Fatalf("golden verletzt:\n got %x\nwant %x", got, want)
	}
	tick, ents, err := DecodeSnapshot(want)
	if err != nil || tick != 42 || len(ents) != 1 || ents[0] != goldenEntity() {
		t.Fatalf("decode: tick=%d ents=%v err=%v", tick, ents, err)
	}
}

func TestDeltaGolden(t *testing.T) {
	want := goldenMust(t, "delta.hex")
	got := EncodeDelta(Delta{Tick: 43, Added: []interest.Entity{goldenEntity()}, Removed: []uint64{9}})
	if !bytes.Equal(got, want) {
		t.Fatalf("golden verletzt:\n got %x\nwant %x", got, want)
	}
	d, err := DecodeDelta(want)
	if err != nil || d.Tick != 43 || len(d.Added) != 1 || d.Added[0] != goldenEntity() ||
		len(d.Updated) != 0 || len(d.Removed) != 1 || d.Removed[0] != 9 {
		t.Fatalf("decode: %+v err=%v", d, err)
	}
}

func TestRundlaufUndReihenfolgeUnabhaengig(t *testing.T) {
	ents := []interest.Entity{
		{ID: 9, Pos: [3]float64{-4, 0, 1}, Layer: 2, Team: 1, Kind: 3},
		goldenEntity(),
		{ID: 555, Pos: [3]float64{0, 0, 0}, Alive: true, Layer: 1},
	}
	a := EncodeSnapshot(1000, ents)
	b := EncodeSnapshot(1000, []interest.Entity{ents[2], ents[0], ents[1]})
	if !bytes.Equal(a, b) {
		t.Fatal("Kodierung hängt von der Reihenfolge der Eingabe ab")
	}
	_, back, err := DecodeSnapshot(a)
	if err != nil {
		t.Fatal(err)
	}
	for i := 1; i < len(back); i++ {
		if back[i-1].ID >= back[i].ID {
			t.Fatalf("runde Liste ungeordnet: %v", back)
		}
	}
	want := map[uint64]interest.Entity{9: ents[0], 7: ents[1], 555: ents[2]}
	for _, e := range back {
		if e != want[e.ID] {
			t.Fatalf("wertverfälschung bei %d: %+v", e.ID, e)
		}
	}
}

func TestDefekteRahmenWerfenFehler(t *testing.T) {
	gut := EncodeSnapshot(42, []interest.Entity{goldenEntity()})
	if _, _, err := DecodeSnapshot(gut[:len(gut)-1]); err == nil {
		t.Fatal("Stutzen muss Fehler geben")
	}
	if _, _, err := DecodeSnapshot(append(append([]byte{}, gut...), 0xFF)); err != ErrTrailing {
		t.Fatalf("Restbytes: %v", err)
	}
	if _, _, err := DecodeSnapshot([]byte("XXXX....")); err != ErrMagic {
		t.Fatalf("fremde magier: %v", err)
	}
	// Absichtlich doppelte IDs: count auf 2 heben und die Entity twice.
	doppelt := append([]byte{}, gut...)
	doppelt[6] = 2 // count
	doppelt = append(doppelt, gut[7:]...)
	if _, _, err := DecodeSnapshot(doppelt); err != ErrDuplicateID {
		t.Fatalf("doppelte ID: %v", err)
	}
	// Riesige count darf nicht allokiert werden, bevor die Bytes fehlen.
	bomb := append([]byte("WBN1\x00\x01"), []byte("\xff\xff\xff\xff\x0f")...)
	if _, _, err := DecodeSnapshot(bomb); err == nil {
		t.Fatal("count-Bombe muss fehlschlagen (abgeschnitten)")
	}
}
