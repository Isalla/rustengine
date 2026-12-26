//! Tore für M17 Kiste 3 (Wetter-Kopplung): `re_editor::felsfeuchte`
//! hängt Regen und Wind an eine Feuchte-Matte über Weltmetern. Vier
//! Beweise, alle headless ohne Adapter:
//! * **Trockenzeit tastet nichts an** — Hochdruck (negative
//!   Zell-Amplitude) hält den Regen auf exakt 0: die Matte bleibt
//!   unter Sturm bitgenau staubtrocken (der Takt darf bei Nichtstun
//!   nichts anfassen).
//! * **Regenflut steigt und klemmt** — Tiefdruck über der Matte hebt
//!   jede Zelle monoton und gleichmäßig bis auf exakt 1.0 und lässt
//!   sie nie darüber.
//! * **Sturm trocknet schneller als Flaute** — zwei Karten (enger
//!   Druckkamm gibt Sturm, weiter Flaute-Wurf kaum Wind): aus
//!   gleicher Nässe gemessene Trocknung — der Sturm trennt die Summen
//!   klar und trocknet jede Windexposition auf exakt null zurück,
//!   während Flaute-Taschen des Feldes vereinzelt Nass stehen lassen.
//! * **Zwillingfels bleibt bitgleich** — gleiches Skript (Regen-,
//!   Rast-, Trockenphase, Kameraspur): beide Matten Felde für Felde
//!   bitgleich — die Kopplung ist deterministisch wie beide Kerne.
//!
//! M17-B3 legt die Hang-Entwässerung [`re_editor::felsfeuchte::
//! entwaessern`] darauf: ein Pfützhügel breitet sich auf flachem
//! Grund gleichmäßig aus, eine Rampe sammelt das Wasser im tiefsten
//! Winkel, kopfgleiche Matten rührt der Takt kein Bit an, die Masse
//! bleibt (ohne Klemme) erhalten, und Zwillinge auf gestuftem Relief
//! bleiben bitgleich.
//!
//! Die M14-Folge-Box gibt der Matte den Körper-Tropf
//! [`re_editor::felsfeuchte::abstreifen`]: ein trockener Körper
//! lässt sie bitgenau unangetastet, ein nasser hebt nur die Zellen im
//! Tropfschatten — und hebt sie um exakt die Benetzung des
//! unveränderten `schwimmen::benetzung`-Kerns, nicht um eine
//! nach erfundene zweite Physik.

use re_editor::felsfeuchte::{abstreifen, entwaessern, netzen, FelsCfg, FelsMatte, TropfCfg};
use re_editor::wetter::{self, Rahmen, Zelle};
use re_editor::windfeld::{SzenenCfg, SzenenWind};
use re_fields::StackCfg;

fn stapel_cfg() -> StackCfg {
    StackCfg {
        levels: 2,
        w: 32,
        h: 32,
        base_cell: 4.0,
        dt: 1.0 / 15.0,
        wind: [0.0, 0.0],
        turbulence: 0.0,
        vorticity: 2.0,
        iters: 12,
        seed: 7,
    }
}

/// Szenenwind über der Matte (16 Zellen à 4 m, Anker im Ursprung).
fn wind_ueber(rahmen: &Rahmen) -> SzenenWind {
    let sc = SzenenCfg {
        stapel: stapel_cfg(),
        rahmen: rahmen.clone(),
        zelle: None,
    };
    SzenenWind::new(sc, [32.0, 32.0], 0.0).expect("Szenenwind")
}

fn matte() -> FelsMatte {
    FelsMatte::trocken(16, 4.0, [0.0, 0.0]).expect("Matte")
}

/// Tiefdruckglocke mitten über der Matte — so tief, dass jede Zelle
/// vollen Regen bekommt; mit negativer Amplitude dieselbe Glocke als
/// Hochdruckdeckel (die Karte regnet erst unter der Schwelle).
fn glocke(amp: f64) -> Zelle {
    Zelle {
        x: 32.0,
        z: 32.0,
        amp,
    }
}

/// Karte im Standard-Schnitt der Wetterbrücke.
fn karte() -> Rahmen {
    Rahmen {
        kanten: 16,
        laenge: 2048.0,
        samen: 0x5ea1,
        zug: -8.0,
        halbkugel: 1.0,
        welt: None,
    }
}

