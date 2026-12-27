//! Draht-Tueren (M9/M29, re-net): der Netcode-Leitungsvertrag als Lektuere.
//!
//! `re-net` ist der sprachgetreue Spiegel des Go-Dienstes `netd`:
//! Wire-Codec, Rahmen-Ebene, Interest-Gesetz, Vorhersage und Rueckspulung,
//! Wartezimmer, Nachspiele und Stimm-Mechanik - alles rein mit `std`,
//! ohne Socket im Kern (`host` ist bewusst socketfrei gebaut). Fuer
//! Assistentin und Entwickler war davon nichts erreichbar: `netz.kompose`
//! meint geometry-Maschen, nicht Netze.
//!
//! Dieses Modul oeffnet die Mechanik als acht zustandslose Tueren unter
//! dem Praefix `draht.` (ADR-0007, Muster wie `feld`/`paket`/`schall`).
//! Keine Tuer oeffnet einen Socket, schickt ein Datagramm oder lauscht:
//! sie fuettern dieselben reinen Funktionen, die Dedicated-Server und
//! Kunde fahren, mit Bytes und Zahlen aus der Anfrage und melden die
//! Antwort als Zahlen, Hexfolgen und Namenslisten. Weil Rust hier das
//! Referenzgesetz ist (docs/netcode.md), ist jede Tuer zugleich ein
//! Paritaets-Beweis: was hier aus den Bytes liest, liest Go Zug um Zug
//! genauso - dieselben Gold-Fixtures, dieselbe Strenge.
//!
//! Bytefolgen laufen durch alle Tueren als Hex-Text (Gross- und
//! Kleinschreibung gleich, Leer-, Doppelpunkt- und Gedankenstriche
//! duerfen stehen) oder als Liste ganzer Bytes.

use re_agent::capability::ToolSpec;
use re_net::{codec, frame, interest, lobby, replay, rollback, varint, view, voice};
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

/// Zahl der gemeldeten Stuecke, ab der eine Antwort gekuerzt wird.
const STUECK_CAP: usize = 64;
/// Obergrenze fuer eingelieferte Einheiten-, Eingabe- und Befehlslisten.
const LISTEN_CAP: usize = 256;

// Les-Werkzeuge ------------------------------------------------------

/// Bytefolge als Grossbuchstaben-Hexfolge ohne Trenner.
fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02X}"));
    }
    s
}

/// Hex-Text oder Byte-Liste als Bytefolge lesen; tolerant gegen
/// Leerzeichen, Punkte und Striche; gerade Zifferenzahl verlangt.
fn bytes_aus(v: &Value) -> Result<Vec<u8>, String> {
    if let Some(t) = v.as_str() {
        let mut ziffern: Vec<u8> = Vec::with_capacity(t.len());
        for c in t.chars() {
            if c.is_whitespace() || c == ':' || c == '_' || c == '-' {
                continue;
            }
            let d = c
                .to_digit(16)
                .ok_or_else(|| format!("'{c}' ist keine Hexziffer"))?;
            ziffern.push(d as u8);
        }
        if !ziffern.len().is_multiple_of(2) {
            return Err("Hextext braucht eine gerade Zahl Ziffern".into());
        }
        let mut out = Vec::with_capacity(ziffern.len() / 2);
        for paar in ziffern.chunks(2) {
            out.push(paar[0] * 16 + paar[1]);
        }
        return Ok(out);
    }
    if let Some(liste) = v.as_array() {
        let mut out = Vec::with_capacity(liste.len());
        for e in liste {
            let n = e
                .as_u64()
                .ok_or_else(|| "Byte-Liste braucht Zahlen 0..=255".to_string())?;
            out.push(u8::try_from(n).map_err(|_| format!("{n} passt nicht in ein Byte"))?);
        }
        return Ok(out);
    }
    Err("Bytefolge als Hex-Text oder Zahlenliste erwartet".into())
}

/// Pflicht-Ganzzahl lesen; negativ ist eine Absage, keine Umschreibung.
fn vorzeichenlos(v: &Value, key: &str) -> Result<u64, String> {
    let n = v
        .get(key)
        .and_then(|w| w.as_i64())
        .ok_or_else(|| format!("`{key}` (Ganzzahl) fehlt"))?;
    u64::try_from(n).map_err(|_| format!("`{key}` muss >= 0 sein, ist {n}"))
}

/// Ganzzahl mit Vorgabe lesen.
fn mit_vorgabe(v: &Value, key: &str, vorgabe: u64) -> Result<u64, String> {
    match v.get(key) {
        None => Ok(vorgabe),
        Some(w) if w.is_null() => Ok(vorgabe),
        Some(_) => vorzeichenlos(v, key),
    }
}

/// Drei Koordinaten aus einem Feld lesen.
fn drei(v: &Value, key: &str) -> Result<[f64; 3], String> {
    let a = v
        .get(key)
        .and_then(|p| p.as_array())
        .filter(|a| a.len() == 3)
        .ok_or_else(|| format!("`{key}` braucht drei Zahlen [x, y, z]"))?;
    let mut out = [0.0f64; 3];
    for (i, e) in a.iter().enumerate() {
        out[i] = e
            .as_f64()
            .ok_or_else(|| format!("`{key}`[{i}] ist keine Zahl"))?;
    }
    Ok(out)
}

/// Eine Einheit aus einer Anfrage-Liste; Feldnamen wie `codec::Entity`.
fn einheit_aus(v: &Value) -> Result<codec::Entity, String> {
    let kind = vorzeichenlos(v, "kind")?;
    let team = vorzeichenlos(v, "team")?;
    let layer = mit_vorgabe(v, "layer", 0)?;
    Ok(codec::Entity {
        id: vorzeichenlos(v, "id")?,
        kind: u16::try_from(kind).map_err(|_| format!("kind {kind} passt nicht in 16 Bit"))?,
        team: u8::try_from(team).map_err(|_| format!("team {team} passt nicht in 8 Bit"))?,
        alive: v.get("alive").and_then(|a| a.as_bool()).unwrap_or(true),
        pos: drei(v, "pos")?,
        radius: v.get("radius").and_then(|r| r.as_f64()).unwrap_or(0.0),
        layer: u32::try_from(layer).map_err(|_| format!("layer {layer} passt nicht in 32 Bit"))?,
    })
}

/// Eine Einheiten-Meldung (Spiegel von [`einheit_aus`]).
fn einheit_melden(e: &codec::Entity) -> Value {
    json!({
        "id": e.id,
        "kind": e.kind,
        "team": e.team,
        "alive": e.alive,
        "pos": e.pos,
        "radius": e.radius,
        "layer": e.layer,
    })
}

/// Eine Einheiten-Liste aus einer Anfrage, mit Kappe.
fn einheiten_aus(v: Option<&Value>) -> Result<Vec<codec::Entity>, String> {
    let Some(liste) = v.and_then(|e| e.as_array()) else {
        return Ok(Vec::new());
    };
    if liste.len() > LISTEN_CAP {
        return Err(format!(
            "hoechstens {LISTEN_CAP} Einheiten, es sind {}",
            liste.len()
        ));
    }
    liste.iter().map(einheit_aus).collect()
}

// draht.kodex --------------------------------------------------------

/// Aenderungs-Block aus einer Anfrage: `tick`, `hinzugefuegt`,
/// `aktualisiert`, `entfernt`.
fn delta_aus(v: &Value) -> Result<codec::Delta, String> {
    let removed = v
        .get("entfernt")
        .and_then(|e| e.as_array())
        .map(|liste| {
            if liste.len() > LISTEN_CAP {
                return Err(format!("hoechstens {LISTEN_CAP} Entfernungen"));
            }
            liste
                .iter()
                .map(|e| {
                    e.as_i64()
                        .and_then(|n| u64::try_from(n).ok())
                        .ok_or_else(|| "entfernt braucht Ganzzahlen >= 0".to_string())
                })
                .collect::<Result<Vec<u64>, String>>()
        })
        .transpose()?
        .unwrap_or_default();
    Ok(codec::Delta {
        tick: mit_vorgabe(v, "takt", 0)?,
        added: einheiten_aus(v.get("hinzugefuegt"))?,
        updated: einheiten_aus(v.get("aktualisiert"))?,
        removed,
    })
}

fn delta_melden(d: &codec::Delta) -> Value {
    json!({
        "takt": d.tick,
        "hinzugefuegt": d.added.iter().map(einheit_melden).collect::<Vec<_>>(),
        "aktualisiert": d.updated.iter().map(einheit_melden).collect::<Vec<_>>(),
        "entfernt": d.removed,
    })
}

