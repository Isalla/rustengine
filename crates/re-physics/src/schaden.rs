//! Schaden als Zustand, nicht als Flag (M26, Kiste 1).
//!
//! Ein getroffener Körper ist nicht „heil / kaputt". Holz splintert,
//! Stein platzt ab, Metall verbeult und reißt, Glas bricht — und vor
//! dem Schrott kommt die Delle. Dieser Kern hält deshalb eine
//! **Schadens-Summe** und leitet daraus die Stufe ab; jeder Schlag
//! zählt, was er hinterlässt und was er durchlässt (der Rest ist der
//! Impuls, mit dem die Löser-Naht M22s Körper weiterwirft).
//!
//! Die Materialtabelle ist der Vertrag:
//!
//! * **Holz** — sammeltwillig, mittlere Schwellen: splitternd, dann
//!   brechend, dann Bruch;
//! * **Stein** — trägt mehr, bevor die erste Abplatzung kommt, aber
//!   danach schneller Riss;
//! * **Metall** — zäh: kleinste Wirkung pro Schlag, höchste
//!   Bruchschwelle; es verbeult früh und reißt spät;
//! * **Glas** — spröde: ein Schlag UNTER der Schwelle hinterlässt
//!   BITGENAU nichts (Scheiben sammeln keinen Urlaub), ein Schlag
//!   darüber bricht sofort.
//!
//! Reparatur senkt die Summe und damit die Stufe; bei sprödem Material
//! heißt Reparatur ehrlich Scheiben-Tausch (der Bruch wird mit dem
//! ersten Rest ausgelöscht). Alles ist reine `f32`-Grundarithmetik in
//! fester Reihenfolge — kein Zufall, keine Transzendente: gleicher
//! Schlag-Folge, gleiche Summe, gleiche Stufe, von Lauf zu Lauf
//! bitgleich (der Walk-Stempel unten nagelt das fest).
//!
//! Ehrliche Lücke dieses Schlags: die Tür fehlt noch — die Lesbarkeit
//! ist als `stufe_wort`/`bericht` vorbereitet, aber noch meldet kein
//! `schaden.*`-Werkzeug den Zustand in Editor und Agentin, und die
//! Same-gesteuerte Stückelung (Kiste 2) wohnt hier noch nicht.

/// Das Material eines Körpers — bestimmt Schwellen, Wirkung und
/// Sprödigkeit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Holz,
    Stein,
    Metall,
    Glas,
}

impl Material {
    /// Schwellen in Schaden-Einheiten: leicht, schwer, Bruch.
    #[inline]
    pub fn schwellen(self) -> (f32, f32, f32) {
        match self {
            Material::Holz => (0.25, 0.6, 1.0),
            Material::Stein => (0.35, 0.75, 1.2),
            Material::Metall => (0.2, 0.55, 1.4),
            Material::Glas => (0.1, 0.15, 0.2),
        }
    }

    /// Schaden-Einheiten pro Schlag-Einheit pro Kilogramm.
    #[inline]
    pub fn wirkung(self) -> f32 {
        match self {
            Material::Holz => 1.0,
            Material::Stein => 0.7,
            Material::Metall => 0.45,
            Material::Glas => 1.0,
        }
    }

    /// Sprödigkeit: ohne Sammlung, ein Schlag entscheidet.
    #[inline]
    pub fn sproede(self) -> bool {
        matches!(self, Material::Glas)
    }

    /// Anteil der Schlag-Energie, der im Schaden bleibt (der Rest wird
    /// als Impuls durchgelassen).
    #[inline]
    pub fn anteil(self) -> f32 {
        match self {
            Material::Holz => 0.4,
            Material::Stein => 0.5,
            Material::Metall => 0.25,
            Material::Glas => 0.1,
        }
    }

    /// Das Wort der Stufe in der Sprache dieses Materials.
    pub fn stufenwort(self, stufe: u32) -> &'static str {
        match (self, stufe) {
            (Material::Holz, 1) => "splitternd",
            (Material::Holz, 2) => "brechend",
            (Material::Stein, 1) => "abgeplatzt",
            (Material::Stein, 2) => "rissig",
            (Material::Metall, 1) => "verbeult",
            (Material::Metall, 2) => "gerissen",
            (_, 0) => "heil",
            (_, _) => "bruch",
        }
    }
}

/// Der Schadens-Zustand eines Körpers oder Körpersstücks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Schaden {
    pub material: Material,
    /// Masse in Kilogramm; `<= 0` oder Muell gilt als 1 (kein Sonderpfad).
    pub masse: f32,
    /// Angesammelte Schaden-Einheiten; bei sprödem Material stets 0
    /// bis zum Bruch.
    pub summe: f32,
    /// Stufe: 0 heil, 1 leicht, 2 schwer, 3 Bruch.
    pub stufe: u32,
    /// Gezaehlte Schlaege — türseitig lesbar, heilt nicht mit.
    pub schlaege: u32,
}

