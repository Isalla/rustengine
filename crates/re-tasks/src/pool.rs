//! Der Kernpool: Arbeit teilt sich über Kerne, der Join folgt fester
//! Reihenfolge (M20, Kasten 1).
//!
//! Ein [`Pool`] hält einen Satz Arbeiterfäden bereit. [`Pool::map`] wirft
//! fertige Brocken in die gemeinsame Schüssel; die Arbeiter holen sich
//! Brocken, bis keine mehr da sind, und legen ihr Ergebnis in das Fach
//! mit dem Brocken-Index. Der Rufer sammelt die Fächer **in
//! Index-Reihenfolge** ein — nicht in Ankunftsreihenfolge. Welcher Faden
//! welchen Brocken rechnet und in welcher Reihenfolge die Brocken
//! fertig werden, ist für das Ergebnis ohne Belang: dasselbe Wort aus
//! Arbeit ergibt auf jeder Maschine dasselbe Wort Ergebnis.
//! [`Pool::reduce`] faltet die Teilergebnisse streng links über die
//! Brocken-Reihenfolge — keine Umgruppierung, kein Nachziehen später
//! fertig gewordener Teile.
//!
//! Hausvertrag (Parität wie bei `re-physics` und `re-fields`):
//! * **Fester Join.** Die Reihenfolge der Ergebnisse ist die Reihenfolge
//!   der Brocken, immer. Ankunftszeit, Kernzahl und Glück spielen
//!   keine Rolle.
//! * **Keine Fließkomma-Umgruppierung.** Die Einteilung in Brocken ist
//!   Teil des Arbeitsauftrags ([`split_len`](crate::split_len)), nicht
//!   der Kernzahl entnommen; die Faltung verläuft über die
//!   Brocken-Folge in fester Assoziierung. Wer die Faltung an der
//!   Fertigstellungszeit aufhängt, verlässt die Doktrin.
//! * **Panik ist ein Ergebnis.** Jeder Brocken läuft gekapselt; die
//!   erste Panik in Brocken-Reihenfolge wird am Join ausgeworfen,
//!   unabhängig davon, welcher Brocken zuerst brannte. Der Pool
//!   überlebt jede Brocken-Panik.
//! * **Der Rufer hilft.** Bei jedem Auftrag arbeitet der rufernde
//!   Faden selbst mit, bis alle Brocken verteilt sind. Deshalb kann
//!   ein Auftrag nie auf einem voll besetzten Pool warten — auch ein
//!   verschachtelter Auftrag (map aus einem Brocken heraus) läuft
//!   selbst auf einem Pool mit einem einzigen Kern durch.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};

/// Ein Typ-erasierter Brocken: läuft, wenn ein Faden ihn aufnimmt.
type Brocken = Arc<dyn Fn() + Send + Sync>;

/// Die gemeinsam genutzte Seite des Pools (von den Arbeitern nur
/// schwach gehalten, damit der letzte [`Pool`]-Tropfen sie freigeben
/// kann).
struct Geteilt {
    /// Offene Brocken in Aufnahme-Reihenfolge.
    schlange: VecDeque<Brocken>,
    /// Der Pool wird abgebaut — keine Brocken mehr annehmen.
    kuendigung: bool,
}

struct Inner {
    geteilt: Mutex<Geteilt>,
    /// Weckt die Arbeiter, wenn Arbeit eintrifft oder abgebaut wird.
    wecker: Condvar,
    /// Zahl der Arbeiterfäden — sie teilt die Arbeit über die Zeit,
    /// aber sie entscheidet über kein Ergebnis (fester Join!).
    kerne: usize,
}

/// Die Sammelstelle eines laufenden [`Pool::map`]-Auftrags.
struct Ablage<R> {
    /// Sperre + Wecker für die Fächer.
    schloss: Mutex<Faecher<R>>,
    cv: Condvar,
}

