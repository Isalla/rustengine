//! voice — die Stimm-Mechanik von M29 Kiste 4: Sprache über die
//! Sitzung.
//!
//! Kein Codec, keine Aufnahme, kein Thread — einen Audio-Codec macht
//! hier niemand handgemacht (ADR-0006). Was lebt, ist die Mechanik,
//! die jeder Stimmdienst braucht: ein uhr-freier Empfänger, der aus
//! „kommt an, wo er will“ wieder „kommt in Ordnung an“ macht.
//!
//! ## Der Draht
//!
//! Ein Sprach-Paket [`VoiceFrame`] trägt eine Folge-Nummer (`seq`)
//! und PCM16-Samples (little-endian). [`kodieren`]/[`dekodieren`]
//! bauen den Behälter auf den crate-eigenen Varinten: `seq`,
//! `anzahl`, dann die Samples — streng gelesen wie der Rest des
//! Crates (Abschnitt, Reste und lügende Längen sind Fehler, nie
//! Winke). Wer später einen Codec einspielt, tauscht die Samples,
//! nicht die Mechanik.
//!
//! ## Der Empfänger
//!
//! [`Empfang`] ist pull-getrieben: der Verbraucher zupft mit
//! [`Empfang::abziehen`] Frame für Frame heraus — keine Uhr, kein
//! Thread, also bitgenau nachfahrbar (die Determinismus-Doktrin,
//! unangetastet). [`Empfang::einlegen`] wirft angekommene Pakete in
//! den Puffer, ein `BTreeMap` nach `seq` — sortierte Ordnung, keine
//! Hash-Lotterie:
//!
//! * **Wiederholen** im Fenster (bis zu `fenster` Frames voraus)
//!   werden sortiert: ein Zuspät (unter der nächsten Spielkarte)
//!   fällt als [`Verwurf::Spaet`], ein Doppelgänger (die `seq` liegt
//!   schon im Puffer) als [`Verwurf::Doppel`], ein Sprung über das
//!   Fenster als [`Verwurf::Rand`].
//! * **Lücken**: fehlt die nächste Karte, wartet der Empfänger
//!   `geduld` Zupfe lang, dann verdeckt er — ein Ersatz-Fragment mit
//!   Auslauf-Blende aus dem letzten Ton; das erste echte Frame nach
//!   einer Verdeckung steigt mit Einblend-Blende ein, damit es
//!   nicht knackt. Zwei Verdeckungen hintereinander sind Stille.
//!   Der erste Treffer startet den Lauf an der kleinsten ankommenden
//!   Karte.

use std::collections::BTreeMap;

/// Obergrenze für Samples je Paket: 100 ms bei 16 kHz — ein lügendes
/// Längenfeld soll Arbeit kosten, nicht RAM.
pub const MAX_ABMESSUNG: usize = 1600;
/// Rahmenlänge eines Ersatz-Fragments ohne Vorgänger-Ton.
pub const GRUND_ABMESSUNG: usize = 320;

/// Ein Sprach-Paket: Folge-Nummer plus PCM16-Samples.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceFrame {
    pub seq: u64,
    pub pcm: Vec<i16>,
}

/// Fehler beim Lesen eines Sprach-Pakets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StimmFehler {
    /// Die Folge endet mitten im Feld.
    Kurz,
    /// Das Längenfeld verspricht mehr als [`MAX_ABMESSUNG`] Samples.
    Bomb,
    /// Es bleiben Reste über.
    Reste,
}

/// Einen Sprach-Rahmen backen: `seq`, `anzahl`, dann die Samples.
pub fn kodieren(f: &VoiceFrame) -> Vec<u8> {
    let mut out = Vec::new();
    crate::varint::append(&mut out, f.seq);
    crate::varint::append(&mut out, f.pcm.len() as u64);
    for &s in &f.pcm {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Einen Sprach-Rahmen lesen — streng, beide Enden.
pub fn dekodieren(b: &[u8]) -> Result<VoiceFrame, StimmFehler> {
    let (seq, n) = lese_varint(b, 0)?;
    let (anzahl, m) = lese_varint(b, n)?;
    if anzahl > MAX_ABMESSUNG as u64 {
        return Err(StimmFehler::Bomb);
    }
    let anzahl = anzahl as usize;
    // `lese_varint` gibt den absoluten Offset zurück — `m` ist der
    // Anfang des Sample-Feldes.
    let feld = match 2usize
        .checked_mul(anzahl)
        .and_then(|bytes| m.checked_add(bytes))
    {
        Some(ende) if ende <= b.len() => ende,
        _ => return Err(StimmFehler::Kurz),
    };
    let mut pcm = Vec::with_capacity(anzahl);
    let mut i = m;
    while i < feld {
        pcm.push(i16::from_le_bytes([b[i], b[i + 1]]));
        i += 2;
    }
    if feld != b.len() {
        return Err(StimmFehler::Reste);
    }
    Ok(VoiceFrame { seq, pcm })
}

fn lese_varint(b: &[u8], at: usize) -> Result<(u64, usize), StimmFehler> {
    if at >= b.len() {
        return Err(StimmFehler::Kurz);
    }
    match crate::varint::read(&b[at..]) {
        crate::varint::ReadVarint::Value { value, used } => Ok((value, at + used)),
        _ => Err(StimmFehler::Kurz),
    }
}

/// Warum ein Paket fallen gelassen wurde.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verwurf {
    /// Die `seq` liegt unter der nächsten Spielkarte — zu spät.
    Spaet,
    /// Dieselbe `seq` liegt schon im Puffer.
    Doppel,
    /// Die `seq` springt weiter als das Fenster reicht.
    Rand,
}

/// Was [`Empfang::abziehen`] ausspuckt: echten Ton oder ein
/// verdecktes Ersatz-Fragment (Blende inklusive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stueck {
    Ton(Vec<i16>),
    Verdeckt(Vec<i16>),
}

