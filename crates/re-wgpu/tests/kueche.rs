//! Beweise für M30 Kiste 1: die Küche — Registry und Speisekammer.
//!
//! Das Kochwerk ist hier hereingetragen (ein `FnMut`), also fährt
//! diese Tor-Welt ohne GPU und ohne Uhr. Bewiesen wird die Mechanik:
//! kanonische Prägung, kanonische Abarbeitungs-Ordnung, Stufen-Hebung
//! statt Doppel-Meldung, Budget, ehrlicher Fehler-Weg, die
//! Pin-Straße `sync` — und ein Nachfahren, das bitgleich backt.

use re_wgpu::kueche::{Auswahl, Rezept, Stufe};

fn rezept(name: &str, shader: &[u8], laid: u64) -> Rezept {
    Rezept {
        name: String::from(name),
        shader: shader.to_vec(),
        laid,
    }
}

/// Kochwerk: immer erfolgreich.
fn heil() -> impl FnMut(&Rezept) -> Result<(), String> {
    |_| Ok(())
}

#[test]
fn praegung_kanonisch_gleiche_spezifikation_gleicher_stempel() {
    let a = rezept("meer-opaque", b"wgsl...", 7).praegung();
    let b = rezept("meer-opaque", b"wgsl...", 7).praegung();
    assert_eq!(a, b, "dieselbe Spezifikation, bitgleiche Prägung");
    // Jedes Feld trägt bei: anderer Name, anderer Shader, anderes Layout.
    assert_ne!(a, rezept("meer-opak2", b"wgsl...", 7).praegung());
    assert_ne!(a, rezept("meer-opaque", b"wgsl..X", 7).praegung());
    assert_ne!(a, rezept("meer-opaque", b"wgsl...", 8).praegung());
    // Und die Länge ist Teil der Prägung — „ab“ + „c“ ist nicht „a“ + „bc“.
    assert_ne!(
        rezept("ab", b"c", 0).praegung(),
        rezept("a", b"bc", 0).praegung()
    );
}

#[test]
fn stufen_ordnen_die_schlange_kanonisch() {
    let mut k = re_wgpu::kueche::Kueche::neu(heil());
    let rest = k.anmelden(rezept("rest", b"1", 0), Stufe::Rest);
    let sicht = k.anmelden(rezept("sicht", b"2", 0), Stufe::Sichtbar);
    let antr = k.anmelden(rezept("antritt", b"3", 0), Stufe::Antritt);
    let vorher = k.anmelden(rezept("vorher", b"4", 0), Stufe::Vorhergesehen);
    // Melde-Ordnung hin, kanonische Ordnung raus: Antritt, Sichtbar,
    // Vorhergesehen, Rest — und je Stufe die Melde-Reihenfolge.
    assert_eq!(
        k.schlange(),
        vec![
            (antr, Stufe::Antritt),
            (sicht, Stufe::Sichtbar),
            (vorher, Stufe::Vorhergesehen),
            (rest, Stufe::Rest),
        ]
    );
    let fertig = k.abeite(10);
    assert_eq!(fertig, vec![antr, sicht, vorher, rest]);
    assert_eq!(k.kammer(), 4);
}

#[test]
fn doppelte_meldung_hebt_nur_senkt_nie() {
    let mut k = re_wgpu::kueche::Kueche::neu(heil());
    let p = k.anmelden(rezept("glas", b"g", 0), Stufe::Sichtbar);
    // Nachzügler mit tieferer Stufe: bleibt, wo er war.
    let q = k.anmelden(rezept("glas", b"g", 0), Stufe::Rest);
    assert_eq!(p, q, "dieselbe Spezifikation, dieselbe Prägung");
    assert_eq!(k.schlange(), vec![(p, Stufe::Sichtbar)], "keine Senkung");
    // Späte Höher-Stufung hebt den Platz in der Schlange.
    let rest2 = k.anmelden(rezept("rest2", b"r", 0), Stufe::Rest);
    k.anmelden(rezept("glas", b"g", 0), Stufe::Antritt);
    assert_eq!(
        k.schlange(),
        vec![(p, Stufe::Antritt), (rest2, Stufe::Rest)],
        "ge hobt an den Anfang"
    );
    assert_eq!(k.angemeldet(), 4, "jede Meldung zählt, auch die vierte");
}

#[test]
fn budget_teilt_und_waehle_zaehlt_um() {
    let mut k = re_wgpu::kueche::Kueche::neu(heil());
    let a = k.anmelden(rezept("a", b"1", 0), Stufe::Antritt);
    let b = k.anmelden(rezept("b", b"2", 0), Stufe::Antritt);
    assert_eq!(k.waehle(a), Auswahl::Ersatz, "noch nicht gekocht");
    assert_eq!(k.abeite(1), vec![a], "Budget 1 kocht genau eine Platte");
    assert_eq!(k.waehle(a), Auswahl::Fertig(a), "scharf im nächsten Frame");
    assert_eq!(k.waehle(b), Auswahl::Ersatz);
    assert_eq!(k.schlange(), vec![(b, Stufe::Antritt)], "b wartet weiter");
    assert_eq!(k.abeite(0), Vec::<u64>::new(), "Budget 0 kocht nichts");
    assert_eq!(k.abeite(5), vec![b]);
    assert!(k.schlange().is_empty());
}

