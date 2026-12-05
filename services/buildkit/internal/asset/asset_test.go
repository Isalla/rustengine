package asset

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// writeTree lays down a deterministic tree (paths are slash-relative).
func writeTree(t *testing.T, files map[string]string) string {
	t.Helper()
	root := t.TempDir()
	for rel, content := range files {
		full := filepath.Join(root, filepath.FromSlash(rel))
		if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(full, []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	return root
}

func sha(s string) string {
	h := sha256.Sum256([]byte(s))
	return hex.EncodeToString(h[:])
}

func TestWalkSortedAndHashed(t *testing.T) {
	root := writeTree(t, map[string]string{
		"zeta.txt":       "z",
		"sub/a.bin":      "aaa",
		"B.md":           "upper",
		"sub/deep/c.txt": "ccc",
	})
	recs, err := Walk(root)
	if err != nil {
		t.Fatal(err)
	}
	want := []string{"B.md", "sub/a.bin", "sub/deep/c.txt", "zeta.txt"}
	if len(recs) != len(want) {
		t.Fatalf("records = %d, want %d", len(recs), len(want))
	}
	for i, r := range recs {
		if r.Path != want[i] {
			t.Errorf("recs[%d].Path = %q, want %q", i, r.Path, want[i])
		}
	}
	if recs[0].Sha256 != sha("upper") || recs[0].Size != 5 {
		t.Errorf("B.md hash/size wrong: %+v", recs[0])
	}
}

// Golden: the manifest bytes for a fixed tree. If this ever changes,
// the contract changed - and with it every mirror (docs/buildfarm.md).
func TestManifestGoldenBytes(t *testing.T) {
	root := writeTree(t, map[string]string{"a.txt": "hallo", "b/c.txt": "welt"})
	recs, err := Walk(root)
	if err != nil {
		t.Fatal(err)
	}
	var buf bytes.Buffer
	if err := WriteManifest(&buf, recs); err != nil {
		t.Fatal(err)
	}
	lines := strings.Split(strings.TrimSuffix(buf.String(), "\n"), "\n")
	if len(lines) != 3 {
		t.Fatalf("lines = %d, want 3\n%s", len(lines), buf.String())
	}
	// Record lines: exact field order and compact spacing are contract.
	wantA := `{"path":"a.txt","sha256":"` + sha("hallo") + `","size":5}`
	wantB := `{"path":"b/c.txt","sha256":"` + sha("welt") + `","size":4}`
	if lines[0] != wantA {
		t.Errorf("line 0 = %s\nwant   %s", lines[0], wantA)
	}
	if lines[1] != wantB {
		t.Errorf("line 1 = %s\nwant   %s", lines[1], wantB)
	}
	// Footer digests the two record lines (each + LF).
	h := sha256.New()
	h.Write([]byte(wantA + "\n" + wantB + "\n"))
	wantFoot := `{"kind":"manifest","version":1,"count":2,"digest":"` + hex.EncodeToString(h.Sum(nil)) + `"}`
	if lines[2] != wantFoot {
		t.Errorf("line 2 = %s\nwant   %s", lines[2], wantFoot)
	}
	// Empty tree: footer only, digest over the empty stream.
	empty := t.TempDir()
	recs2, err := Walk(empty)
	if err != nil {
		t.Fatal(err)
	}
	buf.Reset()
	if err := WriteManifest(&buf, recs2); err != nil {
		t.Fatal(err)
	}
	h0 := sha256.Sum256(nil)
	wantEmpty := `{"kind":"manifest","version":1,"count":0,"digest":"` + hex.EncodeToString(h0[:]) + `"}` + "\n"
	if buf.String() != wantEmpty {
		t.Errorf("empty manifest = %q, want %q", buf.String(), wantEmpty)
	}
}

func TestDeterministicAcrossRuns(t *testing.T) {
	files := map[string]string{"x/1": "one", "x/2": "two", "x/3": "three"}
	root := writeTree(t, files)
	var first string
	for run := 0; run < 3; run++ {
		recs, err := Walk(root)
		if err != nil {
			t.Fatal(err)
		}
		var buf bytes.Buffer
		if err := WriteManifest(&buf, recs); err != nil {
			t.Fatal(err)
		}
		if run == 0 {
			first = buf.String()
		} else if buf.String() != first {
			t.Fatalf("run %d differs from run 0", run)
		}
	}
}

func TestReadManifestRoundtripAndLies(t *testing.T) {
	root := writeTree(t, map[string]string{"a": "1", "b/c": "22"})
	recs, err := Walk(root)
	if err != nil {
		t.Fatal(err)
	}
	var buf bytes.Buffer
	if err := WriteManifest(&buf, recs); err != nil {
		t.Fatal(err)
	}
	got, foot, err := ReadManifest(strings.NewReader(buf.String()))
	if err != nil {
		t.Fatal(err)
	}
	if foot.Count != 2 || len(got) != 2 || got[1].Path != "b/c" {
		t.Fatalf("roundtrip wrong: %+v %+v", got, foot)
	}
	// A tampered record must break the footer check.
	tampered := strings.Replace(buf.String(), `"size":1`, `"size":99`, 1)
	if _, _, err := ReadManifest(strings.NewReader(tampered)); err == nil {
		t.Fatal("tampered manifest accepted")
	}
	// Missing footer.
	noFoot := strings.SplitN(buf.String(), "\n", 2)[0] + "\n"
	if _, _, err := ReadManifest(strings.NewReader(noFoot)); err == nil {
		t.Fatal("footer-less manifest accepted")
	}
	// Two footers.
	two := buf.String() + strings.Split(strings.TrimSuffix(buf.String(), "\n"), "\n")[2] + "\n"
	if _, _, err := ReadManifest(strings.NewReader(two)); err == nil {
		t.Fatal("double footer accepted")
	}
}

func TestVerifyCoversAllDrift(t *testing.T) {
	root := writeTree(t, map[string]string{
		"same.txt":    "keep",
		"changed.txt": "orig",
		"grown.txt":   "abc",
		"gone.txt":    "bye",
	})
	recs, err := Walk(root)
	if err != nil {
		t.Fatal(err)
	}
	probs, err := Verify(root, recs)
	if err != nil {
		t.Fatal(err)
	}
	if len(probs) != 0 {
		t.Fatalf("clean tree reports %v", probs)
	}
	// drift: content change with equal size, size change, deletion
	if err := os.WriteFile(filepath.Join(root, "changed.txt"), []byte("modi"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "grown.txt"), []byte("abcdefgh"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(filepath.Join(root, "gone.txt")); err != nil {
		t.Fatal(err)
	}
	// An extra file is NOT a problem (plan/diff handle additions).
	if err := os.WriteFile(filepath.Join(root, "extra.txt"), []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	probs, err = Verify(root, recs)
	if err != nil {
		t.Fatal(err)
	}
	want := []Problem{
		{"changed.txt", "sha256"},
		{"gone.txt", "missing"},
		{"grown.txt", "size"},
	}
	if len(probs) != len(want) {
		t.Fatalf("probs = %+v, want %+v", probs, want)
	}
	for i, w := range want {
		if probs[i] != w {
			t.Errorf("probs[%d] = %+v, want %+v", i, probs[i], w)
		}
	}
}

func TestPlanSkipsOnlyIdenticalHashes(t *testing.T) {
	root := writeTree(t, map[string]string{
		"keep.txt":  "same",
		"edit.txt":  "new",
		"brand.txt": "fresh",
	})
	cur, err := Walk(root)
	if err != nil {
		t.Fatal(err)
	}
	last := []Record{
		{Path: "keep.txt", Sha256: sha("same"), Size: 4},
		{Path: "edit.txt", Sha256: sha("old"), Size: 3},
	}
	lines := Plan(cur, last)
	got := map[string]string{}
	for _, l := range lines {
		got[l.Path] = l.Action
	}
	want := map[string]string{"brand.txt": "rebuild", "edit.txt": "rebuild", "keep.txt": "skip"}
	for p, w := range want {
		if got[p] != w {
			t.Errorf("plan[%s] = %q, want %q", p, got[p], w)
		}
	}
	if len(lines) != len(want) {
		t.Fatalf("plan len = %d, want %d", len(lines), len(want))
	}
	// Without a stamp everything rebuilds.
	for _, l := range Plan(cur, nil) {
		if l.Action != "rebuild" {
			t.Fatalf("plan without stamp must rebuild all, got %+v", l)
		}
	}
}

func TestDiffClassifiesSorted(t *testing.T) {
	a := []Record{{"a.txt", sha("1"), 1}, {"b.txt", sha("2"), 1}, {"gone.txt", sha("g"), 1}}
	b := []Record{{"a.txt", sha("1"), 1}, {"b.txt", sha("CHANGED"), 1}, {"new.txt", sha("n"), 1}}
	got := Diff(a, b)
	want := []Change{
		{"b.txt", "changed"},
		{"gone.txt", "removed"},
		{"new.txt", "added"},
	}
	if len(got) != len(want) {
		t.Fatalf("diff = %+v, want %+v", got, want)
	}
	for i, w := range want {
		if got[i] != w {
			t.Errorf("diff[%d] = %+v, want %+v", i, got[i], w)
		}
	}
	// Identical manifests: no lines at all (unchanged stays silent).
	if d := Diff(a, a); len(d) != 0 {
		t.Fatalf("identical diff = %+v", d)
	}
}
