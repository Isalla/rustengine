//! Raumklang: Hall-Zonen, Verdeckung und Tauch-Mix (M25, erster Schlag).
//!
//! Die Weiche steht schon: [`crate::immersive::route_reverb`] entscheidet
//! über EAX-Senke oder offene Kette, und der Bus-Graph teilt Hall an.
//! Was fehlte, ist die Frage, WO das Ohr steckt: Eine Höhle und ein
//! Feld dürfen nicht gleich klingen, nur weil der Setzer Glück hatte —
//! die Geometrie muss es sagen. Und geht das Ohr unter Wasser, klingt
//! dieselbe Welt sofort anders: bedämpft, mit mehr Hall-Anteil, weil
//! die Wasseroberfläche zurückwirft.
//!
//! Dieser Kern ist reine Entscheidung aus Geometrie plus ein kleiner
//! Zustandsfilter — kein Mixer-Eingriff, keine Tür:
//!
//! * [`KlangZone`] — ein Hall-Feld (Ort, Radius, Preset, Anteil):
//!   [`zone_at`] wählt die Zone, die das Ohr trägt (erste Trefferstelle
//!   in Listenreihenfolge — kein Raten, keine Autor-Wahl);
//! * [`Wand`] und [`deckung`] — Verdeckung durch Scheiben (die runde
//!   Grundform von Hügel, Fels, Haus): Schneidet die Sehne Hörer→Quelle
//!   eine Scheibe, wird das direkte Signal nach der Sehnenlänge durch
//!   die Wand gedämpft (`1/(1 + lane·dichte)`, rationale Dämpfung statt
//!   `exp`) und die Höhe stärker als die Tiefe (Beugung am Rand lässt
//!   gerade das Hohe durch). Freie Sicht liefert bitgenau die Eins —
//!   jeder bisherige Pfad bleibt, wie er war;
//! * [`tauch_mix`] — der Sprung unter Wasser in Abhängigkeit von der
//!   Tiefe: Pegel sinkt, der Tiefpass-Pol wird träge, der Hall-Anteil
//!   steigt; bei Tiefe 0 stehen die Luftwerte bitgenau da;
//! * [`Klanglage`] — das Bündel, das der Verbraucher anfasst: `rt60`
//!   über `open_rt60` (also direkt durch [`crate::immersive::route_reverb`]
//!   schleifbar), trockener Gain, Hall-Anteil, Dämpfungs-Pol;
//! * [`Daempfer`] — der zugehörige Ein-Pole-Tiefpass im Sample-Pfad
//!   (`y += pol·(x−y)`), Pol 1 lässt das Sample bitgenau durch (die
//!   Verzweigung ist der Vertrag, nicht die Arithmetik).
//!
//! Determinismus: Haus-Arithmetik — `+ - * /`, Vergleich, `sqrt`,
//! `clamp`; keine Transzendenten, kein `pow`. Alle Entscheidungen sind
//! reine Funktionen ihrer Eingaben, von Lauf zu Lauf bitgleich; der
//! Zähler-Stempel unten nagelt einen ganzen Entscheidungs-Walk fest.

use crate::immersive::{open_rt60, EaxPreset};

/// Eine Hall-Zone: ein kreisförmiges Feld mit Preset und Anteil.
/// Der Anteil (`0..=1`) sagt, wie viel vom Bus-Signal in den Hall
/// geht — die Zone allein bestimmt ihn, nicht der Zufall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KlangZone {
    pub pos: [f32; 2],
    pub radius: f32,
    pub preset: EaxPreset,
    pub anteil: f32,
}

impl KlangZone {
    /// Trägt diese Zone das Ohr? Quadratischer Vergleich — keine Wurzel,
    /// bitfest. Radius `<= 0` trägt nie.
    #[inline]
    pub fn traegt(&self, pos: [f32; 2]) -> bool {
        if self.radius <= 0.0 {
            return false;
        }
        let dx = pos[0] - self.pos[0];
        let dy = pos[1] - self.pos[1];
        dx * dx + dy * dy <= self.radius * self.radius
    }
}