/// Fächer eines laufenden Auftrags.
struct Faecher<R> {
    /// Fach je Brocken: `None` = noch nicht fertig, sonst das (gefangene)
    /// Ergebnis.
    faecher: Vec<Option<Result<R, Box<dyn std::any::Any + Send>>>>,
    /// Zahl eingetragener Fächer.
    fertig: usize,
}

/// Ein Satz treuer Arbeiterfäden hinter fester Join-Reihenfolge.
///
/// Klone zeigen auf denselben Satz Fäden; geht der letzte Klon
/// verloren, laufen die Fäden aus. Der Pool ist `Send + Sync` und darf
/// geteilt werden.
pub struct Pool {
    inner: Arc<Inner>,
}

impl Pool {
    /// Ein Pool mit so vielen Kernen, wie die Maschine anzeigt
    /// (mindestens einer). Für Beweis-Tore ist [`Pool::with_threads`]
    /// die ehrlichere Tür: dort steht die Kernzahl im Test, nicht im
    /// Zufall der Maschine.
    pub fn new() -> Self {
        let kerne = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        Self::with_threads(kerne)
    }

    /// Ein Pool mit genau `threads` Arbeiterfäden (nach unten auf 1
    /// geklemmt). Die Kernzahl beeinflusst nur die Aufteilung der
    /// Arbeit über die Zeit — niemals die Reihenfolge der Ergebnisse.
    pub fn with_threads(threads: usize) -> Self {
        let kerne = threads.max(1);
        let pool = Self {
            inner: Arc::new(Inner {
                geteilt: Mutex::new(Geteilt {
                    schlange: VecDeque::new(),
                    kuendigung: false,
                }),
                wecker: Condvar::new(),
                kerne,
            }),
        };
        for _ in 0..kerne {
            let schwach = Arc::downgrade(&pool.inner);
            let gestartet = std::thread::Builder::new()
                .name("re-tasks".to_owned())
                .spawn(move || arbeiter_dasein(schwach));
            if gestartet.is_err() {
                // Ohne zusätzlichen Faden rechnet der Rufer selbst mit —
                // der feste Join bleibt erhalten, nur die Aufteilung
                // wird kleiner. Ein Grund, es ehrlich zu melden.
                eprintln!("re-tasks: Arbeiterfaden nicht gestartet — läuft einstuetzig weiter");
            }
        }
        pool
    }

    /// Zahl der Arbeiterfäden dieses Pools.
    pub fn threads(&self) -> usize {
        self.inner.kerne
    }

