//! Tore für M17 Kasten 2 (lebender Konsument): der Lichtstrom
//! `re_editor::lichtstrom::Lichtstrom` führt Radiance Cascades als
//! Fenster um die Kamera — Snap-Anker, Schiebezug, Takte. Vier
//! Beweise, alle headless ohne Adapter:
//! * **Mikrobewegung ruht** — zwei Ströme, eine Zelle, zwei Kameras:
//!   Bewegung unterhalb der Snap-Schwelle hält Fenster und Feld
//!   bitgleich, der Stream schimmert nicht.
//! * **Kameraspur ohne Erlöschen** — Rundfahrt über je 13 Zellen hin
//!   und zurück unter dem Vollbreitenhimmel: die Mitte bleibt hell
//!   und springt nicht um mehr als die Hälfte — das Licht wandert
//!   mit; die Rückfahrt findet die Startkammer wieder. (Die Fahrt
//!   bleibt binnen Landes: Über die Weltkante geschobene Fenster
//!   dürfen physikgerecht dunkel ausfransen — das wäre kein Strom-
//!   fehler, sondern die Rand-Doktrin.)
//! * **Frische Kante erblüht** — ein Sprung über den Rand des alten
//!   Fensters hebt einen Emitter aus der Schwarzwelt: nach wenigen
//!   Takten steht Licht an der freigelegten Seite.
//! * **Zwillingsfahrt** — dieselbe Fahrschrift (Zellen, Sprünge,
//!   Mikrojitter) auf zwei Strömen: bitgleiches Kaskadenfeld in
//!   jedem Takt — der Stream ist deterministisch wie der Kern.

use re_editor::lichtstrom::{Lichtstrom, StromCfg};
use re_render::gi::{grid_dim, RcConfig, RcScene};

fn kaskade() -> RcConfig {
    RcConfig {
        start_texels: 4,
        angles: vec![8; 8],
        ambient: [0.02, 0.02, 0.02],
    }
}

/// Strom auf 64·64-Welt: Fenster halbe Szenenbreite, vier Züge je
/// Takt, Snap auf eine Level-0-Zelle.
fn strom(welt: RcScene, cam: [f32; 2]) -> Lichtstrom {
    let k = kaskade();
    let g0 = grid_dim(&k, welt.width.max(welt.height), 0);
    let cfg = StromCfg {
        kaskade: k,
        weite: 0.5,
        zuege: 4,
    };
    let snap = cfg.raster_kante(g0);
    Lichtstrom::new(cfg, snap, welt, cam)
}

/// Himmel über Texel 36, volle Breite — bei jeder Kamera x sichtbar.
fn himmelwelt() -> RcScene {
    let mut welt = RcScene::new(64, 64);
    welt.fill_rect(0, 36, 64, 28, [255, 255, 255, 0]);
    welt
}

#[test]
fn mikrobewegung_laesst_den_strom_ruhen() {
    let mut a = strom(himmelwelt(), [0.35, 0.40]);
    let mut b = strom(himmelwelt(), [0.35, 0.40]);
    for _ in 0..40 {
        a.tick([0.35, 0.40]);
        b.tick([0.35, 0.40]);
    }
    assert!(
        a.rc().levels.iter().flatten().any(|v| v[0] > 1.0),
        "warmgelaufener Strom zeigt kein Licht"
    );
    // Beide Kameras bleiben in derselben Snap-Kammer (Raster 0.03125):
    // 0.351 und 0.3525 gehören zur Kammer 3.
    for _ in 0..8 {
        assert!(!a.tick([0.351, 0.40]), "Mikrobewegung meldete Fensterzug");
        assert!(!b.tick([0.3525, 0.40]), "Mikrobewegung meldete Fensterzug");
    }
    assert_eq!(
        a.rc().levels,
        b.rc().levels,
        "Mikrobewegung ließ den Stream schimmern"
    );
}