/// Die Zone, die das Ohr trägt: die ERSTE Trefferstelle in
/// Listenreihenfolge (Überlappung entscheidet die Liste, nicht die
/// Laufzeit-Reihenfolge innerer Mappen).
pub fn zone_at(zonen: &[KlangZone], pos: [f32; 2]) -> Option<usize> {
    zonen.iter().position(|z| z.traegt(pos))
}

/// Eine Verdeckungs-Scheibe (Wand, Fels, Haus): Ort, Radius, Dichte.
/// Die Dichte (`>= 0`) ist das Material — 0 dämpft nichts, 1 ist
/// luftdichte Wand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wand {
    pub pos: [f32; 2],
    pub radius: f32,
    pub dichte: f32,
}

/// Was eine Wand zwischen Hörer und Quelle anrichtet. Freie Sicht:
/// alles bitgenau die Eins, `sehn` null, nicht blockiert.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bedeckung {
    /// Die Sehne schneidet mindestens eine Scheibe.
    pub blockiert: bool,
    /// Aufsummierte Sehnenlänge durch Material (metrisch).
    pub sehn: f32,
    /// Gain des DIREKTEN Signals (Höhe durchgelassen).
    pub direktes: f32,
    /// Gain des HOHEN Anteils — stärker bedämpft als `direktes`
    /// (Beugung am Rand lässt Tiefe eher durch).
    pub hf: f32,
}

/// Verdeckung durch eine Scheibe: Abstand des Scheibenmittelpunkts
/// zur Sehne Hörer→Quelle (Fußpunkt-Parameter geklemmt), dann die
/// Sehne durch die Kreisscheibe. Kein Schnitt: unverändert.
fn bedeckung_einer(wand: &Wand, hoerer: [f32; 2], quelle: [f32; 2]) -> (f32, bool) {
    if wand.radius <= 0.0 || wand.dichte <= 0.0 {
        return (0.0, false);
    }
    let sx = quelle[0] - hoerer[0];
    let sy = quelle[1] - hoerer[1];
    let l2 = sx * sx + sy * sy;
    if l2 <= 0.0 {
        return (0.0, false);
    }
    let t =
        (((wand.pos[0] - hoerer[0]) * sx + (wand.pos[1] - hoerer[1]) * sy) / l2).clamp(0.0, 1.0);
    let px = hoerer[0] + sx * t - wand.pos[0];
    let py = hoerer[1] + sy * t - wand.pos[1];
    let q2 = px * px + py * py;
    let r2 = wand.radius * wand.radius;
    // Echter Schnitt nur bei vergleichbarem Abstand (NaN-Geometrie
    // gilt als keine Beruehrung, nicht als Treffer).
    if q2.partial_cmp(&r2) != Some(core::cmp::Ordering::Less) {
        return (0.0, false);
    }
    // Sehne durch die Scheibe: volle Kreissehne `2·sqrt(r²−q²)`.
    (2.0 * (r2 - q2).sqrt(), true)
}

/// Verdeckung durch alle Wände: Sehnenlängen summieren, die Dichte
/// der schwersten Wand zählt nicht doppelt — jede Scheibe dämpft für
/// sich, das Produkt der rationalen Gewinne ist die Kette.
pub fn deckung(waende: &[Wand], hoerer: [f32; 2], quelle: [f32; 2]) -> Bedeckung {
    let mut b = Bedeckung {
        blockiert: false,
        sehn: 0.0,
        direktes: 1.0,
        hf: 1.0,
    };
    for w in waende {
        let (lane, traf) = bedeckung_einer(w, hoerer, quelle);
        if !traf {
            continue;
        }
        b.blockiert = true;
        b.sehn += lane;
        let x = lane * w.dichte;
        b.direktes *= 1.0 / (1.0 + x);
        // Höhe wird dreimal so hart genommen wie der Gesamtanteil.
        b.hf *= 1.0 / (1.0 + 3.0 * x);
    }
    b
}

/// Der Tauch-Mix: was mit der Welt passiert, wenn das Ohr unter
/// Wasser geht. Bei Tiefe 0 exakt die Luftwerte.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TauchMix {
    /// Pegel des Trockenen unter Wasser (`<= 1`).
    pub pegel: f32,
    /// Pol des Dämpfers (`1` = ungedämpft durch, `-> 0` = matt).
    pub pol: f32,
    /// Multiplikator des Hall-Anteils (`>= 1`, Oberfläche wirft zurück).
    pub nass: f32,
}