    /// Wirft jeden Brocken durch `f` und sammelt die Ergebnisse in
    /// Brocken-Reihenfolge.
    ///
    /// Die Brocken sind die *definierte* Aufteilung der Arbeit (siehe
    /// [`split_len`](crate::split_len) /
    /// [`split_parts`](crate::split_parts)): zwei Läufe mit denselben
    /// Brocken liefern dieselbe Ergebnis-Folge — auf einem Kern wie auf
    /// sechzig, als Zwillingslauf und maschinenübergreifend.
    pub fn map<C, R, F>(&self, brocken: Vec<C>, f: F) -> Vec<R>
    where
        C: Send + 'static,
        R: Send + 'static,
        F: Fn(C) -> R + Send + Sync + 'static,
    {
        let n = brocken.len();
        if n == 0 {
            return Vec::new();
        }
        // Die Funktion wandert als Leihe in den Brocken-Vorrat: der
        // dauerhafte Pool braucht 'static, also trägt eine
        // Schließhülle das Arc.
        let f_um = {
            let f = Arc::new(f);
            move |c: C| f(c)
        };
        let arbeit = Arc::new(Arbeit {
            reste: Mutex::new(brocken.into_iter().map(Some).collect::<Vec<_>>()),
            naechster: AtomicUsize::new(0),
            f: f_um,
        });
        let ablage = Arc::new(Ablage {
            schloss: Mutex::new(Faecher {
                faecher: (0..n).map(|_| None).collect(),
                fertig: 0,
            }),
            cv: Condvar::new(),
        });
        let schaufel: Brocken = {
            let (arbeit, ablage) = (Arc::clone(&arbeit), Arc::clone(&ablage));
            Arc::new(move || schaufle(&arbeit, &ablage, n))
        };
        {
            let mut schlange = self.inner.geteilt.lock().unwrap_or_else(|e| e.into_inner());
            for _ in 0..self.inner.kerne.min(n) {
                schlange.schlange.push_back(Arc::clone(&schaufel));
            }
            drop(schlange);
            self.inner.wecker.notify_all();
        }
        // Der Rufer ist ein Dieb wie jeder andere — so wartet kein
        // Auftrag auf Kerne, die er selbst besetzt hält.
        schaufle(&arbeit, &ablage, n);
        // Warten, bis auch die letzten Arbeiterfäden ihre Fächer
        // eingetragen haben.
        let mut ablage_guard = ablage.schloss.lock().unwrap_or_else(|e| e.into_inner());
        while ablage_guard.fertig < n {
            ablage_guard = ablage
                .cv
                .wait(ablage_guard)
                .unwrap_or_else(|e| e.into_inner());
        }
        // Join in fester Reihenfolge: Fach 0, Fach 1, … — und die erste
        // Panik in dieser Reihenfolge verlässt den Auftrag.
        let mut ergebnisse = Vec::with_capacity(n);
        for fach in ablage_guard.faecher.drain(..) {
            match fach.expect("jedes Fach ist beim Join gefüllt") {
                Ok(wert) => ergebnisse.push(wert),
                Err(panik) => std::panic::resume_unwind(panik),
            }
        }
        ergebnisse
    }

    /// Faltet jeden Brocken durch `map` zu einem Teil und zieht die
    /// Teile **streng links über die Brocken-Reihenfolge** durch
    /// `fold` — beginnend bei `init`.
    ///
    /// Die Assoziierung hängt an den Indizes, nicht an der
    /// Fertigstellung: [`Pool::reduce`] ist auf jeder Maschine und bei
    /// jeder Kernzahl bitgenau dasselbe — sofern die Brockenfolge (und
    /// damit jede Fließkomma-Gruppierung) zum Arbeitsauftrag gehört.
    pub fn reduce<C, A, M, F>(&self, brocken: Vec<C>, init: A, map: M, fold: F) -> A
    where
        C: Send + 'static,
        A: Send + 'static,
        M: Fn(C) -> A + Send + Sync + 'static,
        F: Fn(A, A) -> A,
    {
        let teile = self.map(brocken, map);
        let mut gesamt = init;
        for teil in teile {
            gesamt = fold(gesamt, teil);
        }
        gesamt
    }

