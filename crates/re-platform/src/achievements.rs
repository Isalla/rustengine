//! Achievements & Statistik (M21-6) — die Buchführungs-Naht der
//! Zertifizierungs-Nachbarn (M10). Rein, deterministisch, speicherbar;
//! kein Konsolen-SDK, kein Display, keine Uhr.
//!
//! Zwei Blätter, klar getrennt:
//!
//! * [`Stats`] — benannte Zähler (akkumulieren, setzen, abfragen).
//! * [`Achievements`] — Definitionen (`id`, Titel, Text, Ziel) plus ihr
//!   Fortschritts- und Freischalt-Zustand. Ein Ziel ist entweder ein
//!   Kippschalter (einmal erreicht) oder ein Balken (Wert bis Schwelle);
//!   der Balken kann aus einer [`Stats`]-Zelle gespeist werden
//!   ([`speise_aus`](Achievements::speise_aus)).
//!
//! Die Naht ist bewusst SDK-frei: Konsolen-Backends (Xbox/PS) lesen
//! dieses Blatt und schieben es ins jeweilige Trophy-System. Der
//! Freigabe-Moment — genau einmal `neu` — ist das Signal, das die Engine
//! schon heute für Toast, HUD und Haptik benutzt; die Warteschlange
//! ([`abholen`](Achievements::abholen)) läßt einen pollenden Adapter zu.
//!
//! Wie bei den Spielständen: kein Clock-Zugriff, kanonische Bytes. Eine
//! einmal freigeschaltete Trophäe schließt sich nicht wieder (Konsolen-
//! Doktrin); [`zuruecksetzen`](Achievements::zuruecksetzen) ist für
//! New-Game+ und Tests da.

use std::collections::{BTreeMap, BTreeSet};

// ---------------------------------------------------------------------------
// Statistik
// ---------------------------------------------------------------------------

/// Benannte Zahlen-Zellen. Sortierte Ordnung (BTreeMap) ⇒ kanonische
/// Bytes; nicht-endliche Werte werden zu `0.0` geradgebogen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    zellen: BTreeMap<String, f64>,
}

/// Namen-Grenze (wie bei Belegungs-Aktionen: kurz, escape-frei).
fn name_pruefen(k: &str) -> bool {
    !k.is_empty() && k.len() <= 128 && !k.chars().any(|c| c.is_control())
}

fn heil(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

impl Stats {
    pub fn neu() -> Self {
        Self::default()
    }

    /// Wert einer Zelle (fehlt ⇒ `0.0`).
    pub fn get(&self, name: &str) -> f64 {
        self.zellen.get(name).copied().unwrap_or(0.0)
    }

    pub fn hat(&self, name: &str) -> bool {
        self.zellen.contains_key(name)
    }

    /// Setzen (nicht-endlich ⇒ 0, unsauberer Name ⇒ Ablehnung still).
    pub fn set(&mut self, name: &str, wert: f64) -> f64 {
        if !name_pruefen(name) {
            return self.get(name);
        }
        let v = heil(wert);
        self.zellen.insert(name.to_string(), v);
        v
    }

    /// Erhöhen (Menge darf negativ sein). Gibt den neuen Wert zurück.
    pub fn add(&mut self, name: &str, menge: f64) -> f64 {
        let neu = heil(self.get(name) + heil(menge));
        self.zellen.insert(name.to_string(), neu);
        neu
    }

    pub fn entferne(&mut self, name: &str) -> bool {
        self.zellen.remove(name).is_some()
    }

    pub fn reset(&mut self) {
        self.zellen.clear();
    }

    pub fn zellen(&self) -> usize {
        self.zellen.len()
    }

    /// Namen in Sortierreihenfolge (für Menüs und Kanon-Bytes).
    pub fn namen(&self) -> impl Iterator<Item = &str> {
        self.zellen.keys().map(|s| s.as_str())
    }

    /// Werte in Sortierreihenfolge.
    pub fn paare(&self) -> impl Iterator<Item = (&str, f64)> {
        self.zellen.iter().map(|(k, v)| (k.as_str(), *v))
    }

    /// Kanonische Bytes: `magic | u32 version | u32 n | (Text, f64-Bits)…`.
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"RSTA");
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&(self.zellen.len() as u32).to_le_bytes());
        for (k, v) in &self.zellen {
            schreibe_text(&mut b, k);
            b.extend_from_slice(&heil(*v).to_bits().to_le_bytes());
        }
        b
    }

    /// Strenger Leser — falsche Magie, Schweif oder Abbruch ⇒ Absage.
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut r = Leser::new(bytes);
        r.magic(b"RSTA")?;
        if r.u32()? != 1 {
            return Err("RSTA-Version unbekannt".into());
        }
        let n = r.u32()?;
        if n > MAX_FELDER {
            return Err("zu viele Felder".into());
        }
        let mut zellen = BTreeMap::new();
        for _ in 0..n {
            let name = r.text()?;
            let v = f64::from_bits(r.u64()?);
            if !name_pruefen(&name) {
                return Err("Name unsauber".into());
            }
            zellen.insert(name, heil(v));
        }
        if !r.at_end() {
            return Err("Schweifbytes".into());
        }
        Ok(Self { zellen })
    }
}

