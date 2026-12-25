//! Die Gastgeber-Seite — Rust-Spiegel des Go-`internal/session`-Hubs
//! (docs/netcode.md §6). Der [`Host`] ist bewusst socketfrei:
//! [`Host::handle_packet`] und [`Host::pump`] liefern die zu sendenden
//! Datagramme als Liste zurück. `re-dedicated` hängt einen
//! `UdpSocket` und einen Takt dran; die Gleichlauf-Tore fahren
//! dieselbe Logik ohne Kernel durch.
//!
//! Ein einziger Mutierer (der Host) hält die Welt deterministisch —
//! keine Threads, keine Karten-Zufälligkeit: Sitzungen laufen über
//! [`std::collections::BTreeMap`], also stets aufsteigend nach
//! Adresse, exakt wie Go's `sort.Strings(ids)`.

use std::collections::BTreeMap;

use crate::codec::{self, Delta, Entity};
use crate::frame::{
    self, Frame, TYPE_BYE, TYPE_DELTA, TYPE_FULLREQ, TYPE_HELLO, TYPE_LOBBY, TYPE_MOVE, TYPE_PING,
    TYPE_PONG, TYPE_SNAPSHOT, TYPE_WELCOME,
};
use crate::interest::{self, Observer};
use crate::json;
use crate::lobby::Lobby;
use crate::replay::{self, Kopf};
use crate::rollback::{Input, Tick};

/// Ein zu sendendes Datagramm an eine Absender-Adresse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub to: String,
    pub bytes: Vec<u8>,
}

/// Stumm-Schwelle, bis ein Kunde fällt (50 ms Takt ⇒ 600 ≈ 30 s).
pub const IDLE_TICKS: u64 = 600;

/// Rahmen-Sender: rahmt mit laufender Seq, splittet, sammelt ein.
/// (Assoziierte Funktion — der Client liegt außerhalb der Karten,
/// damit kein Doppelborg Conflict mit &mut self entsteht.)
fn send(to: &str, c: &mut Client, mut f: Frame) -> Vec<Packet> {
    f.seq = c.seq_out;
    f.ack = c.last_ack_in;
    c.seq_out += 1;
    f.split()
        .into_iter()
        .map(|part| Packet {
            to: to.to_string(),
            bytes: part.encode(),
        })
        .collect()
}

struct Client {
    addr: String,
    session: u64,
    own_entity: bool,
    seq_out: u64,
    last_seen: u64,
    needs_full: bool,
    last_sent: BTreeMap<u64, Entity>,
    last_ack_in: u64,
}

impl Client {
    fn new(addr: &str, session: u64, own_entity: bool, tick: u64) -> Self {
        Client {
            addr: addr.to_string(),
            session,
            own_entity,
            seq_out: 0,
            last_seen: tick,
            needs_full: true,
            last_sent: BTreeMap::new(),
            last_ack_in: 0,
        }
    }
}

/// Autoritativer Gastgeber über einer Akteurs-Welt.
pub struct Host {
    cell: f64,
    tick_ms: u32,
    tick: u64,
    entities: BTreeMap<u64, Entity>,
    observers: BTreeMap<u64, Observer>,
    clients: BTreeMap<String, Client>,
    /// Der eigene Wartezimmer-Ordner (M29 Kiste 2 — Live-Steuerfläche
    /// auf der Leitung, docs/netcode.md §12).
    lobby: Lobby,
    /// Die Live-Aufnahme des Eingabe-Stroms (M29 Kiste 3 — Recorder):
    /// je `(spieler, takt)` die zuletzt angenommene Bewegung; die
    /// Kappe des Nachspiel-Formats (ein Eingtrag je Paar) hält die
    /// Tafel von selbst duplikatfrei — Überschreiben heißt: die letzte
    /// Bewegung des Taktes zählt, genau wie in der Welt.
    eingaben: BTreeMap<(u64, Tick), Vec<u8>>,
}

