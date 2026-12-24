//! Beweise fuer M30 Kiste 3: die `grafik.vorwaerme`-Tuer.
//!
//! Eine Tuer, ein Befehlsvorrat — Maus wie Agentin fahren dieselben
//! Befehle. Bewiesen wird: opt-in-Zwang, die Vorwand-Batterie,
//! Verschmelzen gleichem Zellen, kanonische Auslage, das Spaülen in
//! die Küche (Stufe Vorhergesehen), Vergiss als Streaming-Kappe, die
//! Zell-Grenze — und ein Nachfahren, das bitgleiche Vorhersagen backt.

use re_wgpu::kueche::{Kueche, Rezept, Stufe};
use re_wgpu::vorwaerme::{Befehl, Vorwand, Zellenbedarf, MAX_MATERIAL, MAX_ZELLEN};

fn heil() -> impl FnMut(&Rezept) -> Result<(), String> {
    |_| Ok(())
}

fn bedarf(zelle: u64, materialien: &[&str], tueren: &[&str], wetter: &str) -> Zellenbedarf {
    Zellenbedarf {
        zelle,
        materialien: materialien.iter().map(|s| s.to_string()).collect(),
        tueren: tueren.iter().map(|s| s.to_string()).collect(),
        wetter: String::from(wetter),
    }
}

#[test]
fn die_tuer_ist_opt_in_zu_heit_abweisend() {
    let mut t = re_wgpu::vorwaerme::Vorwaerme::neu();
    assert!(!t.offen());
    assert_eq!(
        t.anwenden(Befehl::Melde(bedarf(1, &["glas"], &[], "klar"))),
        Err(Vorwand::Zu),
        "ohne Anmeldung kocht nichts"
    );
    assert_eq!((t.meldungen(), t.abgewiesen(), t.zellen()), (0, 1, 0));
    t.anwenden(Befehl::Ein).unwrap();
    assert!(t.offen());
    t.anwenden(Befehl::Melde(bedarf(1, &["glas"], &[], "klar")))
        .unwrap();
    assert_eq!((t.meldungen(), t.abgewiesen(), t.zellen()), (1, 1, 1));
    // Aus macht die Tuer wieder zu — der Bestand bleibt, Neues wird abgewiesen.
    t.anwenden(Befehl::Aus).unwrap();
    assert_eq!(
        t.anwenden(Befehl::Melde(bedarf(2, &["stahl"], &[], "nebel"))),
        Err(Vorwand::Zu)
    );
    assert_eq!((t.meldungen(), t.abgewiesen(), t.zellen()), (1, 2, 1));
}

#[test]
fn vorwaende_sind_luegender_felder_und_nie_winke() {
    let mut t = re_wgpu::vorwaerme::Vorwaerme::neu();
    t.anwenden(Befehl::Ein).unwrap();
    let langer_stoff = "x".repeat(MAX_MATERIAL + 1);
    let lange_tuer = "t".repeat(33);
    let viele_materialien: Vec<&str> = (0..33).map(|_| "m1").collect();
    let viele_tueren: Vec<&str> = (0..17).map(|_| "t1").collect();
    let faelle: Vec<(Zellenbedarf, Vorwand)> = vec![
        (bedarf(1, &[""], &[], "klar"), Vorwand::Name),
        (
            bedarf(1, &[langer_stoff.as_str()], &[], "klar"),
            Vorwand::Name,
        ),
        (wetter_bedarf(1, "w".repeat(33)), Vorwand::Name),
        (bedarf(1, &["glas"], &[""], "klar"), Vorwand::Name),
        (
            bedarf(1, &[], &[lange_tuer.as_str()], "klar"),
            Vorwand::Name,
        ),
        (bedarf(1, &viele_materialien, &[], "klar"), Vorwand::Menge),
        (bedarf(1, &[], &viele_tueren, "klar"), Vorwand::Menge),
    ];
    for (i, (fall, vorwand)) in faelle.into_iter().enumerate() {
        assert_eq!(t.anwenden(Befehl::Melde(fall)), Err(vorwand), "Fall {i}");
    }
    // Nichts davon hat die Tür gefüllt: jede Abweisung ließ sie leer.
    assert_eq!((t.meldungen(), t.abgewiesen(), t.zellen()), (0, 7, 0));
    // Und eine heile Meldung geht danach durch.
    t.anwenden(Befehl::Melde(bedarf(9, &["glas"], &[], "klar")))
        .unwrap();
}