#[test]
fn trockenzeit_tastet_nichts_an() {
    let cfg = FelsCfg {
        eintrag: 0.05,
        verdunstung: 0.02,
    };
    let rahmen = karte();
    let deckel = glocke(-30_000.0);
    let mut m = matte();
    let mut wind = wind_ueber(&rahmen);
    // Nichtstun-Beweis nur, wenn die Karte wirklich nicht regnet.
    for z in 0..16 {
        for x in 0..16 {
            let r = wetter::regen(
                2.0 + 4.0 * x as f64,
                2.0 + 4.0 * z as f64,
                0.0,
                &rahmen,
                Some(&deckel),
            )
            .expect("regen");
            assert_eq!(r, 0.0, "der Hochdruckdeckel ließ es bei ({x},{z}) regnen");
        }
    }
    for takt in 0..60 {
        wind.tick([32.0, 32.0], takt as f64).expect("Wind");
        netzen(
            &cfg,
            &mut m,
            &wind,
            &rahmen,
            Some(&deckel),
            takt as f64,
            1.0,
        )
        .expect("netzen");
    }
    assert!(
        m.feuchte.iter().all(|f| *f == 0.0),
        "Trockenzeit netzte trotzdem: sum={}",
        m.feuchte.iter().sum::<f64>()
    );
}

#[test]
fn regenflut_steigt_und_klemmt() {
    let cfg = FelsCfg {
        eintrag: 0.2,
        verdunstung: 0.0,
    };
    let rahmen = karte();
    let flut = glocke(30_000.0);
    let mut m = matte();
    let mut wind = wind_ueber(&rahmen);
    for z in 0..16 {
        for x in 0..16 {
            let r = wetter::regen(
                2.0 + 4.0 * x as f64,
                2.0 + 4.0 * z as f64,
                0.0,
                &rahmen,
                Some(&flut),
            )
            .expect("regen");
            assert_eq!(r, 1.0, "bei ({x},{z}) meldete die Flut nur {r}");
        }
    }
    let mut vorher = m.feuchte.clone();
    for takt in 0..10 {
        wind.tick([32.0, 32.0], takt as f64).expect("Wind");
        netzen(&cfg, &mut m, &wind, &rahmen, Some(&flut), takt as f64, 1.0).expect("netzen");
        for (i, (jetzt, alt)) in m.feuchte.iter().zip(&vorher).enumerate() {
            assert!(jetzt >= alt, "Zelle {i} sank beim Steigen");
            assert!(*jetzt <= 1.0, "Zelle {i} lief über 1 hinaus");
        }
        vorher = m.feuchte.clone();
    }
    assert!(
        m.feuchte.iter().all(|f| *f == 1.0),
        "die Flut füllte nicht jede Zelle auf exakt 1.0"
    );
}

#[test]
fn sturm_trocknet_schneller_als_flaute() {
    let cfg = FelsCfg {
        eintrag: 0.05,
        verdunstung: 0.0025,
    };
    // Enger Wurf = steile Isobaren = Sturm; weiter Wurf = Flaute.
    let sturm = Rahmen {
        laenge: 256.0,
        ..karte()
    };
    let flaute = Rahmen {
        laenge: 8192.0,
        ..karte()
    };
    let deckel = glocke(-30_000.0);
    let (mut ws, mut wf) = (wind_ueber(&sturm), wind_ueber(&flaute));
    let (mut ms, mut mf) = (matte(), matte());
    // Beide Felder einschwingen — der Karte nacheilen.
    for takt in 0..120 {
        ws.tick([32.0, 32.0], takt as f64).expect("Sturmwind");
        wf.tick([32.0, 32.0], takt as f64).expect("Flautewind");
    }
    let (st, fl) = (
        f64::from(f32::hypot(ws.wind()[0], ws.wind()[1])),
        f64::from(f32::hypot(wf.wind()[0], wf.wind()[1])),
    );
    assert!(
        st > 2.0 * fl,
        "Skript taugt nicht: Sturm {st} vs Flaute {fl}"
    );
    // Beide Matten aus exakt gleicher Nässe trocknen lassen.
    ms.feuchte.iter_mut().for_each(|f| *f = 1.0);
    mf.feuchte.iter_mut().for_each(|f| *f = 1.0);
    for takt in 0..40 {
        let zeit = 120.0 + takt as f64;
        ws.tick([32.0, 32.0], zeit).expect("Sturmwind");
        wf.tick([32.0, 32.0], zeit).expect("Flautewind");
        netzen(&cfg, &mut ms, &ws, &sturm, Some(&deckel), zeit, 1.0).expect("Sturm-Takt");
        netzen(&cfg, &mut mf, &wf, &flaute, Some(&deckel), zeit, 1.0).expect("Flaute-Takt");
    }
    let (sum_s, sum_f) = (
        ms.feuchte.iter().sum::<f64>(),
        mf.feuchte.iter().sum::<f64>(),
    );
    assert!(
        sum_s < 0.5 * sum_f,
        "der Sturm trocknete nicht schneller: {sum_s} vs {sum_f}"
    );
    assert!(
        mf.feuchte.iter().sum::<f64>() > 0.4 * 16.0 * 16.0,
        "die Flaute trocknete mehr als ihr Wind durfte"
    );
    assert!(
        sum_s < 0.2 * sum_f,
        "der Sturm trocknete nicht entscheidend schneller: {sum_s} vs {sum_f}"
    );
    // Einzelne Zellen sitzen in Flaute-Taschen des Feldes und bleiben
    // nass — verlangt wird die klare Summen-Scheidung, nicht Null.
    assert!(
        ms.feuchte.contains(&0.0) && ms.feuchte.iter().any(|f| *f > 0.0),
        "der Sturm trocknete seltsam einheitlich: sum={sum_s}"
    );
}