impl Host {
    /// frischer Gastgeber; `cell <= 0` nimmt die Gitter-Standardzelle.
    pub fn new(cell: f64, tick_ms: u32) -> Self {
        Host {
            cell: if cell <= 0.0 {
                interest::DEFAULT_CELL
            } else {
                cell
            },
            tick_ms: if tick_ms == 0 { 50 } else { tick_ms },
            tick: 0,
            entities: BTreeMap::new(),
            observers: BTreeMap::new(),
            clients: BTreeMap::new(),
            lobby: Lobby::neu(),
            eingaben: BTreeMap::new(),
        }
    }

    /// Jüngster Welt-Tick.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// Kantenlänge des (Go-seitigen) Gitters, nur für Berichte.
    pub fn cell(&self) -> f64 {
        self.cell
    }

    /// Anzahl aktiver Sitzungen (für Beweise und Status).
    pub fn clients(&self) -> usize {
        self.clients.len()
    }

    /// Der eigene Wartezimmer-Ordner (M29 Kiste 2): die Live-Steuerfläche
    /// sitzt im Gastgeber — dieser Blick zeigt ihn, verändert nichts.
    pub fn lobby(&self) -> &Lobby {
        &self.lobby
    }

    /// Die Live-Aufnahme des Eingabe-Stroms (M29 Kiste 3), kanonisch
    /// sortiert nach `(spieler, takt)` — dieselbe Ordnung, die das
    /// Nachspiel-Format auf die Bytes schreibt.
    pub fn aufnahme(&self) -> Vec<Input> {
        self.eingaben
            .iter()
            .map(|((player, tick), bits)| Input {
                player: *player,
                tick: *tick,
                bits: bits.clone(),
            })
            .collect()
    }

    /// Die Aufnahme als `RPL1`-Container backen — der Taktgeber des
    /// Gastgebers schreibt sich als Takt rate in den Kopf. Leere
    /// Aufnahme ist erlaubt (eine Partie ohne Zug ist eine Partie).
    pub fn nachspiel(&self, spiel: &str) -> Result<Vec<u8>, replay::ReplayError> {
        let kopf = Kopf {
            spiel: spiel.to_string(),
            tick_rate: (1000 / u64::from(self.tick_ms)).max(1) as u32,
        };
        replay::backen(&kopf, &self.aufnahme())
    }

    // ── Welt-Wahrheit (von der Simulation getrieben) ──────────────────

    /// Setzt oder überschreibt eine Einheit.
    pub fn set_entity(&mut self, e: Entity) {
        self.entities.insert(e.id, e);
    }

    /// Entfernt eine Einheit.
    pub fn remove_entity(&mut self, id: u64) {
        self.entities.remove(&id);
    }

    /// Verschiebt eine bestehende Einheit; gibt zurück, ob sie da war.
    pub fn move_entity(&mut self, id: u64, pos: [f64; 3]) -> bool {
        match self.entities.get_mut(&id) {
            Some(e) => {
                e.pos = pos;
                true
            }
            None => false,
        }
    }

    /// Blick in die Weltwahrheit (Tore und Bin-Berichte).
    pub fn entity(&self, id: u64) -> Option<Entity> {
        self.entities.get(&id).copied()
    }

    // ── Rahmen-Eingang ────────────────────────────────────────────────

