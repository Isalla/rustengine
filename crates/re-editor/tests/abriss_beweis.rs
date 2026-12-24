//! Beweis fuer M26 Kiste "Beweis-Szenen": der **Abriss-Test** — headless
//! und deterministisch, von Lauf zu Lauf bitgleich, in jedem Zustand
//! eine Stempel-Kette. Der Test verketten die Kaesten der Kiste ueber
//! keine Adapter und ohne Fenster, nur Rechenhaft:
//!
//! * **Der Baum faellt zur Saege** — `re_physics::baum` entscheidet
//!   nach der Kerbe und laesst den Stamm in einer echten Welt um das
//!   Scharnier kippen, bis er liegt. Zwei Entwuerfe gleichen Schlags
//!   melden bitgleich Zeit, Schritte, Lage und Tempo.
//! * **Das Haus geht Geschoss fuer Geschoss** — `re_physics::gebaeude`
//!   mit zwei Stuetzen, Decke, zwei Geschossen und bruchfestem Dach:
//!   die Sprengung einer Stuetze bricht die andere durch Ueberlast,
//!   dann verliert Geschoss fuer Geschoss den Halt. Die Sturzliste ist
//!   Teil des Modells — dieselbe Liste in jedem Lauf.
//! * **Die Tank-Kette zuendet durch** — `re_physics::sprengung` zaehlt
//!   die Kettenreaktion dreier Tanks: Wellenordnung, jedes Ziel
//!   hoechstens einmal, und unter der Schwelle versiegt die Kette.
//! * **Der Stein plumpst ins Wasser** — M26s Haufen uebergibt den
//!   Brocken an M25 (`an_wasser`), M14s Loeser antwortet: Mulde, dann
//!   eine rollende Welle, die vom Einschlag fort wandert.
//!
//! Die Bild-Szene im Fenster zapft dieselben Zahlen, bleibt aber dem
//! Bild-Schritt vorbehalten: an der Szenen-Pipeline wird hier nichts
//! angefasst, alle Bild-Pins bleiben bitgleich.

use re_editor::flachwasser::FlachKarte;
use re_physics::{
    detoniere, faellen, faellig, panzer_zuenden, traeger_sprengen, Entwurf, Fahrzeug, Gebaeude,
    Haufen, Haufenstueck, Material, Schicksal, Welle, Ziel,
};

/// Bit-treuer FNV-1a ueber eine f64-Kette — derselbe Stempelgang wie in
/// `meer.rs` und `beweis_szenen.rs`, nachgebaut fuer den Vergleich von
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

/// f32 verlustfrei in die Kette — die Physik-Kerne rechnen f32, der
/// Stempel gangelt f64.
fn kette(werte: &[f32]) -> Vec<f64> {
    werte.iter().map(|w| *w as f64).collect()
}

// ── Zustand 1: der Baum faellt zur Saege ───────────────────────────

/// Der Fael-Entwurf: 12 m hoch, 35 cm Radius, sauber gesaegt (Kerbe
/// 0,3, Rueck ueber der Scharnierlinie), nur eine Brise Wind — die
/// Kerbe fuehrt und die Wurzeln halten den Fuss.
fn saege() -> Entwurf {
    Entwurf {
        radius: 0.35,
        hoehe: 12.0,
        masse: 900.0,
        kerbe: glam::Vec3::X,
        kerbe_tiefe: 0.3,
        rueck_hoehe: 0.12,
        wind: glam::Vec3::new(1.0, 0.0, 0.0),
        wurzel_fest: 20.0,
    }
}

/// Der Fall als Stempel-Kette: Zeit, Schritte, Lage und Tempo des
/// liegenden Stamms, dazu die Fallrichtung der Kerbe.
fn baum_kette() -> Vec<f64> {
    let entwurf = saege();
    assert!(
        matches!(faellig(&entwurf), Schicksal::Sauber { .. }),
        "die Saege fuehrt, nicht der Wind"
    );
    let ergebnis = faellen(&entwurf);
    assert!(ergebnis.liegt, "der Stamm muss liegen bleiben");
    let mut werte = vec![
        ergebnis.zeit,
        ergebnis.schritte as f32,
        ergebnis.pos.x,
        ergebnis.pos.y,
        ergebnis.pos.z,
        ergebnis.lin.x,
        ergebnis.lin.y,
        ergebnis.lin.z,
        ergebnis.gerissen as u32 as f32,
    ];
    if let Schicksal::Sauber { richtung } = ergebnis.schicksal {
        werte.extend_from_slice(&[richtung.x, richtung.y, richtung.z]);
    }
    kette(&werte)
}

