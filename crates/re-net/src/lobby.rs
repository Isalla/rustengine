//! lobby — die Wartezimmer-Mechanik von M29 Kiste 2: Sitzung finden,
//! beitreten, verlassen.
//!
//! Die [`Lobby`] ist ein sortierter Sitzungs-Ordner mit Protokoll:
//! [`Lobby::erzeugen`] öffnet eine Warteschlange (der Erzeuger wird
//! Besitzer und erstes Mitglied), [`Lobby::beitreten`] und
//! [`Lobby::verlassen`] ändern den Stand, [`Lobby::suchen`] liefert
//! die Auslage — kanonisch sortiert nach `(name, id)`, also backt
//! dieselbe Folge von Befehlen bitgleiche Antworten (die
//! Determinismus-Doktrin, unangetastet). Verlässt der Besitzer die
//! Runde, schließt sie; Beitritte danach sind Fehler, nie Winke.
//! Das Protokoll nummeriert `seq` monoton und wird mitgeliefert —
//! wer dieselben Befehle in derselben Reihenfolge schickt, sieht
//! dieselbe Spur.
//!
//! ## Privat-Schlüssel — und was hier *nicht* ist
//!
//! Eine Sitzung kann einen Schlüssel tragen (`secret`); ein Beitritt
//! muss ihn treffen, sonst [`LobbyFehler::Schluessel`]. Das ist eine
//! Türschwelle, keine Verschlüsselung: auf der Leitung steht der
//! Schlüssel im Klartext. Echte Sitzung-Verschlüsselung braucht
//! Krypto, und Krypto wird hier nicht handgemacht (und kein Crate
//! genommen, ADR-0006) — sie bleibt ehrlicher Rest der Kiste. Der
//! Vergleich selbst ist konstantzeitlich über den Inhalt
//! ([`schluessel_gleich`]); die Länge gilt nicht als geheim.
//!
//! ## JSONL-Anschluss
//!
//! [`lese_befehl`] zerlegt die Steuer-Ebene (docs/netcode.md §5-Stil:
//! ein Objekt pro Zeile) in [`Befehl`]e, [`Lobby::anwenden`] fährt
//! einen Befehl und antwortet als eine JSONL-Zeile mit fest
//! sortierten Schlüsseln (Go's `json.Marshal`-Ordnung: alphabetisch).
//! Fehler antworten `{"ereignis":"error",…}` und der Strom läuft
//! weiter — wie beim Rest des Kontrollplans.

use std::collections::{BTreeMap, BTreeSet};

use crate::json;

/// Obergrenzen — lügende Felder sollen Arbeit kosten, nicht RAM.
pub const MAX_NAME: usize = 64;
pub const MAX_REGION: usize = 32;
pub const MAX_SPIELER: usize = 256;
pub const MAX_GEHEIM: usize = 64;
/// Wie viele Auslage-Zeilen ein Suchbefehl ohne `limit` höchstens liefert.
pub const AUSLAGE_GRUND: usize = 64;

/// Fehler auf der Lobby-Bühne. Jeder Ast ist ein Grund für eine
/// `error`-Antwort, nie ein Panic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LobbyFehler {
    /// Keine offene Sitzung dieser Kennung.
    Unbekannt,
    /// Die Sitzung ist voll.
    Voll,
    /// Derselbe Name ist schon drin — Beitritt wie Erzeugen.
    Doppelt,
    /// Der Schlüssel trifft nicht (oder fehlt).
    Schluessel,
    /// Ein Name ist leer oder länger als [`MAX_NAME`].
    Name,
    /// EineRegion fehlt, ist leer oder länger als [`MAX_REGION`].
    Region,
    /// Eine Zahl lügt: max bei 0 oder über [`MAX_SPIELER`], oder ein
    /// Schlüssel über [`MAX_GEHEIM`] Bytes.
    Grenze,
    /// Der Genannte ist nicht Mitglied dieser Sitzung.
    Abwesend,
}

impl LobbyFehler {
    /// Der kurze Grund für die `error`-Antwort.
    pub fn grund(&self) -> &'static str {
        match self {
            LobbyFehler::Unbekannt => "unbekannt",
            LobbyFehler::Voll => "voll",
            LobbyFehler::Doppelt => "doppelt",
            LobbyFehler::Schluessel => "schluessel",
            LobbyFehler::Name => "name",
            LobbyFehler::Region => "region",
            LobbyFehler::Grenze => "grenze",
            LobbyFehler::Abwesend => "abwesend",
        }
    }
}