// ---------------------------------------------------------------------------
// Errungenschaften
// ---------------------------------------------------------------------------

/// Eine Trophäen-Definition. `ziel = None` ⇒ Kippschalter (einmal reicht);
/// `Some(n)` (n > 0) ⇒ Balken, frei bei Wert ≥ n.
#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    pub id: String,
    pub titel: String,
    pub text: String,
    pub versteckt: bool,
    pub ziel: Option<f64>,
}

impl Definition {
    pub fn schalter(id: &str, titel: &str, text: &str) -> Self {
        Self {
            id: id.into(),
            titel: titel.into(),
            text: text.into(),
            versteckt: false,
            ziel: None,
        }
    }
    pub fn balken(id: &str, titel: &str, text: &str, ziel: f64) -> Self {
        Self {
            id: id.into(),
            titel: titel.into(),
            text: text.into(),
            versteckt: false,
            ziel: Some(heil(ziel).max(0.0)),
        }
    }
    pub fn versteckt(mut self, v: bool) -> Self {
        self.versteckt = v;
        self
    }
}

/// Die Antwort einer Fortschritts-Änderung.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Aenderung {
    /// id ist definiert.
    pub bekannt: bool,
    /// Jetzt freigeschaltet (auch wenn schon vorher frei).
    pub entsperrt: bool,
    /// Genau in diesem Aufruf frei geworden (der Toast-Moment).
    pub neu: bool,
}

const KEINE: Aenderung = Aenderung {
    bekannt: false,
    entsperrt: false,
    neu: false,
};

/// Fortschritts- und Freischalt-Zustand aller definierten Trophäen.
#[derive(Debug, Clone, Default)]
pub struct Achievements {
    defs: BTreeMap<String, Definition>,
    wert: BTreeMap<String, f64>,
    frei: BTreeSet<String>,
    wartend: Vec<String>,
}

impl Achievements {
    pub fn new() -> Self {
        Self::default()
    }

    /// Definition eintragen (idempotent über die id; Fortschritt bleibt).
    /// Unsaubere ids werden still abgewehrt — dieselbe Schranke wie beim
    /// Lesen, damit jeder Roundtrip durch die eigene Tür paßt.
    pub fn def(&mut self, d: Definition) {
        if !name_pruefen(&d.id) {
            return;
        }
        self.defs.insert(d.id.clone(), d);
    }

    pub fn definition(&self, id: &str) -> Option<&Definition> {
        self.defs.get(id)
    }

    /// Alle Definitionen in id-Sortierung.
    pub fn definitionen(&self) -> impl Iterator<Item = &Definition> {
        self.defs.values()
    }

    pub fn ist_freigeschaltet(&self, id: &str) -> bool {
        self.frei.contains(id)
    }

    /// Aktueller Fortschritts-Wert (Kippschalter: 0/1).
    pub fn fortschritt(&self, id: &str) -> Option<f64> {
        self.wert.get(id).copied()
    }

    /// Fortschritt als Bruch 0..=1 (frei ⇒ 1). Unbekannt ⇒ None.
    pub fn prozent(&self, id: &str) -> Option<f64> {
        let d = self.defs.get(id)?;
        if self.frei.contains(id) {
            return Some(1.0);
        }
        let v = self.wert.get(id).copied().unwrap_or(0.0);
        Some(match d.ziel {
            None => v.clamp(0.0, 1.0),
            Some(n) if n > 0.0 => (v / n).clamp(0.0, 1.0),
            Some(_) => v.clamp(0.0, 1.0),
        })
    }

    /// Fortschritts-Schwelle einer Definition (None = Kippschalter).
    fn frei_wird(d: &Definition, v: f64) -> bool {
        match d.ziel {
            None => v >= 1.0,
            Some(n) if n > 0.0 => v >= n,
            Some(_) => v >= 1.0,
        }
    }

