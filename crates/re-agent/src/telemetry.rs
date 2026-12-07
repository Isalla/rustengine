//! Generation-Telemetrie (M11 Box AF): Kosten- und Latenz-Buchhaltung
//! pro Werkzeug- und Provider-Aufruf, damit ein Agenten-Lauf gedeckelt
//! und geprüft werden kann.
//!
//! Paritaets-Doktrin: Der Kernel ist die eine Wahrheit. Jede Tür durch
//! die [`CapabilityRegistry`](crate::capability::CapabilityRegistry)
//! zählt hier — Maus, Konsole, MCP und Agentin nutzen dieselbe Zelle.
//! Ueberschreitet ein Aufruf das Budget, wird er **nicht** ausgefuehrt:
//! ehrliche Ablehnung statt nachtraeglicher Schönfärberei. Die
//! `telemetry.*`-Tueren selbst sind vom Budget befreit (sonst koennte
//! ein erschöpftes Budget sein eigenes Reset deckeln) — sie werden
//! trotzdem im Protokoll, zehren aber nicht am Arbeitsbudget.
//!
//! Latenzen misst die echte Stechuhr (`Instant`); Tests duerfen Werte
//! per [`CallLedger::record_manual`] einspielen — dieselbe Zelle,
//! dieselbe Regel, ohne Zeitraffer. Die Buchhaltung ist ein Referenz-
//! Protokoll, kein Bit-Versprechen: Millisekunden sind Messwerte, nur
//! Zaehler, Deckel und Ablehnungen sind bestimmt.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

/// Platz im Ringprotokoll — alt verdraengt jung wie im Rollprofil.
pub const RING_KAPAZITAET: usize = 512;

/// Deckel fuer einen Lauf. `None` = offen; jede Grenze gilt als
/// "solange der Zaehler unter ihr liegt" — der Schlag, der sie
/// ueberschreiten wuerde, wird abgelehnt.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UsagePolicy {
    pub max_tool_calls: Option<usize>,
    pub max_tool_ms: Option<f64>,
    pub max_provider_calls: Option<usize>,
    pub max_provider_ms: Option<f64>,
}

impl UsagePolicy {
    fn offen(&self) -> bool {
        self.max_tool_calls.is_none()
            && self.max_tool_ms.is_none()
            && self.max_provider_calls.is_none()
            && self.max_provider_ms.is_none()
    }
}

/// Einzelne Zeile im Laufprotokoll. `ausgefuehrt` unterscheidet die
/// ehrliche Ablehnung (nie gelaufen, ms = 0) vom fehlgeschlagenen
/// Versuch.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    pub seq: u64,
    /// "tool" oder "provider".
    pub art: &'static str,
    pub name: String,
    pub ms: f64,
    pub ok: bool,
    pub ausgefuehrt: bool,
}

#[derive(Default, Debug)]
struct Inner {
    policy: UsagePolicy,
    seq: u64,
    tool_aufrufe: usize,
    tool_ms: f64,
    tool_fehler: usize,
    provider_aufrufe: usize,
    provider_ms: f64,
    provider_fehler: usize,
    abgelehnt: usize,
    eintraege: VecDeque<Entry>,
}

/// Der Laufzettel. Klonbar per Zeiger — alle Halter sehen dieselbe
/// Zelle (Registry, Tueren, Agent-Loop).
#[derive(Clone, Debug, Default)]
pub struct CallLedger {
    inner: Arc<Mutex<Inner>>,
}

/// Laufzeit-Anker eines begonnenen Aufrufs. `finish` schliesst die
/// Zeile; wird der Slot fallengelassen, gilt der Aufruf als Fehler —
/// auch das ist ehrlich gebucht.
#[derive(Debug)]
pub struct Slot<'a> {
    ledger: &'a CallLedger,
    seq: u64,
    art: &'static str,
    name: String,
    started: std::time::Instant,
    erledigt: bool,
    /// true = deckelfrei (`telemetry.*`): bucht ins Protokoll, zehrt
    /// aber nicht am Arbeitsbudget — sonst deckelte sich ein
    /// erschöpfter Lauf selbst den Weg zum Reset.
    frei: bool,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        if !self.erledigt {
            let ms = self.started.elapsed().as_secs_f64() * 1000.0;
            self.ledger
                .buchen(self.seq, self.art, &self.name, ms, false, self.frei);
        }
    }
}