/// Der Schlüssel-Vergleich: über den Inhalt konstantzeitlich, damit
/// ein Angreifer nicht Byte für Byte raten kann. Die Länge steht
/// offen — sie ist hier kein Geheimnis, der Inhalt ist es.
pub fn schluessel_gleich(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut k = 0u8;
    for i in 0..a.len() {
        k |= a[i] ^ b[i];
    }
    k == 0
}

/// Eine Warteschlange.
#[derive(Clone, Debug)]
struct Sitzung {
    id: u64,
    name: String,
    region: String,
    max: usize,
    /// Der Schlüssel; leer heißt: offen für alle.
    geheim: Vec<u8>,
    besitzer: String,
    leute: BTreeSet<String>,
}

/// Die Auslage-Zeile einer Sitzung — ohne Schlüssel, immer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub id: u64,
    pub name: String,
    pub region: String,
    pub spieler: usize,
    pub max: usize,
    pub privat: bool,
}

/// Die Sicht auf die Auslage.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// Nur Sitzungen, deren Name mit diesem Text beginnt.
    pub praefix: String,
    /// Nur diese Region; `None` oder leer heißt: gleichgültig.
    pub region: Option<String>,
    /// Öffentliche Sitzungen allein (Schlüssel-Sitzungen aussieben).
    pub nur_oeffentlich: bool,
    /// Höchstzahl der Zeilen; 0 meint [`AUSLAGE_GRUND`].
    pub hoechstens: usize,
}

/// Was im Protokoll steht. Nur Stand-Änderungen, nie abgewiesene
/// Versuche — das Protokoll ist die Geschichte, nicht das Rauschen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ereignis {
    Erstellt { sitzung: u64, besitzer: String },
    Beigetreten { sitzung: u64, spieler: String },
    Verlassen { sitzung: u64, spieler: String },
    Geschlossen { sitzung: u64 },
}

/// Ein Protokolleintrag mit seiner Monotons-Nummer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Eintrag {
    pub seq: u64,
    pub ereignis: Ereignis,
}

/// Der Sitzungs-Ordner: sortiert, protokolliert, deterministisch.
#[derive(Clone, Debug, Default)]
pub struct Lobby {
    offen: BTreeMap<u64, Sitzung>,
    naechste: u64,
    folge: u64,
    protokoll: Vec<Eintrag>,
}

fn pruefe_name(name: &str) -> Result<(), LobbyFehler> {
    if name.is_empty() || name.len() > MAX_NAME {
        Err(LobbyFehler::Name)
    } else {
        Ok(())
    }
}

impl Lobby {
    pub fn neu() -> Self {
        Lobby {
            offen: BTreeMap::new(),
            naechste: 1,
            folge: 0,
            protokoll: Vec::new(),
        }
    }

    /// Eine Sitzung öffnen: der Erzeuger wird Besitzer und erstes
    /// Mitglied. `geheim` leer heißt: offen für alle.
    pub fn erzeugen(
        &mut self,
        name: &str,
        region: &str,
        max: usize,
        besitzer: &str,
        geheim: &[u8],
    ) -> Result<u64, LobbyFehler> {
        pruefe_name(name)?;
        pruefe_name(besitzer)?;
        if region.is_empty() || region.len() > MAX_REGION {
            return Err(LobbyFehler::Region);
        }
        if max == 0 || max > MAX_SPIELER {
            return Err(LobbyFehler::Grenze);
        }
        if geheim.len() > MAX_GEHEIM {
            return Err(LobbyFehler::Grenze);
        }
        let id = self.naechste;
        self.naechste += 1;
        let mut leute = BTreeSet::new();
        leute.insert(besitzer.to_string());
        self.offen.insert(
            id,
            Sitzung {
                id,
                name: name.to_string(),
                region: region.to_string(),
                max,
                geheim: geheim.to_vec(),
                besitzer: besitzer.to_string(),
                leute,
            },
        );
        self.melde(Ereignis::Erstellt {
            sitzung: id,
            besitzer: besitzer.to_string(),
        });
        self.melde(Ereignis::Beigetreten {
            sitzung: id,
            spieler: besitzer.to_string(),
        });
        Ok(id)
    }

    /// Einer Sitzung beitreten. Der Schlüssel muss treffen, wenn die
    /// Sitzung einen trägt.
    pub fn beitreten(&mut self, id: u64, spieler: &str, geheim: &[u8]) -> Result<(), LobbyFehler> {
        pruefe_name(spieler)?;
        if geheim.len() > MAX_GEHEIM {
            return Err(LobbyFehler::Grenze);
        }
        let s = self.offen.get_mut(&id).ok_or(LobbyFehler::Unbekannt)?;
        if !s.geheim.is_empty() && !schluessel_gleich(&s.geheim, geheim) {
            return Err(LobbyFehler::Schluessel);
        }
        if s.leute.contains(spieler) {
            return Err(LobbyFehler::Doppelt);
        }
        if s.leute.len() >= s.max {
            return Err(LobbyFehler::Voll);
        }
        s.leute.insert(spieler.to_string());
        self.melde(Ereignis::Beigetreten {
            sitzung: id,
            spieler: spieler.to_string(),
        });
        Ok(())
    }

