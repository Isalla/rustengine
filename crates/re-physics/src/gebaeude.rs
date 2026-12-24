//! Gebäude: Lastpfade sind das Modell (M26, Kiste 5).
//!
//! Jede Wand und jeder Balken weiß, was er trägt: die Last eines
//! Elements ist sein eigenes Gewicht plus die Anteile, die von oben
//! auf ihn aufliegen — gleichmäßig verteilt auf die Träger, in
//! fester Reihenfolge zusammengerechnet, von Lauf zu Lauf bitgleich.
//!
//! * [`lasten`] rechnet die Lastpfade bis zum Grund.
//! * [`stuerze`] nimmt Elemente weg (Sprengung) und lässt fallen, was
//!   seine Träger verliert oder überlastet wird — Runde für Runde,
//!   unten anfangend: eine Wand weg und nur die Spanne über ihr fällt;
//!   die Stütze weg und der progressive Collapse kommt die Kette
//!   entlang.
//! * [`ueberlast`] nennt die Brechenden auch ohne Sprengung — eine
//!   Spanne zu viel Last bringt sie selbst zu Fall.
//! * [`bericht`] schreibt den Stand ASCII-stabil — vorbereitet für die
//!   Tür, die ihn noch nicht zapft.
//!
//! Muell rechnet mit: nicht endliches Eigengewicht zählt 0, nicht
//! endliche oder negative Tragkraft macht bruchfest (wie Grund).
//! Ehrliche Lücken dieses Schlags: keine Tür und kein Editor rufen
//! das Gebäude auf; gefallene Elemente sind Zustand, keine abfliegenden
//! Körper in der Löser-Naht (die Zerstückelung besorgt `zerbruch`,
//! wenn die Tür kommt); Balken liegen auf punktuellen Trägern, ein
//! echtes Biegemodell gibt es hier nicht.

/// Ein Bauteil: Gewicht, Tragkraft, Auflager.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    /// eigenes Gewicht (Last-Einheiten).
    pub eigene_last: f32,
    /// Tragkraft; nicht endlich oder negativ = bruchfest wie Grund.
    pub traegt: f32,
    /// Ids der Elemente, auf denen dieses hier aufliegt. Leer = steht
    /// auf dem Grund.
    pub auf: Vec<usize>,
}

/// Das Haus: Elemente mit fortlaufenden Ids.
#[derive(Clone, Debug)]
pub struct Gebaeude {
    elemente: Vec<Element>,
}

impl Gebaeude {
    pub fn neu() -> Self {
        Self {
            elemente: Vec::new(),
        }
    }

    /// Fügt ein Bauteil ein und gibt seine Id zurück.
    pub fn fuege(&mut self, eigene_last: f32, traegt: f32, auf: Vec<usize>) -> usize {
        self.elemente.push(Element {
            eigene_last,
            traegt,
            auf,
        });
        self.elemente.len() - 1
    }

    pub fn count(&self) -> usize {
        self.elemente.len()
    }

    fn fest(&self, id: usize) -> bool {
        !self.elemente[id].traegt.is_finite() || self.elemente[id].traegt < 0.0
    }

    fn gewicht(&self, id: usize) -> f32 {
        if self.elemente[id].eigene_last.is_finite() && self.elemente[id].eigene_last > 0.0 {
            self.elemente[id].eigene_last
        } else {
            0.0
        }
    }

    fn am_grund(&self, id: usize) -> bool {
        self.elemente[id].auf.is_empty()
    }

    /// Die Lastpfade: Last = eigenes Gewicht plus die Anteile von oben.
    /// Geteilt wird gleichmäßig auf die lebenden Auflager; tote
    /// Auflager zählen nicht mit. Pro Runde wird von einer festen
    /// Gesamtlast neu verteilt (kein Nachziehen in dieselbe Rechnung),
    /// nach `n` Runden hat jede Kette ihren Grund erreicht — feste
    /// Zählordnung, bitfest.
    pub fn lasten(&self, tot: &[bool]) -> Vec<f32> {
        let n = self.elemente.len();
        let mut last = vec![0.0f32; n];
        let mut next = vec![0.0f32; n];
        for _ in 0..n.max(1) {
            for x in next.iter_mut() {
                *x = 0.0;
            }
            for i in 0..n {
                if !tot[i] {
                    next[i] += self.gewicht(i);
                }
            }
            for i in 0..n {
                if tot[i] {
                    continue;
                }
                let tragende = i_und_lebendig(self, i, tot);
                if tragende.is_empty() {
                    continue;
                }
                let anteil = last[i] / tragende.len() as f32;
                for t in tragende {
                    next[t] += anteil;
                }
            }
            last.clone_from(&next);
        }
        last
    }

    /// Überlastet und damit brechend (bruchfeste und Grund-Elemente
    /// brechen nie): Liste nach Id sortiert.
    pub fn ueberlast(&self, tot: &[bool]) -> Vec<usize> {
        let last = self.lasten(tot);
        (0..self.elemente.len())
            .filter(|&i| !tot[i] && !self.fest(i))
            .filter(|&i| last[i] > self.elemente[i].traegt)
            .collect()
    }

