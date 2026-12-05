// buildkit — build-farm and launcher file tools (M9).
//
// The tools speak one contract (docs/buildfarm.md): the manifest
// JSONL. A build farm plans against it, a launcher verifies and
// updates against it. Everything is deterministic and offline: the
// tools never reach the network (ADR-0004/ADR-0006) and always emit
// byte-identical output for byte-identical input.
package main

import (
	"encoding/json"
	"fmt"
	"io"
	"os"

	"github.com/Isalla/rustengine/services/buildkit/internal/asset"
)

const usage = `buildkit - build farm & launcher file tools (docs/buildfarm.md)

usage:
  buildkit manifest <dir> [-o out.jsonl]     hash the tree, write manifest JSONL
  buildkit verify   <dir> <manifest.jsonl>   recheck tree against manifest (exit 1 on drift)
  buildkit plan     <dir> [-stamp last.jsonl]  plan a rebuild: skip unchanged, rebuild new/changed
  buildkit diff     <a.jsonl> <b.jsonl>     launcher update list between two manifests
`

func main() {
	if len(os.Args) < 2 {
		fmt.Fprint(os.Stderr, usage)
		os.Exit(2)
	}
	var err error
	switch os.Args[1] {
	case "manifest":
		err = cmdManifest(os.Args[2:])
	case "verify":
		err = cmdVerify(os.Args[2:])
	case "plan":
		err = cmdPlan(os.Args[2:])
	case "diff":
		err = cmdDiff(os.Args[2:])
	case "-h", "--help", "help":
		fmt.Print(usage)
		return
	default:
		fmt.Fprintf(os.Stderr, "unknown command %q\n\n%s", os.Args[1], usage)
		os.Exit(2)
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, "buildkit:", err)
		os.Exit(1)
	}
}

// flagValue pulls "-name value" out of args (contract: at most one
// optional flag per command, positionals keep their order).
func flagValue(args []string, name string) ([]string, string, bool) {
	var rest []string
	var val string
	found := false
	for i := 0; i < len(args); i++ {
		if args[i] == name && i+1 < len(args) {
			val = args[i+1]
			i++
			found = true
			continue
		}
		rest = append(rest, args[i])
	}
	return rest, val, found
}

func cmdManifest(args []string) error {
	rest, out, hasOut := flagValue(args, "-o")
	if len(rest) != 1 {
		return fmt.Errorf("manifest wants <dir> [-o out.jsonl]")
	}
	recs, err := asset.Walk(rest[0])
	if err != nil {
		return err
	}
	w := io.Writer(os.Stdout)
	if hasOut {
		f, err := os.Create(out)
		if err != nil {
			return err
		}
		defer f.Close()
		w = f
	}
	return asset.WriteManifest(w, recs)
}

func cmdVerify(args []string) error {
	if len(args) != 2 {
		return fmt.Errorf("verify wants <dir> <manifest.jsonl>")
	}
	f, err := os.Open(args[1])
	if err != nil {
		return err
	}
	defer f.Close()
	recs, _, err := asset.ReadManifest(f)
	if err != nil {
		return err
	}
	probs, err := asset.Verify(args[0], recs)
	if err != nil {
		return err
	}
	lines := make([]string, 0, len(probs))
	for _, p := range probs {
		l, err := marshalLine(p)
		if err != nil {
			return err
		}
		lines = append(lines, l)
	}
	if err := asset.WriteJSONL(os.Stdout, lines); err != nil {
		return err
	}
	if len(probs) > 0 {
		os.Exit(1)
	}
	return nil
}

func cmdPlan(args []string) error {
	rest, stamp, hasStamp := flagValue(args, "-stamp")
	if len(rest) != 1 {
		return fmt.Errorf("plan wants <dir> [-stamp last.jsonl]")
	}
	recs, err := asset.Walk(rest[0])
	if err != nil {
		return err
	}
	var last []asset.Record
	if hasStamp {
		f, err := os.Open(stamp)
		if err != nil {
			return err
		}
		defer f.Close()
		last, _, err = asset.ReadManifest(f)
		if err != nil {
			return err
		}
	}
	lines := make([]string, 0, len(recs))
	for _, p := range asset.Plan(recs, last) {
		l, err := marshalLine(p)
		if err != nil {
			return err
		}
		lines = append(lines, l)
	}
	return asset.WriteJSONL(os.Stdout, lines)
}

func cmdDiff(args []string) error {
	if len(args) != 2 {
		return fmt.Errorf("diff wants <a.jsonl> <b.jsonl>")
	}
	read := func(p string) ([]asset.Record, error) {
		f, err := os.Open(p)
		if err != nil {
			return nil, err
		}
		defer f.Close()
		recs, _, err := asset.ReadManifest(f)
		return recs, err
	}
	a, err := read(args[0])
	if err != nil {
		return err
	}
	b, err := read(args[1])
	if err != nil {
		return err
	}
	lines := make([]string, 0)
	for _, c := range asset.Diff(a, b) {
		l, err := marshalLine(c)
		if err != nil {
			return err
		}
		lines = append(lines, l)
	}
	return asset.WriteJSONL(os.Stdout, lines)
}

func marshalLine(v any) (string, error) {
	b, err := json.Marshal(v)
	if err != nil {
		return "", err
	}
	return string(b), nil
}