    /// Eine Sitzung verlassen. Geht der Besitzer, schließt sie —
    /// eine Warteschlange ohne Türsteher ist keine.
    pub fn verlassen(&mut self, id: u64, spieler: &str) -> Result<(), LobbyFehler> {
        let besitzer_weg = {
            let s = self.offen.get_mut(&id).ok_or(LobbyFehler::Unbekannt)?;
            if s.leute.remove(spieler) {
                s.besitzer == spieler
            } else {
                return Err(LobbyFehler::Abwesend);
            }
        };
        self.melde(Ereignis::Verlassen {
            sitzung: id,
            spieler: spieler.to_string(),
        });
        if besitzer_weg {
            self.offen.remove(&id);
            self.melde(Ereignis::Geschlossen { sitzung: id });
        }
        Ok(())
    }

    /// Die Auslage: offen, gefiltert, kanonisch sortiert nach
    /// `(name, id)` — gleiche Welt, gleiche Bytes.
    pub fn suchen(&self, f: &Filter) -> Vec<Listing> {
        let grenze = if f.hoechstens == 0 {
            AUSLAGE_GRUND
        } else {
            f.hoechstens
        };
        let mut treffer: Vec<Listing> = self
            .offen
            .values()
            .filter(|s| s.name.starts_with(&f.praefix))
            .filter(|s| match &f.region {
                Some(r) if !r.is_empty() => &s.region == r,
                _ => true,
            })
            .filter(|s| !f.nur_oeffentlich || s.geheim.is_empty())
            .map(listing)
            .collect();
        treffer.sort_by(|a, b| {
            a.name
                .as_bytes()
                .cmp(b.name.as_bytes())
                .then(a.id.cmp(&b.id))
        });
        treffer.truncate(grenze);
        treffer
    }

    /// Eine einzelne offene Sitzung, falls es sie gibt.
    pub fn sicht(&self, id: u64) -> Option<Listing> {
        self.offen.get(&id).map(listing)
    }

    /// Das Protokoll: Stand-Änderungen in Reihenfolge, seq monoton.
    pub fn protokoll(&self) -> &[Eintrag] {
        &self.protokoll
    }

    /// Nächste Folge-Nummer (für Antworten und künftige Ereignisse).
    pub fn folge(&self) -> u64 {
        self.folge
    }

    fn melde(&mut self, e: Ereignis) {
        self.folge += 1;
        self.protokoll.push(Eintrag {
            seq: self.folge,
            ereignis: e,
        });
    }
}

fn listing(s: &Sitzung) -> Listing {
    Listing {
        id: s.id,
        name: s.name.clone(),
        region: s.region.clone(),
        spieler: s.leute.len(),
        max: s.max,
        privat: !s.geheim.is_empty(),
    }
}

// ---------------------------------------------------------------------------
// JSONL-Anschluss (Steuer-Ebene)
// ---------------------------------------------------------------------------

/// Ein zerlegter Steuer-Befehl.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Befehl {
    Erzeugen {
        name: String,
        region: String,
        max: usize,
        besitzer: String,
        geheim: Vec<u8>,
    },
    Beitreten {
        sitzung: u64,
        spieler: String,
        geheim: Vec<u8>,
    },
    Verlassen {
        sitzung: u64,
        spieler: String,
    },
    Suchen {
        filter: Filter,
    },
}

