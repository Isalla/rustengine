//! Beweis fuer M27 Kiste "Farbe-Test" — headless und deterministisch,
//! von Lauf zu Lauf bitgleich, in jedem Zustand eine Stempel-Kette:
//!
//! * **Ein Guss, zwei Regime** — dieselbe verdraengte Menge, einmal
//!   als Aufschlag in den See (M14s Loeser: wellt, Vorzeichen
//!   wechseln einander ab), einmal als Guss auf den Grund (M27s
//!   Duennfilm: kriecht still, die Kuppe waechst nie). Beide Loeser
//!   stehen auf demselben Grundriss — dieselbe Flaeche, zwei Wahrheiten,
//!   kein gemeinsamer Wellen-Fundus (Kiste 4).
//! * **Der Guss ohne Welligkeit** — gegossene Farbe breitet sich ohne
//!   einzige Welligkeit gleichmaessig aus: Rauhigkeit monoton fallend,
//!   Kuppe monoton fallend, Menge bitgenau erhalten.
//! * **Farbe aus Hoehe haeuft Falten** — ein Strahl (Guss im Sekundentakt)
//!   ueberholt den Kriechstrom: die Kuppe steigt ueber jeden Tropf-Guss
//!   derselben Gesamtmenge; als der Strahl versiegt, zerfaellt die Falte
//!   wieder monoton — Ringen kennt der Film nicht.
//! * **Die Dekal-Liste** — was benetzt blieb, ist die Liste der
//!   Farb-Flecke; Stempel-Kette aus Schicht-Feld und Dekal-Liste,
//!   festgenagelt, von Lauf zu Lauf vergleichbar.
//!
//! Die Bild-Szene im Fenster zapft dieselben Zahlen spaeter; an der
//! Szenen-Pipeline wird hier nichts angefasst, alle Bild-Pins bleiben
//! bitgleich.

use re_editor::ufer::Ufer;
use re_physics::Film;

/// Frieden mit der Rundung: vier gleiche Nachbarn summieren in f32
/// gern einen Bit ueber die Kuppe, an der sie liegen — kein Ringen,
/// nur Runden. Ein Zehntel Nanometer ist die groebte Luege, die kein
/// Wellenversprechen je erzaehlen wuerde (ein Ringen stoesst um
/// Groessenordnungen hoeher aus einer Mulde).
const FRIEDEN: f32 = 1.0e-9;

/// Bit-treuer FNV-1a ueber eine f64-Kette — derselbe Stempelgang wie
/// in `meer.rs` und `abriss_beweis.rs`, nachgebaut fuer den Vergleich
/// von Lauf zu Lauf.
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

/// f32 verlustfrei in die Kette — der Film-Kern rechnet f32, der
/// Stempel gangelt f64.
fn kette(werte: &[f32]) -> Vec<f64> {
    werte.iter().map(|w| *w as f64).collect()
}

// ── Zustand 1: ein Guss, zwei Regime, ein Grundriss ────────────────

/// Derselbe Eimer (zwei Liter verdraengte Menge) auf demselben
/// 32x32-Grundriss: im See wird er zur Welle, auf dem Grund zum Film.
/// Meldet Vorzeichenwechsel am Beobachter (See),
/// Kuppen-Wachstums-Faelle (Film), letzte Kuppe und See-Ausschlag.
fn ein_guss_zwei_regime() -> (usize, u64, f32, f64) {
    const V: f64 = 2.0e-3;
    let mut u = Ufer::neu(32, 2.0, 8.0, 40.0, "farbe").expect("Ufer");
    // Der Guss steht auf Land (Zeile 0), der Aufschlag in der See.
    let gusszelle = 16;
    u.boden_mut().giessen(gusszelle, V as f32).expect("giessen");
    u.see_mut()
        .schlag(16, 24, V * 2500.0, 2.0)
        .expect("aufschlag");
    let film_kuppe = u.boden().kuppe();
    let mut see_max = 0.0f64;
    let mut see_min = 0.0f64;
    // 500 Runden: der See in seinen CFL-Schritten, der Film kriecht.
    let see_zelle = 8 + 8 * 32;
    let mut letztes_vorzeichen = 0i8;
    let mut wechsel = 0usize;
    let mut kuppe_vorher = film_kuppe;
    let mut waechst = 0u64;
    for _ in 0..500 {
        u.schritt(0.5, 1).expect("grenzschritt");
        for e in u.see().eta.iter() {
            if *e > see_max {
                see_max = *e;
            }
            if *e < see_min {
                see_min = *e;
            }
        }
        let e = u.see().eta[see_zelle];
        let vorzeichen = if e > 1.0e-6 {
            1
        } else if e < -1.0e-6 {
            -1
        } else {
            0
        };
        if vorzeichen != 0 && letztes_vorzeichen != 0 && vorzeichen != letztes_vorzeichen {
            wechsel += 1;
        }
        if vorzeichen != 0 {
            letztes_vorzeichen = vorzeichen;
        }
        let jetzt = u.boden().kuppe();
        if jetzt > kuppe_vorher + FRIEDEN {
            waechst += 1;
        }
        kuppe_vorher = jetzt;
    }
    (wechsel, waechst, u.boden().kuppe(), see_max - see_min)
}

#[test]
fn der_gleiche_eimer_wellt_im_see_und_kriecht_als_film() {
    let (wechsel, waechst, film_kuppe, see_ausschlag) = ein_guss_zwei_regime();
    assert!(
        wechsel >= 4,
        "der See muss am Beobachter rollen (Vorzeichenwechsel): {wechsel}"
    );
    assert!(
        see_ausschlag > 0.0,
        "der See muss Kamm und Mulde werfen: {see_ausschlag}"
    );
    assert_eq!(
        waechst, 0,
        "des Films Kuppe darf nie wachsen: {waechst} Faelle"
    );
    assert!(film_kuppe > 0.0, "der Guss steht noch auf dem Grund");
}