fn kodex_werk(value: &Value) -> Result<Value, String> {
    let op = value.get("op").and_then(|o| o.as_str()).unwrap_or("knoten");
    match op {
        "knoten" => {
            let einheiten = einheiten_aus(value.get("einheiten"))?;
            if einheiten.is_empty() {
                return Err("fuer `knoten` fehlen die `einheiten`".into());
            }
            let bytes = codec::encode_snapshot(mit_vorgabe(value, "takt", 0)?, &einheiten);
            let zurueck = codec::decode_snapshot(&bytes).map_err(|e| e.to_string())?;
            Ok(json!({
                "marke": "WBN1",
                "hex": hex(&bytes),
                "laenge": bytes.len(),
                "takt": zurueck.0,
                "anzahl": zurueck.1.len(),
                "umkehr": zurueck.1 == einheiten,
            }))
        }
        "knoten_lesen" => {
            let bytes = bytes_aus(
                value
                    .get("bytes")
                    .ok_or("`bytes` (Hex-Text oder Zahlenliste) fehlt")?,
            )?;
            let (takt, einheiten) = codec::decode_snapshot(&bytes).map_err(|e| e.to_string())?;
            let gesamt = einheiten.len();
            Ok(json!({
                "marke": "WBN1",
                "takt": takt,
                "einheiten": einheiten.iter().take(STUECK_CAP).map(einheit_melden).collect::<Vec<_>>(),
                "anzahl": gesamt,
                "gekuerzt": gesamt > STUECK_CAP,
            }))
        }
        "delta" => {
            let d = delta_aus(value)?;
            let bytes = codec::encode_delta(&d);
            let zurueck = codec::decode_delta(&bytes).map_err(|e| e.to_string())?;
            Ok(json!({
                "marke": "WBD1",
                "hex": hex(&bytes),
                "laenge": bytes.len(),
                "umkehr": zurueck == d,
                "geordnet": delta_melden(&zurueck),
            }))
        }
        "delta_lesen" => {
            let bytes = bytes_aus(
                value
                    .get("bytes")
                    .ok_or("`bytes` (Hex-Text oder Zahlenliste) fehlt")?,
            )?;
            let d = codec::decode_delta(&bytes).map_err(|e| e.to_string())?;
            Ok(json!({
                "marke": "WBD1",
                "delta": delta_melden(&d),
            }))
        }
        "schnitt" => {
            // Die Gleichlauf-Maschine: Schnappschuss begattern, dann
            // jeden Delta-Block anwenden - wie es der Kunde tut.
            let schnapp = bytes_aus(
                value
                    .get("schnappschuss")
                    .ok_or("`schnappschuss` (Hex) fehlt")?,
            )?;
            let (takt, einheiten) = codec::decode_snapshot(&schnapp).map_err(|e| e.to_string())?;
            let mut sicht = view::View::new();
            sicht.apply_snapshot(takt, &einheiten);
            let deltas = value
                .get("deltas")
                .and_then(|d| d.as_array())
                .cloned()
                .unwrap_or_default();
            if deltas.len() > LISTEN_CAP {
                return Err(format!("hoechstens {LISTEN_CAP} Deltas, es sind {}", deltas.len()));
            }
            let spur: Vec<Value> = deltas
                .iter()
                .enumerate()
                .map(|(i, d)| match bytes_aus(d) {
                    Err(e) => json!({ "lage": i, "fehler": e }),
                    Ok(bytes) => match codec::decode_delta(&bytes).map_err(|e| e.to_string()) {
                        Err(e) => json!({ "lage": i, "fehler": e }),
                        Ok(delta) => match sicht.apply_delta(&delta) {
                            Ok(()) => json!({ "lage": i, "takt": sicht.tick(), "anzahl": sicht.len() }),
                            Err(e) => json!({ "lage": i, "fehler": e.to_string() }),
                        },
                    },
                })
                .collect();
            let ende: Vec<codec::Entity> = sicht.entities().copied().collect();
            Ok(json!({
                "takt": sicht.tick(),
                "einheiten": ende.iter().take(STUECK_CAP).map(einheit_melden).collect::<Vec<_>>(),
                "anzahl": sicht.len(),
                "spur": spur,
            }))
        }
        anderes => Err(format!(
            "`op` muss knoten, knoten_lesen, delta, delta_lesen oder schnitt sein, nicht `{anderes}`"
        )),
    }
}

// draht.varint -------------------------------------------------------

fn varint_werk(value: &Value) -> Result<Value, String> {
    let op = value
        .get("op")
        .and_then(|o| o.as_str())
        .unwrap_or("schreib");
    match op {
        "schreib" => {
            let mut out = Vec::new();
            varint::append(&mut out, vorzeichenlos(value, "wert")?);
            Ok(json!({ "hex": hex(&out), "laenge": out.len() }))
        }
        "lies" => {
            let bytes = bytes_aus(
                value
                    .get("bytes")
                    .ok_or("`bytes` (Hex-Text oder Zahlenliste) fehlt")?,
            )?;
            match varint::read(&bytes) {
                varint::ReadVarint::Value { value, used } => Ok(json!({
                    "art": "wert",
                    "wert": value.to_string(),
                    "verbrauchte": used,
                    "uebrig": bytes.len() - used,
                })),
                varint::ReadVarint::NeedMore => Ok(json!({ "art": "abgeschnitten" })),
                varint::ReadVarint::Overflow => Ok(json!({ "art": "ueberlauf" })),
            }
        }
        anderes => Err(format!(
            "`op` muss schreib oder lies sein, nicht `{anderes}`"
        )),
    }
}

// draht.rahmen -------------------------------------------------------

/// Die Rahmen-Arten der Leitung, als Name/Zahl-Paare.
fn rahmen_arten() -> Value {
    json!({
        "arten": {
            "hello": frame::TYPE_HELLO, "welcome": frame::TYPE_WELCOME,
            "snapshot": frame::TYPE_SNAPSHOT, "delta": frame::TYPE_DELTA,
            "move": frame::TYPE_MOVE, "ping": frame::TYPE_PING,
            "pong": frame::TYPE_PONG, "bye": frame::TYPE_BYE,
            "fullreq": frame::TYPE_FULLREQ, "lobby": frame::TYPE_LOBBY,
        },
        "zeichen": { "last": frame::FLAG_LAST, "full": frame::FLAG_FULL },
        "mtu": frame::MTU_BYTES,
    })
}

fn rahmen_aus(v: &Value) -> Result<frame::Frame, String> {
    let art = mit_vorgabe(v, "art", frame::TYPE_SNAPSHOT as u64)?;
    let zeichen = mit_vorgabe(v, "zeichen", 0)?;
    for (name, w) in [("art", art), ("zeichen", zeichen)] {
        if w > 255 {
            return Err(format!("`{name}` muss eine Zahl 0..=255 sein, ist {w}"));
        }
    }
    Ok(frame::Frame {
        kind: art as u8,
        flags: zeichen as u8,
        seq: mit_vorgabe(v, "folge", 0)?,
        ack: mit_vorgabe(v, "quittung", 0)?,
        body: v
            .get("koerper")
            .map(bytes_aus)
            .transpose()?
            .unwrap_or_default(),
    })
}

fn rahmen_melden(f: &frame::Frame) -> Value {
    json!({
        "art": f.kind,
        "zeichen": f.flags,
        "folge": f.seq,
        "quittung": f.ack,
        "koerper": hex(&f.body),
        "koerperlaenge": f.body.len(),
    })
}

