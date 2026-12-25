// re-dedicated — der headless Dedicated Server des Engine-Netzes
// (M9, Box C/D). Er ist die Welt-Wahrheit: eine deterministische
// Akteurs-Simulation (Driftfeld mit Wänden), die auf der
// Rahmen-Ebene (docs/netcode.md §6) Kunden bedient — der Host-Kern
// aus `re_net::host` ist derselbe, den die Tore socketfrei fahren.
//
// Der alternative --netd-Zweig speist stattdessen den Go-Dienst über
// die JSONL-Steuer-Ebene (§5): so bleibt auch der Zusammenschluss
// Rust-Simulation → Go-Fächer beweisbar.
//
// Endpunkte nennt immer ein Mensch (ADR-0004); Vorgabe ist Loopback.
//
// Benutzung:
//
//   re-dedicated [--listen 127.0.0.1:7777] [--tick-ms 50] \
//                [--seconds 10] [--count 6] [--netd PFAD] \
//                [--record PFAD] [--verbose]

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, UdpSocket};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use re_net::codec::Entity;
use re_net::host::Host;

/// Wände des Driftfelds (Meter, Würfel um den Ursprung).
const ARENA: f64 = 400.0;

struct Args {
    listen: String,
    tick_ms: u64,
    seconds: f64,
    count: u64,
    netd: Option<String>,
    record: Option<String>,
    verbose: bool,
}

fn main() {
    let args = parse_args(std::env::args().skip(1));
    match &args.netd {
        Some(path) => run_via_netd(path, &args),
        None => run_host(&args),
    }
}

fn parse_args(iter: impl Iterator<Item = String>) -> Args {
    let mut a = Args {
        listen: "127.0.0.1:7777".into(),
        tick_ms: 50,
        seconds: 10.0,
        count: 6,
        netd: None,
        record: None,
        verbose: false,
    };
    let mut iter = iter.peekable();
    while let Some(flag) = iter.next() {
        let mut val = |what: &str| -> String {
            match iter.next() {
                Some(v) => v,
                None => die(&format!("--{what} braucht einen Wert")),
            }
        };
        match flag.as_str() {
            "--listen" => a.listen = val("listen"),
            "--tick-ms" => {
                a.tick_ms = val("tick-ms")
                    .parse()
                    .unwrap_or_else(|_| die("--tick-ms braucht eine Zahl"))
            }
            "--seconds" => {
                a.seconds = val("seconds")
                    .parse()
                    .unwrap_or_else(|_| die("--seconds braucht eine Zahl"))
            }
            "--count" => {
                a.count = val("count")
                    .parse()
                    .unwrap_or_else(|_| die("--count braucht eine Zahl"))
            }
            "--netd" => a.netd = Some(val("netd")),
            "--record" => a.record = Some(val("record")),
            "--verbose" => a.verbose = true,
            other => die(&format!("unbekannter schalter: {other}")),
        }
    }
    a
}

fn die(why: &str) -> ! {
    eprintln!("re-dedicated: {why}");
    std::process::exit(2);
}

/// Auf einen Moment schlafen — Handarbeit, weil `thread::sleep_until`
/// auf unserer Toolchain noch instabil ist (kein Feature-Gate, kein Crate).
fn sleep_until(ziel: Instant) {
    let jetzt = Instant::now();
    if ziel > jetzt {
        thread::sleep(ziel - jetzt);
    }
}

// ── Driftfeld: die Simulation ─────────────────────────────────────────

/// Startzustand: Einheiten auf einer Linie, lineare Geschwindigkeit —
/// nur IEEE-Addition und -Multiplikation, kein Trigonometer im Takt.
fn spawn_field(count: u64) -> Vec<(Entity, [f64; 3])> {
    (0..count)
        .map(|i| {
            let e = Entity {
                id: 1000 + i,
                kind: 1,
                team: (i % 3) as u8,
                alive: true,
                pos: [-200.0 + 80.0 * i as f64, 0.0, -80.0 + 80.0 * (i % 3) as f64],
                radius: 0.5,
                layer: 1,
            };
            let v = [10.0 + 3.0 * i as f64, 0.0, -(6.0 + 2.0 * i as f64)];
            (e, v)
        })
        .collect()
}