    /// Kippschalter erreichen (setzt auf 1). Für reine Erreich-Trophäen.
    pub fn erreiche(&mut self, id: &str) -> Aenderung {
        self.setze(id, 1.0)
    }

    /// Fortschritts-Wert setzen (auf `0..=Ziel` geklemmt). Monoton: eine
    /// einmal freie Trophäe wird durch kleineren Wert nicht wieder gesperrt.
    pub fn setze(&mut self, id: &str, wert: f64) -> Aenderung {
        let Some(d) = self.defs.get(id) else {
            return KEINE;
        };
        let obergrenze = match d.ziel {
            None => 1.0,
            Some(n) => n.max(1.0),
        };
        let v = heil(wert).clamp(0.0, obergrenze);
        let war_frei = self.frei.contains(id);
        let jetzt_frei = war_frei || Self::frei_wird(d, v);
        self.wert.insert(id.into(), v);
        Aenderung {
            bekannt: true,
            entsperrt: jetzt_frei,
            neu: self.hebe_hoch(id, war_frei, jetzt_frei),
        }
    }

    /// Fortschritts-Wert erhöhen (Menge darf negativ sein; Grenze wie oben).
    pub fn mehre(&mut self, id: &str, menge: f64) -> Aenderung {
        let basis = self.wert.get(id).copied().unwrap_or(0.0);
        self.setze(id, basis + heil(menge))
    }

    // hebt eine Trophäe hoch und meldet den einmaligen Neu-Moment.
    fn hebe_hoch(&mut self, id: &str, war_frei: bool, jetzt_frei: bool) -> bool {
        if jetzt_frei && !war_frei {
            self.frei.insert(id.into());
            self.wartend.push(id.into());
            return true;
        }
        false
    }

    /// Speist alle Balken-Definitionen aus der Stats-Zelle gleichen Namens.
    /// Gibt die in diesem Zug neu freigeschalteten ids zurück.
    pub fn speise_aus(&mut self, stats: &Stats) -> Vec<String> {
        let balken: Vec<String> = self
            .defs
            .values()
            .filter(|d| d.ziel.is_some() && !self.frei.contains(&d.id))
            .map(|d| d.id.clone())
            .collect();
        let mut neu = Vec::new();
        for id in balken {
            if self.setze(&id, stats.get(&id)).neu {
                neu.push(id);
            }
        }
        neu
    }

    /// Frisch freigeschaltete Trophäen abholen (Queue leeren) — für Toast,
    /// Haptik und den Konsolen-Adapter.
    pub fn abholen(&mut self) -> Vec<String> {
        std::mem::take(&mut self.wartend)
    }

    pub fn freigaben(&self) -> usize {
        self.frei.len()
    }

    pub fn gesamt(&self) -> usize {
        self.defs.len()
    }

    /// Anteil freigeschaltet (0..=1) — der Gamerscore-Wert.
    pub fn fortschritts_grad(&self) -> f64 {
        if self.defs.is_empty() {
            return 0.0;
        }
        self.frei.len() as f64 / self.defs.len() as f64
    }

    /// Alles neu verriegeln, Werte und Warteschlange leeren (New Game+).
    pub fn zuruecksetzen(&mut self) {
        self.wert.clear();
        self.frei.clear();
        self.wartend.clear();
    }

    /// Kanonische Bytes: `magic | u32 version | u32 n | (id, f64 wert, u8 frei)…`.
    /// Nur der *Zustand* wandert — Definitionen sind Code des Spiels.
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"RACH");
        b.extend_from_slice(&1u32.to_le_bytes());
        // Union aller ids mit Fortschritt oder Freigabe, sortiert.
        let mut ids: BTreeSet<String> = self.wert.keys().cloned().collect();
        ids.extend(self.frei.iter().cloned());
        b.extend_from_slice(&(ids.len() as u32).to_le_bytes());
        for id in ids {
            schreibe_text(&mut b, &id);
            let v = self.wert.get(&id).copied().unwrap_or(0.0);
            b.extend_from_slice(&heil(v).to_bits().to_le_bytes());
            b.push(u8::from(self.frei.contains(&id)));
        }
        b
    }

    /// Strenger Leser; unbekannte ids bleiben als roher Fortschritt stehen
    /// (Definitionen werden erst später nachgereicht).
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut r = Leser::new(bytes);
        r.magic(b"RACH")?;
        if r.u32()? != 1 {
            return Err("RACH-Version unbekannt".into());
        }
        let n = r.u32()?;
        if n > MAX_FELDER {
            return Err("zu viele Felder".into());
        }
        let mut a = Self::default();
        for _ in 0..n {
            let id = r.text()?;
            let v = f64::from_bits(r.u64()?);
            let flag = r.u8()?;
            if !name_pruefen(&id) {
                return Err("id unsauber".into());
            }
            a.wert.insert(id.clone(), heil(v));
            if flag > 1 {
                return Err("Freigabe-Flag kein Bit".into());
            }
            if flag == 1 {
                a.frei.insert(id);
            }
        }
        if !r.at_end() {
            return Err("Schweifbytes".into());
        }
        Ok(a)
    }
}