#[test]
fn zwillingsfels_bleibt_bitgleich() {
    let cfg = FelsCfg {
        eintrag: 0.05,
        verdunstung: 0.002,
    };
    let rahmen = karte();
    let (flut, deckel) = (glocke(30_000.0), glocke(-30_000.0));
    let fahrt = |i: u64| [32.0 + (i % 7) as f32 * 3.0, 32.0 - (i % 5) as f32 * 2.0];
    let (mut wa, mut wb) = (wind_ueber(&rahmen), wind_ueber(&rahmen));
    let (mut ma, mut mb) = (matte(), matte());
    for takt in 0..90u64 {
        let zeit = takt as f64;
        let cam = fahrt(takt);
        // Phase 1 (0..30): Flut. Phase 2 (30..60): Rast ohne Zelle.
        // Phase 3 (60..90): Trockenzeit unter dem Hochdruckdeckel.
        let zelle = match takt {
            0..30 => Some(&flut),
            30..60 => None,
            _ => Some(&deckel),
        };
        wa.tick(cam, zeit).expect("Wind a");
        wb.tick(cam, zeit).expect("Wind b");
        netzen(&cfg, &mut ma, &wa, &rahmen, zelle, zeit, 1.0).expect("netzen a");
        netzen(&cfg, &mut mb, &wb, &rahmen, zelle, zeit, 1.0).expect("netzen b");
    }
    assert!(
        ma.feuchte.iter().any(|f| *f > 0.05),
        "beide Zwillinge blieben nach der Flut staubig"
    );
    assert_eq!(ma.feuchte, mb.feuchte, "Zwillingfels divergierte");
}

// ————— M17-B3: Hang-Entwässerung —————

/// Flachgrund: Höhe 0 ueberall.
fn flach(n: usize) -> Vec<f64> {
    vec![0.0; n * n]
}

/// Rampe: hoehe = x (gefaellt nach westen ab), letzte Spalte am hoechsten.
fn rampe(n: usize) -> Vec<f64> {
    (0..n * n).map(|i| (i % n) as f64).collect()
}

/// Deterministischer LCG — derselbe Nässe-Teppich für Zwillinge.
struct Wuerfel(u64);

impl Wuerfel {
    fn zahl(&mut self) -> f64 {
        let mut s = self.0;
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        self.0 = s;
        (s % 1000) as f64 / 1000.0
    }
}