impl<'a> Slot<'a> {
    /// Aufruf abschliessen: `ok` = Ergebnis erfolgreich.
    pub fn finish(mut self, ok: bool) {
        let ms = self.started.elapsed().as_secs_f64() * 1000.0;
        self.ledger
            .buchen(self.seq, self.art, &self.name, ms, ok, self.frei);
        self.erledigt = true;
    }
}

fn sperre(inner: &Arc<Mutex<Inner>>) -> MutexGuard<'_, Inner> {
    inner.lock().expect("Telemetrie-Sperre vergiftet")
}

/// Budget-Prüfung: art-nahe Zaehler gegen den Deckel.
fn deckel_pruef(p: &UsagePolicy, art: &str, aufrufe: usize, ms: f64) -> Option<String> {
    let (mc, mm) = if art == "tool" {
        (p.max_tool_calls, p.max_tool_ms)
    } else {
        (p.max_provider_calls, p.max_provider_ms)
    };
    if let Some(c) = mc {
        if aufrufe >= c {
            return Some(format!(
                "{art}-Aufrufe gedeckelt ({aufrufe}/{c}) — Lauf erschoepft"
            ));
        }
    }
    if let Some(m) = mm {
        if ms >= m {
            return Some(format!(
                "{art}-Latenz gedeckelt ({ms:.1} ms von {m:.1} ms) — Lauf erschoepft"
            ));
        }
    }
    None
}

impl CallLedger {
    /// Neue Zelle ohne Deckel.
    pub fn neu() -> Self {
        Self::default()
    }

    pub fn set_policy(&self, policy: UsagePolicy) {
        sperre(&self.inner).policy = policy;
    }

    pub fn policy(&self) -> UsagePolicy {
        sperre(&self.inner).policy.clone()
    }