fn rahmen_werk(value: &Value) -> Result<Value, String> {
    let op = value
        .get("op")
        .and_then(|o| o.as_str())
        .unwrap_or("schreib");
    match op {
        "arten" => Ok(rahmen_arten()),
        "schreib" => {
            let f = rahmen_aus(value)?;
            let bytes = f.encode();
            Ok(json!({ "hex": hex(&bytes), "laenge": bytes.len() }))
        }
        "lies" => {
            let bytes = bytes_aus(
                value
                    .get("bytes")
                    .ok_or("`bytes` (Hex-Text oder Zahlenliste) fehlt")?,
            )?;
            let f = frame::Frame::decode(&bytes).map_err(|e| e.to_string())?;
            let mut out = rahmen_melden(&f);
            out["anfang"] = json!(hex(&bytes[..bytes.len().min(8)]));
            Ok(out)
        }
        "teile" => {
            let f = rahmen_aus(value)?;
            let teile = f.split();
            Ok(json!({
                "stueckzahl": teile.len(),
                "stuecke": teile.iter().take(STUECK_CAP).map(rahmen_melden).collect::<Vec<_>>(),
                "mtu": frame::MTU_BYTES,
            }))
        }
        "setze" => {
            //Assembler-Szenario: Rahmen eins nach dem anderen
            //einspielen, jede Luecke melden - dieselbe Maschine, die
            //der Kunde am Stueckwerk betreibt.
            let gaben = value
                .get("rahmen")
                .and_then(|r| r.as_array())
                .ok_or("`rahmen` (Liste) fehlt")?;
            if gaben.len() > LISTEN_CAP {
                return Err(format!(
                    "hoechstens {LISTEN_CAP} Rahmen, es sind {}",
                    gaben.len()
                ));
            }
            let mut sammel = frame::Assembler::default();
            let mut spur = Vec::with_capacity(gaben.len());
            for (i, g) in gaben.iter().enumerate() {
                let f = rahmen_aus(g)?;
                let (korper, luecke) = sammel.push(&f);
                spur.push(json!({
                    "lage": i,
                    "luecke": luecke,
                    "korper": korper.map(|k| hex(&k)),
                }));
            }
            Ok(json!({ "spur": spur }))
        }
        anderes => Err(format!(
            "`op` muss arten, schreib, lies, teile oder setze sein, nicht `{anderes}`"
        )),
    }
}

// draht.sicht --------------------------------------------------------

fn sicht_werk(value: &Value) -> Result<Value, String> {
    let einheiten = einheiten_aus(value.get("einheiten"))?;
    let team = mit_vorgabe(value, "team", 0)?;
    if team > 255 {
        return Err(format!("team muss eine Zahl 0..=255 sein, ist {team}"));
    }
    let schichten = mit_vorgabe(value, "schichten", u32::MAX as u64)?;
    if schichten > u32::MAX as u64 {
        return Err(format!("schichten passt nicht in 32 Bit, ist {schichten}"));
    }
    let beobachter = interest::Observer {
        id: mit_vorgabe(value, "id", 0)?,
        pos: drei(value, "pos")?,
        range: value.get("weite").and_then(|w| w.as_f64()).unwrap_or(0.0),
        layers: schichten as u32,
        team: team as u8,
        team_vision: value
            .get("team_sicht")
            .and_then(|t| t.as_bool())
            .unwrap_or(false),
        max: mit_vorgabe(value, "max", 0)? as usize,
    };
    let ids = interest::visible(&beobachter, &einheiten);
    let gesamt = ids.len();
    Ok(json!({
        "sicht": ids.iter().take(STUECK_CAP).collect::<Vec<_>>(),
        "anzahl": gesamt,
        "gekuerzt": gesamt > STUECK_CAP,
        "gesaet": einheiten.len(),
    }))
}

// draht.rolle --------------------------------------------------------

/// Stand-Typ der Tuer: eine Zahl, die jede Eingabe um ihr erstes
/// Bitbyte mehren kann. Mehr Spiel darf die Tuer nicht kennen - sie
/// faehrt nur den Mechanismus.
type Stand = i64;

/// Der Schritt-Mechanismus des Tuer-Modells: je Eingabe zaehlt ihr
/// erstes Byte (leere Bits nichts), in Spielerordnung.
fn schritt(_takt: rollback::Tick, eingaben: &[rollback::Input], vorher: &Stand) -> Stand {
    eingaben
        .iter()
        .map(|e| e.bits.first().copied().unwrap_or(0) as Stand)
        .sum::<Stand>()
        + vorher
}

fn eingabe_aus(v: &Value) -> Result<rollback::Input, String> {
    Ok(rollback::Input {
        player: vorzeichenlos(v, "spieler")?,
        tick: vorzeichenlos(v, "takt")?,
        bits: v
            .get("bits")
            .map(bytes_aus)
            .transpose()?
            .unwrap_or_default(),
    })
}

fn eingabe_melden(e: &rollback::Input) -> Value {
    json!({
        "spieler": e.player,
        "takt": e.tick,
        "bits": hex(&e.bits),
    })
}

fn eingaben_aus(v: Option<&Value>) -> Result<Vec<rollback::Input>, String> {
    let Some(liste) = v.and_then(|e| e.as_array()) else {
        return Ok(Vec::new());
    };
    if liste.len() > LISTEN_CAP {
        return Err(format!(
            "hoechstens {LISTEN_CAP} Eingaben, es sind {}",
            liste.len()
        ));
    }
    liste.iter().map(eingabe_aus).collect()
}

fn grund_fehler(e: rollback::InputError) -> &'static str {
    match e {
        rollback::InputError::Truncated => "abgeschnitten",
        rollback::InputError::Trailing => "restbytes",
        rollback::InputError::Bomb => "allokationsbombe",
    }
}

fn rueckspul_melden<F>(rep: &rollback::Replica<Stand, F>) -> Value
where
    F: FnMut(rollback::Tick, &[rollback::Input], &Stand) -> Stand,
{
    json!({
        "takt": rep.tick(),
        "stand": rep.state(),
        "geschaetzt": rep.guesses(),
        "rueckspuelungen": rep.rewinds(),
        "nachgespielte_takte": rep.nachgespielte_takte(),
        "verjaehrt": rep.stale(),
    })
}