/// Der pull-getriebene Empfänger.
#[derive(Debug)]
pub struct Empfang {
    fenster: usize,
    geduld: usize,
    naechste: u64,
    puffer: BTreeMap<u64, Vec<i16>>,
    warten: usize,
    am_lauf: bool,
    letzte: Option<Vec<i16>>,
    zuletzt_verdeckt: bool,
    /// Zuspäte Pakete.
    pub spaet: u64,
    /// Doppelgänger.
    pub doppel: u64,
    /// Fernschüsse über das Fenster.
    pub rand: u64,
    /// Verdeckte Lücken (Ersatz-Fragmente gesamt).
    pub verdeckt: u64,
    /// Gespielte echte Frames.
    pub gespielt: u64,
}

impl Empfang {
    /// Ein Empfänger: `fenster` Frames Wiederhol-Reichweite, `geduld`
    /// Zupfe Wartezeit, bevor eine Lücke verdeckt wird.
    pub fn neu(fenster: usize, geduld: usize) -> Self {
        Empfang {
            fenster: fenster.max(1),
            geduld,
            naechste: 0,
            puffer: BTreeMap::new(),
            warten: 0,
            am_lauf: false,
            letzte: None,
            zuletzt_verdeckt: false,
            spaet: 0,
            doppel: 0,
            rand: 0,
            verdeckt: 0,
            gespielt: 0,
        }
    }

    /// Die nächste Spielkarte (für Tests und Taktgeber).
    pub fn naechste(&self) -> u64 {
        self.naechste
    }

    /// Ein Paket anlegen. `Ok(())` heißt: im Puffer.
    pub fn einlegen(&mut self, f: VoiceFrame) -> Result<(), Verwurf> {
        if self.am_lauf && f.seq < self.naechste {
            self.spaet += 1;
            return Err(Verwurf::Spaet);
        }
        if self.puffer.contains_key(&f.seq) {
            self.doppel += 1;
            return Err(Verwurf::Doppel);
        }
        // Das Fenster mißt sich an der Spielkarte — oder, solange der
        // Lauf noch nicht startet, an der kleinsten kommenden Karte:
        // ein Strom darf bei Folge 17 beginnen, nicht nur bei null.
        let marke = if self.am_lauf {
            self.naechste
        } else {
            self.puffer.keys().next().copied().unwrap_or(f.seq)
        };
        let sprung = f.seq.saturating_sub(marke) as usize;
        if sprung > self.fenster {
            self.rand += 1;
            return Err(Verwurf::Rand);
        }
        self.puffer.insert(f.seq, f.pcm);
        Ok(())
    }

    /// Das nächste Frame zupfen: echter Ton, ein verdecktes
    /// Ersatz-Fragment, oder `None`, wenn der Empfänger noch wartet
    /// (Lücke in Geduld, oder der Lauf hat noch nicht begonnen).
    pub fn abziehen(&mut self) -> Option<Stueck> {
        if !self.am_lauf {
            if self.puffer.is_empty() {
                return None;
            }
            // Der erste Treffer startet den Lauf an der kleinsten
            // ankommenden Karte — nicht an einer Lüge von oben.
            self.naechste = *self.puffer.keys().next().expect("nicht leer");
            self.am_lauf = true;
        }
        if let Some(pcm) = self.puffer.remove(&self.naechste) {
            self.naechste += 1;
            self.warten = 0;
            self.gespielt += 1;
            let stueck = if self.zuletzt_verdeckt {
                self.zuletzt_verdeckt = false;
                Stueck::Ton(einblenden(&pcm))
            } else {
                Stueck::Ton(pcm.clone())
            };
            self.letzte = Some(pcm);
            return Some(stueck);
        }
        if self.warten < self.geduld {
            self.warten += 1;
            return None;
        }
        // Die Lücke ist reif: verdecken und einen Takt weiter.
        self.warten = 0;
        self.verdeckt += 1;
        self.naechste += 1;
        let ersatz = if self.zuletzt_verdeckt {
            // Zwei Verdeckungen hintereinander: reine Stille.
            match &self.letzte {
                Some(l) => vec![0i16; l.len()],
                None => vec![0i16; GRUND_ABMESSUNG],
            }
        } else {
            ausblenden(self.letzte.as_deref())
        };
        self.zuletzt_verdeckt = true;
        Some(Stueck::Verdeckt(ersatz))
    }
}

/// Auslauf-Blende über ein Ersatz-Fragment: vom letzten Ton linear in
/// die Stille, oder reine Stille ohne Grund, wenn es keinen
/// Vorgänger-Ton gibt. Deterministische Ganzzahl-Rechnerei — kein
/// Fließkomma-Glück.
fn ausblenden(letzte: Option<&[i16]>) -> Vec<i16> {
    match letzte {
        Some(l) if !l.is_empty() => {
            let n = l.len();
            (0..n)
                .map(|i| (l[i] as i32 * (n - i - 1) as i32 / n as i32) as i16)
                .collect()
        }
        _ => vec![0; GRUND_ABMESSUNG],
    }
}

/// Einblend-Blende über das erste echte Frame nach einer Verdeckung:
/// linear aus der Stille hoch.
fn einblenden(pcm: &[i16]) -> Vec<i16> {
    let n = pcm.len();
    if n <= 1 {
        return vec![0; n];
    }
    (0..n)
        .map(|i| (pcm[i] as i32 * i as i32 / (n as i32 - 1)) as i16)
        .collect()
}