/// Ein Simulationsschritt: linear driften, an den Wänden spiegeln.
//  Achsindex von Hand: über zwei [f64; 3] lässt sich nicht in einem
//  Takt über Leihen iterieren (pos gehört zur Entity, v zum Tupel).
#[allow(clippy::needless_range_loop)]
fn drift(field: &mut [(Entity, [f64; 3])], dt: f64) {
    for (e, v) in field.iter_mut() {
        for axis in 0..3 {
            let mut p = e.pos[axis] + v[axis] * dt;
            let mut vel = v[axis];
            if p > ARENA {
                p = 2.0 * ARENA - p;
                vel = -vel;
            } else if p < -ARENA {
                p = -2.0 * ARENA - p;
                vel = -vel;
            }
            e.pos[axis] = p;
            v[axis] = vel;
        } // Achsindex von Hand: [f64; 3] hat keine Iteration über Leihen.
    }
}
// ── Zweig A: eigener Gastgeber auf der Rahmen-Ebene ──────────────────

fn run_host(args: &Args) {
    let sock = match UdpSocket::bind(&args.listen) {
        Ok(s) => s,
        Err(e) => die(&format!("bind {}: {e}", args.listen)),
    };
    let bound = sock
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or_else(|_| args.listen.clone());
    sock.set_nonblocking(true).expect("nonblocking");

    let mut host = Host::new(0.0, args.tick_ms as u32);
    let mut field = spawn_field(args.count);
    for (e, _) in &field {
        host.set_entity(*e);
    }
    report(
        "ded_ready",
        &format!("{{\"listen\":\"{bound}\",\"tick_ms\":{}}}", args.tick_ms),
    );

    let dt = args.tick_ms as f64 / 1000.0;
    let end = Instant::now() + Duration::from_secs_f64(args.seconds);
    let mut next_tick = Instant::now() + Duration::from_millis(args.tick_ms);
    let mut buf = vec![0u8; 2048];
    loop {
        // Eingang drainen (höchstens 64 Datagramme pro Runde).
        for _ in 0..64 {
            match sock.recv_from(&mut buf) {
                Ok((n, from)) => {
                    let out = host.handle_packet(&from.to_string(), &buf[..n]);
                    fanout(&sock, out, args.verbose);
                }
                Err(_) => break, // kein Paket mehr (wäre blocking)
            }
        }
        if Instant::now() >= end {
            break;
        }
        sleep_until(next_tick);
        next_tick += Duration::from_millis(args.tick_ms);
        drift(&mut field, dt);
        for (e, _) in &field {
            host.set_entity(*e);
        }
        let out = host.pump();
        fanout(&sock, out, args.verbose);
    }
    report(
        "ded_done",
        &format!(
            "{{\"ticks\":{},\"clients\":{}}}",
            host.tick(),
            host.clients()
        ),
    );
    // Live-Aufnahme (M29 Kiste 3): der Gastgeber hat den Eingabe-Strom
    // mitgeschrieben — --record backt ihn als RPL1 aufs Brett.
    if let Some(pfad) = &args.record {
        let back = (|| -> Result<usize, String> {
            let bytes = host
                .nachspiel("re-dedicated")
                .map_err(|e| format!("{e:?}"))?;
            std::fs::write(pfad, &bytes).map_err(|e| e.to_string())?;
            Ok(bytes.len())
        })();
        match back {
            Ok(len) => report(
                "ded_record",
                &format!(
                    "{{\"pfad\":\"{pfad}\",\"bytes\":{len},\"eingaben\":{}}}",
                    host.aufnahme().len()
                ),
            ),
            Err(why) => report(
                "ded_error",
                &format!("{{\"why\":\"record {pfad}: {why}\"}}"),
            ),
        }
    }
}

fn fanout(sock: &UdpSocket, pkts: Vec<re_net::host::Packet>, verbose: bool) {
    for p in pkts {
        if let Ok(addr) = p.to.parse::<SocketAddr>() {
            if sock.send_to(&p.bytes, addr).is_err() && verbose {
                eprintln!("re-dedicated: send an {} fehlgeschlagen", p.to);
            }
        }
    }
}

// ── Zweig B: Simulation speist den Go-Dienst (JSONL) ─────────────────

