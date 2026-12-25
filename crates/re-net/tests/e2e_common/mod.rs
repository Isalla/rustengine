//! Gemeinsame Helfer für die End-zu-End-Tore: ein echter UDP-Kunde
//! (nur `std::net`) plus ein JSONL-Bediener gegen echte Prozesse —
//! `netd` (Go) oder `re-dedicated` (Rust). Die Rahmen- und Codec-Ebene
//! kommt aus `re_net`, damit der Beweis über die geleitete Leitung
//! läuft und nicht über Test-Nachbauten.

#![allow(dead_code)] // nicht jeder Helper lebt in jedem Test-Bin

use std::io::{BufRead, BufReader, Write};
use std::net::UdpSocket;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use re_net::codec::Entity;
use re_net::frame::{self, Assembler, Frame};

/// Wie lang ein Empfang auf Antworten wartet, bevor das Tor scheitert.
pub const READ_TIMEOUT: Duration = Duration::from_secs(8);

/// Ein Dienstkindprozess plus die Adresse, auf der er lauscht.
pub struct Serv {
    pub child: Child,
    pub addr: String,
    /// Steuer-Antworten laufen über einen Leser-Faden mit Kanal — so
    /// kann eine stumme Antwort das Tor an der Frist zerschellen
    /// lassen, statt es für immer zu fressen.
    zeilen: Option<Receiver<String>>,
}

