//! rollback — die Kunde-Seite von M29 Kiste 1: Vorhersage und Rückspulen.
//!
//! Der Leitungsvertrag (docs/netcode.md) beweist seit M9, dass Bytes
//! und Sichtmengen deterministisch sind. Dieser Baustein legt die
//! Spiel-Seite obendrauf: einen Takt-Schritt-Mechanismus, bei dem die
//! Kunde **mit Vorhersage vorausläuft** und **spät angekommenen
//! Eingaben hinterher rollt** — ohne die Determinismus-Doktrin
//! anzufassen. Zwilling-Läufe (Server und Kunde über denselben
//! Eingabe-Strom) enden bytegleich, Tor für Tor.
//!
//! Das Modell ist Takt-Raster (Lockstep mit Eingabe-Verzug):
//!
//! * `known` hält jede angekommene Eingabe bei `(takt, spieler)`;
//!   die Wahrheitstafel ist ein `BTreeMap` — sortierte Ordnung statt
//!   Hash-Glück, wie es die Doktrin verlangt.
//! * [`Replica::advance`] schiebt die Vorhersage um einen Takt: je
//!   Spieler zählt seine **letzte bekannte Eingabe** als Schätzung,
//!   fehlt jede, spielt er ohne Eingabe. Jeder Takt mit einer
//!   Schätzung wird notiert ([`Replica::guesses`]).
//! * [`Replica::note`] nimmt eine späte Eingabe auf: liegt ihr Takt
//!   nicht später als die Spitze, wird von dort bis zur Spitze
//!   **nachgespielt** — derselbe Schritt-Mechanismus, der auch
//!   vorwärts läuft, also zwingend dieselbe Bahn.
//! * [`Replica::confirm`] ist der Blick auf den Gastgeber: ein Takt,
//!   dessen Stand nicht stimmt, wird durch den echten ersetzt und
//!   von dort aufwärts nachgespielt.
//! * Das Fenster ist ehrlich begrenzt: [`Replica::window`] Takte weit
//!   zurück reicht die Geschichte; ältere Korrekturen zählt
//!   [`Replica::stale`] und verlangt ein neues Siegel — der Lauf
//!   panikt nie über einer verjährten Korrektur.
//!
//! Der Schritt-Mechanismus ist fremd: `FnMut(Tick, &[Input], &Z) -> Z`.
//! re-net bleibt crate-frei (ADR-0006) und erfindet kein Spiel — die
//! Tore fahren einen zweidimensionalen Kugel-Verkehr als Beweis-Stoff.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

/// Ein Takt auf dem Raster.
pub type Tick = u64;

/// Eine Eingabe: ein Spieler sendet je Takt höchstens eine, mit
/// undurchsichtigen Bits (die Achsen dekodiert das Spiel).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub player: u64,
    pub tick: Tick,
    pub bits: Vec<u8>,
}

/// Fehler beim Eingabe-Decode — dieselbe Strenge wie der Rest des
/// Crates: Abschnitt, Rest und Allokationsbombe werden verworfen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputError {
    /// Die Folge endet mitten in einem Feld.
    Truncated,
    /// Nach dem letzten Feld stehen Reste.
    Trailing,
    /// Ein Feld verspricht mehr Bytes, als die Folge hat.
    Bomb,
}

/// Die Eingabe-Folge auf die Leitung: Varint-Zähler, dann je
/// Eingabe `spieler, takt, laenge, bits` — vor dem Kodieren nach
/// `(spieler, takt)` sortiert, damit gleiche Mengen gleiche Bytes
/// geben (Doktrin: keine Einfüge-Ordnung).
pub fn encode_inputs(inputs: &[Input]) -> Vec<u8> {
    let mut sortiert: Vec<&Input> = inputs.iter().collect();
    sortiert.sort_by(|a, b| a.player.cmp(&b.player).then(a.tick.cmp(&b.tick)));
    let mut out = Vec::new();
    crate::varint::append(&mut out, sortiert.len() as u64);
    for i in sortiert {
        crate::varint::append(&mut out, i.player);
        crate::varint::append(&mut out, i.tick);
        crate::varint::append(&mut out, i.bits.len() as u64);
        out.extend_from_slice(&i.bits);
    }
    out
}