    /// Verarbeitet einen eingegangenen Datagramm und gibt die
    /// Antwort-Datagramme zurück.
    pub fn handle_packet(&mut self, from: &str, data: &[u8]) -> Vec<Packet> {
        let f = match Frame::decode(data) {
            Ok(f) => f,
            Err(_) => return Vec::new(), // Rahmenmüll: schweigend verwerfen
        };
        if f.kind == TYPE_HELLO {
            return self.on_hello(from, &f);
        }
        if !self.clients.contains_key(from) {
            return Vec::new(); // ohne Begrüßung wird nichts bedient
        }
        let tick_now = self.tick;
        let mut c = self.clients.remove(from).expect("checked above");
        c.last_seen = tick_now;
        if f.ack > c.last_ack_in {
            c.last_ack_in = f.ack;
        }
        let out = match f.kind {
            TYPE_MOVE => {
                // Nur der eigene Avatar darf wandern — genau wie im Hub.
                if c.own_entity {
                    if let Some(pos) = json::vec3(&f.body, "pos") {
                        if self.move_entity(c.session, pos) {
                            // Live-Aufnahme (M29 Kiste 3): die angenommene
                            // Bewegung wird notiert — der Takt, den sie
                            // treibt, ist der nächste (der nächste pump
                            // fächert sie auf), also stets ≥ 1.
                            self.eingaben
                                .insert((c.session, self.tick + 1), f.body.clone());
                        }
                    }
                }
                Vec::new()
            }
            TYPE_LOBBY => {
                // Live-Steuerfläche (M29 Kiste 2): die JSONL-Haut der
                // Lobby rides auf der Leitung — eine Zeile rein, eine
                // Zeile raus, gestempelt mit der Lobby-eigenen Folge.
                // Der Gast schreibt, der Gastgeber hört — wie beim Rest.
                let seq = self.lobby.folge();
                let antwort = self.lobby.anwenden(seq, &f.body);
                send(
                    from,
                    &mut c,
                    Frame {
                        kind: TYPE_LOBBY,
                        flags: 0,
                        seq: 0,
                        ack: 0,
                        body: antwort,
                    },
                )
            }
            TYPE_PING => send(
                from,
                &mut c,
                Frame {
                    kind: TYPE_PONG,
                    flags: 0,
                    seq: 0,
                    ack: 0,
                    body: f.body.clone(),
                },
            ),
            TYPE_FULLREQ => {
                c.needs_full = true;
                Vec::new()
            }
            TYPE_BYE => {
                self.drop_world(&c);
                return Vec::new(); // ohne Rückgabe: Sitzung ist zu
            }
            _ => Vec::new(),
        };
        self.clients.insert(c.addr.clone(), c);
        out
    }

    fn on_hello(&mut self, from: &str, f: &Frame) -> Vec<Packet> {
        let Some(obs_raw) = json::object(&f.body, "observer") else {
            return Vec::new(); // ohne Beobachter kein Grund zur Freude
        };
        let ent = json::object(&f.body, "entity");
        // Rebind: derselbe Absender darf erneut grüßen — die alte
        // Sitzung unter dieser Adresse fällt dabei.
        if let Some(old) = self.clients.remove(from) {
            self.drop_world(&old);
        }
        let observer = Observer {
            id: 0,
            pos: json::vec3(obs_raw, "pos").unwrap_or([0.0; 3]),
            range: json::number(obs_raw, "range").unwrap_or(0.0),
            layers: json::uint(obs_raw, "layers").unwrap_or(0) as u32,
            team: json::uint(obs_raw, "team").unwrap_or(0) as u8,
            team_vision: json::boolean(obs_raw, "team_vision").unwrap_or(false),
            max: json::uint(obs_raw, "max").unwrap_or(0) as usize,
        };
        let id = self.next_id();
        self.observers.insert(id, Observer { id, ..observer });
        let own_entity = ent.is_some();
        if let Some(ent) = ent {
            self.entities.insert(
                id,
                Entity {
                    id,
                    kind: json::uint(ent, "kind").unwrap_or(0) as u16,
                    team: json::uint(ent, "team").unwrap_or(0) as u8,
                    alive: true,
                    pos: observer.pos,
                    radius: json::number(ent, "radius").unwrap_or(0.0),
                    layer: json::uint(ent, "layer").unwrap_or(0) as u32,
                },
            );
        }
        let mut c = Client::new(from, id, own_entity, self.tick);
        let welcome = format!("{{\"session\":{id},\"tick_ms\":{}}}", self.tick_ms);
        let mut out = send(
            from,
            &mut c,
            Frame {
                kind: TYPE_WELCOME,
                flags: 0,
                seq: 0,
                ack: 0,
                body: welcome.into_bytes(),
            },
        );
        out.extend(self.emit_snapshot(&mut c));
        self.clients.insert(c.addr.clone(), c);
        out
    }

    // ── Takt-Fächer ───────────────────────────────────────────────────