fn run_via_netd(path: &str, args: &Args) {
    let mut child = spawn_netd(path, args);
    let stdin = child.stdin.take().expect("stdin-pipe");
    let stdout = child.stdout.take().expect("stdout-pipe");
    let (tx, rx) = mpsc::channel::<String>();
    // Leser-Faden: hält die Pipe leer, reichert Zeilen an den Kanal an.
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if tx.send(line.trim_end().to_string()).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut stdin = stdin;
    let mut field = spawn_field(args.count);
    for (e, _) in &field {
        let _ = writeln!(
            stdin,
            "{{\"cmd\":\"entity_add\",\"entity\":{}}}",
            entity_json(e)
        );
    }
    report(
        "ded_ready",
        &format!("{{\"via\":\"netd\",\"tick_ms\":{}}}", args.tick_ms),
    );
    let _ = stdin.flush();

    let dt = args.tick_ms as f64 / 1000.0;
    let end = Instant::now() + Duration::from_secs_f64(args.seconds);
    let mut next_tick = Instant::now() + Duration::from_millis(args.tick_ms);
    let mut ticks = 0u64;
    loop {
        while let Ok(line) = rx.try_recv() {
            if args.verbose {
                println!("{line}");
            }
        }
        if Instant::now() >= end {
            break;
        }
        sleep_until(next_tick);
        next_tick += Duration::from_millis(args.tick_ms);
        drift(&mut field, dt);
        ticks += 1;
        for (e, _) in &field {
            if writeln!(
                stdin,
                "{{\"cmd\":\"entity_move\",\"id\":{},\"pos\":[{},{},{}]}}",
                e.id, e.pos[0], e.pos[1], e.pos[2]
            )
            .is_err()
            {
                report("ded_error", "{\"why\":\"netd-stdin zu\"}");
                let _ = child.kill();
                let _ = child.wait();
                std::process::exit(1);
            }
        }
        // Takt weitergeben — als rohe Bytes, am Format-Parser vorbei.
        if stdin.write_all(b"{\"cmd\":\"tick\"}\n").is_err() {
            report("ded_error", "{\"why\":\"netd-stdin zu\"}");
            let _ = child.kill();
            let _ = child.wait();
            std::process::exit(1);
        }
        let _ = stdin.flush();
    }
    // Steuerkanal sauber schließen: netd beendet sich mit dem stdin.
    drop(stdin);
    let mut saw_done = 0usize;
    let deadline = Instant::now() + Duration::from_millis(500);
    while let Ok(line) = rx.recv_timeout(
        deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1)),
    ) {
        if line.contains("\"error\"") {
            saw_done += 1;
            if args.verbose {
                println!("{line}");
            }
        }
        if Instant::now() > deadline {
            break;
        }
    }
    let _ = child.wait();
    report(
        "ded_done",
        &format!("{{\"ticks\":{ticks},\"netd_fehler\":{saw_done}}}"),
    );
}

/// Startt den Go-Dienst. Sicherheit (Sicherheitsphase 2026-12-13):
/// `path` kommt ausschließlich aus dem Operator-Argument `--netd`
/// (Zeile 82), nie aus Netzeingaben; `Command::new` führt direkt aus
/// — keine Shell, kein Splitten, kein Interpretieren von Meta-Zeichen.
/// Das ist die bewusste Operatorschnittstelle dieses Binaries; Türen
/// oder Pakete erreichen diese Funktion nicht.
fn spawn_netd(path: &str, args: &Args) -> Child {
    let mut cmd = Command::new(path);
    cmd.arg("-listen")
        .arg(&args.listen)
        .arg("-tick-ms")
        .arg(args.tick_ms.to_string());
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    match cmd.spawn() {
        Ok(c) => c,
        Err(e) => die(&format!("netd {path}: {e}")),
    }
}

/// Entity als Vertrags-JSON (docs/netcode.md §5).
fn entity_json(e: &Entity) -> String {
    format!(
        "{{\"id\":{},\"pos\":[{},{},{}],\"radius\":{},\"layer\":{},\"team\":{},\"alive\":{},\"kind\":{}}}",
        e.id,
        e.pos[0],
        e.pos[1],
        e.pos[2],
        e.radius,
        e.layer,
        e.team,
        e.alive,
        e.kind
    )
}

fn report(event: &str, json_rest: &str) {
    // {"event":"ded_ready", ...} — die Zusammensetzung ist absichtlich
    // Handarbeit: ein Melde-Crate wäre bei null Abhängigkeiten frech.
    let body = &json_rest[1..json_rest.len() - 1]; // { ... } abschälen
    println!("{{\"event\":\"{event}\",{body}}}");
}
