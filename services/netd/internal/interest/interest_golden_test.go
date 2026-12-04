package interest

import (
	"bufio"
	"encoding/json"
	"os"
	"strings"
	"testing"
)

// TestGoldenesInterestgesetz prüft die sprachübergreifende Musterdatei
// testdata/interest.txt (Generator: cmd/interest-corpus). Jedes Muster
// muss dem BruteForce-Referenzgesetz UND dem Gitter gleich sein — so
// hält eine einzige Datei beide Go-Pfade und den Rust-Spiegel
// (crates/re-net/tests/parity.rs liest dieselbe Datei) an dieselbe
// Kette (docs/netcode.md §4, ADR-0006).

type musterFall struct {
	Name     string   `json:"name"`
	Obs      Observer `json:"observer"`
	Entities []Entity `json:"entities"`
	Expected []uint64 `json:"expected"`
}

func ladeMuster(t *testing.T) []musterFall {
	t.Helper()
	raw, err := os.ReadFile("../../testdata/interest.txt")
	if err != nil {
		t.Fatalf("musterdatei: %v", err)
	}
	var fälle []musterFall
	sc := bufio.NewScanner(strings.NewReader(string(raw)))
	for nr := 1; sc.Scan(); nr++ {
		line := strings.TrimSpace(sc.Text())
		if line == "" {
			continue
		}
		var f musterFall
		if err := json.Unmarshal([]byte(line), &f); err != nil {
			t.Fatalf("zeile %d: %v", nr, err)
		}
		fälle = append(fälle, f)
	}
	if len(fälle) < 8 {
		t.Fatalf("das Goldene muss die Regeln breit abdecken, fand %d Fälle", len(fälle))
	}
	return fälle
}

func eq(t *testing.T, label string, got, want []uint64) {
	t.Helper()
	if len(got) != len(want) {
		t.Fatalf("%s: got %v, want %v", label, got, want)
	}
	for i := range got {
		if got[i] != want[i] {
			t.Fatalf("%s: got %v, want %v", label, got, want)
		}
	}
}

func TestGoldenesInterestgesetz(t *testing.T) {
	for _, f := range ladeMuster(t) {
		if got := BruteForce(f.Obs, f.Entities); !sameSlice(got, f.Expected) {
			t.Fatalf("%s: brute %v, golden %v", f.Name, got, f.Expected)
		}
		for _, zelle := range []float64{0, DefaultCell, 4096.0} {
			// 0 prüft die Default-Auswahl; Riesen-Zellweiten dürfen
			// dasselbe liefern. winzige Zellen bleiben fern: mit einer
			// Hülle von 600 m Radius wären Millionen Zellen zu scannen —
			// das ist Laufzeit, kein Gesetz.
			if got := Compute(f.Obs, f.Entities, zelle); !sameSlice(got, f.Expected) {
				t.Fatalf("%s: gitter zelle=%v liefert %v, golden %v", f.Name, zelle, got, f.Expected)
			}
		}
	}
}

func sameSlice(a, b []uint64) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

// TestGoldenerzeugerTreu: der Generator muss reproduzierbar sein — die
// Datei ändert sich nicht, wenn man sie aus denselben Mustern neu
// schreibt (kein Hash-Zufall, keine Zeit).
func TestGoldenerzeugerTreu(t *testing.T) {
	raw, err := os.ReadFile("../../testdata/interest.txt")
	if err != nil {
		t.Fatalf("musterdatei: %v", err)
	}
	sc := bufio.NewScanner(strings.NewReader(string(raw)))
	var nachbau strings.Builder
	enc := json.NewEncoder(&nachbau)
	for sc.Scan() {
		line := strings.TrimSpace(sc.Text())
		if line == "" {
			continue
		}
		var f musterFall
		if err := json.Unmarshal([]byte(line), &f); err != nil {
			t.Fatal(err)
		}
		f.Expected = BruteForce(f.Obs, f.Entities)
		if f.Expected == nil {
			f.Expected = []uint64{}
		}
		if err := enc.Encode(f); err != nil {
			t.Fatal(err)
		}
	}
	if nachbau.String() != string(raw) {
		t.Fatal("das Goldene ist nicht reproduzierbar — Generator nachziehen")
	}
}