    /// Wie [`Pool::map`], aber die Brockenarbeit darf Daten des Rufers
    /// **ausleihen** (kein `'static`-Zwang): Sie leiht sich die Arbeit
    /// für die Dauer des Auftrags eigene Fäden aus dem Vorrat des
    /// Pools — die Kernzahl bleibt dieselbe Tür, der feste Join
    /// derselbe. Abnehmer, die große Puffer nicht klonen können
    /// (Dekompression, Feldlöser, Backfarm), treten hier ein.
    ///
    /// Die geliehenen Fäden leben nur bis zum Join; der Pool selbst
    /// bleibt unbenutzt stehen. Deshalb kostet der Leihweg pro
    /// Auftrag einen Satz Fadenstarts — für Brockenarbeit, die
    /// genug lang dauert, ein Spottpreis; für Mini-Aufträge nimm
    /// [`Pool::map`].
    pub fn map_scoped<C, R, F>(&self, brocken: Vec<C>, f: F) -> Vec<R>
    where
        C: Send,
        R: Send,
        F: Fn(C) -> R + Sync,
    {
        let n = brocken.len();
        if n == 0 {
            return Vec::new();
        }
        let arbeit = Arbeit {
            reste: Mutex::new(brocken.into_iter().map(Some).collect::<Vec<_>>()),
            naechster: AtomicUsize::new(0),
            f: &f,
        };
        let ablage = Ablage {
            schloss: Mutex::new(Faecher {
                faecher: (0..n).map(|_| None).collect(),
                fertig: 0,
            }),
            cv: Condvar::new(),
        };
        std::thread::scope(|s| {
            for _ in 0..self.inner.kerne.min(n) {
                let gestartet = std::thread::Builder::new()
                    .name("re-tasks".to_owned())
                    .spawn_scoped(s, || schaufle(&arbeit, &ablage, n));
                if gestartet.is_err() {
                    // Ohne geliehenen Faden rechnet der Rufer selbst —
                    // der feste Join bleibt erhalten.
                    eprintln!("re-tasks: Leihefaden nicht gestartet — läuft einstuetzig weiter");
                }
            }
            // Der Rufer hilft wieder mit — auch ohne einen einzigen
            // geliehenen Faden läuft der Auftrag durch.
            schaufle(&arbeit, &ablage, n);
            let mut ablage_guard = ablage.schloss.lock().unwrap_or_else(|e| e.into_inner());
            while ablage_guard.fertig < n {
                ablage_guard = ablage
                    .cv
                    .wait(ablage_guard)
                    .unwrap_or_else(|e| e.into_inner());
            }
            // Join in fester Reihenfolge — mit demselben Würfel wie
            // bei [`Pool::map`].
            let mut ergebnisse = Vec::with_capacity(n);
            for fach in ablage_guard.faecher.drain(..) {
                match fach.expect("jedes Fach ist beim Join gefüllt") {
                    Ok(wert) => ergebnisse.push(wert),
                    Err(panik) => std::panic::resume_unwind(panik),
                }
            }
            ergebnisse
        })
    }

    /// Der Prozess-brunnen: ein gemeinsam genutzter Pool für
    /// Laufzeit-Abnehmer (Streaming-Dekompression, Feldlöser), die
    /// nicht jeden Auftrag einen neuen Satz Fäden kosten sollen.
    /// Angelegt beim ersten Griff, für die Lebensdauer des Prozesses.
    pub fn shared() -> &'static Pool {
        static POOL: std::sync::OnceLock<Pool> = std::sync::OnceLock::new();
        POOL.get_or_init(Pool::new)
    }
}

impl Default for Pool {
    fn default() -> Self {
        Self::new()
    }
}

/// Der gekapselte Arbeitsauftrag von [`Pool::map`] und
/// [`Pool::map_scoped`]: Brocken-Vorrat, Verteil-Zähler und die
/// gemeinsame Funktion.
struct Arbeit<C, R, F: Fn(C) -> R> {
    reste: Mutex<Vec<Option<C>>>,
    naechster: AtomicUsize,
    f: F,
}

/// Ein Faden (Arbeiter oder Rufer) schleuft Brocken durch, bis der
/// Verteil-Zähler über den Vorrat hinauszeigt.
fn schaufle<C, R, F>(arbeit: &Arbeit<C, R, F>, ablage: &Ablage<R>, n: usize)
where
    C: Send,
    R: Send,
    F: Fn(C) -> R + Sync,
{
    loop {
        let i = arbeit.naechster.fetch_add(1, Ordering::SeqCst);
        // Der Zähler läuft über den Vorrat hinaus weiter; ab hier ist
        // dieser Faden mit dem Auftrag fertig.
        if i >= n {
            break;
        }
        // Der Index gehört diesem Faden allein — das Herausnehmen
        // braucht nur die gemeinsame Tür, die Arbeit selbst geschieht
        // außerhalb jeder Sperre.
        let Some(brocken) = arbeit.reste.lock().unwrap_or_else(|e| e.into_inner())[i].take() else {
            continue;
        };
        // Panik wird zum Ergebnis im eigenen Fach — der Faden bleibt
        // am Leben, der Join würfelt später nach Reihenfolge, nicht
        // nach Zeit.
        let ergebnis = catch_unwind(AssertUnwindSafe(|| (arbeit.f)(brocken)));
        let mut faecher = ablage.schloss.lock().unwrap_or_else(|e| e.into_inner());
        faecher.faecher[i] = Some(ergebnis);
        faecher.fertig += 1;
        drop(faecher);
        ablage.cv.notify_one();
    }
}