const MAX_FELDER: u32 = 1_000_000;

// ---------------------------------------------------------------------------
// Kleiner binärer Leser/Schreiber (Haus-Idiom wie bei den Spielständen)
// ---------------------------------------------------------------------------

fn schreibe_text(b: &mut Vec<u8>, s: &str) {
    b.extend_from_slice(&(s.len() as u32).to_le_bytes());
    b.extend_from_slice(s.as_bytes());
}

struct Leser<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Leser<'a> {
    fn new(s: &'a [u8]) -> Self {
        Self { s, i: 0 }
    }
    fn magic(&mut self, m: &[u8]) -> Result<(), String> {
        if self.s.len() >= m.len() && &self.s[..m.len()] == m {
            self.i += m.len();
            Ok(())
        } else {
            Err("falsche Magie".into())
        }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.i + n > self.s.len() {
            return Err("Abbruch".into());
        }
        let aus = &self.s[self.i..self.i + n];
        self.i += n;
        Ok(aus)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Result<u64, String> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(u64::from_le_bytes(a))
    }
    fn text(&mut self) -> Result<String, String> {
        let n = self.u32()? as usize;
        if n > self.s.len() {
            return Err("Text-Lüge".into());
        }
        let b = self.take(n)?;
        std::str::from_utf8(b)
            .map(|s| s.to_string())
            .map_err(|_| "Text ist kein UTF-8".to_string())
    }
    fn at_end(&self) -> bool {
        self.i == self.s.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_zaehlen_und_ordenen_sich() {
        let mut s = Stats::neu();
        assert_eq!(s.get("kills"), 0.0);
        assert_eq!(s.add("b", 3.0), 3.0);
        assert_eq!(s.add("a", 1.5), 1.5);
        assert_eq!(s.add("b", 2.5), 5.5);
        assert_eq!(s.set("z", -4.0), -4.0);
        let namen: Vec<&str> = s.namen().collect();
        assert_eq!(namen, vec!["a", "b", "z"], "BTreeMap sortiert");
        assert!(s.hat("a") && !s.hat("y"));
        assert!(s.entferne("a") && !s.entferne("a"));
        assert_eq!(s.set("w", f64::NAN), 0.0, "NaN wird geradgebogen");
    }

    #[test]
    fn stats_zwilling_und_streng() {
        let mut s = Stats::neu();
        s.set("spielzeit", 120.5);
        s.add("tode", 3.0);
        let bytes = s.encode();
        assert_eq!(Stats::decode(&bytes).unwrap(), s);
        assert_eq!(s.encode(), bytes, "Zwilling bytegleich");
        let mut kaputt = bytes.clone();
        kaputt[0] = b'X';
        assert!(Stats::decode(&kaputt).is_err(), "Magie");
        assert!(Stats::decode(&bytes[..bytes.len() - 1]).is_err(), "Abbruch");
        let mut schweif = bytes.clone();
        schweif.push(0);
        assert!(Stats::decode(&schweif).is_err(), "Schweif");
    }

    #[test]
    fn kipp_schalter_gibt_genau_einen_toast() {
        let mut a = Achievements::new();
        a.def(Definition::schalter(
            "erster_tod",
            "Erster Tod",
            "Stirb einmal",
        ));
        let e1 = a.erreiche("erster_tod");
        assert!(e1.bekannt && e1.entsperrt && e1.neu);
        let e2 = a.erreiche("erster_tod");
        assert!(e2.bekannt && e2.entsperrt && !e2.neu, "kein zweiter Toast");
        assert_eq!(a.abholen(), vec!["erster_tod".to_string()]);
        assert!(a.abholen().is_empty(), "Queue ist leer");
        assert_eq!(a.prozent("erster_tod"), Some(1.0));
        assert!(!a.erreiche("unbekannt").bekannt);
    }

    #[test]
    fn balken_klettert_zur_schwelle() {
        let mut a = Achievements::new();
        a.def(Definition::balken("sammler", "Sammler", "Finde 10", 10.0));
        assert_eq!(a.prozent("sammler"), Some(0.0));
        assert!(!a.mehre("sammler", 4.0).entsperrt);
        assert_eq!(a.prozent("sammler"), Some(0.4));
        assert!(!a.mehre("sammler", 5.0).neu, "9 von 10 noch nicht");
        let zehnte = a.mehre("sammler", 1.0);
        assert!(zehnte.entsperrt && zehnte.neu);
        assert_eq!(a.prozent("sammler"), Some(1.0));
        // Monoton: Rückgang sperrt nicht wieder zu.
        let fall = a.setze("sammler", 0.0);
        assert!(fall.entsperrt && !fall.neu);
        assert!(a.ist_freigeschaltet("sammler"));
        assert_eq!(a.prozent("sammler"), Some(1.0), "frei bleibt 100%");
    }

    #[test]
    fn stats_speisen_die_balken() {
        let mut s = Stats::neu();
        s.set("kopfe", 7.0);
        let mut a = Achievements::new();
        a.def(Definition::balken("kopfe", "Kopfgeld", "10 Köpfe", 10.0));
        assert!(a.speise_aus(&s).is_empty(), "7 < 10, keine Freigabe");
        assert_eq!(a.prozent("kopfe"), Some(0.7));
        s.set("kopfe", 10.0);
        assert_eq!(a.speise_aus(&s), vec!["kopfe".to_string()], "jetzt frei");
        assert!(a.speise_aus(&s).is_empty(), "frei bleibt frei, kein Toast");
    }

    #[test]
    fn fortschritts_grad_und_reset() {
        let mut a = Achievements::new();
        a.def(Definition::schalter("a", "A", ""));
        a.def(Definition::schalter("b", "B", ""));
        a.def(Definition::schalter("c", "C", ""));
        a.def(Definition::schalter("d", "D", ""));
        assert_eq!(a.fortschritts_grad(), 0.0);
        a.erreiche("a");
        a.erreiche("c");
        assert_eq!(a.fortschritts_grad(), 0.5);
        assert_eq!((a.freigaben(), a.gesamt()), (2, 4));
        a.zuruecksetzen();
        assert_eq!(a.fortschritts_grad(), 0.0);
        assert!(!a.ist_freigeschaltet("a"));
    }

    #[test]
    fn achievements_zustand_reist_als_zwilling() {
        let mut a = Achievements::new();
        a.def(Definition::balken("x", "X", "", 10.0));
        a.def(Definition::schalter("y", "Y", ""));
        a.mehre("x", 3.0);
        a.erreiche("y");
        let bytes = a.encode();
        let wieder = Achievements::decode(&bytes).unwrap();
        assert_eq!(wieder.fortschritt("x"), Some(3.0));
        assert!(wieder.ist_freigeschaltet("y"));
        assert!(!wieder.ist_freigeschaltet("x"));
        assert_eq!(a.encode(), bytes, "Zwilling bytegleich");
        let mut kaputt = bytes.clone();
        kaputt[0] = b'Q';
        assert!(Achievements::decode(&kaputt).is_err());
    }

    #[test]
    fn decode_kennt_fremde_ids_ohne_definition() {
        // Zustand kann vor den Definitionen geladen werden (Boot-Reihenfolge).
        let mut a = Achievements::new();
        a.def(Definition::balken("z", "Z", "", 5.0));
        a.setze("z", 5.0);
        let bytes = a.encode();
        let roh = Achievements::decode(&bytes).unwrap();
        assert!(roh.frei.contains("z"));
        assert!(roh.defs.is_empty(), "decode erfindet keine Definitionen");
        // …und die nachgereichte Definition trifft auf den geretteten Wert.
        let mut spiel = roh;
        spiel.def(Definition::balken("z", "Z", "", 5.0));
        assert!(spiel.ist_freigeschaltet("z"));
        assert_eq!(spiel.prozent("z"), Some(1.0));
    }

    #[test]
    fn versteckte_und_sortierte_definitionen() {
        let mut a = Achievements::new();
        a.def(Definition::schalter("b", "B", "").versteckt(true));
        a.def(Definition::schalter("a", "A", ""));
        let ids: Vec<&str> = a.definitionen().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b"]);
        assert!(a.definition("b").unwrap().versteckt);
        assert!(!a.definition("a").unwrap().versteckt);
    }
}