/// Was ein Schlag hinterlassen hat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Antwort {
    /// Stufe vor dem Schlag.
    pub vor: u32,
    /// Stufe nach dem Schlag.
    pub nach: u32,
    /// Im Schaden steckengebliebene Energie.
    pub schluckt: f32,
    /// Als Impuls durchgelassene Energie (für die Löser-Naht).
    pub durch: f32,
    /// Der Bruch ist in diesem Schlag passiert.
    pub gebricht: bool,
}

/// Stufe aus der Summe: wie viele Schwellen erreicht sind.
fn stufe_aus(material: Material, summe: f32) -> u32 {
    let (leicht, schwer, bruch) = material.schwellen();
    let mut s = 0u32;
    if summe >= leicht {
        s += 1;
    }
    if summe >= schwer {
        s += 1;
    }
    if summe >= bruch {
        s += 1;
    }
    s
}

impl Schaden {
    pub fn neu(material: Material, masse: f32) -> Self {
        Self {
            material,
            masse,
            summe: 0.0,
            stufe: 0,
            schlaege: 0,
        }
    }

    /// Die wirksame Masse: Muell und Null werden zu 1, nicht zu NaN.
    #[inline]
    fn tragende_masse(&self) -> f32 {
        if self.masse.is_finite() && self.masse > 0.0 {
            self.masse
        } else {
            1.0
        }
    }

    /// Der Schlag: `energie` ist die aufgenommene kinetische Energie
    /// (Joule). Nicht endliche oder nicht positive Energie ist kein
    /// Schlag — sie rührt nichts an.
    pub fn schlage(&mut self, energie: f32) -> Antwort {
        let e = if energie.is_finite() && energie > 0.0 {
            energie
        } else {
            0.0
        };
        let vor = self.stufe;
        if e == 0.0 {
            return Antwort {
                vor,
                nach: vor,
                schluckt: 0.0,
                durch: 0.0,
                gebricht: false,
            };
        }
        self.schlaege += 1;
        if self.stufe == 3 {
            // Already broken: nothing left to damage, all through.
            return Antwort {
                vor,
                nach: 3,
                schluckt: 0.0,
                durch: e,
                gebricht: false,
            };
        }
        let vorschlag = e * self.material.wirkung() / self.tragende_masse();
        let mut schluckt = 0.0f32;
        let gebricht;
        if self.material.sproede() {
            // Glas sammelt nicht: eine Schwelle, kein Urlaub.
            gebricht = vorschlag >= self.material.schwellen().2;
            if gebricht {
                self.stufe = 3;
                schluckt = e * self.material.anteil();
            }
        } else {
            self.summe += vorschlag;
            self.stufe = stufe_aus(self.material, self.summe);
            gebricht = self.stufe == 3 && vor < 3;
            schluckt = e * self.material.anteil();
        }
        Antwort {
            vor,
            nach: self.stufe,
            schluckt,
            durch: e - schluckt,
            gebricht,
        }
    }

    /// Reparatur: senkt die Summe um `menge` und damit die Stufe. Bei
    /// sprödem Material ist jede Reparatur ein Tausch — der Bruch geht
    /// mit dem ersten Rest weg. Rückgabe: tatsächlich entfernte
    /// Schaden-Einheiten.
    pub fn repariere(&mut self, menge: f32) -> f32 {
        let m = if menge.is_finite() && menge > 0.0 {
            menge
        } else {
            0.0
        };
        if m == 0.0 {
            return 0.0;
        }
        if self.material.sproede() {
            let alt = if self.stufe == 3 { 1.0 } else { 0.0 };
            self.stufe = 0;
            self.summe = 0.0;
            return alt;
        }
        let vorher = self.summe;
        self.summe -= m;
        if self.summe < 0.0 {
            self.summe = 0.0;
        }
        self.stufe = stufe_aus(self.material, self.summe);
        vorher - self.summe
    }

    /// Lesbarer Zustand für Türen und Konsole: Material plus Stufe.
    pub fn stufe_wort(&self) -> &'static str {
        self.material.stufenwort(self.stufe)
    }

    /// Vollständiger Bericht für Tool-Antworten (allociert bewusst
    /// nicht im Physik-Takt, nur an der Tür).
    pub fn bericht(&self) -> String {
        format!(
            "{}: stufe {} ({}) summe {:.4} schlaege {}",
            material_name(self.material),
            self.stufe,
            self.stufe_wort(),
            self.summe,
            self.schlaege
        )
    }
}