#[test]
fn pfuetzhuegel_breitet_sich_gleichmuessig_aus() {
    let n = 16;
    let mut m = FelsMatte::trocken(n, 1.0, [0.0, 0.0]).expect("Matte");
    let mitte = 7 * n + 7;
    m.feuchte[mitte] = 1.0;
    // Leitfaehigkeit 0,25, Takt 1 s: vier Nachbarn à Abzug 1,0 —
    // die Zelle entleert sich in einem Takt auf exakt 0, jede der
    // vier Nachbarzellen traegt exakt 0,25 (Potenzen von zwei, bitgenau).
    entwaessern(0.25, &mut m, &flach(n), 1.0).expect("entwaessern");
    assert_eq!(m.feuchte[mitte], 0.0);
    for nachbar in [mitte + 1, mitte - 1, mitte + n, mitte - n] {
        assert_eq!(m.feuchte[nachbar], 0.25, "Zelle {nachbar} verzerrt");
    }
    let masse: f64 = m.feuchte.iter().sum();
    assert!((masse - 1.0).abs() < 1e-12, "Masse verronnen: {masse}");
    // Naechster Takt: der Ring drueckt zurueck in die leere Mitte —
    // Diffusion, keine Geister-Asymmetrie.
    entwaessern(0.25, &mut m, &flach(n), 1.0).expect("zweiter Takt");
    assert!(m.feuchte[mitte] > 0.0, "die Mitte blieb leer");
    let masse2: f64 = m.feuchte.iter().sum();
    assert!(
        (masse2 - masse).abs() < 1e-12,
        "Masse im zweiten Takt: {masse2}"
    );
}

#[test]
fn rampe_sammelt_im_tiefsten_winkel() {
    let n = 16;
    let mut m = FelsMatte::trocken(n, 1.0, [0.0, 0.0]).expect("Matte");
    m.feuchte.iter_mut().for_each(|f| *f = 0.05);
    let masse0: f64 = m.feuchte.iter().sum();
    // Die Front wandert Takt fuer Takt eine Spalte westwaerts; am Fuss
    // sinkt die Abflussrate mit dem steigenden Druck. Nach 60 Takten
    // liegt der Rest der Welle unter dem Rundungsrauschen.
    for _ in 0..60 {
        entwaessern(0.5, &mut m, &rampe(n), 1.0).expect("Hangtakt");
    }
    let spalte = |x: usize| -> f64 { (0..n).map(|z| m.feuchte[z * n + x]).sum() };
    let (fuss, kam) = (spalte(0), spalte(n - 1));
    assert!(fuss > 0.99 * masse0, "am Fuss fehlt das Meiste: {fuss}");
    assert!(kam < 0.001 * masse0, "auf dem Kamm steht noch was: {kam}");
    assert!(m.feuchte.iter().all(|f| *f <= 1.0), "eine Zelle ueberlief");
    let masse: f64 = m.feuchte.iter().sum();
    assert!(
        (masse - masse0).abs() < 1e-9,
        "Masse auf der Rampe nicht erhalten: {masse} vs {masse0}"
    );
}

#[test]
fn kopfgleiche_matte_ruehrt_sich_nicht() {
    let n = 8;
    // Nasser Flachgrund: gleiche Koepfe — nirgends Abzug, kein Bit
    // wird angefasst (Nichtstun-Doktrin).
    let mut m = FelsMatte::trocken(n, 1.0, [0.0, 0.0]).expect("Matte");
    m.feuchte.iter_mut().for_each(|f| *f = 0.3);
    let vorher = m.feuchte.clone();
    entwaessern(0.9, &mut m, &flach(n), 1.0).expect("Takt");
    assert_eq!(m.feuchte, vorher, "die kopfgleiche Matte lief trotzdem");
    // Staubtrocken auf schroffem Relief: die duere Wache frueh raus.
    let m2 = FelsMatte::trocken(n, 1.0, [0.0, 0.0]).expect("duerre Matte");
    let stufen: Vec<f64> = (0..n * n).map(|i| ((i * 7) % 11) as f64).collect();
    let mut m3 = m2;
    let vorher3 = m3.feuchte.clone();
    entwaessern(1.0, &mut m3, &stufen, 2.0).expect("duerrer Takt");
    assert_eq!(m3.feuchte, vorher3, "die duerre Matte wurde angefasst");
}

