package control

import (
	"bytes"
	"encoding/json"
	"strings"
	"testing"
)

// kanalFahre — Skript durch Run jagen und die Ereigniszeilen einsammeln.
func kanalFahre(t *testing.T, skript string) []map[string]any {
	t.Helper()
	var out bytes.Buffer
	srv := NewServer(0)
	if err := srv.Run(strings.NewReader(skript), &out); err != nil {
		t.Fatalf("kanal: %v", err)
	}
	var ereignisse []map[string]any
	for _, zeile := range strings.Split(strings.TrimSpace(out.String()), "\n") {
		var e map[string]any
		if err := json.Unmarshal([]byte(zeile), &e); err != nil {
			t.Fatalf("zeile %q: %v", zeile, err)
		}
		ereignisse = append(ereignisse, e)
	}
	return ereignisse
}

func sichtVon(t *testing.T, ev []map[string]any, observer float64) string {
	t.Helper()
	for _, e := range ev {
		if e["event"] == "view" && e["observer"] == observer {
			ids, _ := json.Marshal(e["visible"])
			return strings.Trim(string(ids), "[]")
		}
	}
	t.Fatalf("kein view-ereignis für beobachter %v", observer)
	return ""
}

func TestKanalTicktSichtenNachGesetz(t *testing.T) {
	skript := `
{"cmd":"hello"}
{"cmd":"entity_add","entity":{"id":1,"pos":[10,0,0],"layer":1,"alive":true}}
{"cmd":"entity_add","entity":{"id":2,"pos":[1000,0,0],"layer":1,"alive":true}}
{"cmd":"entity_add","entity":{"id":3,"pos":[20,0,0],"layer":1,"team":0,"alive":false}}
{"cmd":"observer_add","observer":{"id":10,"pos":[0,0,0],"range":100,"layers":1,"team":0,"team_vision":true}}
{"cmd":"observer_add","observer":{"id":11,"pos":[0,0,0],"range":100,"layers":2}}
{"cmd":"observer_add","observer":{"id":12,"pos":[0,0,0],"range":100,"layers":1,"team":0,"team_vision":true,"max":1}}
{"cmd":"tick"}
{"cmd":"entity_move","id":2,"pos":[30,0,0]}
{"cmd":"tick"}
{"cmd":"entity_remove","id":1}
{"cmd":"tick"}
`
	ev := kanalFahre(t, skript)
	if ev[0]["event"] != "hello" || ev[0]["service"] != "netd" {
		t.Fatalf("hello: %v", ev[0])
	}
	// Erster Tick: 1 (Nähe), 3 (Geister-Sicht, Team 0); 2 zu fern;
	// o11 sieht wegen Ebenenmaske 2 nichts; o12 knickt auf den Nächsten.
	if got := sichtVon(t, ev, 10); got != "1,3" {
		t.Fatalf("tick1 o10: %q, erwartet 1,3", got)
	}
	if got := sichtVon(t, ev, 11); got != "" {
		t.Fatalf("tick1 o11: %q, erwartet leer", got)
	}
	if got := sichtVon(t, ev, 12); got != "1" {
		t.Fatalf("tick1 o12: %q, erwartet 1", got)
	}
	// Nach entity_move rückt 2 ins Bild — drittes view-Ereignis-Paar.
	views2 := 0
	var letzte string
	for _, e := range ev {
		if e["event"] == "view" && e["observer"] == float64(10) {
			views2++
			ids, _ := json.Marshal(e["visible"])
			letzte = strings.Trim(string(ids), "[]")
		}
	}
	if views2 != 3 {
		t.Fatalf("drei ticks für o10, gesehen %d", views2)
	}
	_ = letzte
	// Letzter Tick nach remove von 1: nur noch 2 (30 m) und Geist 3 (20 m).
	if letzte != "2,3" {
		t.Fatalf("tick3 o10: %q, erwartet 2,3", letzte)
	}
}

func TestKanalÜberlebtFehlerhafteZeilen(t *testing.T) {
	skript := `
{"cmd":"unbekannt"
{hallo}
{"cmd":"good"}
{"cmd":"hello"}
`
	ev := kanalFahre(t, skript)
	var fehler int
	var hello bool
	for _, e := range ev {
		if e["event"] == "error" {
			fehler++
		}
		if e["event"] == "hello" {
			hello = true
		}
	}
	// Zwei defekte Zeilen + ein unbekanntes Kommando „good“ = drei Fehler,
	// der Kanal bleibt trotzdem offen bis hello durch ist.
	if fehler != 3 || !hello {
		t.Fatalf("fehler=%d hello=%v (erwartet 3, true)", fehler, hello)
	}
}

func TestSeqZaehltMonoton(t *testing.T) {
	ev := kanalFahre(t, `{"cmd":"hello"}
{"cmd":"reset"}
{"cmd":"state"}`)
	var letzte float64
	for _, e := range ev {
		seq, ok := e["seq"].(float64)
		if !ok || seq <= letzte {
			t.Fatalf("seq nicht monoton: %v", e)
		}
		letzte = seq
	}
}