#[test]
fn gift_zaehlt_grund_und_geht_nie_wieder_in_die_schlange() {
    let mut k = re_wgpu::kueche::Kueche::neu(|r| {
        if r.name == "gift" {
            Err(String::from("naga murrt"))
        } else {
            Ok(())
        }
    });
    let gift = k.anmelden(rezept("gift", b"x", 0), Stufe::Antritt);
    let heil = k.anmelden(rezept("heil", b"y", 0), Stufe::Antritt);
    assert_eq!(k.abeite(1), Vec::<u64>::new(), "die Platte missglückt");
    assert_eq!(k.gescheitert(), 1);
    assert_eq!(k.grund(gift), Some("naga murrt"));
    assert_eq!(k.grund(heil), None);
    // Blindes Wiederholen wäre Betrug am Takt: die Schlange trägt nur
    // noch das Heile, Gift ist endgültig draußen.
    assert_eq!(k.schlange(), vec![(heil, Stufe::Antritt)]);
    assert_eq!(k.abeite(5), vec![heil]);
    assert!(k.schlange().is_empty());
    // Ein frisches Anmelden ist ein neuer Versuch.
    k.anmelden(rezept("gift", b"x", 0), Stufe::Rest);
    assert_eq!(k.schlange(), vec![(gift, Stufe::Rest)]);
}

#[test]
fn sync_strasse_kocht_sofort_fremdes_ist_fehler() {
    let mut k = re_wgpu::kueche::Kueche::neu(heil());
    let p = k.anmelden(rezept("pin", b"p", 0), Stufe::Rest);
    let and = k.anmelden(rezept("and", b"a", 0), Stufe::Antritt);
    // Die Pin-Straße kocht sofort, queue hin, queue her.
    assert_eq!(k.sync(p), Ok(()));
    assert!(k.fertig(p));
    assert_eq!(
        k.schlange(),
        vec![(and, Stufe::Antritt)],
        "p verlaesst die Schlange, der Rest bleibt"
    );
    // Fremde Prägung: ehrlicher Fehler.
    assert_eq!(k.sync(p ^ 1), Err(String::from("fremd")));
    // Bereits Fertiges: Ok, ohne nochmal zu kochen.
    assert_eq!(k.sync(p), Ok(()));
    assert_eq!(k.kammer(), 1);
}

#[test]
fn sync_gift_traegt_grund_und_zahlt() {
    let mut k = re_wgpu::kueche::Kueche::neu(|r| {
        if r.name == "gift" {
            Err(String::from("kaputt"))
        } else {
            Ok(())
        }
    });
    let gift = k.anmelden(rezept("gift", b"g", 0), Stufe::Antritt);
    assert_eq!(k.sync(gift), Err(String::from("kaputt")));
    assert_eq!(k.gescheitert(), 1);
    assert_eq!(k.grund(gift), Some("kaputt"));
    assert!(!k.fertig(gift));
    // Und es liegt nicht mehr in der Schlange — auch hier kein Retry.
    assert!(k.schlange().is_empty());
}

#[test]
fn nachfahren_backt_bitgleiche_kueche() {
    // Derselbe Fahrplan, zweimal gefahren: Prägungen, Done-Folgen,
    // Schlange und Statistik zeichnen bitgleich — die Determinismus-
    // Doktrin, auch in der Küche.
    let fahrplan = || {
        let mut k = re_wgpu::kueche::Kueche::neu(heil());
        let mut spur = vec![
            k.anmelden(rezept("d", b"4", 4), Stufe::Rest),
            k.anmelden(rezept("a", b"1", 1), Stufe::Antritt),
            k.anmelden(rezept("c", b"3", 3), Stufe::Vorhergesehen),
            k.anmelden(rezept("b", b"2", 2), Stufe::Sichtbar),
            k.anmelden(rezept("a", b"1", 1), Stufe::Sichtbar),
        ];
        spur.extend(k.abeite(2));
        spur.push(k.anmelden(rezept("e", b"5", 5), Stufe::Antritt));
        spur.extend(k.abeite(10));
        (
            spur,
            k.schlange(),
            (k.angemeldet(), k.kammer(), k.gescheitert()),
        )
    };
    let (spur_a, schlange_a, zahl_a) = fahrplan();
    let (spur_b, schlange_b, zahl_b) = fahrplan();
    assert_eq!(spur_a, spur_b, "Prägungen und Done-Folge bitgleich");
    assert_eq!(schlange_a, schlange_b, "die Schlange zeichnet gleich");
    assert_eq!(zahl_a, zahl_b, "die Statistik zeichnet gleich");
    assert_eq!(zahl_a, (6, 5, 0), "sechs Meldungen, fünf Kammern");
}
