//! kueche — die Registry und Speisekammer von M30 Kiste 1: Pipelines
//! simmern im Hintergrund, während das Spiel spielt.
//!
//! Die Kiste ist der Mechanismus, nicht der Herd: Ein [`Rezept`]
//! beschreibt eine Pipeline als Spezifikation (Name, Shader-Bytes,
//! Layout-Kennung) und trägt ihre Prägung — eine handgemachte FNV-1a
//! über alle Felder, also backt dieselbe Spezifikation bitgleich und
//! die Kammer ist eine Karte, kein Hash-Glück. [`Kueche::anmelden`]
//! legt Rezepte mit einer [`Stufe`] in die Warteschlange
//! (Antrittsmenge, Sichtbares, Vorhergesehenes, Rest),
//! [`Kueche::abeite`] kocht `budget` viele Platten je Aufruf — in
//! kanonischer Ordnung (Stufe, dann Melde-Reihenfolge) — und das
//! echte Kochwerk ist hereingetragen: ein Schritt-Mechanismus
//! `FnMut(&Rezept) -> Result<(), String>`, den die Kiste nie selbst
//! erfindet (so fährt die Tor-Welt ohne GPU, so fährt der Pin ohne
//! Uhr).
//!
//! Der Renderpfad fragt mit [`Kueche::waehle`]: liegt die Prägung in
//! der Kammer, wird sie gezeichnet; sonst greift die billige
//! Ersatz-Pipeline — scharf geschaltet im nächsten Frame.
//! [`Kueche::sync`] ist die Pin-Straße: eine gemeldete Prägung wird
//! sofort gekocht, queue hin, queue her — Pin-Läufe fahren die Küche
//! synchron, und ihre Bild-Stempel bleiben bitgleich.
//!
//! Fehler sind ehrlich: ein missglücktes Kochwerk zählt
//! [`Kueche::gescheitert`], trägt seinen Grund in
//! [`Kueche::grund`] und geht nie wieder in die Warteschlange —
//! blindes Wiederholen wäre Betrug am Takt. Neue Versuche meldet der
//! Caller mit frischem Anmelden.

use std::collections::{BTreeMap, BTreeSet};

/// FNV-1a: Grundwert und Prime (handgemacht, wie im Rest des Hauses).
const FNV_GRUND: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

pub(crate) fn fnv(h: u64, b: &[u8]) -> u64 {
    let mut s = h;
    for &byte in b {
        s ^= byte as u64;
        s = s.wrapping_mul(FNV_PRIME);
    }
    s
}

pub(crate) const FNV_ANFANG: u64 = FNV_GRUND;

/// Der hungrigste Ast zuerst: Antrittsmenge, dann Sichtbares, dann
/// Vorhergesehenes, dann der Rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stufe {
    /// Was der erste Bild braucht — bei Boot fertig.
    Antritt,
    /// Auf dem Bildschirm oder unmittelbar davor.
    Sichtbar,
    /// Von Streaming oder Vorhersage ins nächste Zimmer gemeldet.
    Vorhergesehen,
    /// Der stille Rest.
    Rest,
}

/// Eine Pipeline-Spezifikation: Name, Shader-Bytes, Layout-Kennung.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rezept {
    pub name: String,
    pub shader: Vec<u8>,
    pub laid: u64,
}

impl Rezept {
    /// Die Prägung: FNV-1a über Länge und Bytes aller Felder — gleiche
    /// Spezifikation, bitgleiche Prägung.
    pub fn praegung(&self) -> u64 {
        let mut h = fnv(FNV_GRUND, self.name.as_bytes());
        h = fnv(h, &self.name.len().to_le_bytes());
        h = fnv(h, &self.shader);
        h = fnv(h, &self.shader.len().to_le_bytes());
        h = fnv(h, &self.laid.to_le_bytes());
        h
    }
}

/// Was der Renderpfad für eine Prägung bekommt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auswahl {
    /// Die Kammer hält die echte Pipeline bereit.
    Fertig(u64),
    /// Noch nicht: die billige Ersatz-Pipeline malt weiter.
    Ersatz,
}

/// Die Küche: Warteschlange, Kochwerk, Speisekammer.
pub struct Kueche<F>
where
    F: FnMut(&Rezept) -> Result<(), String>,
{
    koch: F,
    /// (Stufe, Melde-Ordnung, Prägung) — sortiert eingefügt.
    schlange: Vec<(Stufe, u64, u64)>,
    rezepte: BTreeMap<u64, Rezept>,
    fertig: BTreeSet<u64>,
    grund: BTreeMap<u64, String>,
    folgen: u64,
    angemeldet: u64,
    gescheitert: u64,
}