/// Mini-Bedarf mit langem Wetter.
fn wetter_bedarf(zelle: u64, wetter: String) -> Zellenbedarf {
    Zellenbedarf {
        zelle,
        materialien: vec![String::from("glas")],
        tueren: Vec::new(),
        wetter,
    }
}

#[test]
fn verschmelzen_und_letztes_wetter_gilt() {
    let mut t = re_wgpu::vorwaerme::Vorwaerme::neu();
    t.anwenden(Befehl::Ein).unwrap();
    t.anwenden(Befehl::Melde(bedarf(3, &["glas"], &["godrays"], "klar")))
        .unwrap();
    t.anwenden(Befehl::Melde(bedarf(
        3,
        &["stahl", "glas"],
        &["kaustik"],
        "nebel",
    )))
    .unwrap();
    assert_eq!(t.zellen(), 1, "dieselbe Zelle verschmilzt");
    let spur = t.vorhersage();
    assert_eq!(spur.len(), 2, "zwei Materialien, zwei Zeilen");
    assert_eq!(spur[0].material, "glas");
    assert_eq!(spur[1].material, "stahl", "sortiert, keine Hash-Lotterie");
    for p in &spur {
        assert_eq!(p.wetter, "nebel", "die letzte Meldung gibt das Wetter an");
        assert_eq!(p.tueren, vec!["godrays".to_string(), "kaustik".to_string()]);
    }
    // Zelle ohne Material trägt nichts vor — ohne Bedarf kocht niemand.
    t.anwenden(Befehl::Melde(bedarf(4, &[], &["godrays"], "sturm")))
        .unwrap();
    assert_eq!(t.vorhersage().len(), 2);
    assert_eq!(t.zellen(), 2);
}

#[test]
fn vorhersage_kanonisch_und_praege_gleich() {
    let mut t = re_wgpu::vorwaerme::Vorwaerme::neu();
    t.anwenden(Befehl::Ein).unwrap();
    t.anwenden(Befehl::Melde(bedarf(7, &["b", "a"], &["t1"], "w")))
        .unwrap();
    t.anwenden(Befehl::Melde(bedarf(2, &["c"], &[], "w")))
        .unwrap();
    let spur = t.vorhersage();
    let zellen: Vec<u64> = spur.iter().map(|p| p.zelle).collect();
    assert_eq!(zellen, vec![2, 7, 7], "erst nach Zelle, dann nach Namen");
    // Gleicher Bedarf, gleiche Prägung — und Wetter allein ändert sie.
    let a = spur[1].praegung();
    let gleich = re_wgpu::vorwaerme::Prognose {
        zelle: 7,
        material: String::from("a"),
        tueren: vec![String::from("t1")],
        wetter: String::from("w"),
    };
    assert_eq!(a, gleich.praegung());
    let mut fremdes_wetter = gleich.clone();
    fremdes_wetter.wetter = String::from("nebel");
    assert_ne!(a, fremdes_wetter.praegung());
}

#[test]
fn spuele_meldet_die_kueche_vorhergesehen_an() {
    let mut t = re_wgpu::vorwaerme::Vorwaerme::neu();
    t.anwenden(Befehl::Ein).unwrap();
    t.anwenden(Befehl::Melde(bedarf(1, &["glas", "stahl"], &[], "klar")))
        .unwrap();
    let mut kueche = Kueche::neu(heil());
    // Boot-Set geht vor: die Küche legt Vorhergesehenes dahinter.
    let boot = kueche.anmelden(
        Rezept {
            name: String::from("boot"),
            shader: b"b".to_vec(),
            laid: 0,
        },
        Stufe::Antritt,
    );
    assert_eq!(t.spuele(&mut kueche), 2);
    let schlange = kueche.schlange();
    assert_eq!(schlange.len(), 3);
    assert_eq!(schlange[0].1, Stufe::Antritt, "Boot zuerst");
    assert_eq!(schlange[1].1, Stufe::Vorhergesehen);
    assert_eq!(schlange[2].1, Stufe::Vorhergesehen);
    // Nochmal spülen: dieselben Prägungen, die Küche hebt nicht zweimal.
    assert_eq!(t.spuele(&mut kueche), 2);
    assert_eq!(
        kueche.schlange().len(),
        3,
        "doppelte Praegungen nicht zweimal"
    );
    let done = kueche.abeite(10);
    assert_eq!(done.len(), 3);
    assert!(done.contains(&boot), "das Boot-Set wurde zuerst gekocht");
    assert_eq!(kueche.kammer(), 3);
}

