//! Beweis fuer M25 Kiste "Beweis-Szenen": der **Topf-Test** — Topf
//! (M14s Flachwasser-Loeser) ueber gestreiftem Boden — in der die
//! Oberflaechenbewegung das Bodenbild sichtbar durch das Wasser
//! schwimmen muss, Stempel-Paare headless-vergleichbar in beiden
//! Zustaenden. Alle vier Beweise laufen ohne Adapter, nur Rechen-
//! haft:
//! * **Zwillinge** — zwei Laefer des Loesers mit gleichen Gaben melden
//!   bitgleiche eta-Felder (das M14-Tor gilt im Topf weiter).
//! * **Der Boden schwimmt** — das gesehene Streifenbild unterscheidet
//!   sich vom nackten Boden, sobald der Wall laeuft; in der Ruhelage
//!   ist es bitgleich und jeder Schwimm-Betrag null.
//! * **Stempel-Paare** — Ruhelage und Wall melden feste Stempel,
//!   von Lauf zu Lauf bitgleich (headless-vergleichbar).
//! * **Strand-Kette** — ein Brecher ueber flachem Sand hebt die
//!   Sediment-Fahne, die Truebung steigt; ebbt die See, klart das
//!   Wasser wieder auf wie die Fahne sinkt — eine von Lauf zu Lauf
//!   bitgleiche Stempel-Kette.

use re_editor::flachwasser::FlachKarte;
use re_render::beweis::{fahne_schritt, streifenband, topf_bild, FahneCfg, TopfRand};