fn rolle_werk(value: &Value) -> Result<Value, String> {
    let op = value.get("op").and_then(|o| o.as_str()).unwrap_or("lauf");
    match op {
        "eingaben" => {
            let gaben = value.get("eingaben").ok_or("`eingaben` (Liste) fehlt")?;
            let liste = eingaben_aus(Some(gaben))?;
            if liste.is_empty() {
                return Err("fuer `eingaben` braucht es mindestens eine Eingabe".into());
            }
            let bytes = rollback::encode_inputs(&liste);
            match rollback::decode_inputs(&bytes) {
                Ok(zurueck) => Ok(json!({
                    "hex": hex(&bytes),
                    "laenge": bytes.len(),
                    "umkehr": zurueck == liste,
                    "eingaben": zurueck.iter().map(eingabe_melden).collect::<Vec<_>>(),
                    "anzahl": zurueck.len(),
                })),
                Err(e) => Err(format!("Eingabe-Strom unlesbar: {}", grund_fehler(e))),
            }
        }
        "lauf" => {
            // Ein Vorhersage-Lauf: Ereignisse der Reihe nach -
            // `vor` spielt einen Takt voraus, `gabe` nimmt (auch eine
            // spaete) Eingabe auf, `siegel` vergleicht mit dem Gast.
            let ereignisse = value
                .get("ereignisse")
                .and_then(|e| e.as_array())
                .ok_or("`ereignisse` (Liste) fehlt")?;
            if ereignisse.len() > SCHRIFT_CAP {
                return Err(format!(
                    "hoechstens {SCHRIFT_CAP} Ereignisse, es sind {}",
                    ereignisse.len()
                ));
            }
            let saat = value.get("saat").and_then(|s| s.as_i64()).unwrap_or(0);
            let fenster = usize::try_from(mit_vorgabe(value, "fenster", 8)?).unwrap_or(8);
            let mut rep = rollback::Replica::new(saat, fenster, schritt);
            let mut spur = Vec::with_capacity(ereignisse.len());
            for (i, e) in ereignisse.iter().enumerate() {
                let akt = e.get("akt").and_then(|a| a.as_str()).unwrap_or("vor");
                match akt {
                    "vor" => {
                        rep.advance();
                        spur.push(json!({ "lage": i, "akt": "vor", "takt": rep.tick(), "stand": rep.state() }));
                    }
                    "gabe" => {
                        let g = e
                            .get("gabe")
                            .ok_or_else(|| format!("Ereignis {i}: `gabe` fehlt"))?;
                        let input = eingabe_aus(g)?;
                        rep.note(input.clone());
                        spur.push(json!({
                            "lage": i, "akt": "gabe", "takt": rep.tick(),
                            "stand": rep.state(), "rueckgespult": rep.rewinds(),
                        }));
                    }
                    "siegel" => {
                        let s = e
                            .get("siegel")
                            .ok_or_else(|| format!("Ereignis {i}: `siegel` fehlt"))?;
                        let takt = vorzeichenlos(s, "takt")?;
                        let wahr = s
                            .get("stand")
                            .and_then(|w| w.as_i64())
                            .ok_or_else(|| format!("Ereignis {i}: `siegel.stand` fehlt"))?;
                        let einig = rep.confirm(takt, &wahr);
                        spur.push(json!({
                            "lage": i, "akt": "siegel", "einig": einig,
                            "takt": rep.tick(), "stand": rep.state(),
                        }));
                    }
                    anderes => {
                        return Err(format!(
                            "Ereignis {i}: `akt` muss vor, gabe oder siegel sein, nicht `{anderes}`"
                        ))
                    }
                }
            }
            let mut aus = rueckspul_melden(&rep);
            aus["spur"] = json!(spur);
            Ok(aus)
        }
        "zwilling" => {
            // Der Doktrin-Beweis: derselbe Eingabe-Strom, einmal
            // puenklich, einmal um `verzug` Takte spaet - beide
            // Laufe muessen auf demselben Stand enden.
            let takte = usize::try_from(vorzeichenlos(value, "takte")?)
                .map_err(|_| "takte zu gross".to_string())?;
            if takte > SCHRIFT_CAP {
                return Err(format!("hoechstens {SCHRIFT_CAP} Takte"));
            }
            let verzug = usize::try_from(mit_vorgabe(value, "verzug", 2)?).unwrap_or(2);
            let saat = value.get("saat").and_then(|s| s.as_i64()).unwrap_or(0);
            let fenster = usize::try_from(mit_vorgabe(value, "fenster", 8)?).unwrap_or(8);
            let gaben = eingaben_aus(value.get("eingaben"))?;
            for g in &gaben {
                if g.tick == 0 {
                    return Err(
                        "Eingaben im Zwilling beginnen bei Takt 1 (Takt Null waere Vorlauf)".into(),
                    );
                }
                if g.tick as usize + verzug > takte {
                    return Err(format!(
                        "Eingabe (spieler {}, takt {}) kaeme im spaeten Lauf erst nach Takt {takte} an - verkleinere verzug oder erhohe takte",
                        g.player, g.tick
                    ));
                }
            }
            let mut puenktlich = rollback::Replica::new(saat, fenster, schritt);
            let mut spaet = rollback::Replica::new(saat, fenster, schritt);
            let nach_takt: std::collections::BTreeMap<u64, Vec<rollback::Input>> = gaben
                .iter()
                .cloned()
                .fold(std::collections::BTreeMap::new(), |mut m, g| {
                    m.entry(g.tick).or_default().push(g);
                    m
                });
            for t in 1..=takte as u64 {
                if let Some(gaben) = nach_takt.get(&t) {
                    for g in gaben.clone() {
                        puenktlich.note(g);
                    }
                }
                puenktlich.advance();
                if let Some(gaben) = nach_takt.get(&(t.saturating_sub(verzug as u64))) {
                    for g in gaben.clone() {
                        if spaet.tick() + 1 >= g.tick {
                            spaet.note(g);
                        }
                    }
                }
                spaet.advance();
            }
            let gleich = puenktlich.state() == spaet.state();
            let mut aus = json!({
                "takte": takte,
                "verzug": verzug,
                "stand_puenktlich": puenktlich.state(),
                "stand_spaet": spaet.state(),
                "gleich": gleich,
                "spaeter": rueckspul_melden(&spaet),
            });
            aus["puenktlich"] = rueckspul_melden(&puenktlich);
            Ok(aus)
        }
        anderes => Err(format!(
            "`op` muss eingaben, lauf oder zwilling sein, nicht `{anderes}`"
        )),
    }
}

/// Obergrenze fuer Szenario-Schritte (Laeufe, Salven).
const SCHRIFT_CAP: usize = 1024;

// draht.nachspiel ----------------------------------------------------

fn grund_replay(e: replay::ReplayError) -> String {
    match e {
        replay::ReplayError::Kurz => "abgeschnitten".into(),
        replay::ReplayError::Magie => "fremde magier".into(),
        replay::ReplayError::Summe => "pruefsumme passt nicht".into(),
        replay::ReplayError::Bomb => "allokationsbombe".into(),
        replay::ReplayError::TaktNull => "takt null in der aufzeichnung".into(),
        replay::ReplayError::Doppelt { player, tick } => {
            format!("doppelter eingabe-slot (spieler {player}, takt {tick})")
        }
        replay::ReplayError::Eingabe(inner) => format!("eingabe-schwanz: {}", grund_fehler(inner)),
    }
}

fn nachspiel_werk(value: &Value) -> Result<Value, String> {
    let op = value.get("op").and_then(|o| o.as_str()).unwrap_or("backen");
    match op {
        "backen" => {
            let kopf = replay::Kopf {
                spiel: value
                    .get("spiel")
                    .and_then(|s| s.as_str())
                    .ok_or("`spiel` (Text) fehlt")?
                    .to_string(),
                tick_rate: mit_vorgabe(value, "rate", 20)? as u32,
            };
            let gaben = eingaben_aus(value.get("eingaben"))?;
            match replay::backen(&kopf, &gaben) {
                Ok(bytes) => {
                    let laenge = bytes.len();
                    let hex = hex(&bytes);
                    let zurueck = replay::lesen(&bytes).map_err(grund_replay)?;
                    Ok(json!({
                        "marke": "RPL1",
                        "hex": hex,
                        "laenge": laenge,
                        "umkehr": zurueck.0 == kopf && zurueck.1 == gaben,
                    }))
                }
                Err(e) => Err(grund_replay(e)),
            }
        }
        "lies" => {
            let bytes = bytes_aus(
                value
                    .get("bytes")
                    .ok_or("`bytes` (Hex-Text oder Zahlenliste) fehlt")?,
            )?;
            let (kopf, gaben) = replay::lesen(&bytes).map_err(grund_replay)?;
            let gesamt = gaben.len();
            Ok(json!({
                "marke": "RPL1",
                "spiel": kopf.spiel,
                "rate": kopf.tick_rate,
                "eingaben": gaben.iter().take(STUECK_CAP).map(eingabe_melden).collect::<Vec<_>>(),
                "anzahl": gesamt,
                "gekuerzt": gesamt > STUECK_CAP,
            }))
        }
        anderes => Err(format!(
            "`op` muss backen oder lies sein, nicht `{anderes}`"
        )),
    }
}

// draht.wartezimmer --------------------------------------------------

fn grund_verwurf(e: voice::Verwurf) -> &'static str {
    match e {
        voice::Verwurf::Spaet => "zu spaet",
        voice::Verwurf::Doppel => "doppelganger",
        voice::Verwurf::Rand => "ueber den rand",
    }
}

fn ereignis_melden(e: &lobby::Ereignis) -> Value {
    match e {
        lobby::Ereignis::Erstellt { sitzung, besitzer } => {
            json!({ "art": "erstellt", "sitzung": sitzung, "besitzer": besitzer })
        }
        lobby::Ereignis::Beigetreten { sitzung, spieler } => {
            json!({ "art": "beigetreten", "sitzung": sitzung, "spieler": spieler })
        }
        lobby::Ereignis::Verlassen { sitzung, spieler } => {
            json!({ "art": "verlassen", "sitzung": sitzung, "spieler": spieler })
        }
        lobby::Ereignis::Geschlossen { sitzung } => {
            json!({ "art": "geschlossen", "sitzung": sitzung })
        }
    }
}

fn wartezimmer_werk(value: &Value) -> Result<Value, String> {
    let gaben = value
        .get("befehle")
        .and_then(|b| b.as_array())
        .ok_or("`befehle` (Liste von Steuer-Befehlen) fehlt")?;
    if gaben.len() > LISTEN_CAP {
        return Err(format!(
            "hoechstens {LISTEN_CAP} Befehle, es sind {}",
            gaben.len()
        ));
    }
    let mut ordner = lobby::Lobby::neu();
    let antworten: Vec<Value> = gaben
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let seq = mit_vorgabe(g, "seq", i as u64 + 1)?;
            let mut koerper = g.clone();
            if let Some(obj) = koerper.as_object_mut() {
                obj.remove("seq");
            }
            let bytes = serde_json::to_vec(&koerper).map_err(|e| e.to_string())?;
            let antwort = ordner.anwenden(seq, &bytes);
            let text = String::from_utf8_lossy(&antwort).trim_end().to_string();
            let gedeutet: Value =
                serde_json::from_str(&text).unwrap_or_else(|_| json!({ "zeile": text }));
            Ok(json!({ "lage": i, "seq": seq, "antwort": gedeutet }))
        })
        .collect::<Result<_, String>>()?;
    let protokoll: Vec<Value> = ordner
        .protokoll()
        .iter()
        .take(STUECK_CAP)
        .map(|e| json!({ "seq": e.seq, "ereignis": ereignis_melden(&e.ereignis) }))
        .collect();
    Ok(json!({
        "antworten": antworten,
        "protokoll": protokoll,
        "folge": ordner.folge(),
    }))
}