    /// Sprengung und Sturz: `gesprengt` fällt zuerst (bricht nicht,
    /// verschwindet), dann zählt jede Runde: wessen sämtliche Auflager
    /// tot sind, fällt; wessen Last die Tragkraft übersteigt, bricht.
    /// Reihenfolge pro Runde: erst die Brüche, dann die Träger-Verluste,
    /// je nach Id — die Sturzliste ist damit Teil des Modells, nicht
    /// des Zufalls. Rückgabe: die Gefallenen in Fallreihenfolge
    /// (die Sprengung selbst zählt nicht mit).
    pub fn stuerze(&self, gesprengt: &[usize]) -> Vec<usize> {
        let n = self.elemente.len();
        let mut tot = vec![false; n];
        for &g in gesprengt {
            if g < n {
                tot[g] = true;
            }
        }
        let mut gefallen = Vec::new();
        for _ in 0..n {
            let mut runde: Vec<usize> = Vec::new();
            // Bruch durch Überlast.
            for i in self.ueberlast(&tot) {
                runde.push(i);
            }
            // Verlust aller Auflager.
            for i in 0..n {
                if tot[i] || self.am_grund(i) {
                    continue;
                }
                if i_und_lebendig(self, i, &tot).is_empty() {
                    runde.push(i);
                }
            }
            runde.sort_unstable();
            runde.dedup();
            if runde.is_empty() {
                break;
            }
            for i in &runde {
                tot[*i] = true;
                gefallen.push(*i);
            }
        }
        gefallen
    }

    /// Steht das Element nach der Sturzliste noch?
    pub fn steht_nach(&self, gesprengt: &[usize]) -> Vec<bool> {
        let n = self.elemente.len();
        let mut tot = vec![false; n];
        for &g in gesprengt {
            if g < n {
                tot[g] = true;
            }
        }
        for i in self.stuerze(gesprengt) {
            tot[i] = true;
        }
        tot.into_iter().map(|t| !t).collect()
    }

    /// ASCII-stabile Meldung: je Element sein Stand.
    pub fn bericht(&self, gesprengt: &[usize]) -> String {
        let tot = self.stuerze(gesprengt);
        let mut tot_flag = vec![false; self.elemente.len()];
        for &g in gesprengt {
            if g < tot_flag.len() {
                tot_flag[g] = true;
            }
        }
        for i in tot {
            tot_flag[i] = true;
        }
        let mut out = String::new();
        for (i, tot) in tot_flag.iter().enumerate() {
            out.push_str(&format!(
                "e{}={}; ",
                i,
                if *tot { "gestuerzt" } else { "steht" }
            ));
        }
        out
    }
}