/// Einen Steuer-Befehl zerlegen. Ein fremder oder löchriger Körper
/// ist ein Grund, nie eine Panic.
pub fn lese_befehl(body: &[u8]) -> Result<Befehl, String> {
    let op = json::string(body, "op")
        .map(|s| String::from_utf8_lossy(&s).into_owned())
        .ok_or_else(|| String::from("op"))?;
    let text = |key: &str| -> Result<String, String> {
        json::string(body, key)
            .map(|s| String::from_utf8_lossy(&s).into_owned())
            .ok_or_else(|| format!("feHLT: {key}"))
    };
    let schlussel = || -> Result<Vec<u8>, String> {
        Ok(json::string(body, "secret")
            .map(|s| s.into_owned())
            .unwrap_or_default())
    };
    match op.as_str() {
        "lobby_create" => {
            let max = json::uint(body, "max").ok_or_else(|| String::from("feHLT: max"))?;
            Ok(Befehl::Erzeugen {
                name: text("name")?,
                region: text("region")?,
                max: usize::try_from(max).map_err(|_| String::from("grenze: max"))?,
                besitzer: text("owner")?,
                geheim: schlussel()?,
            })
        }
        "lobby_join" => Ok(Befehl::Beitreten {
            sitzung: json::uint(body, "session").ok_or_else(|| String::from("feHLT: session"))?,
            spieler: text("player")?,
            geheim: schlussel()?,
        }),
        "lobby_leave" => Ok(Befehl::Verlassen {
            sitzung: json::uint(body, "session").ok_or_else(|| String::from("feHLT: session"))?,
            spieler: text("player")?,
        }),
        "lobby_list" => Ok(Befehl::Suchen {
            filter: Filter {
                praefix: json::string(body, "prefix")
                    .map(|s| String::from_utf8_lossy(&s).into_owned())
                    .unwrap_or_default(),
                region: json::string(body, "region")
                    .map(|s| String::from_utf8_lossy(&s).into_owned()),
                nur_oeffentlich: json::boolean(body, "public_only").unwrap_or(false),
                hoechstens: json::uint(body, "limit").unwrap_or(0) as usize,
            },
        }),
        anderes => Err(format!("fremd: {anderes}")),
    }
}

impl Lobby {
    /// Einen Steuer-Befehl fahren und als JSONL-Zeile antworten
    /// (Schlüssel alphabetisch sortiert, Zeile endet mit `\n`).
    /// Fehler antworten `error` — der Strom läuft weiter.
    pub fn anwenden(&mut self, seq: u64, body: &[u8]) -> Vec<u8> {
        let antwort = match lese_befehl(body) {
            Ok(Befehl::Erzeugen {
                name,
                region,
                max,
                besitzer,
                geheim,
            }) => match self.erzeugen(&name, &region, max, &besitzer, &geheim) {
                Ok(id) => ok_zeile(seq, "lobby_created", Some(id)),
                Err(f) => fehler_zeile(seq, f.grund()),
            },
            Ok(Befehl::Beitreten {
                sitzung,
                spieler,
                geheim,
            }) => match self.beitreten(sitzung, &spieler, &geheim) {
                Ok(()) => ok_zeile(seq, "lobby_joined", Some(sitzung)),
                Err(f) => fehler_zeile(seq, f.grund()),
            },
            Ok(Befehl::Verlassen { sitzung, spieler }) => match self.verlassen(sitzung, &spieler) {
                Ok(()) => ok_zeile(seq, "lobby_left", Some(sitzung)),
                Err(f) => fehler_zeile(seq, f.grund()),
            },
            Ok(Befehl::Suchen { filter }) => {
                let treffer = self.suchen(&filter);
                let mut z = String::from("{\"ereignis\":\"lobby_list\",\"lobbies\":[");
                for (i, l) in treffer.iter().enumerate() {
                    if i > 0 {
                        z.push(',');
                    }
                    listing_json(l, &mut z);
                }
                z.push_str("],\"seq\":");
                z.push_str(&seq.to_string());
                z.push_str("}\n");
                z.into_bytes()
            }
            Err(grund) => fehler_zeile(seq, &grund),
        };
        antwort
    }
}

/// Eine Sitzung als Auslage-Objekt (ohne Schlüssel, immer).
fn listing_json(l: &Listing, out: &mut String) {
    out.push_str("{\"id\":");
    out.push_str(&l.id.to_string());
    out.push_str(",\"max\":");
    out.push_str(&l.max.to_string());
    out.push_str(",\"name\":");
    flucht(&l.name, out);
    out.push_str(",\"privat\":");
    out.push_str(if l.privat { "true" } else { "false" });
    out.push_str(",\"region\":");
    flucht(&l.region, out);
    out.push_str(",\"spieler\":");
    out.push_str(&l.spieler.to_string());
    out.push('}');
}

fn ok_zeile(seq: u64, ereignis: &str, sitzung: Option<u64>) -> Vec<u8> {
    let mut z = format!("{{\"ereignis\":\"{ereignis}\"");
    if let Some(id) = sitzung {
        z.push_str(",\"sitzung\":");
        z.push_str(&id.to_string());
    }
    z.push_str(",\"seq\":");
    z.push_str(&seq.to_string());
    z.push_str("}\n");
    z.into_bytes()
}

fn fehler_zeile(seq: u64, grund: &str) -> Vec<u8> {
    let mut z = String::from("{\"ereignis\":\"error\",\"seq\":");
    z.push_str(&seq.to_string());
    z.push_str(",\"why\":");
    flucht(grund, &mut z);
    z.push_str("}\n");
    z.into_bytes()
}

/// Text als JSON-String schreiben: Anführer, Rückstrich und
/// Steuerzeichen flüchten, Rest bleibt, was er ist.
fn flucht(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