/// Tiefe in Metern, nicht-negativ genommen (negative Tiefe ist kein
/// Zustand, sondern ein Fehler des Aufrufers — geklemmt statt geraten).
pub fn tauch_mix(tiefe: f32) -> TauchMix {
    let t = if tiefe.is_finite() {
        tiefe.max(0.0)
    } else {
        0.0
    };
    TauchMix {
        // Pegel fällt rational mit der Tiefe (Hörens-Sage über
        // Knochenleitung: nicht dramatisch, aber messbar).
        pegel: 1.0 / (1.0 + 0.15 * t),
        // Höhe stirbt zuerst: der Eine-Pole-Pol wird mit der Tiefe träge.
        pol: 1.0 / (1.0 + 1.5 * t),
        // Die Wasseroberfläche wirft zurück: Hall-Anteil steigt, gesättigt.
        nass: 1.0 + t / (1.0 + t),
    }
}

/// Die Klang-Lage: das gebündelte Ergebnis, das ein Verbraucher
/// anfasst — Hallzeit, trockener Gain, Hall-Anteil, Dämpfungs-Pol.
/// `rt60` kommt über `open_rt60`, passt also unmittelbar durch
/// [`crate::immersive::route_reverb`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Klanglage {
    /// Getragene Zone (`None` = Freiland, kein Zonen-Hall).
    pub zone: Option<usize>,
    /// Nachhallzeit der Lage (`0` = trocken).
    pub rt60: f32,
    /// Hall-Anteil der Lage (Zone × Tauch-Boost).
    pub anteil: f32,
    /// Gain des direkten Signals (Entfernung bleibt beim Verbraucher).
    pub direktes: f32,
    /// Gain des hohen Anteils.
    pub hf: f32,
    /// Pol des Dämpfers (`1` = keiner).
    pub pol: f32,
    /// Blockiert mindestens eine Wand die Sicht?
    pub blockiert: bool,
}

/// Die Lage am Ohr: Zone (falls tragend), Verdeckung, Tauch-Mix.
/// Reihenfolge der Multiplikation fest: Zone liefert Preset und
/// Anteil, der Tauch-Mix hebt den Anteil und dämpft das Trockene,
/// die Wand dämpft darüber das Direkte.
pub fn lage(
    zonen: &[KlangZone],
    waende: &[Wand],
    hoerer: [f32; 2],
    quelle: [f32; 2],
    tiefe: f32,
) -> Klanglage {
    let z = zone_at(zonen, hoerer);
    let bed = deckung(waende, hoerer, quelle);
    let tauch = tauch_mix(tiefe);
    match z {
        Some(i) => Klanglage {
            zone: Some(i),
            rt60: open_rt60(&zonen[i].preset),
            anteil: (zonen[i].anteil * tauch.nass).min(1.0),
            direktes: bed.direktes * tauch.pegel,
            hf: bed.hf * tauch.pegel,
            pol: tauch.pol,
            blockiert: bed.blockiert,
        },
        None => Klanglage {
            zone: None,
            rt60: 0.0,
            // Freiland ohne Zone: nur der Tauch-Hall der Oberfläche
            // (aus dem Nichts wird kein Preset).
            anteil: 0.0,
            direktes: bed.direktes * tauch.pegel,
            hf: bed.hf * tauch.pegel,
            pol: tauch.pol,
            blockiert: bed.blockiert,
        },
    }
}

/// Der Eine-Pole-Tiefpass im Sample-Pfad: `y += pol·(x−y)`.
/// Pol 1 lässt jedes Sample bitgenau durch — die Verzweigung ist der
/// Vertrag, weil `y + (x − y)` rechnerisch nicht auf `x` zurückkommt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Daempfer {
    pub zustand: f32,
    pub pol: f32,
}

impl Daempfer {
    pub fn neu(pol: f32) -> Self {
        Self {
            zustand: 0.0,
            pol: pol.clamp(0.0, 1.0),
        }
    }