/// ASCII-Materialname für Berichte (Türen melden keine Fremdschrift).
pub fn material_name(material: Material) -> &'static str {
    match material {
        Material::Holz => "holz",
        Material::Stein => "stein",
        Material::Metall => "metall",
        Material::Glas => "glas",
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gleichschlag_antwortet_jedes_material_anders() {
        let e = 0.5f32;
        let ant = |m: Material| {
            let mut s = Schaden::neu(m, 1.0);
            let a = s.schlage(e);
            (s.stufe, a.nach, s.summe)
        };
        let holz = ant(Material::Holz);
        let stein = ant(Material::Stein);
        let metall = ant(Material::Metall);
        let glas = ant(Material::Glas);
        // Holz: 0,5 Einheiten — ueber der leichten, unter der schweren
        // Schwelle: splitternd.
        assert_eq!(holz.0, 1, "holz {holz:?}");
        // Stein traegt mehr: 0,35 Einheiten wirken — genau die leichte
        // Schwelle, also knapp abgeplatzt, aber weniger Summe als Holz.
        assert_eq!(stein.0, 1, "stein {stein:?}");
        assert!(stein.2 < holz.2, "stein muss weniger annehmen");
        // Metall: zaeh — deutlich weniger Summe als Holz, aber die
        // leichte Schwelle (0,2) ist mit 0,225 gerade erreicht.
        assert!(metall.2 < stein.2, "metall {metall:?} vs stein {stein:?}");
        assert_eq!(metall.0, 1);
        // Glas: spröde — 0,5 wirkt wie 0,5 und ueberschreitet 0,2:
        // sofortiger Bruch, Summe bleibt null.
        assert_eq!(glas.0, 3, "glas {glas:?}");
        assert_eq!(glas.2, 0.0);
        // Stufen-Woerter sprechen die Sprache des Materials.
        assert_eq!(Material::Holz.stufenwort(1), "splitternd");
        assert_eq!(Material::Stein.stufenwort(2), "rissig");
        assert_eq!(Material::Metall.stufenwort(1), "verbeult");
        assert_eq!(Material::Glas.stufenwort(3), "bruch");
    }

    #[test]
    fn holz_sammelt_stufenweise_vor_dem_schrott() {
        let mut s = Schaden::neu(Material::Holz, 1.0);
        let spur: Vec<u32> = (0..9).map(|_| s.schlage(0.15).nach).collect();
        // 9 x 0,15 = 1,35 Einheiten — die Stufen steigen 0,1,1,2,2,2,3…
        // und ueberspringen nichts: vor dem Schrott steht die Delle.
        assert_eq!(spur, vec![0, 1, 1, 2, 2, 2, 3, 3, 3], "spur {spur:?}");
        let monoton = spur.windows(2).all(|f| f[1] >= f[0]);
        assert!(monoton, "Stufe darf nicht zurückfallen");
        assert_eq!(s.schlaege, 9);
    }

    #[test]
    fn glas_sammelt_nicht_und_bricht_auf_einen_schlag() {
        let mut s = Schaden::neu(Material::Glas, 1.0);
        // Unter der Schwelle: kein Urlaub — Stufen und Summe bleiben
        // bitgenau null, nur der Zaehler zaehlt.
        for _ in 0..20 {
            let a = s.schlage(0.1);
            assert_eq!((a.nach, a.schluckt), (0, 0.0));
        }
        assert_eq!(s.summe, 0.0);
        assert_eq!(s.stufe, 0);
        assert_eq!(s.schlaege, 20);
        // Ueberschwelle: ein Schlag, Bruch.
        let a = s.schlage(0.25);
        assert!(a.gebricht);
        assert_eq!(a.nach, 3);
        // Und danach geht alle Energie durch — nichts schluckt mehr.
        let b = s.schlage(0.25);
        assert_eq!(b.schluckt, 0.0);
        assert_eq!(b.durch, 0.25);
        assert!(!b.gebricht);
    }

    #[test]
    fn schwere_schlaege_duerfen_ueberspringen_und_zerstoeren() {
        // Ein Kanonenklotz auf Holz darf direkt durchbrechen — die
        // Stufe folgt der Summe, nicht der Höflichkeit.
        let mut s = Schaden::neu(Material::Holz, 1.0);
        let a = s.schlage(5.0);
        assert_eq!(a.nach, 3);
        assert_eq!(s.stufe_wort(), "bruch");
        // Masse maechtet: derselbe Schlag durch 25 Kilo bleibt unter
        // der ersten Schwelle.
        let mut schwer = Schaden::neu(Material::Holz, 25.0);
        assert_eq!(schwer.schlage(5.0).nach, 0);
        assert!(schwer.summe < 0.25, "masse muss dämpfen: {}", schwer.summe);
    }

    #[test]
    fn energie_teilt_sich_in_schlucken_und_durchgang() {
        for m in [Material::Holz, Material::Stein, Material::Metall] {
            let mut s = Schaden::neu(m, 2.0);
            let a = s.schlage(3.0);
            let anteil = m.anteil();
            assert!(a.schluckt > 0.0 && a.schluckt < 3.0, "{m:?} {a:?}");
            assert!((a.schluckt + a.durch - 3.0).abs() <= 3e-6, "{m:?} {a:?}");
            assert!((a.schluckt - 3.0 * anteil).abs() <= 1e-6);
            assert_eq!(a.durch, 3.0 - a.schluckt);
        }
    }

    #[test]
    fn reparatur_senkt_stufen_und_kehrt_bitgenau_zur_heit() {
        let mut s = Schaden::neu(Material::Stein, 1.0);
        for _ in 0..3 {
            s.schlage(0.4);
        }
        assert_eq!(s.stufe, 2, "summe {} sollte schwer sein", s.summe);
        let vorher = s.summe;
        let tat = s.repariere(0.3);
        assert!((tat - 0.3).abs() < 1e-6, "entfernt {tat}");
        assert_eq!(s.stufe, 1);
        assert!((s.summe - (vorher - 0.3)).abs() < 1e-6);
        // Ueberschuessige Reparatur: nichts Unter Null, Stufe heil.
        let tat2 = s.repariere(99.0);
        assert!(tat2 > 0.0 && tat2 <= vorher);
        assert_eq!(s.summe, 0.0);
        assert_eq!(s.stufe, 0);
        // Bitgenau wie ein frischer Zustand (nur der Zaehler bleibt).
        let frisch = Schaden::neu(Material::Stein, 1.0);
        assert_eq!(frisch.summe.to_bits(), s.summe.to_bits());
        assert_eq!(frisch.stufe, s.stufe);
        // Glas: Reparatur heisst Tausch.
        let mut g = Schaden::neu(Material::Glas, 1.0);
        assert_eq!(g.schlage(0.5).nach, 3);
        assert_eq!(g.repariere(0.001), 1.0);
        assert_eq!((g.stufe, g.summe), (0, 0.0));
    }

    #[test]
    fn muell_rihrt_nichts_an() {
        let mut s = Schaden::neu(Material::Holz, f32::NAN);
        for e in [f32::NAN, -1.0, 0.0, f32::INFINITY] {
            let a = s.schlage(e);
            assert_eq!(a.nach, 0, "energie {e} verbiegt die Stufe");
            assert_eq!(a.schluckt, 0.0);
            assert_eq!(a.durch, 0.0);
        }
        assert_eq!(s.summe, 0.0);
        assert_eq!(s.schlaege, 0);
        // Muell-Masse rechnet wie Masse 1.
        let a = s.schlage(0.3);
        assert_eq!(a.nach, 1);
        assert!((s.summe - 0.3).abs() < 1e-6, "summe {}", s.summe);
        // Muell-Reparatur ist keine Reparatur.
        let vorher = s.summe;
        for m in [f32::NAN, -2.0, 0.0] {
            assert_eq!(s.repariere(m), 0.0);
        }
        assert_eq!(s.summe, vorher);
    }

    #[test]
    fn bericht_und_wort_sind_ascii_und_stabil() {
        let mut s = Schaden::neu(Material::Metall, 1.0);
        s.schlage(0.5);
        let t = s.bericht();
        assert!(t.starts_with("metall: stufe"), "{t}");
        assert!(t.is_ascii(), "bericht verlaesst ASCII: {t}");
        assert_eq!(s.stufe_wort(), "verbeult");
        // Zweiter Bericht derselben Lage: wortgleich.
        assert_eq!(t, s.bericht());
    }

    #[test]
    fn schaden_walk_stempelt_von_lauf_zu_lauf() {
        // FNV ueber eine feste Schlag-Folge durch alle vier Materialien:
        // von Lauf zu Lauf bitgleich, weil reine Arithmetik.
        let walk = || -> u64 {
            let materialien = [
                Material::Holz,
                Material::Stein,
                Material::Metall,
                Material::Glas,
            ];
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for (mi, m) in materialien.iter().enumerate() {
                let mut s = Schaden::neu(*m, 1.0 + mi as f32);
                for i in 0..24u32 {
                    let e = ((i * 7) % 13) as f32 * 0.11 + 0.03;
                    let a = s.schlage(e);
                    if i % 9 == 8 {
                        s.repariere(0.2);
                    }
                    for v in [
                        s.summe.to_bits() as u64,
                        s.stufe as u64,
                        a.nach as u64,
                        a.schluckt.to_bits() as u64,
                    ] {
                        hash ^= v;
                        hash = hash.wrapping_mul(0x0100_0000_01b3);
                    }
                }
            }
            hash
        };
        let a = walk();
        let b = walk();
        assert_eq!(a, b, "die Kette meldete zwei Wahrheiten");
        assert_eq!(format!("{a:016x}"), "cae311f1f008bd24");
    }
}