    /// Schiebt die Welt einen Tick vor und fächert die Deltas auf.
    pub fn pump(&mut self) -> Vec<Packet> {
        self.tick += 1;
        let tick = self.tick;
        let mut out = Vec::new();
        // BTreeMap-Iteration = sortierte Adressen, wie Go's sort.Strings.
        let addrs: Vec<String> = self.clients.keys().cloned().collect();
        for addr in addrs {
            let mut c = match self.clients.remove(&addr) {
                Some(c) => c,
                None => continue,
            };
            let observer = match self.observers.get(&c.session).copied() {
                Some(o) => o,
                None => {
                    self.drop_world(&c); // Beobachter weg: Sitzung fällt
                    continue;
                }
            };
            if tick.saturating_sub(c.last_seen) > IDLE_TICKS {
                self.drop_world(&c); // stummer Kunde: fallenlassen
                continue;
            }
            if c.needs_full {
                out.extend(self.emit_snapshot_with(&mut c, &observer));
            } else {
                out.extend(self.emit_delta_with(&mut c, &observer));
            }
            self.clients.insert(addr, c);
        }
        out
    }

    // ── Ausgaben ──────────────────────────────────────────────────────

    fn emit_snapshot(&mut self, c: &mut Client) -> Vec<Packet> {
        let Some(observer) = self.observers.get(&c.session).copied() else {
            return Vec::new();
        };
        self.emit_snapshot_with(c, &observer)
    }

    fn emit_snapshot_with(&mut self, c: &mut Client, observer: &Observer) -> Vec<Packet> {
        let visible = self.visible_entities(observer);
        let body = codec::encode_snapshot(self.tick, &visible);
        c.last_sent = visible.iter().map(|e| (e.id, *e)).collect();
        c.needs_full = false;
        let addr = c.addr.clone();
        send(
            &addr,
            c,
            Frame {
                kind: TYPE_SNAPSHOT,
                flags: frame::FLAG_FULL,
                seq: 0,
                ack: 0,
                body,
            },
        )
    }

    fn emit_delta_with(&mut self, c: &mut Client, observer: &Observer) -> Vec<Packet> {
        let visible = self.visible_entities(observer);
        let now: BTreeMap<u64, Entity> = visible.into_iter().map(|e| (e.id, e)).collect();
        let mut d = Delta {
            tick: self.tick,
            added: Vec::new(),
            updated: Vec::new(),
            removed: Vec::new(),
        };
        for (id, e) in &now {
            match c.last_sent.get(id) {
                None => d.added.push(*e),
                Some(old) if old != e => d.updated.push(*e),
                Some(_) => {}
            }
        }
        for id in c.last_sent.keys() {
            if !now.contains_key(id) {
                d.removed.push(*id);
            }
        }
        if d.added.is_empty() && d.updated.is_empty() && d.removed.is_empty() {
            return Vec::new(); // stille Welt: kein Rahmen, keine Seq
        }
        c.last_sent = now;
        let addr = c.addr.clone();
        send(
            &addr,
            c,
            Frame {
                kind: TYPE_DELTA,
                flags: 0,
                seq: 0,
                ack: 0,
                body: codec::encode_delta(&d),
            },
        )
    }

    // ── Helfer ────────────────────────────────────────────────────────

    fn visible_entities(&self, observer: &Observer) -> Vec<Entity> {
        let all: Vec<Entity> = self.entities.values().copied().collect();
        let ids = interest::visible(observer, &all);
        ids.into_iter()
            .filter_map(|id| self.entities.get(&id).copied())
            .collect()
    }

    /// Entfernt die Welt-Spuren einer Sitzung (Beobachter + Avatar).
    fn drop_world(&mut self, c: &Client) {
        self.observers.remove(&c.session);
        if c.own_entity {
            self.entities.remove(&c.session);
        }
        self.clients.remove(&c.addr);
    }

    /// nächste freie ID (Einheiten- und Beobachtersicht), wie Go's NextID.
    fn next_id(&self) -> u64 {
        let mut id = 0u64;
        loop {
            if !self.entities.contains_key(&id) && !self.observers.contains_key(&id) {
                return id;
            }
            id += 1;
        }
    }
}
