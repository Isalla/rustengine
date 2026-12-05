// Package asset defines the build-farm and launcher file contract: a
// deterministic, sorted JSONL manifest of a directory tree, the plan a
// build farm derives from it, and the diff a launcher derives to update
// a tree in place. Everything is deterministic: same tree, same bytes,
// on every run and every machine (parity doctrine: tools mirror the
// reference step by step and never fake results).
package asset

import (
	"bufio"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
)

// Version is the manifest schema version written into the footer.
const Version = 1

// Record describes one regular file. Field order is contractual: the
// JSONL lines encode path, sha256, size in exactly this order.
type Record struct {
	Path   string `json:"path"`
	Sha256 string `json:"sha256"`
	Size   int64  `json:"size"`
}

// Footer is the last JSONL line of a manifest; it commits to the
// record lines above it via Digest.
type Footer struct {
	Kind    string `json:"kind"`
	Version int    `json:"version"`
	Count   int    `json:"count"`
	Digest  string `json:"digest"`
}

// FileSHA256 hashes a file and returns the lowercase hex digest.
func FileSHA256(path string) (string, error) {
	f, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer f.Close()
	h := sha256.New()
	if _, err := io.Copy(h, f); err != nil {
		return "", err
	}
	return hex.EncodeToString(h.Sum(nil)), nil
}

// Walk collects every regular file below root as records with
// slash-separated paths relative to root, sorted byte-wise. Symlinks
// and directories are not entries; unreadable files are errors.
func Walk(root string) ([]Record, error) {
	var recs []Record
	err := filepath.WalkDir(root, func(p string, d os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if d.IsDir() || !d.Type().IsRegular() {
			return nil
		}
		info, err := d.Info()
		if err != nil {
			return err
		}
		rel, err := filepath.Rel(root, p)
		if err != nil {
			return err
		}
		sum, err := FileSHA256(p)
		if err != nil {
			return err
		}
		recs = append(recs, Record{
			Path:   filepath.ToSlash(rel),
			Sha256: sum,
			Size:   info.Size(),
		})
		return nil
	})
	if err != nil {
		return nil, err
	}
	sort.Slice(recs, func(i, j int) bool { return recs[i].Path < recs[j].Path })
	return recs, nil
}

// Digest commits to the record lines: sha256 over each line followed
// by a single LF, lowercase hex. Empty input digests the empty stream.
func Digest(lines []string) string {
	h := sha256.New()
	for _, l := range lines {
		h.Write([]byte(l))
		h.Write([]byte{'\n'})
	}
	return hex.EncodeToString(h.Sum(nil))
}

func jsonLine(v any) (string, error) {
	b, err := json.Marshal(v)
	if err != nil {
		return "", err
	}
	return string(b), nil
}

// RecordLines renders all record lines in contract order.
func RecordLines(recs []Record) ([]string, error) {
	out := make([]string, 0, len(recs))
	for _, r := range recs {
		l, err := jsonLine(r)
		if err != nil {
			return nil, err
		}
		out = append(out, l)
	}
	return out, nil
}

// FooterLine renders the JSONL footer line committing to recs.
func FooterLine(recs []Record) (string, error) {
	lines, err := RecordLines(recs)
	if err != nil {
		return "", err
	}
	return jsonLine(Footer{Kind: "manifest", Version: Version, Count: len(recs), Digest: Digest(lines)})
}

// WriteJSONL writes lines with LF endings.
func WriteJSONL(w io.Writer, lines []string) error {
	bw := bufio.NewWriter(w)
	for _, l := range lines {
		if _, err := bw.WriteString(l + "\n"); err != nil {
			return err
		}
	}
	return bw.Flush()
}

// WriteManifest writes the manifest JSONL (record lines + footer) for
// recs to w.
func WriteManifest(w io.Writer, recs []Record) error {
	lines, err := RecordLines(recs)
	if err != nil {
		return err
	}
	footer, err := FooterLine(recs)
	if err != nil {
		return err
	}
	return WriteJSONL(w, append(lines, footer))
}