impl<F> Kueche<F>
where
    F: FnMut(&Rezept) -> Result<(), String>,
{
    /// Eine Küche mit hereingetragenem Kochwerk.
    pub fn neu(koch: F) -> Self {
        Kueche {
            koch,
            schlange: Vec::new(),
            rezepte: BTreeMap::new(),
            fertig: BTreeSet::new(),
            grund: BTreeMap::new(),
            folgen: 0,
            angemeldet: 0,
            gescheitert: 0,
        }
    }

    /// Ein Rezept anmelden. Gleiche Prägung meldet nicht zweimal —
    /// sie hebt höchstens die Stufe (niemals senkt ein Nachzügler).
    /// Gibt die Prägung zurück.
    pub fn anmelden(&mut self, r: Rezept, stufe: Stufe) -> u64 {
        let praegung = r.praegung();
        self.angemeldet += 1;
        if self.fertig.contains(&praegung) {
            return praegung;
        }
        if let Some(pos) = self.schlange.iter().position(|e| e.2 == praegung) {
            if stufe < self.schlange[pos].0 {
                let (_, seq, p) = self.schlange.remove(pos);
                self.einschieben(stufe, seq, p);
            }
            return praegung;
        }
        self.folgen += 1;
        let seq = self.folgen;
        self.rezepte.insert(praegung, r);
        self.einschieben(stufe, seq, praegung);
        praegung
    }

    /// Bis zu `budget` Platten kochen, in kanonischer Ordnung.
    /// Gibt die Prägungen zurück, die in dieser Runde fertig wurden.
    /// Missglückte gehen verloren (Zähler plus Grund), nie erneut.
    pub fn abeite(&mut self, budget: usize) -> Vec<u64> {
        let mut done = Vec::new();
        for _ in 0..budget {
            let Some((_, _, praegung)) = self.schlange.first().copied() else {
                break;
            };
            // Das Rezept liegt sortiert in der Kammer-Ablage.
            let r = self.rezepte.get(&praegung).expect("angemeldet").clone();
            match (self.koch)(&r) {
                Ok(()) => {
                    self.schlange.remove(0);
                    self.fertig.insert(praegung);
                    done.push(praegung);
                }
                Err(grund) => {
                    self.schlange.remove(0);
                    self.grund.insert(praegung, grund);
                    self.gescheitert += 1;
                }
            }
        }
        done
    }

    /// Pin-Straße: diese gemeldete Prägung sofort kochen, unabhängig
    /// von der Warteschlange. `Err` für Fremdes und für Gift.
    pub fn sync(&mut self, praegung: u64) -> Result<(), String> {
        let Some(r) = self.rezepte.get(&praegung).cloned() else {
            if self.fertig.contains(&praegung) {
                return Ok(());
            }
            return Err(String::from("fremd"));
        };
        if let Some(pos) = self.schlange.iter().position(|e| e.2 == praegung) {
            self.schlange.remove(pos);
        }
        match (self.koch)(&r) {
            Ok(()) => {
                self.fertig.insert(praegung);
                Ok(())
            }
            Err(grund) => {
                self.grund.insert(praegung, grund.clone());
                self.gescheitert += 1;
                Err(grund)
            }
        }
    }

    /// Was der Renderpfad zeichnet: die fertige Pipeline oder Ersatz.
    pub fn waehle(&self, praegung: u64) -> Auswahl {
        if self.fertig.contains(&praegung) {
            Auswahl::Fertig(praegung)
        } else {
            Auswahl::Ersatz
        }
    }

    /// Die Warteschlange von außen: (Prägung, Stufe), kanonisch.
    pub fn schlange(&self) -> Vec<(u64, Stufe)> {
        self.schlange.iter().map(|(s, _, p)| (*p, *s)).collect()
    }

    /// Hält die Kammer diese Prägung?
    pub fn fertig(&self, praegung: u64) -> bool {
        self.fertig.contains(&praegung)
    }

    /// Warum ein Rezept missglückte, falls überhaupt.
    pub fn grund(&self, praegung: u64) -> Option<&str> {
        self.grund.get(&praegung).map(String::as_str)
    }

    /// Rezepte je gemeldet — Zähler für Tore und Operateure.
    pub fn angemeldet(&self) -> u64 {
        self.angemeldet
    }

    /// In der Kammer liegende Pipelines.
    pub fn kammer(&self) -> usize {
        self.fertig.len()
    }

    /// Missglückte Kochwerke (endgültig verworfene Platten).
    pub fn gescheitert(&self) -> u64 {
        self.gescheitert
    }

    fn einschieben(&mut self, stufe: Stufe, seq: u64, praegung: u64) {
        let pos = self
            .schlange
            .partition_point(|(s, q, _)| (*s, *q) < (stufe, seq));
        self.schlange.insert(pos, (stufe, seq, praegung));
    }
}
