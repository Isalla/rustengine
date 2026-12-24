//! Beweise fuer M30 Kiste 2: der zweistufige Speicher
//! (`re_wgpu::einwecker`).
//!
//! Der Uebersetzer ist hereingetragen, also faehrt diese Tor-Welt
//! ohne naga. Bewiesen wird die Mechanik: zweiter Start ohne Arbeit,
//! strenge Dose (Zerruetteltes ist immer Wurf), fremde Marke ohne
//! Verdacht, Obergrenze, Schreib-Pech ohne Tod, atomarer Pfad ohne
//! Reste — und ein Nachfahren, das bitgleiche Dosen backt.

use re_wgpu::einwecker::{setze_treiber_caches, treiber_caches, Einwecker, Fund};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

fn wurzel_pfad(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("re-einwecker-{tag}-{}", std::process::id()))
}

/// Frische Kammer: Pfad plus Saubermachen des Altbestands.
fn kammer(tag: &str) -> PathBuf {
    let p = wurzel_pfad(tag);
    let _ = std::fs::remove_dir_all(&p);
    p
}

/// Zähler der Übersetzer-Aufrufe und der hereingetragene Übersetzer.
type Zaehler = Rc<Cell<u32>>;
type Uebersetzer = Box<dyn FnMut(&[u8]) -> Result<Vec<u8>, String>>;

/// Uebersetzer: +1 auf jedem Byte — und er zaehlt seine Aufrufe.
fn schieber() -> (Zaehler, Uebersetzer) {
    let zaehler = Rc::new(Cell::new(0u32));
    let z = Rc::clone(&zaehler);
    (
        zaehler,
        Box::new(move |w: &[u8]| {
            z.set(z.get() + 1);
            Ok(w.iter().map(|b| b.wrapping_add(1)).collect())
        }),
    )
}

fn inhalt(f: &Fund) -> Vec<u8> {
    match f {
        Fund::Kammer(v) | Fund::Frisch { inhalt: v, .. } => v.clone(),
    }
}

#[test]
fn zweiter_start_kennt_keine_uebersetzungsarbeit() {
    let wurzel = kammer("start");
    let (zaehler_a, ueber_a) = schieber();
    let mut e = Einwecker::neu(&wurzel, "naga-0.1", 0, ueber_a);
    let f1 = e.hole(7, b"wgsl").unwrap();
    assert_eq!(inhalt(&f1), b"xhtm".to_vec(), "w->x, g->h, s->t, l->m");
    assert!(matches!(f1, Fund::Frisch { gelegt: true, .. }));
    assert_eq!(
        (zaehler_a.get(), e.treff(), e.arbeit(), e.gelegt()),
        (1, 0, 1, 1)
    );
    // Neuer Einwecker, dieselbe Kammer: Treffer ohne jeden Gram Arbeit.
    let (zaehler_b, ueber_b) = schieber();
    let mut zweiter = Einwecker::neu(&wurzel, "naga-0.1", 0, ueber_b);
    let f2 = zweiter.hole(7, b"wgsl").unwrap();
    assert_eq!(f2, Fund::Kammer(b"xhtm".to_vec()), "Inhalt aus der Dose");
    assert_eq!(
        (zaehler_b.get(), zweiter.treff(), zweiter.arbeit()),
        (0, 1, 0)
    );
    std::fs::remove_dir_all(&wurzel).unwrap();
}