// draht.stimme -------------------------------------------------------

fn stimme_werk(value: &Value) -> Result<Value, String> {
    let op = value.get("op").and_then(|o| o.as_str()).unwrap_or("rahmen");
    match op {
        "rahmen" => {
            if let Some(gabe) = value.get("rahmen") {
                let pcm = gabe
                    .get("tone")
                    .and_then(|p| p.as_array())
                    .ok_or("`rahmen.tone` (Liste ganzer Samples) fehlt")?;
                if pcm.len() > voice::MAX_ABMESSUNG {
                    return Err(format!(
                        "hoechstens {} Samples, es sind {}",
                        voice::MAX_ABMESSUNG,
                        pcm.len()
                    ));
                }
                let samples: Result<Vec<i16>, String> = pcm
                    .iter()
                    .map(|s| {
                        s.as_i64()
                            .and_then(|n| i16::try_from(n).ok())
                            .ok_or_else(|| "tone braucht Zahlen -32768..=32767".to_string())
                    })
                    .collect();
                let rahmen = voice::VoiceFrame {
                    seq: mit_vorgabe(gabe, "folge", 0)?,
                    pcm: samples?,
                };
                let bytes = voice::kodieren(&rahmen);
                let laenge = bytes.len();
                let hex = hex(&bytes);
                let zurueck = voice::dekodieren(&bytes).map_err(grund_stimme)?;
                return Ok(json!({
                    "hex": hex,
                    "laenge": laenge,
                    "umkehr": zurueck == rahmen,
                }));
            }
            let bytes = bytes_aus(value.get("bytes").ok_or("`bytes` oder `rahmen` fehlt")?)?;
            let rahmen = voice::dekodieren(&bytes).map_err(grund_stimme)?;
            let gesamt = rahmen.pcm.len();
            Ok(json!({
                "folge": rahmen.seq,
                "tone": rahmen.pcm.iter().take(STUECK_CAP).collect::<Vec<_>>(),
                "anzahl": gesamt,
                "gekuerzt": gesamt > STUECK_CAP,
                "abmessung": voice::MAX_ABMESSUNG,
            }))
        }
        "empfang" => {
            // Der Ruckel-Puffer: Pakete eins nach dem anderen einlegen
            // (fehlender `tone` meint einen Leitungsverlust) und dann
            // `ziehen`-mal Ton abziehen - Luecken werden verdeckt.
            let fenster = usize::try_from(mit_vorgabe(value, "fenster", 3)?).unwrap_or(3);
            let geduld = usize::try_from(mit_vorgabe(value, "geduld", 2)?).unwrap_or(2);
            let gaben = value
                .get("pakete")
                .and_then(|p| p.as_array())
                .ok_or("`pakete` (Liste) fehlt")?;
            if gaben.len() > LISTEN_CAP {
                return Err(format!(
                    "hoechstens {LISTEN_CAP} Pakete, es sind {}",
                    gaben.len()
                ));
            }
            let ziehen =
                usize::try_from(mit_vorgabe(value, "ziehen", gaben.len() as u64)?).unwrap_or(0);
            let ziehen = ziehen.min(SCHRIFT_CAP);
            let mut empfang = voice::Empfang::neu(fenster, geduld);
            let mut spur = Vec::with_capacity(gaben.len());
            for (i, g) in gaben.iter().enumerate() {
                let folge = vorzeichenlos(g, "folge")?;
                match g.get("tone") {
                    None | Some(Value::Null) => {
                        spur.push(json!({ "lage": i, "folge": folge, "verlust": true }))
                    }
                    Some(tone) => {
                        let samples = tone
                            .as_array()
                            .ok_or_else(|| format!("paket {i}: `tone` braucht eine Zahlenliste"))?;
                        if samples.len() > voice::MAX_ABMESSUNG {
                            return Err(format!("paket {i}: ueber der Abmessung"));
                        }
                        let pcm: Result<Vec<i16>, String> = samples
                            .iter()
                            .map(|s| {
                                s.as_i64()
                                    .and_then(|n| i16::try_from(n).ok())
                                    .ok_or_else(|| "tone braucht Zahlen -32768..=32767".to_string())
                            })
                            .collect();
                        let rahmen = voice::VoiceFrame {
                            seq: folge,
                            pcm: pcm?,
                        };
                        match empfang.einlegen(rahmen) {
                            Ok(()) => {
                                spur.push(json!({ "lage": i, "folge": folge, "angenommen": true }))
                            }
                            Err(e) => spur.push(
                                json!({ "lage": i, "folge": folge, "verwurf": grund_verwurf(e) }),
                            ),
                        }
                    }
                }
            }
            let zuege: Vec<Value> = (0..ziehen)
                .map(|i| match empfang.abziehen() {
                    None => json!({ "lage": i, "stueck": null }),
                    Some(voice::Stueck::Ton(samples)) => json!({
                        "lage": i, "art": "ton", "laenge": samples.len(),
                    }),
                    Some(voice::Stueck::Verdeckt(samples)) => json!({
                        "lage": i, "art": "verdeckt", "laenge": samples.len(),
                    }),
                })
                .collect();
            Ok(json!({
                "spur": spur,
                "zuege": zuege,
                "nachste": empfang.naechste(),
                "zaehler": {
                    "spaet": empfang.spaet,
                    "doppel": empfang.doppel,
                    "rand": empfang.rand,
                    "verdeckt": empfang.verdeckt,
                    "gespielt": empfang.gespielt,
                },
            }))
        }
        anderes => Err(format!(
            "`op` muss rahmen oder empfang sein, nicht `{anderes}`"
        )),
    }
}

fn grund_stimme(e: voice::StimmFehler) -> String {
    match e {
        voice::StimmFehler::Kurz => "abgeschnitten".into(),
        voice::StimmFehler::Bomb => "laengerfeld ueber der abmessung".into(),
        voice::StimmFehler::Reste => "restbytes nach dem letzten sample".into(),
    }
}

// Registrierung ------------------------------------------------------