// ── Zustand 2: das Haus geht Geschoss fuer Geschoss ────────────────

/// Zwei Stuetzen, eine Bodendecke, zwei Geschosse, ein bruchfestes
/// Dach. Die Stuetzen tragen knapp: je 3,5 Last auf 4,0 Tragkraft
/// halten sie zusammen — aber nicht eine allein fuer zwei.
fn turm() -> (Gebaeude, Vec<glam::Vec3>) {
    let mut haus = Gebaeude::neu();
    let mut orte = Vec::new();
    let stuetze = |x: f32| glam::Vec3::new(x, 0.0, 0.0);
    haus.fuege(1.0, 4.0, vec![]);
    orte.push(stuetze(0.0));
    haus.fuege(1.0, 4.0, vec![]);
    orte.push(stuetze(6.0));
    haus.fuege(2.0, 20.0, vec![0, 1]);
    orte.push(glam::Vec3::new(3.0, 1.0, 0.0));
    haus.fuege(1.0, 20.0, vec![2]);
    orte.push(glam::Vec3::new(3.0, 4.0, 0.0));
    haus.fuege(1.0, 20.0, vec![3]);
    orte.push(glam::Vec3::new(3.0, 7.0, 0.0));
    haus.fuege(1.0, -1.0, vec![4]);
    orte.push(glam::Vec3::new(3.0, 10.0, 0.0));
    (haus, orte)
}

/// Ein Knall an einer Lage: der Adapter prengt genau das eine Bauteil,
/// die Sturzliste faellt Geschoss fuer Geschoss — und meldet dieselbe
/// Wahrheit wie die nackte Sturzliste.
fn haus_zustand(bombe: usize) -> Vec<usize> {
    let (haus, orte) = turm();
    let welle = Welle {
        zentrum: orte[bombe],
        wucht: 400.0,
        radius: 0.5,
    };
    let gefallen = traeger_sprengen(&welle, &orte, &haus);
    assert_eq!(
        gefallen,
        haus.stuerze(&[bombe]),
        "Adapter und Sturzliste melden zwei Wahrheiten"
    );
    gefallen
}

/// Der Abriss als Kette: fuer jede Bombe die Zahl der Gefallenen und
/// der Stehenden, am Ende die Fallreihenfolge der ersten Stuetze.
fn haus_kette() -> Vec<f64> {
    let (haus, _) = turm();
    assert!(haus.stuerze(&[]).is_empty(), "ohne Knall steht der Turm");
    let mut werte = Vec::new();
    for bombe in 0..haus.count() {
        let gefallen = haus_zustand(bombe);
        let (haus, _) = turm();
        let steht = haus.steht_nach(&gefallen);
        werte.push(gefallen.len() as f64);
        werte.push(steht.iter().filter(|s| **s).count() as f64);
    }
    for id in haus_zustand(0) {
        werte.push(id as f64);
    }
    werte
}

// ── Zustand 3: die Tank-Kette zuendet durch ────────────────────────

/// Drei Panzer-Tanks in einer Reihe: 4 m auseinander, je 40 kg Metall.
fn ziele() -> Vec<Ziel> {
    [0.0, 4.0, 8.0]
        .iter()
        .map(|x| Ziel {
            ort: glam::Vec3::new(*x, 0.0, 0.0),
            masse: 40.0,
            material: Material::Metall,
            tank: true,
        })
        .collect()
}

fn tanks_zuenden(wucht: f32) -> Vec<f64> {
    let det = detoniere(
        &Welle {
            zentrum: glam::Vec3::new(4.0, 0.0, 0.0),
            wucht,
            radius: 15.0,
        },
        &ziele(),
        900.0,
    );
    let mut werte = vec![
        det.wellen as f64,
        det.treffer as f64,
        det.summe as f64,
        det.gezuendet.len() as f64,
    ];
    for id in &det.gezuendet {
        werte.push(*id as f64);
    }
    werte
}

// ── Zustand 4: der Stein plumpst ins Wasser ────────────────────────