/// Bit-treuer FNV-1a ueber ein f64-Feld — derselbe Stempelgang wie in
/// `meer.rs` (dort `pub(crate)`), nachgebaut fuer den Vergleich von
/// Lauf zu Lauf.
fn stempel(werte: &[f64]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for w in werte {
        for b in w.to_bits().to_le_bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

fn hex16(wert: u64) -> String {
    let mut s = String::new();
    for i in (0..16).rev() {
        s.push(char::from_digit(((wert >> (i * 4)) & 0xf) as u32, 16).unwrap());
    }
    s
}

/// Der Topf-Rand: 16 Zellen a 1 m, 5 m Wasser ueber feinen
/// Streifen von 0,25 m Breite — schmal genug, dass der Schwimm-
/// Versatz des Walls (bis ~0,18 m) eine Kante ueberqueren kann.
fn topf_rand() -> TopfRand {
    TopfRand {
        kanten: 16,
        masche: 1.0,
        wassertiefe: 5.0,
        breite: 0.25,
    }
}

/// Ein Topf-Lauf: Loeser bauen, (optional) Quelle und Schritte, dann
/// durch das Wasser auf den Streifenboden schauen.
fn topf_wand(wall: bool) -> (Vec<f64>, Vec<f64>) {
    let mut karte = FlachKarte::setze(16, 1.0, 5.0, 0.0).expect("Blatt");
    if wall {
        karte.quelle(8, 8, 1.0).expect("Quelle");
        for _ in 0..12 {
            karte.schritt().expect("Schritt");
        }
    }
    let rand = topf_rand();
    let bild = topf_bild(&karte.eta, &rand).expect("Topfbild");
    (
        bild.schwimmen
            .iter()
            .chain(bild.streifen.iter())
            .copied()
            .collect(),
        bild.streifen,
    )
}

#[test]
fn zweillaufer_melden_dasselbe_wasser() {
    // Zwillinge: zwei unabhaengige Laeufer des M14-Loesers, gleiche
    // Gaben — bitgleiche Oberflaeche, bitgleiches Topfbild.
    let a = topf_wand(true);
    let b = topf_wand(true);
    assert_eq!(
        a.0.iter().map(|w| w.to_bits()).collect::<Vec<_>>(),
        b.0.iter().map(|w| w.to_bits()).collect::<Vec<_>>(),
        "der Loeser meldete zwei Wahrheiten"
    );
}

#[test]
fn ruhige_lage_zeigt_den_nackten_boden() {
    let rand = topf_rand();
    let n = 16usize;
    let (ruhe, streifen) = topf_wand(false);
    assert!(
        ruhe[..n * n].iter().all(|s| *s == 0.0),
        "im Stillen schwimmt bitgenau nichts"
    );
    // Und das Gesehene ist der nackte Boden, Tap fuer Tap.
    for z in 0..n {
        for x in 0..n {
            let nackt = streifenband((x as f64 + 0.5) * rand.masche, rand.breite);
            assert_eq!(streifen[z * n + x], nackt);
        }
    }
}

#[test]
fn wallen_laesst_den_boden_schwimmen() {
    // Der Wall des M14-Loesers verschiebt das Bodenbild: mindestens
    // eine Zelle sieht einen anderen Streifen als den nackten Boden,
    // und der groesste Schwimm-Betrag ist deutlich ueber null.
    let (wall, streifen) = topf_wand(true);
    let n = 16usize;
    let max_schwimmen = wall[..n * n].iter().fold(0.0f64, |m, s| m.max(*s));
    assert!(
        max_schwimmen > 0.1,
        "der Wall muss schieben: {max_schwimmen}"
    );
    let nacktes_bild: Vec<f64> = (0..n)
        .flat_map(|z| {
            (0..n).map(move |x| {
                let _ = z;
                streifenband((x as f64 + 0.5) * 1.0, 0.25)
            })
        })
        .collect();
    assert_ne!(
        streifen, nacktes_bild,
        "der Wall musste das Bodenbild verbiegen"
    );
}

#[test]
fn stempel_paare_sitzen_fest() {
    // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-24):
    // Ruhelage und Wall — zwei Stempel, in beiden Zustaenden von
    // Lauf zu Lauf bitgleich.
    let (ruhe, _) = topf_wand(false);
    let (wall, _) = topf_wand(true);
    assert_eq!(hex16(stempel(&ruhe)), "ea8e72bda425d325");
    assert_eq!(hex16(stempel(&wall)), "4d808e62a53d5e93");
}

#[test]
fn strand_kette_hebt_und_klart() {
    // Flut: ein Brecher (2,75 m See in 4,25 m Wasser — rollend) ueber
    // Sand hebt die Fahne, die Truebung steigt. Dann Ebbe: glatte
    // See, kein Strom — das Wasser klart wieder auf, wie die Fahne
    // sinkt. Zwei Laeufe melden bitgleiche Ketten.
    let flut = FahneCfg {
        wellenhoehe: 2.75,
        wassertiefe: 4.25,
        boden_sandig: 1.0,
        strom_betrag: 0.0,
        dt: 0.25,
    };
    let kette = || {
        let mut k = 0.0;
        let mut werte = Vec::new();
        for _ in 0..12 {
            let s = fahne_schritt(k, &flut).expect("Flutschritt");
            werte.extend_from_slice(&[s.k, s.zuwachs, s.klarheit]);
            k = s.k;
        }
        assert!(k > 0.3, "bei Brandung muss Truebung stehen: {k}");
        let hoechst = k;
        for _ in 0..12 {
            let s = fahne_schritt(k, &FahneCfg::still()).expect("Ebbeschritt");
            werte.extend_from_slice(&[s.k, s.zuwachs, s.klarheit]);
            k = s.k;
        }
        assert!(k < 0.01, "am Ende klart das Wasser: {k}");
        assert!(hoechst > k, "die Fahne sinkt unter ihre Spitze");
        (werte, k)
    };
    let (a, ka) = kette();
    let (b, kb) = kette();
    assert_eq!(
        a.iter().map(|w| w.to_bits()).collect::<Vec<_>>(),
        b.iter().map(|w| w.to_bits()).collect::<Vec<_>>(),
        "die Kette meldete zwei Wahrheiten"
    );
    assert_eq!(ka.to_bits(), kb.to_bits());
    // Die Kette selbst als Stempel, festzunageln (2026-12-24).
    assert_eq!(hex16(stempel(&a)), "a922607bd58500f7");
}