impl Serv {
    /// Startet `netd` im UDP-Modus: -listen, Stdio-Steuerung offen,
    /// damit das Tor Einheiten über die JSONL-Ebene einspielen kann.
    pub fn netd(tick_ms: u32) -> Serv {
        let bin =
            std::env::var("NETD_BIN").expect("NETD_BIN zeigt aufs netd-Binary (CI: go build)");
        let addr = free_port();
        let mut child = Command::new(&bin)
            .args(["-listen", &addr, "-tick-ms", &tick_ms.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("netd {bin}: {e}"));
        let stdout = child.stdout.take().expect("stdout-pipe");
        let (tx, rx) = mpsc::channel::<String>();
        thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            let mut l = String::new();
            loop {
                l.clear();
                match r.read_line(&mut l) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if tx.send(l.clone()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        // Ready: erst wenn der Steuerkanal antwortet, ist der Dienst da.
        write_zeile(
            child.stdin.as_mut().expect("stdin-pipe"),
            "{\"cmd\":\"hello\"}",
        );
        let l = warte_zeile(&rx, "event", Duration::from_secs(5));
        assert!(l.contains("\"event\":\"hello\""), "start-hello: {l}");
        Serv {
            child,
            addr,
            zeilen: Some(rx),
        }
    }

    /// Startet `re-dedicated`, wartet auf die `ded_ready`-Zeile und
    /// liest die tatsächlich gebundene Adresse aus dem Bericht.
    pub fn dedicated(tick_ms: u32, seconds: &str) -> Serv {
        Serv::dedicated_inner(tick_ms, seconds, None)
    }

    /// Wie [`Serv::dedicated`], aber mit `--record PFAD`: der Bericht
    /// `ded_record` am Laufende bleibt im Kanal lesbar.
    pub fn dedicated_record(tick_ms: u32, seconds: &str, pfad: &str) -> Serv {
        Serv::dedicated_inner(tick_ms, seconds, Some(pfad))
    }

    fn dedicated_inner(tick_ms: u32, seconds: &str, record: Option<&str>) -> Serv {
        // Cargo baut_bins für Integrationstore und nennt ihren Pfad.
        let bin = env!("CARGO_BIN_EXE_re-dedicated");
        let addr = free_port();
        let mut cmd = Command::new(bin);
        cmd.args([
            "--listen",
            &addr,
            "--tick-ms",
            &tick_ms.to_string(),
            "--seconds",
            seconds,
            "--count",
            "6",
        ]);
        if let Some(pfad) = record {
            cmd.args(["--record", pfad]);
        }
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("re-dedicated starten");
        let stdout = child.stdout.take().expect("stdout-pipe");
        let (tx, rx) = mpsc::channel::<String>();
        thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            let mut l = String::new();
            loop {
                l.clear();
                match r.read_line(&mut l) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if tx.send(l.clone()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let gebunden = loop {
            let l = warte_zeile(&rx, "ded_", Duration::from_secs(5));
            if l.contains("ded_ready") {
                // {"event":"ded_ready","listen":"127.0.0.1:PORT",...}
                if let Some(rest) = l.split("\"listen\":\"").nth(1) {
                    break rest.split('"').next().expect("adresse").to_string();
                }
                panic!("ded_ready ohne adresse: {l}");
            }
        };
        Serv {
            child,
            addr: gebunden,
            // Die Leser-Leitung bleibt offen: `ded_done`/`ded_record`
            // am Laufende sind für Tore interessant.
            zeilen: Some(rx),
        }
    }

    /// Eine Berichtzeile abwarten (z. B. `"ded_record"`), über die
    /// Leser-Leitung; scheitert an der Frist.
    pub fn warte_auf(&mut self, was: &str, frist: Duration) -> String {
        let rx = self.zeilen.as_ref().expect("leser-leitung");
        let start = Instant::now();
        loop {
            let rest = frist.saturating_sub(start.elapsed());
            match rx.recv_timeout(rest.max(Duration::from_millis(1))) {
                Ok(l) if l.contains(was) => return l,
                Ok(_) => {}
                Err(_) => panic!("bericht {was} blieb aus"),
            }
        }
    }

    /// Steuerbefehl als JSONL-Zeile schreiben und die Bestätigung
    /// abwarten (Zeile mit `waehle`, z. B. `"event":"ok"`).
    pub fn steure(&mut self, zeile: &str, waehle: &str) -> String {
        write_zeile(self.child.stdin.as_mut().expect("stdin-pipe"), zeile);
        let rx = self.zeilen.as_ref().expect("steuer-pipe");
        loop {
            let l = warte_zeile(rx, "event", Duration::from_secs(5));
            if l.contains(waehle) || l.contains("\"event\":\"error\"") {
                return l;
            }
        }
    }

    /// Einheiten über die Steuer-Ebene einspielen; jede Antwort muss ok sein.
    pub fn fuette(&mut self, count: u64, layer: u32) {
        for i in 0..count {
            let l = self.steure(
                &control_add(1000 + i, (i as f64 + 1.0) * 20.0, layer),
                "\"event\":\"ok\"",
            );
            assert!(!l.contains("\"event\":\"error\""), "entity_add {i}: {l}");
        }
    }
}

impl Drop for Serv {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn write_zeile(stdin: &mut impl Write, zeile: &str) {
    writeln!(stdin, "{zeile}").expect("steuerzeile");
    stdin.flush().expect("flush");
}

/// Nächste Zeile vom Leser-Faden; scheitert an der Frist.
fn warte_zeile(rx: &Receiver<String>, was: &str, frist: Duration) -> String {
    match rx.recv_timeout(frist) {
        Ok(l) => l,
        Err(RecvTimeoutError::Timeout) => panic!("steuerantwort ({was}) blieb aus"),
        Err(RecvTimeoutError::Disconnected) => panic!("steuerkanal geschlossen ({was})"),
    }
}

/// Freier Loopback-Port: kurz binden, Port ablesen, loslassen.
fn free_port() -> String {
    let s = UdpSocket::bind("127.0.0.1:0").expect("freier Port");
    let a = s.local_addr().expect("local_addr").to_string();
    drop(s);
    // kurz Luft — das Loslassen ist sonst noch nicht durch.
    std::thread::sleep(Duration::from_millis(30));
    a
}

/// Ein Kunde mit eigenem Socket und Assembler — wie ein echter Kunde
/// behandelt er Rahmen, setzt Teilstücke zusammen und puffert
/// Rahmen, die gerade nicht gebraucht werden.
pub struct Client {
    sock: UdpSocket,
    server: String,
    asm: Assembler,
    wartend: Vec<Frame>,
    /// Letzter hello-Inhalt — wird nach einem ICMP-Rest erneut gereicht.
    letzter_hello: Vec<u8>,
}

impl Client {
    pub fn connect(server: &str) -> Client {
        let sock = UdpSocket::bind("127.0.0.1:0").expect("Kunde bindet");
        sock.set_nonblocking(true).expect("nonblocking");
        sock.connect(server).expect("verundene UDP-Peere");
        Client {
            sock,
            server: server.to_string(),
            asm: Assembler::default(),
            wartend: Vec::new(),
            letzter_hello: Vec::new(),
        }
    }

    /// hello senden, welcome + Schnappschuss erwarten. Liefert
    /// (Sitzungsnummer, Tick-Raster, Einheiten des ersten Bildes).
    pub fn handshake(
        &mut self,
        range: f64,
        layers: u32,
        mit_avatar: bool,
    ) -> (u64, u32, Vec<Entity>) {
        // Der optionale Avatar hängt am Ende — vorangestellt würde er
        // ein Komma direkt hinter die öffnende Klammer setzen und das
        // JSON ungültig machen (der Hub schweigt dann für immer).
        let entity = if mit_avatar {
            ",\"entity\":{\"kind\":1,\"layer\":1,\"radius\":0.5,\"team\":0}"
        } else {
            ""
        };
        let body = format!(
            "{{\"observer\":{{\"layers\":{layers},\"max\":0,\"pos\":[0,0,0],\
             \"range\":{range},\"team\":0,\"team_vision\":false}}{entity}}}"
        );
        self.send(frame::TYPE_HELLO, 0, body.as_bytes());
        self.letzter_hello = body.into_bytes();
        let mut session = None;
        let mut tick_ms = None;
        let mut ents = None;
        while session.is_none() || ents.is_none() {
            let f = self.recv_frame();
            match f.kind {
                frame::TYPE_WELCOME => {
                    if let Some(raw) = self.finish(&f) {
                        session = re_net::json::uint(&raw, "session");
                        tick_ms = re_net::json::uint(&raw, "tick_ms").map(|v| v as u32);
                    }
                }
                frame::TYPE_SNAPSHOT => {
                    if let Some(body) = self.finish(&f) {
                        let (_, e) =
                            re_net::codec::decode_snapshot(&body).expect("snapshot-decode");
                        ents = Some(e);
                    }
                }
                other => panic!("unerwarteter rahmentyp {other:#04x} beim begruessungstanz"),
            }
        }
        (
            session.expect("welcome mit session"),
            tick_ms.expect("welcome mit tick_ms"),
            ents.expect("schnappschuss"),
        )
    }

    pub fn send(&mut self, kind: u8, seq: u64, body: &[u8]) {
        let f = Frame {
            kind,
            flags: frame::FLAG_LAST,
            seq,
            ack: 0,
            body: body.to_vec(),
        };
        self.sock.send(&f.encode()).expect("senden");
    }

    /// Nächstes Datagramm als Rahmen; ungefragt Angekommenes wird nicht
    /// verworfen, sondern vorgemerkt (es fehlt ja noch). Ein ICMP-Rest
    /// vom vorauseilenden hello (Dienst bound gerade erst) wird
    /// abgeräumt und der hello erneut gereicht.
    pub fn recv_frame(&mut self) -> Frame {
        if let Some(f) = self.wartend.pop() {
            return f;
        }
        let start = Instant::now();
        let mut buf = vec![0u8; 2048];
        loop {
            match self.sock.recv(&mut buf) {
                Ok(n) => return Frame::decode(&buf[..n]).expect("gültiger rahmen vom dienst"),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if start.elapsed() > READ_TIMEOUT {
                        panic!("empfang von {} blieb aus: keine antwort", self.server);
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                    // ICMP-Rest abgeräumt; hello nachreichen, weiterhören.
                    if !self.letzter_hello.is_empty() {
                        let hello = self.letzter_hello.clone();
                        self.send(frame::TYPE_HELLO, 0, &hello);
                    }
                    if start.elapsed() > READ_TIMEOUT {
                        panic!("empfang von {} blieb aus: {e}", self.server);
                    }
                }
                Err(e) => panic!("empfang von {} blieb aus: {e}", self.server),
            }
        }
    }

    /// Rahmen durch den Assembler; liefert den vollständigen Körper,
    /// wenn einer fertig ist.
    pub fn finish(&mut self, f: &Frame) -> Option<Vec<u8>> {
        let (body, _gap) = self.asm.push(f);
        body
    }

    /// Nächster vollständiger Körper eines Rahmens vom Typ `kind`
    /// (Teilstücke inklusive); andere Rahmen wandern in die Warteschlange.
    pub fn recv_body(&mut self, kind: u8) -> Vec<u8> {
        let mut rutschen = 0usize;
        loop {
            let f = self.recv_frame();
            if f.kind != kind {
                self.wartend.push(f);
                rutschen += 1;
                assert!(rutschen < 48, "zu viele Fremd-Rahmen vor typ {kind:#04x}");
                continue;
            }
            if let Some(body) = self.finish(&f) {
                return body;
            }
        }
    }

    /// Bewegt den eigenen Avatar.
    pub fn mv(&mut self, pos: [f64; 3]) {
        let body = format!("{{\"pos\":[{},{},{}]}}", pos[0], pos[1], pos[2]);
        self.send(frame::TYPE_MOVE, 1, body.as_bytes());
    }

    pub fn fullreq(&mut self) {
        self.send(frame::TYPE_FULLREQ, 2, b"");
    }

    pub fn bye(&mut self) {
        self.send(frame::TYPE_BYE, 3, b"");
    }
}

/// entity_add als JSONL-Steuerzeile (docs/netcode.md §5).
pub fn control_add(id: u64, x: f64, layer: u32) -> String {
    format!(
        "{{\"cmd\":\"entity_add\",\"entity\":{{\"id\":{id},\"pos\":[{x},0,0],\"radius\":0.5,\
         \"layer\":{layer},\"team\":0,\"alive\":true,\"kind\":1}}}}"
    )
}