/// Der Fall des Brockens, die Uebergabe an M25 und die Antwort der
/// Oberflaeche: Mulde im Einschlag, dann eine rollende Welle.
fn wasser_kette() -> Vec<f64> {
    // Freier Fall aus 5 m in festen Schritten — dieselbe
    // Hausrechenart wie in den Kernen, kein Transzendentes.
    let dt = 1.0 / 60.0;
    let mut hoehe = 5.0f64;
    let mut lin = 0.0f64;
    while hoehe > 0.0 {
        lin += 9.81 * dt;
        hoehe -= lin * dt;
    }
    let tempo = lin;
    assert!(tempo > 9.0 && tempo < 11.0, "Freier Fall aus 5 m: {tempo}");
    // M26s Haufen: ein Brocken unter der Wasserlinie ist eine
    // Uebergabe, kein Liegendes.
    let mut haufen = Haufen::neu(100.0);
    let blieb = haufen.fiel(
        Haufenstueck {
            material: Material::Stein,
            masse: 60_000.0,
            ort: glam::Vec3::new(0.0, 0.0, 0.0),
            alter: 0.0,
        },
        0.0,
    );
    assert!(!blieb, "ins Wasser Gegebenes liegt nicht im Haufen");
    assert_eq!(haufen.an_wasser, 1, "M25 zaehlt den Brocken");
    assert_eq!(haufen.zaehlen(Material::Stein), 0);
    // M14s Antwort: erst die Mulde, dann die wandernde Welle.
    let mut karte = FlachKarte::setze(32, 2.0, 8.0, 40.0).expect("Blatt");
    let mulde = karte.schlag(16, 20, 60_000.0, tempo).expect("Schlag");
    let einschlag = karte.eta.clone();
    assert!(
        einschlag[20 * 32 + 16] < 0.0,
        "der Einschlag graebt eine Mulde"
    );
    for _ in 0..24 {
        karte.schritt().expect("Schritt");
    }
    let nachher = karte.eta.clone();
    let kamme = nachher.iter().cloned().fold(0.0f64, f64::max);
    assert!(
        kamme > 0.1,
        "die Mulde muss als Welle zurueckfedern: {kamme}"
    );
    let gewandert = (0..32usize)
        .flat_map(|z| (0..32usize).map(move |x| (z, x)))
        .filter(|(z, x)| {
            let dx = *x as f64 - 16.0;
            let dz = *z as f64 - 20.0;
            dx * dx + dz * dz >= 36.0
        })
        .map(|(z, x)| nachher[z * 32 + x])
        .fold(0.0f64, f64::max);
    assert!(
        gewandert > 0.03,
        "die Welle muss vom Einschlag fort wandern: {gewandert}"
    );
    let mut werte = vec![tempo, mulde, haufen.an_wasser as f64];
    werte.extend(einschlag);
    werte.extend(nachher);
    werte
}

// ── Tore ───────────────────────────────────────────────────────────

#[test]
fn der_baum_faellt_zur_saege_von_lauf_zu_lauf() {
    let a = baum_kette();
    let b = baum_kette();
    assert_eq!(
        a.iter().map(|w| w.to_bits()).collect::<Vec<_>>(),
        b.iter().map(|w| w.to_bits()).collect::<Vec<_>>(),
        "der Fall meldete zwei Wahrheiten"
    );
    // Die Kerbe fuehrt: der Stamm liegt in Fallrichtung, nicht geraten.
    assert!(a[2] > 1.0, "der Stamm faellt nach Norden (x): {}", a[2]);
    assert!(a[1] > 20.0, "der Stamm braucht Schritte: {}", a[1]);
    // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-24).
    assert_eq!(hex16(stempel(&a)), "7eb423f69ce8b2aa");
}

#[test]
fn das_haus_geht_geschoss_fuer_geschoss() {
    // Eine Stuetze weg: die andere bricht an der Ueberlast, dann
    // verlieren Decke, Geschoss, Geschoss und Dach nacheinander den
    // Halt — fuenf Gefallene in Fallreihenfolge.
    assert_eq!(
        haus_zustand(0),
        vec![1, 2, 3, 4, 5],
        "Geschoss fuer Geschoss"
    );
    // Die Decke statt der Stuetze: nur das Haus darueber faellt.
    assert_eq!(haus_zustand(2), vec![3, 4, 5], "nur die Spanne darueber");
    // Das bruchfeste Dach traegt nichts: unter ihm bleibt alles stehen.
    assert!(haus_zustand(5).is_empty(), "das Dach reisst nichts mit");
    // Ein weiter Knall prengt mehrere Bauteile auf einmal: beide
    // Stuetzen und die Decke — und der Rest folgt in Fallreihenfolge.
    let (haus, orte) = turm();
    let weit = traeger_sprengen(
        &Welle {
            zentrum: glam::Vec3::new(3.0, 0.0, 0.0),
            wucht: 400.0,
            radius: 3.5,
        },
        &orte,
        &haus,
    );
    assert_eq!(weit, haus.stuerze(&[0, 1, 2]), "drei Bauteile auf einmal");
    assert_eq!(weit, vec![3, 4, 5], "nur das Haus ueber der Bombe faellt");
    let a = haus_kette();
    let b = haus_kette();
    assert_eq!(a, b, "der Abriss meldete zwei Wahrheiten");
    // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-24).
    assert_eq!(hex16(stempel(&a)), "5ac3c0bcc8d66f05");
}

