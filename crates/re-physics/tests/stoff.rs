//! M22 Kiste 4 — Beweise für Stoff und weiche Körper.
//!
//! Das Tuch weht am festgezurrten Winkel, fällt flach auf den Tisch
//! und wirft sich über die Kugel; der Beutel knüllt sich auf dem
//! Boden, ohne sein Volumen zu verlieren — und am Ende der
//! Zwillingslauf: zwei frische Kleinkörper mit gleichem Skript
//! liefern bitgenaue Spuren, wie es die Determinismus-Doktrin
//! verlangt.

use re_physics::{DruckCfg, DruckKoerper, Stoff, StoffCfg};

#[test]
fn die_flagge_weht_und_der_festhalter_ruehrt_sich_nicht() {
    // Eine Flagge am Mast (linke Spalte fest) im Seitenwind: nach
    // vier Sekunden hängt und drifet sie, aber jeder Festhalter
    // steht bitgenau, und kein Knoten ist davongeflogen.
    let mut f = Stoff::new(StoffCfg {
        wind: [3.0, 0.5, 0.0],
        ..StoffCfg::default()
    })
    .unwrap();
    for r in 0..8 {
        let k = f.knoten(r, 0);
        f.setze_fest(k, true);
    }
    f.schritte(240);
    for r in 0..8 {
        let o = f.ort(f.knoten(r, 0)).unwrap();
        assert_eq!(o, [0.0, -(r as f32) * 0.25, 0.0], "Festhalter {r} wandert");
    }
    let flaggenspitze = f.ort(f.knoten(7, 7)).unwrap();
    assert!(
        flaggenspitze[0] > 0.5,
        "der Wind wirft die Spitze nicht: {flaggenspitze:?}"
    );
    for i in 0..64 {
        let o = f.ort(i).unwrap();
        assert!(o.iter().all(|w| w.is_finite()), "Knoten {i} fliegt fort");
    }
}

#[test]
fn das_tuch_fällt_und_legt_sich_flach() {
    // Das Tischtuch hängt waagerecht acht Zentimeter über der Diele
    // und fällt auf die Ebene bei y = -0.03: nach fünf Sekunden liegt
    // alles flach auf dem Tisch, kein Knoten ist untergerutscht.
    let mut t = Stoff::new(StoffCfg::default()).unwrap();
    for r in 0..8 {
        for s in 0..8 {
            let k = t.knoten(r, s);
            t.setze_ort(k, [s as f32 * 0.25, 0.05, r as f32 * 0.25]);
        }
    }
    t.add_ebene([0.0, 1.0, 0.0], 0.03).unwrap();
    t.schritte(300);
    let mut hoch = f32::MIN;
    let mut tief = f32::MAX;
    for i in 0..64 {
        let o = t.ort(i).unwrap();
        assert!(o[1] >= -0.0301, "Knoten {i} liegt unter dem Tisch: {o:?}");
        hoch = hoch.max(o[1]);
        tief = tief.min(o[1]);
    }
    assert!(
        hoch - tief < 0.02,
        "das Tuch liegt nicht flach: {hoch} vs {tief}"
    );
}

#[test]
fn der_beutel_knüllt_sich_ohne_die_lunge_zu_verlieren() {
    // Ein praller Beutel fällt aus zwei Metern auf den Boden: er
    // knüllt sich zusammen, bleibt aber atmenah am Ruhevolumen
    // und über der Diele.
    let mut d = DruckKoerper::new(DruckCfg::default(), [0.0, 2.0, 0.0]).unwrap();
    let ruhe = d.ruhe_volumen();
    assert!((ruhe - 1.0).abs() < 1e-4, "Ruhevolumen: {ruhe}");
    d.add_ebene([0.0, 1.0, 0.0], 0.0).unwrap();
    d.schritte(600);
    let v = d.volumen();
    assert!(v > ruhe * 0.5 && v < ruhe * 1.5, "die Lunge versagt: {v}");
    for i in 0..8 {
        let o = d.ort(i).unwrap();
        assert!(o[1] >= -1e-3, "Knoten {i} sinkt durch die Diele: {o:?}");
        assert!(o.iter().all(|w| w.is_finite()));
    }
}

#[test]
fn zweillauf_ist_bitgenau() {
    // Gemischtes Skript: ein Sturm-Tuch über Kugel und Tisch mit
    // zwei Festhaltern, dazu ein Beutel, der auf eine schräge Diele
    // fällt. Zwei frische Läufe müssen Bitmuster für Bitmuster
    // wiederkommen — sonst ist die Doktrin gebrochen.
    fn tuch_spur() -> Vec<[u32; 3]> {
        let mut t = Stoff::new(StoffCfg {
            wind: [2.0, 0.0, 1.5],
            daempfung: 0.02,
            ..StoffCfg::default()
        })
        .unwrap();
        t.add_ebene([0.0, 1.0, 0.0], 2.5).unwrap();
        t.add_kugel([0.875, -1.5, 0.0], 1.0).unwrap();
        t.setze_fest(t.knoten(0, 0), true);
        t.setze_fest(t.knoten(0, 7), true);
        let mut spur = Vec::new();
        for runde in 1..=240u64 {
            if runde == 120 {
                // Der Wind dreht im Lauf — ein Skript, das beide
                // Läufe gleichzeitig blind trifft.
                t.setze_wind([-4.0, 0.0, 1.0]).unwrap();
            }
            t.schritte(1);
            if runde % 8 == 0 {
                let o = t.tiefster();
                spur.push([o[0].to_bits(), o[1].to_bits(), o[2].to_bits()]);
            }
        }
        spur
    }

    fn beutel_spur() -> Vec<[u32; 3]> {
        let mut d = DruckKoerper::new(DruckCfg::default(), [0.5, 3.0, -0.25]).unwrap();
        // Schräge Diele: Normale (0, 2, 1) normiert-artig über
        // reine Grundrechenarten — hier als festes Bitmuster-Paar.
        d.add_ebene([0.0, 0.8944272, 0.4472136], 0.0).unwrap();
        let mut spur = Vec::new();
        for runde in 1..=360u64 {
            d.schritte(1);
            if runde % 12 == 0 {
                let o = d.ort(7).unwrap();
                spur.push([o[0].to_bits(), o[1].to_bits(), o[2].to_bits()]);
            }
        }
        spur
    }

    let erste = tuch_spur();
    let zweite = tuch_spur();
    assert_eq!(erste, zweite, "Gleiches Tuch-Skript, bitgenaue Spur");
    assert!(erste.len() >= 20);
    let dritte = beutel_spur();
    let vierte = beutel_spur();
    assert_eq!(dritte, vierte, "Gleiches Beutel-Skript, bitgenaue Spur");
    assert!(dritte.len() >= 20);
}