#[test]
fn zerruettetes_ist_immer_wurf_und_backt_neu() {
    let wurzel = kammer("wurf");
    let (_z, ueber) = schieber();
    let mut e = Einwecker::neu(&wurzel, "naga-0.1", 0, ueber);
    e.hole(9, b"stoff").unwrap();
    let dose = e.dose_pfad(9);
    // Fünf Weisen, eine Dose zu zerstören — jede ist Wurf, keine lügt.
    let heil = std::fs::read(&dose).unwrap();
    let marke_len = "naga-0.1".len();
    let faelle: Vec<Vec<u8>> = vec![
        heil[..heil.len() - 1].to_vec(), // abgeschnitten
        {
            let mut v = heil.clone();
            let n = v.len();
            v[n - 3] ^= 0xff; // Pruefsumme zerruettelt
            v
        },
        {
            // Inhalt-Byte gedreht: die Pruefsumme passt nicht mehr.
            let mut v = heil.clone();
            v[12 + marke_len + 4] ^= 0x01;
            v
        },
        {
            let mut v = heil.clone();
            v.push(0); // Reste
            v
        },
        vec![0xde, 0xad, 0xbe, 0xef], // fremde Magie
    ];
    for (i, fall) in faelle.iter().enumerate() {
        std::fs::write(&dose, fall).unwrap();
        let (_z2, ueber2) = schieber();
        let mut pruefer = Einwecker::neu(&wurzel, "naga-0.1", 0, ueber2);
        let fund = pruefer.hole(9, b"stoff").unwrap();
        assert!(
            matches!(fund, Fund::Frisch { .. }),
            "Fall {i} musste neu backen: {fund:?}"
        );
        assert_eq!(pruefer.verworfen(), 1, "Fall {i} zaehlt als Wurf");
    }
    std::fs::remove_dir_all(&wurzel).unwrap();
}

#[test]
fn fremde_marke_ist_nicht_treffer_ohne_verdacht() {
    let wurzel = kammer("marke");
    let (_z, ueber) = schieber();
    let mut alt = Einwecker::neu(&wurzel, "naga-0.1", 0, ueber);
    alt.hole(3, b"a").unwrap();
    // Anderer Uebersetzer, dieselbe Kammer: kein Treffer, kein Wurf —
    // und die alte Dose wird ueberschrieben, als waere sie nie da gewesen.
    let (z_neu, ueber_neu) = schieber();
    let mut neu = Einwecker::neu(&wurzel, "naga-0.2+spirv1.6", 0, ueber_neu);
    let fund = neu.hole(3, b"a").unwrap();
    assert!(matches!(fund, Fund::Frisch { gelegt: true, .. }));
    assert_eq!(
        (z_neu.get(), neu.verworfen()),
        (1, 0),
        "ein Gram Arbeit, null Wurf"
    );
    let (_z3, ueber3) = schieber();
    let mut nochmal = Einwecker::neu(&wurzel, "naga-0.2+spirv1.6", 0, ueber3);
    assert!(matches!(nochmal.hole(3, b"a").unwrap(), Fund::Kammer(_)));
    std::fs::remove_dir_all(&wurzel).unwrap();
}

#[test]
fn grenze_und_pech_sind_laut_aber_nie_toedlich() {
    // Obergrenze: uebersetzt, nie gelegt.
    let wurzel = kammer("grenze");
    let (_z, ueber) = schieber();
    let mut e = Einwecker::neu(&wurzel, "m", 2, ueber);
    let fund = e.hole(1, b"langstoff").unwrap();
    assert_eq!(
        inhalt(&fund),
        b"mbohtupgg".to_vec(),
        "l->m, a->b, n->o, g->h, s->t, t->u, o->p, f->g, f->g"
    );
    assert!(
        matches!(fund, Fund::Frisch { gelegt: false, .. }),
        "ueber der Grenze: Inhalt aus der Hand"
    );
    assert_eq!(e.zu_gross(), 1);
    assert!(
        !wurzel.join("0000000000000001.spv").exists(),
        "keine Dose ueber der Grenze"
    );
    let _ = std::fs::remove_dir_all(&wurzel);

    // Schreib-Pech: wo die Wurzel haer sein soll, liegt eine Datei —
    // und das Bild bekommt den Inhalt trotzdem.
    let blockiert = kammer("pech");
    std::fs::write(&blockiert, b"ich bin eine Datei").unwrap();
    let (_z2, ueber2) = schieber();
    let mut p = Einwecker::neu(blockiert.join("kammer"), "m", 0, ueber2);
    let fund = p.hole(5, b"x").unwrap();
    assert!(
        matches!(fund, Fund::Frisch { gelegt: false, .. }),
        "Pech, nicht Panik"
    );
    assert_eq!((p.io_fehler(), p.arbeit()), (1, 1));
    std::fs::remove_file(&blockiert).unwrap();
}