#[test]
fn vergiss_kappt_alte_zellen_und_kocht_weiter() {
    let mut t = re_wgpu::vorwaerme::Vorwaerme::neu();
    t.anwenden(Befehl::Ein).unwrap();
    for z in [1u64, 5, 9, 12] {
        t.anwenden(Befehl::Melde(bedarf(z, &["glas"], &[], "klar")))
            .unwrap();
    }
    t.anwenden(Befehl::Vergiss(9)).unwrap();
    assert_eq!(t.zellen(), 2, "nur Zellen ab 9 bleiben");
    assert_eq!(t.vergessen(), 2);
    let spur = t.vorhersage();
    assert_eq!(
        spur.iter().map(|p| p.zelle).collect::<Vec<_>>(),
        vec![9, 12]
    );
    // Zähler-Arbeit: Vergiss ist keine Meldung und weist nichts ab.
    assert_eq!((t.meldungen(), t.abgewiesen()), (4, 0));
}

#[test]
fn zell_grenze_ist_hart_nachzuegler_passieren() {
    let mut t = re_wgpu::vorwaerme::Vorwaerme::neu();
    t.anwenden(Befehl::Ein).unwrap();
    for z in 0..MAX_ZELLEN as u64 {
        t.anwenden(Befehl::Melde(bedarf(z, &["m"], &[], "w")))
            .unwrap();
    }
    assert_eq!(t.zellen(), MAX_ZELLEN);
    assert_eq!(
        t.anwenden(Befehl::Melde(bedarf(MAX_ZELLEN as u64, &["m"], &[], "w"))),
        Err(Vorwand::Ueberlauf),
        "die 257. neue Zelle ist eine Vorwand"
    );
    // Bekannte Zellen dürfen weiter nachmelden — die Grenze zählt Zellen.
    t.anwenden(Befehl::Melde(bedarf(3, &["n"], &[], "w")))
        .unwrap();
    assert_eq!(t.meldungen(), MAX_ZELLEN as u64 + 1);
}

#[test]
fn nachfahren_backt_bitgleiche_vorhersage() {
    let fahrplan = || {
        let mut t = re_wgpu::vorwaerme::Vorwaerme::neu();
        let spur = vec![
            t.anwenden(Befehl::Melde(bedarf(4, &["glas"], &[], "klar"))),
            t.anwenden(Befehl::Ein),
            t.anwenden(Befehl::Melde(bedarf(4, &["stahl"], &["kaustik"], "nebel"))),
            t.anwenden(Befehl::Melde(bedarf(2, &["b", "a"], &[], "sonnig"))),
            t.anwenden(Befehl::Melde(bedarf(2, &["a"], &[], "windig"))),
            t.anwenden(Befehl::Vergiss(3)),
        ];
        let mut kueche = Kueche::neu(heil());
        let gemeldet = t.spuele(&mut kueche);
        (
            spur,
            t.vorhersage(),
            (t.meldungen(), t.abgewiesen(), t.vergessen(), t.zellen()),
            gemeldet,
            kueche.schlange().len(),
            kueche.angemeldet(),
        )
    };
    let a = fahrplan();
    let b = fahrplan();
    assert_eq!(a, b, "Tuer, Auslage und Kueche zeichnen bitgleich");
    // Und der Inhalt der Auslage ist, was die Geschichte hergibt:
    // die erste Meldung fiel auf eine zuere Tuer — Zelle 4 traegt nur
    // "stahl" vor, Zelle 2 ist vergessen.
    assert_eq!(a.1.len(), 1, "nur Zelle 4 traegt noch vor");
    assert_eq!(a.1[0].material, "stahl");
    assert_eq!(a.1[0].tueren, vec!["kaustik".to_string()]);
    assert_eq!(a.1[0].wetter, "nebel");
    assert_eq!(
        a.2,
        (3, 1, 1, 1),
        "drei Meldungen, eine Abweisung, eine Zelle fort"
    );
    assert_eq!(a.3, 1, "eine Zeile gespuelt");
    assert_eq!((a.4, a.5), (1, 1), "ein Rezept angemeldet");
}