    /// Ein Sample; bei Pol 1 bitgenau das Eingangs-Sample.
    #[inline]
    pub fn sample(&mut self, x: f32) -> f32 {
        if self.pol >= 1.0 {
            return x;
        }
        self.zustand += self.pol * (x - self.zustand);
        self.zustand
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::immersive::{route_reverb, ReverbRoute, SinkCaps};
    use crate::reverb::Reverb;

    fn hoehle() -> KlangZone {
        KlangZone {
            pos: [0.0, 0.0],
            radius: 8.0,
            preset: EaxPreset::HALLE,
            anteil: 0.45,
        }
    }

    #[test]
    fn zone_traegt_nach_geometrie_erste_trefferstelle() {
        let zonen = [
            KlangZone {
                pos: [0.0, 0.0],
                radius: 1.0,
                preset: EaxPreset::KABINE,
                anteil: 0.2,
            },
            hoehle(),
        ];
        // Freiland: keine Zone, kein Raten.
        assert_eq!(zone_at(&zonen, [50.0, 50.0]), None);
        // Beide tragen: die erste Stelle der Liste entscheidet.
        assert_eq!(zone_at(&zonen, [0.5, 0.0]), Some(0));
        assert_eq!(zone_at(&zonen, [3.0, 0.0]), Some(1));
        // Rand exakt dabei, Radius 0 traegt nie.
        let exakt = KlangZone {
            pos: [0.0, 0.0],
            radius: 8.0,
            preset: EaxPreset::KAMMER,
            anteil: 0.0,
        };
        assert!(exakt.traegt([0.0, 8.0]));
        assert!(exakt.traegt([8.0, 0.0]));
        assert!(!exakt.traegt([0.0, 8.0001]));
        let tot = KlangZone {
            radius: 0.0,
            ..hoehle()
        };
        assert!(!tot.traegt([0.0, 0.0]));
    }

    #[test]
    fn hoehle_und_feld_klingen_verschieden_ohne_autor_glueck() {
        // Dieselbe Welt, dieselbe Quelle: nur die OHR-STELLE entscheidet.
        let zonen = [hoehle()];
        let in_der_hoehle = lage(&zonen, &[], [1.0, 1.0], [4.0, 0.0], 0.0);
        let aufs_feld = lage(&zonen, &[], [50.0, 50.0], [4.0, 0.0], 0.0);
        assert_eq!(aufs_feld.zone, None);
        assert_eq!(aufs_feld.rt60, 0.0);
        assert_eq!(aufs_feld.anteil, 0.0);
        assert!(in_der_hoehle.zone == Some(0));
        assert!(
            in_der_hoehle.rt60 > 3.0,
            "Höhl-Hall zu kurz: {}",
            in_der_hoehle.rt60
        );
        assert!(in_der_hoehle.anteil > 0.0);
        // Und der Nachhall BEWEIST es: derselbe Impuls, zwei Hallzeiten.
        // Nach 8 000 Frames Warmfahren (die erste Rückwurf-Runde ist in
        // beiden gleich) wirft die Höhle in den folgenden 12 000 Frames
        // noch, das Feld ist verhallt.
        let schwanz = |rt60: f32| -> f32 {
            let mut rv = Reverb::new(48000, rt60.max(0.05));
            rv.process(1.0);
            for _ in 0..8000 {
                rv.tick_silence();
            }
            let mut sum = 0.0f32;
            for _ in 0..12000 {
                let (l, r) = rv.tick_silence();
                sum += l.abs() + r.abs();
            }
            sum
        };
        let h = schwanz(in_der_hoehle.rt60);
        let f = schwanz(aufs_feld.rt60);
        assert!(h > f * 10.0, "Höhle {h} vs Feld {f} — kein Unterschied");
    }

    #[test]
    fn deckung_laesst_freie_sicht_bitgenau_ruhen() {
        let waende = [Wand {
            pos: [0.0, 0.0],
            radius: 2.0,
            dichte: 1.0,
        }];
        // Volle Sehne durch die Mitte: direktes 1/(1+4), hf 1/(1+12).
        let b = deckung(&waende, [0.0, -10.0], [0.0, 10.0]);
        assert!(b.blockiert);
        assert!((b.sehn - 4.0).abs() < 1e-4, "Sehne {}", b.sehn);
        assert!((b.direktes - 0.2).abs() < 1e-5, "direktes {}", b.direktes);
        assert!((b.hf - 1.0 / 13.0).abs() < 1e-5, "hf {}", b.hf);
        // Daneben: freie Sicht — die Einsen stehen bitgenau.
        let frei = deckung(&waende, [8.0, -10.0], [8.0, 10.0]);
        assert!(!frei.blockiert);
        assert_eq!(frei.sehn, 0.0);
        assert_eq!(frei.direktes, 1.0);
        assert_eq!(frei.hf, 1.0);
        // Tangente knapp ausserhalb: kein Schnitt, keine Dampfung.
        let knapp = deckung(&waende, [2.0 + 1e-6, -10.0], [2.0 + 1e-6, 10.0]);
        assert!(!knapp.blockiert, "Schweif-Streifen blockiert");
        assert_eq!(knapp.direktes, 1.0);
    }

    #[test]
    fn mehrere_waende_ketten_sich_und_hoeren_nicht_auf() {
        let w = Wand {
            pos: [0.0, 0.0],
            radius: 1.0,
            dichte: 1.0,
        };
        let wandern = [w, w, w];
        let einfach = deckung(&[w], [-5.0, 0.0], [5.0, 0.0]);
        let dreifach = deckung(&wandern, [-5.0, 0.0], [5.0, 0.0]);
        assert!(dreifach.direktes < einfach.direktes);
        assert!(dreifach.direktes > 0.0, "Kette darf nicht auf null fallen");
        assert!(dreifach.hf < dreifach.direktes);
    }

    #[test]
    fn tauch_mix_beginnt_bei_der_luft_und_wird_matt() {
        let luft = tauch_mix(0.0);
        assert_eq!(luft.pegel, 1.0);
        assert_eq!(luft.pol, 1.0);
        assert_eq!(luft.nass, 1.0);
        // Müll-Tiefe (NaN, negativ) ist kein Sonderpfad: Luft.
        assert_eq!(tauch_mix(f32::NAN), luft);
        assert_eq!(tauch_mix(-3.0), luft);
        let tief = tauch_mix(2.0);
        assert!(tief.pegel < 1.0 && tief.pegel > 0.5);
        assert!(tief.pol < 0.3 && tief.pol > 0.0);
        assert!(tief.nass > 1.0 && tief.nass < 2.0);
        // Monotonie: tiefer = immer matter und nasser.
        for (a, b) in [(0.5f32, 1.0), (1.0, 3.0), (3.0, 9.0)] {
            let x = tauch_mix(a);
            let y = tauch_mix(b);
            assert!(y.pegel < x.pegel && y.pol < x.pol && y.nass > x.nass);
        }
    }

    #[test]
    fn tauch_lage_hebt_hall_und_daempft_trocken() {
        let zonen = [hoehle()];
        let luft = lage(&zonen, &[], [0.0, 0.0], [3.0, 0.0], 0.0);
        let unter = lage(&zonen, &[], [0.0, 0.0], [3.0, 0.0], 2.0);
        assert_eq!(unter.zone, luft.zone);
        assert!(
            unter.anteil > luft.anteil,
            "unter Wasser muss der Hall steigen"
        );
        assert!(unter.direktes < luft.direktes, "und das Trockene fallen");
        assert!(unter.pol < luft.pol);
        // Zone plus Wand plus Tauchgang: alles wirkt zusammen.
        let waende = [Wand {
            pos: [1.5, 0.0],
            radius: 0.8,
            dichte: 1.0,
        }];
        let zu = lage(&zonen, &waende, [0.0, 0.0], [3.0, 0.0], 1.0);
        assert!(zu.blockiert);
        assert!(zu.direktes < unter.direktes);
    }

    #[test]
    fn daempfer_laesst_bei_pol_eins_bitgenau_durch() {
        let signal: Vec<f32> = (0..64).map(|i| (i % 7) as f32 * 0.25 - 1.0).collect();
        let mut offen = Daempfer::neu(1.0);
        for x in &signal {
            assert_eq!(offen.sample(*x), *x);
        }
        // Stille gegen einen vollen Zustand: 0.75 + 0,5·(0−0.75) = 0.375,
        // exakt in der Dualdarstellung — und der nächste Zug 0.1875.
        let mut m2 = Daempfer {
            zustand: 0.75,
            pol: 0.5,
        };
        assert_eq!(m2.sample(0.0), 0.375);
        assert_eq!(m2.sample(0.0), 0.1875);
        assert_eq!(m2.zustand, 0.1875);
        // Hohe Saege wird matter als tiefe: das Nulldurchgangs-Maß.
        let zaehler = |periode: u32| -> f32 {
            let mut d = Daempfer::neu(0.5);
            let mut flips = 0.0f32;
            let mut energie = 0.0f32;
            let mut vorige = 0.0f32;
            for i in 0..2048u32 {
                let x = ((i % periode) as f32) / (periode as f32 * 0.5) - 1.0;
                let y = d.sample(x);
                if y * vorige < 0.0 {
                    flips += 1.0;
                }
                energie += y * y;
                vorige = y;
            }
            flips / energie.max(1e-9)
        };
        assert!(zaehler(16) > zaehler(256) * 4.0, "Höhen-Trennung fehlt");
    }

    #[test]
    fn weiche_reicht_die_zonenzeit_an_route_reverb() {
        // Die Naht zu M8: eine Lage speist die Hall-Weiche unverändert.
        let zonen = [hoehle()];
        let l = lage(&zonen, &[], [0.0, 0.0], [3.0, 0.0], 0.0);
        let preset = zonen[l.zone.unwrap()].preset;
        assert_eq!(
            route_reverb(
                &SinkCaps {
                    eax: true,
                    ..Default::default()
                },
                &preset
            ),
            ReverbRoute::EaxSink(preset)
        );
        assert_eq!(
            route_reverb(&SinkCaps::default(), &preset),
            ReverbRoute::OpenChain { rt60: l.rt60 }
        );
    }

    #[test]
    fn entscheidungs_walk_stempelt_von_lauf_zu_lauf() {
        // FNV über die Bits einer kompletten Geometrie-Wanderung:
        // Zone, Verdeckung, Tauchgang — von Lauf zu Lauf bitgleich.
        let zonen = [
            KlangZone {
                pos: [0.0, 0.0],
                radius: 6.0,
                preset: EaxPreset::HALLE,
                anteil: 0.5,
            },
            KlangZone {
                pos: [20.0, 0.0],
                radius: 4.0,
                preset: EaxPreset::KAMMER,
                anteil: 0.25,
            },
        ];
        let waende = [
            Wand {
                pos: [3.0, 0.0],
                radius: 1.5,
                dichte: 1.0,
            },
            Wand {
                pos: [10.0, -2.0],
                radius: 2.0,
                dichte: 0.4,
            },
        ];
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for i in 0..64u32 {
            let hoerer = [i as f32 * 0.8 - 6.0, (i % 5) as f32 - 2.0];
            let quelle = [12.0 - i as f32 * 0.3, 4.0];
            let l = lage(&zonen, &waende, hoerer, quelle, (i % 4) as f32 * 0.75);
            let felder = [
                l.zone.unwrap_or(9) as u64,
                l.rt60.to_bits() as u64,
                l.anteil.to_bits() as u64,
                l.direktes.to_bits() as u64,
                l.hf.to_bits() as u64,
                l.pol.to_bits() as u64,
                l.blockiert as u64,
            ];
            for v in felder {
                hash ^= v;
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        }
        let zweiter = {
            let mut h2: u64 = 0xcbf2_9ce4_8422_2325;
            for i in 0..64u32 {
                let hoerer = [i as f32 * 0.8 - 6.0, (i % 5) as f32 - 2.0];
                let quelle = [12.0 - i as f32 * 0.3, 4.0];
                let l = lage(&zonen, &waende, hoerer, quelle, (i % 4) as f32 * 0.75);
                let felder = [
                    l.zone.unwrap_or(9) as u64,
                    l.rt60.to_bits() as u64,
                    l.anteil.to_bits() as u64,
                    l.direktes.to_bits() as u64,
                    l.hf.to_bits() as u64,
                    l.pol.to_bits() as u64,
                    l.blockiert as u64,
                ];
                for v in felder {
                    h2 ^= v;
                    h2 = h2.wrapping_mul(0x0100_0000_01b3);
                }
            }
            h2
        };
        assert_eq!(hash, zweiter, "die Kette meldete zwei Wahrheiten");
        assert_eq!(format!("{hash:016x}"), "28f05129a9b59604");
    }
}