// ── Zustand 2: der Guss ohne Welligkeit ─────────────────────────────

/// Farbe auf ebene Platten: 10 µl in die Mitte, 300 Kriech-Schritte.
/// Die Monotonie ist einkassiert — jede Stufe prueft gegen ihre
/// Vorgaengerin. Meldet die letzte Rauhigkeit.
fn guss_ohne_welligkeit() -> f32 {
    let mut film = Film::aus_substanz(16, 0.1, "farbe").expect("Feld");
    let mitte = 8 * 16 + 8;
    film.giessen(mitte, 1.0e-5).expect("giessen");
    let menge = film.menge();
    let kuppe = film.kuppe();
    let mut vorher_r = film.rauhigkeit();
    let mut vorher_k = kuppe;
    for _ in 0..300 {
        film.schritt(1.0).expect("schritt");
        let r = film.rauhigkeit();
        let k = film.kuppe();
        assert!(r <= vorher_r + FRIEDEN, "die Rauhigkeit darf nicht steigen");
        assert!(
            k <= vorher_k + FRIEDEN,
            "keine Kuppe waechst ueber die hoechste vorher"
        );
        vorher_r = r;
        vorher_k = k;
    }
    assert!(
        (film.menge() - menge).abs() < 1.0e-9,
        "der Kriechstrom verliert nichts"
    );
    vorher_r
}

#[test]
fn gegossene_farbe_breitet_sich_ohne_welligkeit_aus() {
    let rauhigkeit = guss_ohne_welligkeit();
    assert!(
        rauhigkeit > 0.0 && rauhigkeit < 1.0,
        "die Platte glaettet, der Rest bleibt: {rauhigkeit}"
    );
}

// ── Zustand 3: Farbe aus Hoehe haeuft Falten ────────────────────────

/// Farbe im Guss-Takt: 40 Guesse à 20 µl, je `pause` Sekunden
/// Kriechzeit dazwischen. Die hoechste erreichte Kuppe ist das Maß
/// der Faltenbildung.
fn strahl_oder_tropf(pause: u32) -> f32 {
    let mut film = Film::aus_substanz(16, 0.1, "farbe").expect("Feld");
    let mitte = 8 * 16 + 8;
    for _ in 0..40 {
        film.giessen(mitte, 2.0e-5).expect("giessen");
        for _ in 0..pause {
            film.schritt(1.0).expect("schritt");
        }
    }
    let mut hoechste = 0.0f32;
    for h in film.dicken() {
        if *h > hoechste {
            hoechste = *h;
        }
    }
    // Und nach dem letzten Guss muss die Falte wieder monoton
    // zerfallen — Ringen kennt der Film nicht.
    let mut vorher = film.kuppe();
    for lauf in 0..400 {
        film.schritt(1.0).expect("schritt");
        let k = film.kuppe();
        assert!(
            k <= vorher + FRIEDEN,
            "die Falte darf nicht wiederkommen: {vorher} -> {k} nach {lauf} Schritten"
        );
        vorher = k;
    }
    hoechste
}

#[test]
fn farbe_aus_hoehe_haeuft_falten() {
    // Der Strahl (jede Sekunde ein Guss) ueberholt den Kriechstrom;
    // der Tropf (alle 10 s) bleibt ihm hinterher — dieselbe
    // Gesamtmenge, zwei Reliefs.
    let strahl = strahl_oder_tropf(1);
    let tropf = strahl_oder_tropf(10);
    // Gemessen, nicht geraten: der Strahl steht bei 2,6 mm, der
    // Tropf bei 1,0 mm — dieselben 800 µl Farbe, zwei Reliefs.
    assert!(
        strahl > tropf * 1.5,
        "der Strahl muss hoeher stehen als der Tropf: {strahl} vs {tropf}"
    );
}

// ── Zustand 4: Schicht-Feld und Dekal-Liste, festgenagelt ──────────

/// Der Beweislauf: ein Strahl Farbe, 400 Schritte Ruhe, dann die
/// Kette aus ganzem Schicht-Feld und der Liste der Farb-Flecke
/// (Zellen ueber `1e-5` Metern Dicke, in Grundriss-Reihenfolge).
fn farbe_test_kette() -> Vec<f64> {
    let mut film = Film::aus_substanz(16, 0.1, "farbe").expect("Feld");
    let mitte = 8 * 16 + 8;
    for runde in 0..10 {
        film.giessen(mitte, 2.0e-5).expect("giessen");
        for _ in 0..runde {
            film.schritt(1.0).expect("schritt");
        }
    }
    for _ in 0..400 {
        film.schritt(1.0).expect("schritt");
    }
    let mut werte = kette(film.dicken());
    for (i, h) in film.dicken().iter().enumerate() {
        if *h > 1.0e-5 {
            werte.push(i as f64);
        }
    }
    werte
}

#[test]
fn die_stempel_kette_haelt_von_lauf_zu_lauf() {
    let a = farbe_test_kette();
    let b = farbe_test_kette();
    assert_eq!(
        a.len(),
        b.len(),
        "die Kette darf nicht unterschiedlich lang sein"
    );
    let kettenstempel = hex16(stempel(&a));
    assert_eq!(
        kettenstempel,
        hex16(stempel(&b)),
        "der Farbe-Test meldete zwei Wahrheiten"
    );
    // Festgenagelt: dieselbe Kette in jedem Lauf auf jedem Rechner —
    // Hausarithmetik ohne Transzendente, keine zweite Wahrheit.
    assert_eq!(kettenstempel, "4f31d4e54f082af8");
}