// ReadManifest parses manifest JSONL: any number of record lines, one
// footer line anywhere marked by "kind". It validates that the footer
// count and digest match the records exactly: a manifest that lies is
// rejected, not trusted.
func ReadManifest(r io.Reader) ([]Record, Footer, error) {
	dec := json.NewDecoder(r)
	var recs []Record
	var foot *Footer
	for {
		var raw json.RawMessage
		if err := dec.Decode(&raw); err != nil {
			if err == io.EOF {
				break
			}
			return nil, Footer{}, fmt.Errorf("manifest line: %w", err)
		}
		var probe struct {
			Kind string `json:"kind"`
		}
		if err := json.Unmarshal(raw, &probe); err != nil {
			return nil, Footer{}, err
		}
		if probe.Kind != "" {
			var f Footer
			if err := json.Unmarshal(raw, &f); err != nil {
				return nil, Footer{}, err
			}
			if foot != nil {
				return nil, Footer{}, fmt.Errorf("manifest: two footers")
			}
			foot = &f
			continue
		}
		var rec Record
		if err := json.Unmarshal(raw, &rec); err != nil {
			return nil, Footer{}, err
		}
		recs = append(recs, rec)
	}
	if foot == nil {
		return nil, Footer{}, fmt.Errorf("manifest: footer missing")
	}
	lines, err := RecordLines(recs)
	if err != nil {
		return nil, Footer{}, err
	}
	if foot.Count != len(recs) || foot.Digest != Digest(lines) {
		return nil, Footer{}, fmt.Errorf("manifest: footer does not match records")
	}
	return recs, *foot, nil
}

// Problem is a verify finding; one JSONL line per broken file.
type Problem struct {
	Path    string `json:"path"`
	Problem string `json:"problem"`
}

// Verify rehashes the tree below root against the records and reports
// missing files, size drift and hash drift as problems (sorted by
// path). Extra files in the tree are not problems: the plan and diff
// tools cover additions.
func Verify(root string, recs []Record) ([]Problem, error) {
	var probs []Problem
	for _, rec := range recs {
		full := filepath.Join(root, filepath.FromSlash(rec.Path))
		info, err := os.Stat(full)
		if err != nil {
			probs = append(probs, Problem{Path: rec.Path, Problem: "missing"})
			continue
		}
		if !info.Mode().IsRegular() {
			probs = append(probs, Problem{Path: rec.Path, Problem: "not-a-file"})
			continue
		}
		if info.Size() != rec.Size {
			probs = append(probs, Problem{Path: rec.Path, Problem: "size"})
			continue
		}
		sum, err := FileSHA256(full)
		if err != nil {
			return nil, err
		}
		if sum != rec.Sha256 {
			probs = append(probs, Problem{Path: rec.Path, Problem: "sha256"})
		}
	}
	sort.Slice(probs, func(i, j int) bool { return probs[i].Path < probs[j].Path })
	return probs, nil
}

// PlanLine is one plan entry: the record plus the derived action.
type PlanLine struct {
	Path   string `json:"path"`
	Sha256 string `json:"sha256"`
	Size   int64  `json:"size"`
	Action string `json:"action"`
}

// Plan diffs a fresh tree walk against the last known manifest: files
// whose hash differs (or that are new) must be rebuilt, unchanged
// files are skipped. Input records must be sorted; output is
// deterministic.
func Plan(recs []Record, last []Record) []PlanLine {
	prev := make(map[string]string, len(last))
	for _, r := range last {
		prev[r.Path] = r.Sha256
	}
	out := make([]PlanLine, 0, len(recs))
	for _, r := range recs {
		act := "rebuild"
		if prev[r.Path] == r.Sha256 {
			act = "skip"
		}
		out = append(out, PlanLine{Path: r.Path, Sha256: r.Sha256, Size: r.Size, Action: act})
	}
	return out
}

// Change is a diff entry between two manifests (launcher update list).
type Change struct {
	Path   string `json:"path"`
	Change string `json:"change"`
}

// Diff classifies paths as added, removed or changed; unchanged paths
// are omitted. Sorted by path, deterministic.
func Diff(a, b []Record) []Change {
	am := make(map[string]string, len(a))
	for _, r := range a {
		am[r.Path] = r.Sha256
	}
	bm := make(map[string]string, len(b))
	for _, r := range b {
		bm[r.Path] = r.Sha256
	}
	seen := make(map[string]bool, len(am)+len(bm))
	var out []Change
	for _, r := range a {
		if seen[r.Path] {
			continue
		}
		seen[r.Path] = true
		hb, ok := bm[r.Path]
		switch {
		case !ok:
			out = append(out, Change{Path: r.Path, Change: "removed"})
		case hb != r.Sha256:
			out = append(out, Change{Path: r.Path, Change: "changed"})
		}
	}
	for _, r := range b {
		if !seen[r.Path] {
			out = append(out, Change{Path: r.Path, Change: "added"})
		}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Path < out[j].Path })
	return out
}