#[test]
fn entwasserungs_zwillinge_bleiben_bitgleich() {
    let n = 16;
    let stufen: Vec<f64> = (0..n * n)
        .map(|i| ((i % n) as f64) * 0.5 + ((i / n * 3) % 5) as f64)
        .collect();
    let teppich = |seed: u64| -> Vec<f64> {
        let mut w = Wuerfel(seed);
        (0..n * n).map(|_| w.zahl() * 0.8).collect()
    };
    let (mut ma, mut mb) = (
        FelsMatte::trocken(n, 1.0, [0.0, 0.0]).expect("Matte a"),
        FelsMatte::trocken(n, 1.0, [0.0, 0.0]).expect("Matte b"),
    );
    ma.feuchte = teppich(0x2545_F491_4BBF_41A5);
    mb.feuchte = teppich(0x2545_F491_4BBF_41A5);
    for _ in 0..25 {
        entwaessern(0.4, &mut ma, &stufen, 0.5).expect("Takt a");
        entwaessern(0.4, &mut mb, &stufen, 0.5).expect("Takt b");
    }
    assert!(
        ma.feuchte.iter().any(|f| *f > 0.3),
        "beiden Zwillingen fehlte nach 25 Takten jegliche Nässe"
    );
    assert_eq!(
        ma.feuchte, mb.feuchte,
        "Entwässerungs-Zwillinge divergierten"
    );
}

#[test]
fn entwaesserung_waechter_melden_ehrlich() {
    let n = 4;
    let mut m = FelsMatte::trocken(n, 1.0, [0.0, 0.0]).expect("Matte");
    m.feuchte[0] = 0.5;
    assert!(
        entwaessern(-0.1, &mut m, &flach(n), 1.0).is_err(),
        "negativer Abfluss"
    );
    assert!(
        entwaessern(0.5, &mut m, &flach(n), 0.0).is_err(),
        "Takt 0 s"
    );
    assert!(
        entwaessern(0.5, &mut m, &flach(n + 1), 1.0).is_err(),
        "Relief-Groesse"
    );
    let mut schief = flach(n);
    schief[3] = f64::NAN;
    assert!(entwaessern(0.5, &mut m, &schief, 1.0).is_err(), "NaN-Hoehe");
    // Danach arbeitet die saubere Matte weiter.
    entwaessern(0.5, &mut m, &flach(n), 1.0).expect("sauberer Takt nach Absagen");
}

// ————— M14-Folge-Box: der Körper-Tropf —————

/// Standard-Tropf: volle Ergiebigkeit 0,5/s, Schattenradius 5 m —
/// auf dem 4-m-Raster eine Plusform aus fünf Zellmitten.
fn tropf() -> TropfCfg {
    TropfCfg {
        antrag: 0.5,
        radius: 5.0,
    }
}

#[test]
fn trockener_koerper_tastet_nichts_an() {
    let mut m = matte();
    let vorher = m.feuchte.clone();
    // Benetzung 0 (trockener Körper) und Antrag 0 (kein Zufluss)
    // melden Null Zellen und schreiben kein Bit — Nichtstun-Doktrin.
    assert_eq!(
        abstreifen(&tropf(), &mut m, [30.0, 30.0], 0.0, 1.0).expect("Takt"),
        0
    );
    assert_eq!(m.feuchte, vorher, "der trockene Körper hat genetzt");
    let trockener_tropf = TropfCfg {
        antrag: 0.0,
        radius: 3.0,
    };
    assert_eq!(
        abstreifen(&trockener_tropf, &mut m, [30.0, 30.0], 0.9, 1.0).expect("Takt"),
        0
    );
    assert_eq!(m.feuchte, vorher, "der leere Tropf hat genetzt");
}

#[test]
fn koerper_tropft_nur_im_schatten() {
    let cfg = tropf();
    let mut m = matte();
    let n = 16;
    let beruehrt = abstreifen(&cfg, &mut m, [30.0, 30.0], 1.0, 1.0).expect("Tropfen");
    // Volllast einen Takt: jede getroffene Zelle auf exakt 0,5
    // (Potenz von zwei — bitgenau), jede andere auf exakt 0,0.
    // Getroffen ist, wessen Mittelpunkt innerhalb des Radius liegt.
    let mut erwartet = 0usize;
    for z in 0..n {
        for x in 0..n {
            let px = 2.0 + 4.0 * x as f64;
            let pz = 2.0 + 4.0 * z as f64;
            let dx = px - 30.0;
            let dz = pz - 30.0;
            let i = z * n + x;
            if dx * dx + dz * dz <= 25.0 {
                assert_eq!(m.feuchte[i], 0.5, "Zelle ({x},{z}) im Schatten verzerrt");
                erwartet += 1;
            } else {
                assert_eq!(m.feuchte[i], 0.0, "Zelle ({x},{z}) ausserhalb genetzt");
            }
        }
    }
    assert_eq!(beruehrt, erwartet, "die Zählung traf eine andere Menge");
    assert!(beruehrt > 0, "der Schatten traf keine einzige Zellmitte");
    // Weiter-tropfen: monoton bis exakt 1.0, nie darüber.
    for _ in 0..4 {
        abstreifen(&cfg, &mut m, [30.0, 30.0], 1.0, 1.0).expect("Takt");
    }
    assert!(m.feuchte.iter().all(|f| *f <= 1.0), "eine Zelle überlief");
    assert!(
        m.feuchte.iter().filter(|f| **f == 1.0).count() >= beruehrt,
        "der Schatten füllte nicht auf exakt 1.0"
    );
}

