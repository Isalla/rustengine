// netd — der Netcode-Dienst des Engine-Netzes (M9, ADR-0006).
//
// ohne -listen: reine JSONL-Steuer-Ebene auf Stdio (Schachtel A).
// mit   -listen: derselbe Weltzustand bedient zusätzlich UDP-Kunden
//
//	(Schachtel B) — Handshake, Schnappschüsse, Deltas,
//	Interest-Gesetz. Ein Actor-Goroutine serialisiert
//	Stdio-Zeilen, Pakete und Tick, die Welt bleibt
//	deterministisch.
//
// Endpunkte nennt der Mensch (ADR-0004): ohne -listen passiert
// networkmäßig nichts, mit -listen bindet nur die angegebene Adresse.
//
// Benutzng:
//
//	netd [-cell meter] [-listen 127.0.0.1:7777] [-tick-ms 50] \
//	     < befehle.jsonl
package main

import (
	"bufio"
	"flag"
	"net"
	"os"
	"time"

	"github.com/Isalla/rustengine/services/netd/internal/control"
	"github.com/Isalla/rustengine/services/netd/internal/session"
)

func main() {
	cell := flag.Float64("cell", 64.0, "Kantenlänge des Interest-Gitters (Meter)")
	listen := flag.String("listen", "", "UDP-Rahmen-Ebene auf dieser Adresse (z. B. 127.0.0.1:7777; leer = aus)")
	tickMs := flag.Int("tick-ms", 50, "Taktrate der Rahmen-Ebene in Millisekunden")
	flag.Parse()

	srv := control.NewServer(*cell)
	if *listen == "" {
		if err := srv.Run(os.Stdin, os.Stdout); err != nil {
			fatal(err)
		}
		return
	}
	udp, err := net.ListenPacket("udp", *listen)
	if err != nil {
		fatal(err)
	}
	defer udp.Close()
	hub := session.NewHub(srv, *tickMs)

	type zeile struct{ raw []byte }
	lines := make(chan zeile, 64)
	go func() {
		sc := bufio.NewScanner(os.Stdin)
		sc.Buffer(make([]byte, 0, 64*1024), 4*1024*1024)
		for sc.Scan() {
			line := append([]byte(nil), sc.Bytes()...)
			if len(line) > 0 {
				lines <- zeile{line}
			}
		}
		close(lines)
	}()

	type datagramm struct {
		from string
		raw  []byte
	}
	rx := make(chan datagramm, 256)
	go func() {
		buf := make([]byte, 64*1024)
		for {
			n, addr, err := udp.ReadFrom(buf)
			if err != nil {
				close(rx)
				return
			}
			pkt := datagramm{from: addr.String(), raw: append([]byte(nil), buf[:n]...)}
			select {
			case rx <- pkt:
			default: // überlaufende Kunden: Paket fallen statt blockieren
			}
		}
	}()

	ticker := time.NewTicker(time.Duration(*tickMs) * time.Millisecond)
	defer ticker.Stop()
	for {
		select {
		case l, ok := <-lines:
			if !ok {
				return
			}
			if err := srv.HandleLine(l.raw, os.Stdout); err != nil {
				fatal(err)
				return
			}
		case p, ok := <-rx:
			if !ok {
				return
			}
			fanout(hub.HandlePacket(p.from, p.raw), udp)
		case <-ticker.C:
			fanout(hub.Pump(), udp)
		}
	}
}

func fanout(pkts []session.Packet, udp net.PacketConn) {
	for _, p := range pkts {
		addr, err := net.ResolveUDPAddr("udp", p.To)
		if err != nil {
			continue
		}
		udp.WriteTo(p.Body, addr)
	}
}

func fatal(err error) {
	os.Stderr.WriteString("netd: " + err.Error() + "\n")
	os.Exit(1)
}