#[test]
fn kameraspur_schiebt_mit_statt_zu_erloeschen() {
    // Achtung Fensterraum: Die Kamera darf mit ihrem Fenster nicht
    // über den Welttrand schieben — die Doktrin lässt die Welt an
    // der Bildkante enden (kein Himmel jenseits), und sobald eine
    // grobe Levelzelle mit ihrem Zentrum über 1.0 ragt, kippt sie
    // schwarz und reißt über den Grobfutter die Mitte mit. Das ist
    // korrekte Physik, kein Stromfehler — die Fahrt bleibt deshalb
    // binnen Landes und geht hin und zurück.
    let mut s = strom(himmelwelt(), [0.30, 0.40]);
    for _ in 0..60 {
        s.tick([0.30, 0.40]);
    }
    // Mitte unten, Blick nach oben (Richtung 2 von 8): trifft den
    // Vollbreitenhimmel — bei jeder Kameralage dasselbe Bild.
    let helle = |st: &Lichtstrom| st.rc().sample(0, 8, 4, 2)[0];
    let mut vorher = helle(&s);
    assert!(vorher > 1.0, "Mitte blieb dunkel: {vorher}");
    let kante = 0.5 / 16.0;
    for i in 1..=26 {
        let stufe = i.min(26 - i) as f32; // dreizehn Zellen rechts, zurück ins Lager
        let war = vorher;
        s.tick([0.30 + kante * stufe, 0.40]);
        vorher = helle(&s);
        assert!(vorher > 1.0, "Mitte erlosch bei Schritt {i}");
        assert!(
            vorher > 0.5 * war,
            "Mitte blendete ab bei Schritt {i}: {war} → {vorher}"
        );
    }
    // Rück ans Startlager: dieselbe Kammer wie in der Warmfahrt.
    assert_eq!(
        s.rc().fenster[0],
        0.03125,
        "Rückfahrt fand die Kammer nicht"
    );
}

#[test]
fn frische_kante_erblueht_in_takten() {
    // Emitter rechts, knapp jenseits des Anfangsfensters [0.05, 0.55].
    let mut welt = RcScene::new(64, 64);
    welt.fill_rect(40, 24, 12, 12, [255, 255, 255, 0]);
    let mut s = strom(welt, [0.30, 0.45]);
    for _ in 0..60 {
        s.tick([0.30, 0.45]);
    }
    assert!(
        s.rc().levels.iter().flatten().all(|v| v[0] < 0.1),
        "Schwarzwelt vor dem Sprung war nicht dunkel"
    );
    // Sprung ans rechte Rand: Fenster [0.45, 0.95] hebt den Emitter.
    let cam_neu = [0.70, 0.45];
    assert!(s.tick(cam_neu), "Fenster folgte dem Sprung nicht");
    let rechts = |st: &Lichtstrom| st.rc().sample(0, 10, 8, 2)[0];
    let mut bluehte = false;
    for _ in 0..40 {
        if rechts(&s) > 1.0 {
            bluehte = true;
            break;
        }
        s.tick(cam_neu);
    }
    assert!(bluehte, "ins Freigelegte floss kein Licht nach");
}

#[test]
fn zwillingsfahrt_bleibt_bitgleich() {
    let mut welt = himmelwelt();
    welt.fill_rect(20, 10, 10, 8, [180, 180, 180, 0]); // Inhalt
    welt.fill_rect(30, 30, 18, 2, [0, 0, 0, 255]); // Deckplatte
    let kante = 0.5 / 16.0;
    let fahrt: Vec<[f32; 2]> = (0..40)
        .map(|i| {
            let x = 0.30 + kante * (i as f32 - (i / 8) as f32 * 12.0);
            let jitter = [0.0, 0.011, 0.004][i % 3];
            [x + jitter, 0.40 + 0.002 * ((i % 5) as f32 - 2.0)]
        })
        .collect();
    let mut a = strom(welt.clone(), [0.30, 0.40]);
    let mut b = strom(welt.clone(), [0.30, 0.40]);
    for (n, &cam) in fahrt.iter().enumerate() {
        a.tick(cam);
        b.tick(cam);
        assert_eq!(a.rc().levels, b.rc().levels, "Zwillingsfeld in Takt {n}");
    }
    assert!(
        a.rc().levels.iter().flatten().any(|v| v[0] > 1.0),
        "die Fahrt fuhr durch eine leere Welt"
    );
}