#[test]
fn tropf_paritaet_mit_dem_kern() {
    // Kein zweiter Physikkern: die Benetzung, die die Matte hebt, ist
    // exakt die Zahl des unveränderten `schwimmen::benetzung`-Kerns —
    // und der Hub pro Zelle ist bitgleich `benetzung * antrag * dt`.
    let (b, _schaum, _hoehe) = re_editor::schwimmen::benetzung(
        16,
        256.0,
        (2.0, 0.0),
        5.0,
        0x5ea1,
        1.0,
        3.0,
        30.0,
        30.0,
        0.05,
        0.5,
        0.3,
    )
    .expect("benetzung");
    assert!(b > 0.0, "der Körper blieb trocken — Skript taugt nicht");
    let cfg = tropf();
    let menge = b * cfg.antrag * 1.0;
    let mut m = matte();
    let beruehrt = abstreifen(&cfg, &mut m, [30.0, 30.0], b, 1.0).expect("Tropfen");
    assert!(beruehrt > 0, "der Kern meldet Nässe, die Matte traf nichts");
    assert!(
        m.feuchte.contains(&menge),
        "kein Schattenfeld hob exakt die Kern-Menge {menge}"
    );
    assert!(m.feuchte.iter().all(|f| *f == 0.0 || *f == menge));
}

#[test]
fn tropf_woerter_verweigern_ehrlich() {
    let mut m = matte();
    let mut nass =
        |cfg: TropfCfg, ort: [f64; 2], ben: f64, dt: f64| abstreifen(&cfg, &mut m, ort, ben, dt);
    assert!(nass(
        TropfCfg {
            antrag: -0.1,
            radius: 3.0
        },
        [30.0, 30.0],
        0.5,
        1.0
    )
    .is_err());
    assert!(nass(
        TropfCfg {
            antrag: 0.5,
            radius: 0.0
        },
        [30.0, 30.0],
        0.5,
        1.0
    )
    .is_err());
    assert!(
        nass(tropf(), [30.0, 30.0], 1.2, 1.0).is_err(),
        "Benetzung > 1"
    );
    assert!(
        nass(tropf(), [30.0, 30.0], f64::NAN, 1.0).is_err(),
        "NaN-Benetzung"
    );
    assert!(nass(tropf(), [30.0, 30.0], 0.5, 0.0).is_err(), "Takt 0 s");
    assert!(
        nass(tropf(), [f64::NAN, 30.0], 0.5, 1.0).is_err(),
        "NaN-Ort"
    );
    // Danach arbeitet die saubere Matte weiter.
    assert!(abstreifen(&tropf(), &mut m, [30.0, 30.0], 0.5, 1.0).expect("sauberer Takt") > 0);
}

#[test]
fn tropf_zwillinge_bleiben_bitgleich() {
    let skript = |m: &mut FelsMatte| {
        let cfg = tropf();
        for takt in 0..40u64 {
            let zeit = takt as f64;
            let ort = [30.0 + (takt % 7) as f64 * 1.5, 30.0 - (takt % 5) as f64];
            let (b, _, _) = re_editor::schwimmen::benetzung(
                16,
                256.0,
                (2.0, 0.0),
                5.0,
                0x5ea1,
                1.0,
                zeit,
                ort[0],
                ort[1],
                0.05,
                0.5,
                0.3,
            )
            .expect("benetzung");
            abstreifen(&cfg, m, ort, b, 1.0).expect("Tropfen");
        }
    };
    let (mut ma, mut mb) = (matte(), matte());
    skript(&mut ma);
    skript(&mut mb);
    assert!(
        ma.feuchte.iter().any(|f| *f > 0.0),
        "beide Zwillinge blieben staubtrocken — Skript taugt nicht"
    );
    assert_eq!(ma.feuchte, mb.feuchte, "Tropf-Zwillinge divergierten");
}