    /// Aufruf beginnen: erlaubt oder ehrliche Ablehnung (der Text
    /// nennt Zaehler und Deckel). `telemetry.*` ist deckelfrei.
    pub fn begin(&self, art: &'static str, name: &str) -> Result<Slot<'_>, String> {
        let frei = name.starts_with("telemetry.");
        if !frei {
            let grund = {
                let inner = sperre(&self.inner);
                if inner.policy.offen() {
                    None
                } else {
                    let (a, m) = if art == "tool" {
                        (inner.tool_aufrufe, inner.tool_ms)
                    } else {
                        (inner.provider_aufrufe, inner.provider_ms)
                    };
                    deckel_pruef(&inner.policy, art, a, m)
                }
            };
            if let Some(grund) = grund {
                self.ablehnen(art, name);
                return Err(grund);
            }
        }
        let mut inner = sperre(&self.inner);
        inner.seq += 1;
        let seq = inner.seq;
        drop(inner);
        Ok(Slot {
            ledger: self,
            seq,
            art,
            name: name.to_string(),
            started: std::time::Instant::now(),
            erledigt: false,
            frei,
        })
    }

    /// Buchungsanker eines abgelehnten Versuchs vermerken (laeuft
    /// nie, ms = 0) — fuer das Protokoll, nicht fuer die Zaehler.
    fn ablehnen(&self, art: &'static str, name: &str) {
        let mut inner = sperre(&self.inner);
        inner.abgelehnt += 1;
        inner.seq += 1;
        let seq = inner.seq;
        inner.eintraege.push_back(Entry {
            seq,
            art,
            name: name.to_string(),
            ms: 0.0,
            ok: false,
            ausgefuehrt: false,
        });
        while inner.eintraege.len() > RING_KAPAZITAET {
            inner.eintraege.pop_front();
        }
    }

    /// Abgeschlossenen Aufruf buchen (von [`Slot::finish`] und Drop);
    /// die seq wurde bei `begin` reserviert.
    fn buchen(&self, seq: u64, art: &'static str, name: &str, ms: f64, ok: bool, frei: bool) {
        let mut inner = sperre(&self.inner);
        let e = Entry {
            seq,
            art,
            name: name.to_string(),
            ms,
            ok,
            ausgefuehrt: true,
        };
        if !frei {
            if art == "tool" {
                inner.tool_aufrufe += 1;
                inner.tool_ms += ms;
                if !ok {
                    inner.tool_fehler += 1;
                }
            } else {
                inner.provider_aufrufe += 1;
                inner.provider_ms += ms;
                if !ok {
                    inner.provider_fehler += 1;
                }
            }
        }
        inner.eintraege.push_back(e);
        while inner.eintraege.len() > RING_KAPAZITAET {
            inner.eintraege.pop_front();
        }
    }

    /// Handbuchung ohne Stechuhr (Tests, Nachtraege).
    pub fn record_manual(&self, art: &'static str, name: &str, ms: f64, ok: bool) {
        let mut inner = sperre(&self.inner);
        inner.seq += 1;
        let e = Entry {
            seq: inner.seq,
            art,
            name: name.to_string(),
            ms,
            ok,
            ausgefuehrt: true,
        };
        if art == "tool" {
            inner.tool_aufrufe += 1;
            inner.tool_ms += ms;
            if !ok {
                inner.tool_fehler += 1;
            }
        } else {
            inner.provider_aufrufe += 1;
            inner.provider_ms += ms;
            if !ok {
                inner.provider_fehler += 1;
            }
        }
        inner.eintraege.push_back(e);
        while inner.eintraege.len() > RING_KAPAZITAET {
            inner.eintraege.pop_front();
        }
    }

    /// Versuch einer von aussen abgelehnten Tuer (PermissionHook) —
    /// gezaehlt, nie ausgefuehrt.
    pub fn record_refused(&self, name: &str) {
        self.ablehnen("tool", name);
    }

    /// Der Bericht: Deckel, Summen, letzte Zeilen (neueste zuletzt).
    pub fn report(&self) -> Value {
        let inner = sperre(&self.inner);
        let eintraege: Vec<Value> = inner
            .eintraege
            .iter()
            .map(|e| {
                json!({
                    "seq": e.seq,
                    "art": e.art,
                    "name": e.name,
                    "ms": (e.ms * 1000.0).round() / 1000.0,
                    "ok": e.ok,
                    "ausgefuehrt": e.ausgefuehrt,
                })
            })
            .collect();
        json!({
            "policy": inner.policy,
            "tool": {
                "aufrufe": inner.tool_aufrufe,
                "ms": (inner.tool_ms * 1000.0).round() / 1000.0,
                "fehler": inner.tool_fehler,
            },
            "provider": {
                "aufrufe": inner.provider_aufrufe,
                "ms": (inner.provider_ms * 1000.0).round() / 1000.0,
                "fehler": inner.provider_fehler,
            },
            "abgelehnt": inner.abgelehnt,
            "eintraege_gesamt": inner.eintraege.len(),
            "eintraege": eintraege,
        })
    }

    /// Zaehler, seq und Protokoll nullen — der Deckel bleibt stehen
    /// (Reset eines Laufs, nicht der Politik).
    pub fn reset(&self) {
        let mut inner = sperre(&self.inner);
        let policy = inner.policy.clone();
        *inner = Inner {
            policy,
            ..Default::default()
        };
    }

    /// Nur die Summen (fuer Logs und Panels).
    pub fn gesamt(&self) -> (usize, f64, usize) {
        let inner = sperre(&self.inner);
        (
            inner.tool_aufrufe + inner.provider_aufrufe,
            inner.tool_ms + inner.provider_ms,
            inner.tool_fehler + inner.provider_fehler + inner.abgelehnt,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_deckelt_aufrufe_und_lehnt_ehrlich_ab() {
        let led = CallLedger::neu();
        led.set_policy(UsagePolicy {
            max_tool_calls: Some(2),
            ..Default::default()
        });
        let s = led.begin("tool", "scene.stats").unwrap();
        s.finish(true);
        let s = led.begin("tool", "scene.stats").unwrap();
        s.finish(true);
        let err = led
            .begin("tool", "scene.stats")
            .expect_err("dritter Schlag");
        assert!(err.contains("gedeckelt"), "{err}");
        let bericht = led.report();
        assert_eq!(bericht["abgelehnt"], json!(1));
        assert_eq!(
            bericht["tool"]["aufrufe"],
            json!(2),
            "abgelehnte laufen nie"
        );
        assert_eq!(bericht["tool"]["fehler"], json!(0));
        // Die letzte Zeile zeigt die Ablehnung als nie ausgefuehrt.
        let letzte = bericht["eintraege"].as_array().unwrap().last().unwrap();
        assert_eq!(letzte["ausgefuehrt"], json!(false));
    }

    #[test]
    fn latenz_budget_zaehlt_ms_und_befreit_tueren() {
        let led = CallLedger::neu();
        led.record_manual("tool", "test.schwer", 12.0, true);
        led.set_policy(UsagePolicy {
            max_tool_ms: Some(10.0),
            ..Default::default()
        });
        assert!(
            led.begin("tool", "test.leicht").is_err(),
            "12 ms > 10 ms Deckel"
        );
        // telemetry.* ist deckelfrei — sonst kaeme kein Reset mehr durch.
        let f = led.begin("tool", "telemetry.reset").unwrap();
        f.finish(true);
        let f = led.begin("tool", "telemetry.get").unwrap();
        f.finish(true);
        assert_eq!(
            led.report()["tool"]["aufrufe"],
            json!(1),
            "Telemetrie-Lesezuege zehren nicht am Budget"
        );
        let blaetter = led.report()["eintraege"].as_array().unwrap().clone();
        assert!(
            blaetter
                .iter()
                .any(|e| e["name"] == json!("telemetry.get") && e["ok"] == json!(true)),
            "im Protokoll stehen sie trotzdem"
        );
    }

    #[test]
    fn reset_loescht_buchhaltung_und_laesst_den_deckel_stehn() {
        let led = CallLedger::neu();
        let policy = UsagePolicy {
            max_provider_calls: Some(1),
            ..Default::default()
        };
        led.set_policy(policy.clone());
        led.record_manual("provider", "complete", 5.0, true);
        assert!(led.begin("provider", "complete").is_err());
        led.reset();
        assert_eq!(led.policy(), policy, "Reset ist nicht die Politik");
        let s = led.begin("provider", "complete").expect("frischer Lauf");
        s.finish(true);
        let bericht = led.report();
        assert_eq!(bericht["provider"]["fehler"], json!(0));
    }

    #[test]
    fn ring_verdraengt_das_aelteeste_blatt() {
        let led = CallLedger::neu();
        for i in 0..(RING_KAPAZITAET + 40) {
            led.record_manual("tool", &format!("w{i}"), 1.0, true);
        }
        let bericht = led.report();
        let blaetter = bericht["eintraege"].as_array().unwrap();
        assert_eq!(blaetter.len(), RING_KAPAZITAET);
        assert_eq!(blaetter[0]["name"], json!("w40"), "aeltestes Blatt ist weg");
        assert_eq!(bericht["tool"]["aufrufe"], json!(RING_KAPAZITAET + 40));
    }

    #[test]
    fn slot_bucht_bei_finish_und_bei_drop_als_fehler() {
        let led = CallLedger::neu();
        let s = led.begin("tool", "gut").unwrap();
        s.finish(true);
        drop(led.begin("tool", "verhungert").unwrap());
        let bericht = led.report();
        assert_eq!(bericht["tool"]["aufrufe"], json!(2));
        assert_eq!(
            bericht["tool"]["fehler"],
            json!(1),
            "Drop ohne finish = Fehler"
        );
        let blaetter = bericht["eintraege"].as_array().unwrap();
        assert!(blaetter.iter().any(|e| e["ok"] == json!(false)));
    }
}