#[test]
fn atomarer_pfad_hinterlaesst_keine_part_datei() {
    let wurzel = kammer("atomar");
    let (_z, ueber) = schieber();
    let mut e = Einwecker::neu(&wurzel, "m", 0, ueber);
    e.hole(11, b"z").unwrap();
    let dateien: Vec<String> = std::fs::read_dir(&wurzel)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        dateien,
        vec!["000000000000000b.spv".to_string()],
        "nur die Dose, kein .part"
    );
    std::fs::remove_dir_all(&wurzel).unwrap();
}

#[test]
fn fehlerhafte_uebersetzung_ist_ein_fehler_und_keine_luege() {
    let wurzel = kammer("gift");
    let mut e = Einwecker::neu(&wurzel, "m", 0, |_| Err(String::from("naga murrt")));
    assert_eq!(e.hole(2, b"x").unwrap_err().0, "naga murrt");
    assert_eq!(
        (e.arbeit(), e.gelegt(), e.io_fehler()),
        (1, 0, 0),
        "keine halbe Dose"
    );
    assert!(
        !wurzel.exists() || std::fs::read_dir(&wurzel).map_or(true, |d| d.count() == 0),
        "die Kammer bleibt leer"
    );
    let _ = std::fs::remove_dir_all(&wurzel);
}

#[test]
fn nachfahren_backt_bitgleiche_dosen() {
    // Derselbe Fahrplan, zweimal gefahren, in zwei Kammern: dieselben
    // Bytes auf der Platte — die Determinismus-Doktrin, auch im Schrank.
    let fahrplan = |tag: &str| -> Vec<(u64, Vec<u8>)> {
        let wurzel = kammer(tag);
        let (_z, ueber) = schieber();
        let mut e = Einwecker::neu(&wurzel, "naga-0.1", 0, ueber);
        let mut spur = Vec::new();
        for (p, stoff) in [(5u64, &b"aa"[..]), (6, b"bb"), (5, b"aa"), (7, b"cc")] {
            let fund = e.hole(p, stoff).unwrap();
            spur.push((p, inhalt(&fund)));
        }
        spur
    };
    let spur_a = fahrplan("spur-a");
    let spur_b = fahrplan("spur-b");
    assert_eq!(spur_a, spur_b, "Schritt fuer Schritt bitgleich");
    // Und die Dosen selbst: dieselben Bytes in beiden Kammern.
    for p in [5u64, 6, 7] {
        let a = std::fs::read(wurzel_pfad("spur-a").join(format!("{p:016x}.spv"))).unwrap();
        let b = std::fs::read(wurzel_pfad("spur-b").join(format!("{p:016x}.spv"))).unwrap();
        assert_eq!(a, b, "Dose {p} bitgleich");
    }
    std::fs::remove_dir_all(wurzel_pfad("spur-a")).unwrap();
    std::fs::remove_dir_all(wurzel_pfad("spur-b")).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn treiber_wahl_biegt_mesa_in_die_wurzel() {
    let wurzel = kammer("treiber");
    let vorher = std::env::var("MESA_SHADER_CACHE_DIR").ok();
    let wahl = setze_treiber_caches(&wurzel);
    assert_eq!(
        wahl,
        vec![("MESA_SHADER_CACHE_DIR", wurzel.join("treiber").join("mesa"))]
    );
    assert_eq!(std::env::var("MESA_SHADER_CACHE_DIR").unwrap(), wahl[0].1);
    assert!(wahl[0].1.is_dir(), "die gewaehlte Ecke existiert");
    // Reine Rechnung ohne Seiteneffekt faehrt dieselbe Schiene.
    assert_eq!(
        treiber_caches(Path::new("/x")),
        vec![("MESA_SHADER_CACHE_DIR", PathBuf::from("/x/treiber/mesa"))]
    );
    // Rueckbau: fremde Laeufe nicht vergiften.
    match vorher {
        Some(v) => std::env::set_var("MESA_SHADER_CACHE_DIR", v),
        None => std::env::remove_var("MESA_SHADER_CACHE_DIR"),
    }
    let _ = std::fs::remove_dir_all(&wurzel);
}