/// Eingabe-Folge von der Leitung lesen — streng, ohne Restduldung.
pub fn decode_inputs(b: &[u8]) -> Result<Vec<Input>, InputError> {
    let mut pos = 0usize;
    let lese = |pos: &mut usize| -> Result<u64, InputError> {
        match crate::varint::read(&b[*pos..]) {
            crate::varint::ReadVarint::Value { value, used } => {
                *pos += used;
                Ok(value)
            }
            _ => Err(InputError::Truncated),
        }
    };
    let n = lese(&mut pos)? as usize;
    let mut out = Vec::new();
    for _ in 0..n {
        let player = lese(&mut pos)?;
        let tick = lese(&mut pos)?;
        let len = lese(&mut pos)? as usize;
        if len > b.len() - pos {
            return Err(InputError::Bomb);
        }
        out.push(Input {
            player,
            tick,
            bits: b[pos..pos + len].to_vec(),
        });
        pos += len;
    }
    if pos != b.len() {
        return Err(InputError::Trailing);
    }
    Ok(out)
}

/// Der Vorhersage-Mechanismus. `Z` ist der Spiel-Stand (rein und
/// klonbar), `F` der Schritt-Mechanismus des Spiels — der einzige
/// Teil, den re-net nicht kennt.
pub struct Replica<Z, F>
where
    Z: Clone + PartialEq,
    F: FnMut(Tick, &[Input], &Z) -> Z,
{
    schritt: F,
    /// Wahrheitstafel: jede angekommene Eingabe bei (Takt, Spieler).
    known: BTreeMap<(Tick, u64), Input>,
    /// Alle Spieler, von denen je eine Eingabe ankam.
    spieler: BTreeSet<u64>,
    /// Geschichte: Stand nach Takt t (lückenlos von `boden` bis
    /// `spitze`; ohne Vorwärts-Siegelung beginnt sie bei Takt 0).
    geschichte: BTreeMap<Tick, Z>,
    /// Ältester Takt, den die Geschichte noch hält.
    boden: Tick,
    window: usize,
    spitze: Tick,
    guesses: u64,
    rewinds: u64,
    nachgespielt: u64,
    stale: u64,
}