/// Die draht-Türen an den Seam hängen (acht Türen, Präfix `draht.`).
pub fn register_draht_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "draht.kodex",
            "Der Draht-Kodex des Netcode (M9/M29, re-net): fahret die WBN1-/WBD1-Blocks wie Dedicated-Server und Kunde; 'op' knoten kodiert 'einheiten' [{id, kind, team, alive, pos, radius, layer}] bei 'takt' zu Hex, knoten_lesen und delta_lesen lesen 'bytes' (Hex oder Zahlenliste) streng zurueck (Marken, Ordnung, Restbytes), delta backt den Aenderungs-Block aus 'takt', 'hinzugefuegt', 'aktualisiert', 'entfernt', und schnitt faehrt die Gleichlauf-Maschine: 'schnappschuss' plus 'deltas' als Hex-Folge, gemeldet je Takt die Sicht -- derselbe Parser, der gegen Go's Gold-Fixtures steht; es wird kein Socket geoeffnet"
            ,
            json!({ "typ": "object", "felder": {
                "op": { "typ": "string" },
                "takt": { "typ": "integer" },
                "einheiten": { "typ": "array" },
                "bytes": { "typ": "string" },
                "hinzugefuegt": { "typ": "array" },
                "aktualisiert": { "typ": "array" },
                "entfernt": { "typ": "array" },
                "schnappschuss": { "typ": "string" },
                "deltas": { "typ": "array" }
            } }),
        ),
        |args| kodex_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "draht.varint",
            "Die Varint-Stufe der Leitung (M9, re-net): Go-kompatibles LEB128, Tuer zu Tuer wie im Codec; 'op' schreib codiert 'wert' zu Hex, lies liest 'bytes' und meldet 'art' (wert, abgeschnitten oder ueberlauf), den Wert als Dezimaltext (u64 sprengt JSON-Zahlen), die verbrauchten und uebrigen Bytes; reine Zahlenlektuere, ein Socket wird nicht geoeffnet"
            ,
            json!({ "typ": "object", "felder": {
                "op": { "typ": "string" },
                "wert": { "typ": "integer" },
                "bytes": { "typ": "string" }
            } }),
        ),
        |args| varint_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "draht.rahmen"
            ,
            "Die Rahmen-Ebene der Leitung (M9, re-net): 'WB' plus art, zeichen, folge, quittung, koerper; 'op' arten nennt die zehn Rahmen-Typen (hello bis lobby) mit den Zeichen last und full und der MTU 1200, schreib codiert einen Rahmen ('art', 'zeichen', 'folge', 'quittung', 'koerper' als Hex), lies liest 'bytes' streng, teile zerlegt einen grossen Koerper in MTU-freundliche Stuecke, und setze faehrt den Stueck-Sammler: 'rahmen'-Liste der Reihe nach eingespielt, jede Luecke gemeldet -- Paritaet zu Go's Assembler; es wird kein Datagramm gesendet"
            ,
            json!({ "typ": "object", "felder": {
                "op": { "typ": "string" },
                "art": { "typ": "integer" },
                "zeichen": { "typ": "integer" },
                "folge": { "typ": "integer" },
                "quittung": { "typ": "integer" },
                "koerper": { "typ": "string" },
                "bytes": { "typ": "string" },
                "rahmen": { "typ": "array" }
            } }),
        ),
        |args| rahmen_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "draht.sicht"
            ,
            "Das Interest-Gesetz (M9, re-net): welche Einheiten ein Sichtkanal sieht; 'pos' und 'weite' des Beobachters, 'schichten'-Maske (Vorgabe alle), 'team' und 'team_sicht' (Geistersicht fuer verbuendete Tote), 'max' als Bandbreiten-Korsett (0 = offen), 'einheiten' wie im Kodex; meldet die sichtbaren ids aufsteigend nach Regel 4 (naechste zuerst, dann id) -- dieselbe brute-force Regel, die der Dienst gegen Go zieht; reine Rechenlektuere, kein Kanal wird geoeffnet"
            ,
            json!({ "typ": "object", "felder": {
                "pos": { "typ": "array" },
                "weite": { "typ": "number" },
                "schichten": { "typ": "integer" },
                "team": { "typ": "integer" },
                "team_sicht": { "typ": "boolean" },
                "max": { "typ": "integer" },
                "einheiten": { "typ": "array" }
            } }),
        ),
        |args| sicht_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "draht.rolle"
            ,
            "Vorhersage und Rueckspulung (M29, re-net): 'op' eingaben backt den Eingabe-Strom [{spieler, takt, bits}] canonisch zu Hex und liest ihn zurueck, lauf faehrt ein Szenario aus 'ereignissen' ({akt: vor} spielt vor, {akt: gabe, gabe: {...}} nimmt auch eine spaete Eingabe auf, {akt: siegel, siegel: {takt, stand}} vergleicht mit dem Gast) auf dem Stand 'saat' mit 'fenster' Takten Reichweite und meldet Takt, Stand, geschaetzte, rueckgespulte und verjaehrte Takte; zwilling laeuft denselben Strom einmal puenklich und um 'verzug' Takte spaet und beweist 'gleich' auf dem Ziel-Stand nach 'takte' Takten; der Schritt-Mechanismus der Tuer zaehlt je Eingabe ihr erstes Bitbyte -- ein Modell, nicht das Spiel; keine Verbindung"
            ,
            json!({ "typ": "object", "felder": {
                "op": { "typ": "string" },
                "eingaben": { "typ": "array" },
                "ereignisse": { "typ": "array" },
                "saat": { "typ": "integer" },
                "fenster": { "typ": "integer" },
                "takte": { "typ": "integer" },
                "verzug": { "typ": "integer" }
            } }),
        ),
        |args| rolle_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "draht.nachspiel"
            ,
            "Nachspiel-Aufzeichnung (M29, re-net): RPL1-Dateien aus Kopf und Eingabe-Strom; 'op' backen buendelt 'spiel' (Name), 'rate' (Takte pro Sekunde, Vorgabe 20) und 'eingaben' zu bitgleichen Hex mit Pruefsumme, lies liest 'bytes' zurueck und meldet Kopf und Strom; doppelte Slots (derselbe Spieler im selben Takt) und Takt Null sind Absagen, keine Panik -- dieselbe Strenge wie die Leitung; es wird nichts aufgezeichnet, nur gerechnet"
            ,
            json!({ "typ": "object", "felder": {
                "op": { "typ": "string" },
                "spiel": { "typ": "string" },
                "rate": { "typ": "integer" },
                "eingaben": { "typ": "array" },
                "bytes": { "typ": "string" }
            } }),
        ),
        |args| nachspiel_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "draht.wartezimmer"
            ,
            "Die Wartezimmer-Mechanik (M29, re-net): ein Befehls-Strom durch den Sitzungs-Ordner; 'befehle' als Liste von Steuer-Befehlen mit 'op' lobby_create (name, region, max, owner, secret), lobby_join (session, player, secret), lobby_leave (session, player) oder lobby_list (prefix, region, public_only, limit), je mit optionaler 'seq'; meldet die JSONL-Antworten (fehler antworten 'error', der Strom laeuft weiter), das Protokoll der Stand-Aenderungen und die naechste Folge -- kanonisch sortiert, also backt derselbe Strom bitgleiche Spuren wie Go; es wird nichts gepaart, kein Zimmer betreten"
            ,
            json!({ "typ": "object", "felder": {
                "befehle": { "typ": "array" }
            } }),
        ),
        |args| wartezimmer_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "draht.stimme"
            ,
            "Die Stimm-Mechanik (M29, re-net): PCM16-Rahmen und der Ruckel-Puffer; 'op' rahmen backt {folge, tone} zu Hex und liest 'bytes' zurueck (hochstens 1600 Samples, sonst Absage), empfang faehrt ein Empfang-Szenario: 'pakete' [{folge, tone}] -- ohne 'tone' als Leitungsverlust -- in den Puffer ('fenster', 'geduld') gelegt, dann 'ziehen'-mal abgezogen, gemeldet je Zug echter Ton oder verdecktes Ersatz-Fragment mit den Zahlern spaet, doppel, rand, verdeckt und gespielt; es hoert niemand zu, es wird kein Geraet geoeffnet"
            ,
            json!({ "typ": "object", "felder": {
                "op": { "typ": "string" },
                "bytes": { "typ": "string" },
                "rahmen": { "typ": "object" },
                "pakete": { "typ": "array" },
                "fenster": { "typ": "integer" },
                "geduld": { "typ": "integer" },
                "ziehen": { "typ": "integer" }
            } }),
        ),
        |args| stimme_werk(&args),
    );
}

/// Der Deskriptor der Draht-Stufe: alle Türen unter `draht.`.
pub fn draht_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-draht".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "draht.".into(),
        summary: "Türen des Netcode-Leitungsvertrags (M9/M29, re-net): \
                  WBN1/WBD1-Blöcke und die Gleichlauf-Maschine, Varint und \
                  Rahmen-Ebene mit Stück-Sammler, das Interest-Gesetz, \
                  Vorhersage und Rückspulung samt Zwilling-Beweis, \
                  RPL1-Nachspiele, der Wartezimmer-Befehlsstrom und die \
                  Stimm-Mechanik — dieselben reinen Funktionen, die \
                  Dedicated-Server und Kunden fahren, zustandslos lesbar; \
                  kein Socket, kein Datagramm, kein Lauscher"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `draht.*`-Türen. Reine
/// Bytes- und Zahlenlektüre ohne eigenen Zustand — Leitungen leben in der Anfrage.
pub struct DrahtPlugin {
    desc: PluginDescriptor,
}

impl DrahtPlugin {
    pub fn new() -> Self {
        Self {
            desc: draht_descriptor(),
        }
    }
}

impl Default for DrahtPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for DrahtPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_draht_tools(&mut seam);
        Ok(())
    }
}