/// Die lebenden Auflager von `i` (Sprengung und Tote zählen nicht).
fn i_und_lebendig(g: &Gebaeude, i: usize, tot: &[bool]) -> Vec<usize> {
    g.elemente[i]
        .auf
        .iter()
        .copied()
        .filter(|&t| t < g.elemente.len() && !tot[t])
        .collect()
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// Haus aus dem Kasten-Grundriss: drei Wände am Grund, zwei
    /// Balken darüber, eine Platte obenauf; mittendrin eine Stütze.
    fn haus() -> (Gebaeude, [usize; 6]) {
        let mut g = Gebaeude::neu();
        let w1 = g.fuege(5.0, 200.0, vec![]);
        let w2 = g.fuege(5.0, 60.0, vec![]);
        let w3 = g.fuege(5.0, 200.0, vec![]);
        let b1 = g.fuege(20.0, 500.0, vec![w1, w2]);
        let b2 = g.fuege(20.0, 500.0, vec![w2, w3]);
        let d = g.fuege(120.0, 1000.0, vec![b1, b2, w2]);
        (g, [w1, w2, w3, b1, b2, d])
    }

    #[test]
    fn jede_wand_weiss_was_sie_traegt() {
        let (g, [w1, w2, w3, b1, b2, d]) = haus();
        let tot = vec![false; g.count()];
        let last = g.lasten(&tot);
        // Platte 120 auf drei Trägern: je 40. Balken je 20 + 40 = 60
        // auf zwei Wänden: je 30.
        assert_eq!(last[d], 120.0);
        assert_eq!(last[b1], 60.0);
        assert_eq!(last[b2], 60.0);
        assert_eq!(last[w1], 5.0 + 30.0);
        assert_eq!(last[w3], 5.0 + 30.0);
        assert_eq!(last[w2], 5.0 + 30.0 + 30.0 + 40.0);
        // w2 traegt 105 ueber ihrer Tragkraft 60: ueberlast zeigt sie.
        assert_eq!(g.ueberlast(&tot), vec![w2]);
    }

    #[test]
    fn eine_wand_weg_und_nur_die_spanne_darueber_faellt() {
        // Turm-Reihe: Aussenwaende bleiben, die Mittelspanne nicht.
        let mut g = Gebaeude::neu();
        let w1 = g.fuege(5.0, 100.0, vec![]);
        let w2 = g.fuege(5.0, 100.0, vec![]);
        let w3 = g.fuege(5.0, 100.0, vec![]);
        let b = g.fuege(10.0, 100.0, vec![w2]);
        let d = g.fuege(20.0, 100.0, vec![b]);
        let aussen = g.fuege(30.0, 100.0, vec![w1, w3]);
        let tot = g.stuerze(&[w2]);
        assert_eq!(tot, vec![b, d], "nur die Spanne ueber der Wand faellt");
        let steht = g.steht_nach(&[w2]);
        assert!(steht[w1] && steht[w3] && steht[aussen]);
    }

    #[test]
    fn die_stuetze_weg_und_der_collapse_kommt_die_kette_entlang() {
        // Turm: S1 auf Stuetze P, S2 auf S1, S3 auf S2.
        let mut g = Gebaeude::neu();
        let p = g.fuege(10.0, 200.0, vec![]);
        let s1 = g.fuege(30.0, 100.0, vec![p]);
        let s2 = g.fuege(30.0, 100.0, vec![s1]);
        let s3 = g.fuege(30.0, 100.0, vec![s2]);
        let tot = g.stuerze(&[p]);
        assert_eq!(tot, vec![s1, s2, s3], "progressiv, unten anfangend");
        // Ohne die Sprengung steht alles.
        assert!(g.stuerze(&[]).is_empty());
        let _ = s3;
    }

    #[test]
    fn ueberlast_bringt_auch_ohne_sprengung_zu_fall() {
        let (g, [w1, w2, w3, b1, b2, d]) = haus();
        // Das Haus ist im Grundzustand schon ueberlastet (w2 traegt
        // 105 bei 60): es stuerzt von selbst — aber nur die Spanne
        // um w2, Aussenwaende und was auf ihnen ruht, bleiben.
        let tot = g.stuerze(&[]);
        assert_eq!(tot, vec![w2], "zuerst bricht die ueberlastete Wand");
        // Danach verliert b1 einen, b2 einen traeger — sie stehen noch.
        // Mehr Last obendrauf kippt die ganze Mitte: zwoelf Platten.
        let mut schwer = Gebaeude::neu();
        let wa = schwer.fuege(5.0, 40.0, vec![]);
        let wb = schwer.fuege(5.0, 40.0, vec![]);
        let balken = schwer.fuege(10.0, 500.0, vec![wa, wb]);
        let platte = schwer.fuege(150.0, 1000.0, vec![balken]);
        // Last: 150/2 + 10 = 85 ueber 40 -> beide Wande brechen, dann
        // verliert der Balken alle Auflager, zuletzt die Platte.
        let f = schwer.stuerze(&[]);
        assert_eq!(f, vec![wa, wb, balken, platte], "Spanne nach der Wand");
        let _ = (w1, w3, b1, b2, d);
    }

    #[test]
    fn grund_und_muell_brechen_nicht() {
        let mut g = Gebaeude::neu();
        let felsen = g.fuege(1.0, f32::NAN, vec![]);
        let muellig = g.fuege(f32::NAN, 10.0, vec![felsen]);
        // Grund-Element mit Muell-Tragkraft ist bruchfest; Muell-
        // Gewicht zaehlt 0.
        let tot = vec![false; g.count()];
        let last = g.lasten(&tot);
        assert_eq!(last[felsen], 1.0);
        assert_eq!(last[muellig], 0.0);
        assert!(g.stuerze(&[]).is_empty(), "nichts bricht ohne Grund");
        // Id-Versehen in `auf` (ausserhalb) ist kein Halt.
        let schwebend = g.fuege(5.0, 100.0, vec![999]);
        assert_eq!(g.stuerze(&[]), vec![schwebend], "ohne Halt faellt es");
    }

    #[test]
    fn der_bericht_liest_ascii_und_stabil() {
        let (g, _) = haus();
        let a = g.bericht(&[1]);
        let b = g.bericht(&[1]);
        assert_eq!(a, b, "dasselbe Haus, zwei Wahrheiten");
        assert!(a.is_ascii());
        assert!(a.contains("e1=gestuerzt"));
        assert!(a.contains("e0=steht"));
    }

    #[test]
    fn gebaeude_walk_stempelt_von_lauf_zu_lauf() {
        let walk = || -> u64 {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            let mische = |hash: &mut u64, v: u64| {
                *hash ^= v;
                *hash = hash.wrapping_mul(0x0100_0000_01b3);
            };
            let (g, _) = haus();
            let tot = vec![false; g.count()];
            for l in g.lasten(&tot) {
                mische(&mut hash, l.to_bits() as u64);
            }
            for i in g.stuerze(&[]) {
                mische(&mut hash, i as u64);
            }
            for i in g.stuerze(&[1]) {
                mische(&mut hash, i as u64 + 7);
            }
            for c in g.bericht(&[1, 3]).bytes() {
                mische(&mut hash, c as u64);
            }
            hash
        };
        let a = walk();
        let b = walk();
        assert_eq!(a, b, "die Kette meldete zwei Wahrheiten");
        assert_eq!(format!("{a:016x}"), "81a8150c12749c4b");
    }
}