impl<Z, F> Replica<Z, F>
where
    Z: Clone + PartialEq,
    F: FnMut(Tick, &[Input], &Z) -> Z,
{
    /// Ein Lauf auf dem Siegel-Stand: ab Takt 0, mit `window` Takten
    /// Rückspul-Reichweite.
    pub fn new(seed: Z, window: usize, schritt: F) -> Self {
        let mut geschichte = BTreeMap::new();
        geschichte.insert(0u64, seed);
        Self {
            schritt,
            known: BTreeMap::new(),
            spieler: BTreeSet::new(),
            geschichte,
            boden: 0,
            window: window.max(1),
            spitze: 0,
            guesses: 0,
            rewinds: 0,
            nachgespielt: 0,
            stale: 0,
        }
    }

    pub fn tick(&self) -> Tick {
        self.spitze
    }

    /// Die Rückspul-Reichweite in Takten.
    pub fn window(&self) -> usize {
        self.window
    }

    /// Der Stand an der Spitze (Vorhersage oder Wahrheit, je nachdem
    /// was zuletzt nachgespielt wurde).
    pub fn state(&self) -> &Z {
        &self.geschichte[&self.spitze]
    }

    /// Stand eines noch in der Geschichte gehaltenen Takts.
    pub fn state_at(&self, t: Tick) -> Option<&Z> {
        self.geschichte.get(&t)
    }

    /// Takten, die mit einer Schätzung vorgespult wurden.
    pub fn guesses(&self) -> u64 {
        self.guesses
    }

    /// Wie oft eine Korrektur (verspätete Eingabe oder geheilter
    /// Takt) eine Rückspul-Arbeit auslöste.
    pub fn rewinds(&self) -> u64 {
        self.rewinds
    }

    /// Takte, die nachgespielt wurden (Rückspul-Arbeit gesamt).
    pub fn nachgespielte_takte(&self) -> u64 {
        self.nachgespielt
    }

    /// Korrekturen, die zu verjährt waren — der Lauf ignoriert sie
    /// und wartet auf ein neues Siegel per [`Replica::confirm`].
    pub fn stale(&self) -> u64 {
        self.stale
    }

    /// Die Eingabe-Menge eines Takts: je bekanntem Spieler die letzte
    /// Eingabe bei Takt <= t, in Spielernummer sortiert. Der zweite
    /// Wert sagt, ob mindestens eine davon eine Schätzung war (ihr
    /// Takt liegt unter `t`) — die Spitze rückt trotzdem weiter.
    fn menge(&self, t: Tick) -> (Vec<Input>, bool) {
        let mut out = Vec::new();
        let mut geraten = false;
        for &p in &self.spieler {
            let range = (Bound::Included((0, p)), Bound::Included((t, p)));
            if let Some((_, inp)) = self.known.range(range).next_back() {
                if inp.tick < t {
                    geraten = true;
                }
                out.push(inp.clone());
            }
        }
        (out, geraten)
    }

    /// Einen Takt vorspielen. Kommt für einen bekannten Spieler
    /// keine echte Eingabe an seinem Takt an, zählt der Takt als
    /// geschätzt — die Spitze rückt trotzdem weiter (Vorhersage).
    pub fn advance(&mut self) {
        let t = self.spitze + 1;
        let (menge, geraten) = self.menge(t);
        if geraten {
            self.guesses += 1;
        }
        let vorher = self.state().clone();
        let neu = (self.schritt)(t, &menge, &vorher);
        self.geschichte.insert(t, neu);
        self.spitze = t;
        self.engen();
    }

    /// Die Geschichte aufs Fenster einengen: alles älter als
    /// `window` Takte unter der Spitze fällt, `boden` rückt nach.
    fn engen(&mut self) {
        if self.spitze > self.window as u64 {
            self.boden = self.spitze - self.window as u64;
            let halten = self.geschichte.split_off(&self.boden);
            self.geschichte = halten;
        }
    }

    /// Von `von` (inklusive) bis zur Spitze neu rechnen. Braucht den
    /// Stand von `von - 1` in der Geschichte — sonst ist die
    /// Korrektur verjährt.
    fn nachspielen(&mut self, von: Tick) -> bool {
        if von == 0 || self.boden >= von || !self.geschichte.contains_key(&(von - 1)) {
            self.stale += 1;
            return false;
        }
        self.rewinds += 1;
        for t in von..=self.spitze {
            let (menge, _) = self.menge(t);
            let vorher = self.geschichte[&(t - 1)].clone();
            let neu = (self.schritt)(t, &menge, &vorher);
            self.geschichte.insert(t, neu);
            self.nachgespielt += 1;
        }
        true
    }

    /// Eine Eingabe aufnehmen. Sie landet immer in der Tafel (auch
    /// eine vorausgeeilte); eine **verspätete** (Takt nicht später
    /// als die Spitze) löst das Nachspielen ab ihrem Takt aus — auch
    /// der aktuelle Spitzentakt wird dann neu geschritten. Zu
    /// verjährte Korrekturen zählen still auf [`Replica::stale`].
    pub fn note(&mut self, input: Input) {
        let t = input.tick;
        self.spieler.insert(input.player);
        self.known.insert((t, input.player), input);
        if t <= self.spitze {
            self.nachspielen(t);
        }
    }

    /// Der Blick auf den Gastgeber: stimmt der eigene Stand zu Takt
    /// `t` mit dem versprochenen überein? Ein Nein wird geheilt: der
    /// echte Stand ersetzt den alten, aufwärts wird nachgespielt.
    /// Ein Takt jenseits der Spitze (der Gast eilte voraus) versetzt
    /// das Siegel nach vorn — die alte Geschichte fällt, unter der
    /// Spitze gilt von nun an des Gastgebers Stand.
    pub fn confirm(&mut self, t: Tick, truth: &Z) -> bool {
        if t > self.spitze {
            self.geschichte.clear();
            self.geschichte.insert(t, truth.clone());
            self.spitze = t;
            self.boden = t;
            return true;
        }
        let einver = self.geschichte.get(&t).is_some_and(|s| s == truth);
        if !einver {
            if t < self.boden {
                self.stale += 1;
                return false;
            }
            self.geschichte.insert(t, truth.clone());
            if t < self.spitze {
                self.nachspielen(t + 1);
            }
        }
        einver
    }
}