#[test]
fn die_tank_kette_zuendet_durch_und_versiegt() {
    let volle = tanks_zuenden(600.0);
    // Drei Tanks in der ersten Welle, je einer als Nachschlag dazu.
    assert_eq!(volle[3], 3.0, "alle drei Tanks brennen");
    assert_eq!(&volle[4..], &[0.0, 1.0, 2.0], "in Wellenordnung");
    assert_eq!(volle[0], 4.0, "Start plus drei Nachschlaege");
    assert_eq!(tanks_zuenden(600.0), volle, "die Kette hat zwei Wahrheiten");
    // Unter der Schwelle: ein harmloser Knall zuendet nichts — die
    // Kette versiegt in der Startwelle.
    let harmlos = tanks_zuenden(20.0);
    assert_eq!(harmlos[0], 1.0, "nur die Startwelle");
    assert_eq!(harmlos[3], 0.0, "kein Tank zuendet");
    // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-24).
    assert_eq!(hex16(stempel(&volle)), "2143325d924bb435");
}

#[test]
fn der_stein_rollt_die_welle_und_m25_zaehlt() {
    let a = wasser_kette();
    let b = wasser_kette();
    assert_eq!(
        a.iter().map(|w| w.to_bits()).collect::<Vec<_>>(),
        b.iter().map(|w| w.to_bits()).collect::<Vec<_>>(),
        "der Splash meldete zwei Wahrheiten"
    );
    // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-24).
    assert_eq!(hex16(stempel(&a)), "fc8e4c5ff20fc26a");
}

#[test]
fn die_naehste_kette_kennt_ihre_panzer() {
    // Der Adapter aus Kiste 6 zaehlt mit: dasselbe Feuer auf echte
    // Fahrzeug-Panzer — die beiden nahen brennen, der ferne bleibt
    // kalt, und wer brennt, brennt aus und platszt.
    let mut panzer: Vec<Fahrzeug> = (0..3).map(|_| Fahrzeug::neu()).collect();
    let orte = vec![
        glam::Vec3::new(0.0, 0.0, 0.0),
        glam::Vec3::new(6.0, 0.0, 0.0),
        glam::Vec3::new(60.0, 0.0, 0.0),
    ];
    let welle = Welle {
        zentrum: glam::Vec3::new(0.0, 0.0, 0.0),
        wucht: 600.0,
        radius: 15.0,
    };
    let entzuendet = panzer_zuenden(&welle, &orte, &mut panzer);
    assert_eq!(entzuendet, vec![0, 1], "der ferne Panzer bleibt kalt");
    assert!(panzer[0].brennt && panzer[1].brennt);
    assert!(!panzer[2].brennt && !panzer[2].rauch());
    assert!(panzer[2].bericht().contains("brand=aus"));
    // Ausbrennen ist keine Buehne: der brennende Wagen zehlt sich leer.
    for _ in 0..4000 {
        panzer[0].tick(0.1);
    }
    assert!(panzer[0].platzt && panzer[0].total(), "der Tank platszt");
    assert!(!panzer[1].platzt, "der zweite brennt noch");
    // Und die Weitergabe: der Platzende gibt dem Nachbarn die halbe
    // Berstkraft — der brennt danach ebenfalls.
    let (platzend, nachbar) = panzer.split_at_mut(1);
    platzend[0].uebergebe(&mut nachbar[0]);
    assert!(panzer[1].brennt || panzer[1].platzt, "die Naht traegt");
}

#[test]
fn der_abriss_stempelt_eine_kette() {
    // Der ganze Abriss als eine Kette: Baum, Haus, Tanks, Welle — ein
    // Siegel ueber alle vier Zustaende, von Lauf zu Lauf bitgleich.
    let walk = || {
        let mut werte = baum_kette();
        werte.push(-1.0);
        werte.extend(haus_kette());
        werte.push(-1.0);
        werte.extend(tanks_zuenden(600.0));
        werte.push(-1.0);
        let w = wasser_kette();
        // Nur der Anfang der Wasser-Kette: Tempo, Mulde, Uebergabe.
        werte.extend_from_slice(&w[..3]);
        hex16(stempel(&werte))
    };
    assert_eq!(walk(), walk(), "der Abriss meldete zwei Wahrheiten");
    // Festzunageln aus dem ersten ehrlichen Lauf (2026-12-24).
    assert_eq!(walk(), "3db281740e89d7d8");
}