// Beweise ------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn einheit(id: u64, x: f64, schicht: u64) -> Value {
        json!({ "id": id, "kind": 1, "team": 0, "pos": [x, 0.0, 0.0], "layer": schicht })
    }

    /// Ein Feld in ein Objekt-Argument legen.
    fn leg(mut basis: Value, feld: &str, wert: Value) -> Value {
        basis.as_object_mut().unwrap().insert(feld.into(), wert);
        basis
    }

    #[test]
    fn kodex_umkehr_und_kanonische_ordnung() {
        // Geordnete Gaben kehren als dieselben Einheiten zurueck.
        let out = kodex_werk(&json!({
            "op": "knoten", "takt": 7,
            "einheiten": [einheit(2, 1.0, 1), einheit(5, 2.0, 1)]
        }))
        .unwrap();
        assert_eq!(&out["hex"].as_str().unwrap()[..8], "57424E31"); // WBN1
        assert_eq!(out["takt"], json!(7));
        assert_eq!(out["anzahl"], json!(2));
        assert_eq!(out["umkehr"], json!(true));

        // Ungeordnete Gabe: die Bytes sind canonisch sortiert, die
        // Umkehr vergleicht gegen die canonische Folge.
        let ungeordnet = kodex_werk(&json!({
            "op": "knoten", "takt": 7,
            "einheiten": [einheit(5, 2.0, 1), einheit(2, 1.0, 1)]
        }))
        .unwrap();
        assert_eq!(ungeordnet["umkehr"], json!(false));
        assert_eq!(ungeordnet["hex"], out["hex"]);

        // Lesen mit Restbytes ist eine Absage, kein Weghueren.
        let mut hex = out["hex"].as_str().unwrap().to_string();
        hex.push_str("FF");
        assert!(kodex_werk(&json!({ "op": "knoten_lesen", "bytes": hex }))
            .unwrap_err()
            .contains("restbytes"));
    }

    #[test]
    fn kodex_delta_und_schnitt_fahren_die_maschine() {
        let d = kodex_werk(&json!({
            "op": "delta", "takt": 3,
            "hinzugefuegt": [einheit(9, 4.0, 1)],
            "entfernt": [2]
        }))
        .unwrap();
        assert_eq!(&d["hex"].as_str().unwrap()[..8], "57424431"); // WBD1
        assert_eq!(d["umkehr"], json!(true));

        let snap = kodex_werk(&json!({
            "op": "knoten", "takt": 1,
            "einheiten": [einheit(2, 1.0, 1), einheit(5, 2.0, 1)]
        }))
        .unwrap();
        let schnitt = kodex_werk(&json!({
            "op": "schnitt",
            "schnappschuss": snap["hex"],
            "deltas": [d["hex"]]
        }))
        .unwrap();
        assert_eq!(schnitt["takt"], json!(3));
        // id 2 entfernt, id 9 hinzu: {5, 9} bleiben uebrig.
        assert_eq!(schnitt["anzahl"], json!(2));
        assert!(schnitt["spur"][0]["fehler"].is_null());

        // Ein fremder Block ist eine Absage mit Grund.
        assert!(kodex_werk(&json!({ "op": "delta_lesen", "bytes": "0011" })).is_err());
    }

    #[test]
    fn varint_gold_wie_go() {
        assert_eq!(
            varint_werk(&json!({ "op": "schreib", "wert": 300 })).unwrap()["hex"],
            json!("AC02")
        );
        let lies = varint_werk(&json!({ "op": "lies", "bytes": "AC02FF" })).unwrap();
        assert_eq!(lies["art"], json!("wert"));
        assert_eq!(lies["wert"], json!("300"));
        assert_eq!(lies["verbrauchte"], json!(2));
        assert_eq!(lies["uebrig"], json!(1));
        assert_eq!(
            varint_werk(&json!({ "op": "lies", "bytes": "80" })).unwrap()["art"],
            json!("abgeschnitten")
        );
        assert_eq!(
            varint_werk(&json!({ "op": "lies", "bytes": "FF".repeat(11) })).unwrap()["art"],
            json!("ueberlauf")
        );
    }

    #[test]
    fn rahmen_teilen_und_setzen() {
        let arten = rahmen_werk(&json!({ "op": "arten" })).unwrap();
        assert_eq!(arten["arten"].as_object().unwrap().len(), 10);
        assert_eq!(arten["mtu"], json!(1200));

        // Ein grosser Koerper wird MTU-freundlich gestueckelt.
        let koerper = "AB".repeat(2500);
        let teile = rahmen_werk(&json!({
            "op": "teile", "art": 3, "folge": 7, "koerper": koerper
        }))
        .unwrap();
        assert_eq!(teile["stueckzahl"], json!(3));
        assert_eq!(teile["stuecke"][2]["zeichen"], json!(1)); // FLAG_LAST

        // Dieselben Stuecke fuellt der Sammler wieder voll zusammen.
        let gaben: Vec<Value> = teile["stuecke"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| json!({ "art": s["art"], "zeichen": s["zeichen"], "folge": 7, "koerper": s["koerper"] }))
            .collect();
        let setze = rahmen_werk(&json!({ "op": "setze", "rahmen": gaben })).unwrap();
        assert_eq!(
            setze["spur"][2]["korper"].as_str().unwrap().to_lowercase(),
            koerper.to_lowercase()
        );
        assert_eq!(setze["spur"][0]["luecke"], json!(false));

        // Neue Folge mitten im Stueckwerk: Luecke, altes Stuckwerk fort.
        let luecke = rahmen_werk(&json!({ "op": "setze", "rahmen": [
            { "art": 3, "folge": 5, "koerper": "AA" },
            { "art": 3, "folge": 6, "zeichen": 1, "koerper": "BB" }
        ] }))
        .unwrap();
        assert_eq!(luecke["spur"][1]["luecke"], json!(true));
        assert_eq!(luecke["spur"][1]["korper"], json!("BB"));
    }

    #[test]
    fn sicht_gesetz_regelt_maske_totenbande_korsett() {
        let basis = json!({
            "pos": [0.0, 0.0, 0.0], "weite": 10.0,
            "einheiten": [einheit(1, 0.0, 1), einheit(2, 100.0, 1), einheit(3, 1.0, 2)]
        });
        // Schicht 1 nur: id 3 faellt durch die Maske, id 2 durch die Weite.
        let nur1 = sicht_werk(&leg(basis.clone(), "schichten", json!(1))).unwrap();
        assert_eq!(nur1["sicht"], json!([1]));
        // Alle Schichten: id 3 (Schicht 2) kommt dazu, naechste zuerst.
        let alle = sicht_werk(&basis).unwrap();
        assert_eq!(alle["sicht"], json!([1, 3]));
        // Korsett: eine Einheit.
        let knapp = sicht_werk(&leg(basis, "max", json!(1))).unwrap();
        assert_eq!(knapp["sicht"], json!([1]));

        // Toter Kamerad: ohne Geistersicht unsichtbar, mit ihr sichtbar.
        let toter = json!({ "id": 8, "kind": 1, "team": 1, "alive": false, "pos": [1.0, 0.0, 0.0], "layer": 1 });
        let band = json!({
            "pos": [0.0, 0.0, 0.0], "weite": 10.0, "team": 1,
            "einheiten": [einheit(1, 0.0, 1), toter]
        });
        let ohne = sicht_werk(&band).unwrap();
        assert_eq!(ohne["sicht"], json!([1]));
        let mit = sicht_werk(&leg(band, "team_sicht", json!(true))).unwrap();
        assert_eq!(mit["sicht"], json!([1, 8]));
    }

    #[test]
    fn rolle_eingaben_sind_canonisch() {
        let ungeordnet = rolle_werk(&json!({ "op": "eingaben", "eingaben": [
            { "spieler": 2, "takt": 1, "bits": "0A" },
            { "spieler": 1, "takt": 3, "bits": "" }
        ] }))
        .unwrap();
        // Vor dem Kodieren wird nach (spieler, takt) sortiert - die
        // Umkehr vergleicht gegen die canonische Folge.
        assert_eq!(ungeordnet["umkehr"], json!(false));
        assert_eq!(ungeordnet["eingaben"][0]["spieler"], json!(1));
        // Dieselben Eingaben in canonischer Ordnung kehren gleich zurueck.
        let canonisch =
            rolle_werk(&json!({ "op": "eingaben", "eingaben": ungeordnet["eingaben"].clone() }))
                .unwrap();
        assert_eq!(canonisch["umkehr"], json!(true));
        assert_eq!(canonisch["hex"], ungeordnet["hex"]);
    }

    #[test]
    fn rolle_lauf_und_zwilling_beweisen_determinismus() {
        // Spaete Gabe: ein Rueckspulen, Stand 20 (je Takt das erste Byte).
        let lauf = rolle_werk(&json!({ "op": "lauf", "fenster": 8, "ereignisse": [
            { "akt": "vor" },
            { "akt": "vor" },
            { "akt": "gabe", "gabe": { "spieler": 1, "takt": 1, "bits": "0A" } },
            { "akt": "siegel", "siegel": { "takt": 1, "stand": 10 } }
        ] }))
        .unwrap();
        assert_eq!(lauf["stand"], json!(20));
        assert_eq!(lauf["rueckspuelungen"], json!(1));
        assert_eq!(lauf["spur"][3]["einig"], json!(true));

        // Zwilling: puenklich gegen spaet - gleicher Ziel-Stand.
        let zwilling = rolle_werk(&json!({
            "op": "zwilling", "takte": 6, "verzug": 2, "fenster": 8,
            "eingaben": [
                { "spieler": 1, "takt": 1, "bits": "01" },
                { "spieler": 1, "takt": 2, "bits": "02" },
                { "spieler": 1, "takt": 3, "bits": "03" },
                { "spieler": 1, "takt": 4, "bits": "04" }
            ]
        }))
        .unwrap();
        assert_eq!(zwilling["gleich"], json!(true));
        assert_eq!(zwilling["stand_spaet"], json!(18));
        assert_eq!(zwilling["spaeter"]["rueckspuelungen"], json!(4));
        assert!(zwilling["spaeter"]["geschaetzt"].as_u64().unwrap() > 0);
        assert_eq!(zwilling["puenktlich"]["rueckspuelungen"], json!(0));

        // Vorausgeeilte Eingabe ohne Spaet-Ankunft: Absage mit Grund.
        assert!(rolle_werk(&json!({
            "op": "zwilling", "takte": 4, "verzug": 2,
            "eingaben": [{ "spieler": 1, "takt": 4, "bits": "01" }]
        }))
        .unwrap_err()
        .contains("verzug"));
    }

    #[test]
    fn nachspiel_backt_und_prueft_scharf() {
        let back = nachspiel_werk(&json!({
            "op": "backen", "spiel": "inseln", "rate": 20,
            "eingaben": [{ "spieler": 1, "takt": 1, "bits": "01" }]
        }))
        .unwrap();
        assert_eq!(&back["hex"].as_str().unwrap()[..8], "52504C31"); // RPL1
        assert_eq!(back["umkehr"], json!(true));
        let lies = nachspiel_werk(&json!({ "op": "lies", "bytes": back["hex"] })).unwrap();
        assert_eq!(lies["spiel"], json!("inseln"));
        assert_eq!(lies["anzahl"], json!(1));

        // Doppelter Slot und Takt Null sind mehrdeutig: Absage.
        assert!(nachspiel_werk(&json!({
            "op": "backen", "spiel": "x",
            "eingaben": [
                { "spieler": 1, "takt": 1, "bits": "01" },
                { "spieler": 1, "takt": 1, "bits": "02" }
            ]
        }))
        .unwrap_err()
        .contains("doppelt"));
        assert!(nachspiel_werk(&json!({ "bytes": "0011", "op": "lies" })).is_err());
    }

    #[test]
    fn wartezimmer_strom_antwortet_und_protokolliert() {
        let out = wartezimmer_werk(&json!({ "befehle": [
            { "op": "lobby_create", "name": "Aere", "region": "nord", "max": 2, "owner": "ana", "secret": "k" },
            { "op": "lobby_join", "session": 1, "player": "ben" },
            { "op": "lobby_join", "session": 1, "player": "ca", "secret": "k" },
            { "op": "lobby_list" }
        ] }))
        .unwrap();
        assert_eq!(
            out["antworten"][0]["antwort"]["ereignis"],
            json!("lobby_created")
        );
        // Beitritt ohne Schluessel: Fehler-Antwort, der Strom laeuft weiter.
        assert_eq!(out["antworten"][1]["antwort"]["ereignis"], json!("error"));
        assert_eq!(out["antworten"][1]["antwort"]["why"], json!("schluessel"));
        assert_eq!(
            out["antworten"][2]["antwort"]["ereignis"],
            json!("lobby_joined")
        );
        let auslage = out["antworten"][3]["antwort"]["lobbies"]
            .as_array()
            .unwrap();
        assert_eq!(auslage.len(), 1);
        assert_eq!(auslage[0]["privat"], json!(true));
        assert_eq!(auslage[0]["spieler"], json!(2));
        // Das Protokoll traegt nur Stand-Aenderungen: der Erzeuger ist
        // erstes Mitglied, der abgewiesene Beitritt fehlt.
        let protokoll = out["protokoll"].as_array().unwrap();
        assert_eq!(protokoll.len(), 3);
        assert_eq!(protokoll[0]["ereignis"]["art"], json!("erstellt"));
        assert_eq!(protokoll[1]["ereignis"]["art"], json!("beigetreten"));
        assert_eq!(protokoll[1]["ereignis"]["spieler"], json!("ana"));
        assert_eq!(protokoll[2]["ereignis"]["spieler"], json!("ca"));
    }

    #[test]
    fn stimme_rahmen_und_ruckel_puffer() {
        let rahmen = stimme_werk(&json!({
            "op": "rahmen", "rahmen": { "folge": 3, "tone": [1, -2, 3] }
        }))
        .unwrap();
        assert_eq!(rahmen["umkehr"], json!(true));
        assert!(rahmen["laenge"].as_u64().unwrap() > 2);
        let lies = stimme_werk(&json!({ "op": "rahmen", "bytes": rahmen["hex"] })).unwrap();
        assert_eq!(lies["folge"], json!(3));
        assert_eq!(lies["tone"], json!([1, -2, 3]));

        // Ueber der Abmessung: Absage, keine Allokationsbombe.
        assert!(stimme_werk(&json!({
            "op": "rahmen",
            "rahmen": { "folge": 1, "tone": vec![0i64; voice::MAX_ABMESSUNG + 1] }
        }))
        .is_err());

        // Empfang: Folge 1 an, 2 verloren, 3 an - nach der Geduld
        // rueckt ein verdecktes Ersatz-Fragment ein, dann echter Ton.
        let empfang = stimme_werk(&json!({
            "op": "empfang", "fenster": 3, "geduld": 1, "ziehen": 4,
            "pakete": [
                { "folge": 1, "tone": [1, 2, 3] },
                { "folge": 2 },
                { "folge": 3, "tone": [4, 5, 6] }
            ]
        }))
        .unwrap();
        assert_eq!(empfang["zuege"][0]["art"], json!("ton"));
        assert!(
            empfang["zuege"][1]["stueck"].is_null() && empfang["zuege"][1].get("art").is_none()
        );
        assert_eq!(empfang["zuege"][2]["art"], json!("verdeckt"));
        assert_eq!(empfang["zuege"][3]["art"], json!("ton"));
        assert_eq!(empfang["zaehler"]["gespielt"], json!(2));
        assert_eq!(empfang["zaehler"]["verdeckt"], json!(1));
    }

    #[test]
    fn boese_argumente_paniken_nicht() {
        assert!(kodex_werk(&json!({ "op": "fremd" })).is_err());
        assert!(kodex_werk(&json!({ "op": "knoten" })).is_err()); // ohne Einheiten
        assert!(kodex_werk(&json!({
            "op": "knoten", "einheiten": [{ "id": -1, "kind": 0, "team": 0, "pos": [0, 0, 0] }]
        }))
        .is_err()); // negative id
        assert!(kodex_werk(&json!({
            "op": "knoten", "einheiten": [{ "id": 1, "kind": 70000, "team": 0, "pos": [0, 0, 0] }]
        }))
        .is_err()); // kind ueber 16 Bit
        assert!(bytes_aus(&json!("nothex")).is_err());
        assert!(bytes_aus(&json!("ABC")).is_err()); // ungerade Ziffern
        assert!(varint_werk(&json!({ "op": "schreib" })).is_err()); // wert fehlt
        assert!(varint_werk(&json!({ "op": "schreib", "wert": -5 })).is_err());
        assert!(rahmen_werk(&json!({ "op": "schreib", "art": 999 })).is_err()); // ueber 8 Bit
        assert!(rahmen_werk(&json!({ "op": "setze" })).is_err()); // liste fehlt
        assert!(sicht_werk(&json!({ "pos": [0, 0] })).is_err()); // drei fehlen
        assert!(sicht_werk(&json!({ "pos": [0, 0, 0], "team": 300 })).is_err());
        assert!(rolle_werk(&json!({ "op": "lauf" })).is_err()); // ereignisse fehlen
        assert!(rolle_werk(&json!({
            "op": "lauf", "ereignisse": [{ "akt": "fremd" }]
        }))
        .is_err());
        assert!(nachspiel_werk(&json!({ "op": "backen" })).is_err()); // spiel fehlt
        assert!(wartezimmer_werk(&json!({})).is_err()); // befehle fehlen
        assert!(stimme_werk(&json!({ "op": "empfang" })).is_err()); // pakete fehlen
        assert!(stimme_werk(&json!({
            "op": "rahmen", "rahmen": { "folge": 1, "tone": [70000] }
        }))
        .is_err()); // sample ueber i16
    }
}