/// Der Arbeiterkreislauf: Brocken holen, bis Kündigung oder Abbau.
///
/// Der Faden hält den Pool nur *schwach*: geht der letzte [`Pool`]-
/// Klon verloren, läuft der Faden von selbst aus.
fn arbeiter_dasein(inner: Weak<Inner>) {
    loop {
        let Some(inner) = inner.upgrade() else {
            return;
        };
        let brocken = {
            let mut geteilt = inner.geteilt.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if geteilt.kuendigung {
                    return;
                }
                if let Some(brocken) = geteilt.schlange.pop_front() {
                    break brocken;
                }
                geteilt = inner
                    .wecker
                    .wait(geteilt)
                    .unwrap_or_else(|e| e.into_inner());
            }
        };
        // Kein Brocken darf den Faden töten — Brocken kapseln selbst;
        // dieser Gürtel fängt nur Restfehler.
        let _ = catch_unwind(AssertUnwindSafe(|| brocken()));
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Abbauen: Fahne setzen, Fäden laufen beim nächsten Aufwachen
        // aus. Offene Brocken sterben mit der Schlange — es kann keinen
        // wartenden Rufer mehr geben, der Rufer hält stets einen Klon.
        self.geteilt
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .kuendigung = true;
        self.wecker.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_sammelt_in_brocken_reihenfolge() {
        let pool = Pool::with_threads(4);
        let brocken: Vec<usize> = (0..64).collect();
        let ergebnisse = pool.map(brocken, |i| i * 2);
        assert_eq!(ergebnisse, (0..64).map(|i| i * 2).collect::<Vec<_>>());
    }

    #[test]
    fn leerer_auftrag_ist_leer() {
        let pool = Pool::with_threads(2);
        assert!(pool.map(Vec::<u8>::new(), |b| b + 1).is_empty());
    }

    #[test]
    fn verschachtelter_auftrag_laeuft_auf_einem_kern() {
        // Echter Fall: derselbe Einstern-Pool wird aus einem Brocken
        // heraus erneut beauftragt. Ohne den mithelfenden Rufer würde
        // das fürs Ungültige warten — mit ihm rechnet der wartende
        // Faden die Kinder selbst.
        let pool = Arc::new(Pool::with_threads(1));
        let innen_pool = Arc::clone(&pool);
        let aussen = pool.map(vec![1usize, 2, 3], move |i| {
            innen_pool
                .map(vec![i, 10 * i], |x| 2 * x)
                .iter()
                .sum::<usize>()
        });
        assert_eq!(aussen, vec![2 + 20, 4 + 40, 6 + 60]);
    }

    #[test]
    fn leihweg_sammelt_ebenfalls_nach_index() {
        let pool = Pool::with_threads(4);
        let werke: Vec<u32> = (0..40).collect(); // bleibt beim Rufer liegen
        let ergebnisse = pool.map_scoped((0..40usize).collect::<Vec<_>>(), |i| werke[i] + 7);
        assert_eq!(
            ergebnisse,
            (0..40).map(|i| i as u32 + 7).collect::<Vec<u32>>()
        );
    }

    #[test]
    fn brunnen_teilt_sich_selbst() {
        let a = Pool::shared();
        let b = Pool::shared();
        assert!(
            std::ptr::eq(a, b),
            "derselbe Brunnen für den ganzen Prozess"
        );
        assert_eq!(a.map(vec![1usize, 2], |x| x * 2), vec![2, 4]);
    }
}
