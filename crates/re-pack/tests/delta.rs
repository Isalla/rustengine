//! Die Delta-Gates (M24 Kiste 5): Roundtrip, Determinismus,
//! Basis-Prüfung, Beschädigung und Anständigkeit gegen Vorrat.

use re_pack::delta::{self, MAGIC};

fn rausch(saat: u64, len: usize) -> Vec<u8> {
    let mut x = saat | 1;
    (0..len)
        .map(|_| {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            ((x.wrapping_mul(0x2545F4914F6CDD1D)) >> 40) as u8
        })
        .collect()
}

#[test]
fn roundtrip_kleine_faelle() {
    let faelle: &[(&[u8], &[u8])] = &[
        (b"", b""),
        (b"", b"neu"),
        (b"alt", b""),
        (b"hallo welt", b"hallo welt"),
        (b"abc", b"xyz"),
        (&rausch(1, 40), &rausch(2, 40)),
        (
            b"alter text mit einem langen Satz darin",
            b"alter text mit langem satz darin",
        ),
    ];
    for (alte, neue) in faelle {
        let d = delta::delta(alte, neue).unwrap();
        assert_eq!(&d[..8], MAGIC, "Magie");
        assert_eq!(
            delta::anwende(alte, &d).unwrap(),
            *neue,
            "roundtrip len {} -> {}",
            alte.len(),
            neue.len()
        );
    }
}

#[test]
fn derselbe_input_backt_bitgleich() {
    let alte = rausch(7, 5000);
    let mut neue = alte.clone();
    neue[1000] = b'!';
    neue.splice(2000..2010, rausch(9, 30));
    let a = delta::delta(&alte, &neue).unwrap();
    let b = delta::delta(&alte, &neue).unwrap();
    assert_eq!(a, b, "Delta-Backen ist nicht deterministisch");
}

#[test]
fn aenderung_bleibt_klein() {
    let alte = rausch(11, 200_000);
    let mut neue = alte.clone();
    neue[123_456] = neue[123_456].wrapping_add(1);
    let m = delta::messen(&alte, &neue).unwrap();
    assert!(
        m.delta_bytes < m.datei_bytes / 100,
        "ein Byte in 200 KB darf keine 2 KB-Beule füllen: {} B",
        m.delta_bytes
    );
}

#[test]
fn falsche_basis_wird_abgelehnt() {
    let alte = rausch(3, 4000);
    let neue = rausch(4, 4000);
    let d = delta::delta(&alte, &neue).unwrap();
    let fremd = rausch(5, 4000);
    let fehler = delta::anwende(&fremd, &d).unwrap_err().to_string();
    assert!(fehler.contains("Basis"), "Fehlertext: {fehler}");
    // Auch eine um ein Byte verstümmelte Basis ist eine andere Basis.
    let mut angekratzt = alte.clone();
    angekratzt[0] ^= 1;
    assert!(delta::anwende(&angekratzt, &d).is_err());
}

#[test]
fn beschadigtes_delta_zaehlt() {
    let alte = rausch(21, 3000);
    let neue = rausch(22, 3000);
    let d = delta::delta(&alte, &neue).unwrap();
    // Ein Bit im Leib (nach dem Kopf) kippen: entweder Kompressor- oder
    // Ergebnis-Hash-Schranke muss greifen — niemals ein halbes Bild.
    for stelle in [delta::HEAD_LEN, d.len() / 2, d.len() - 1] {
        let mut kaputt = d.clone();
        kaputt[stelle] ^= 0x80;
        assert!(
            delta::anwende(&alte, &kaputt).is_err(),
            "Bit-Kippe bei {stelle} blieb unbemerkt"
        );
    }
    // Kopf-Versehnungen: gekürzt, Magie fremd, Zahlen gelogen.
    assert!(delta::anwende(&alte, &d[..d.len() - 1]).is_err());
    assert!(delta::anwende(&alte, &d[..8]).is_err());
    let mut fremde_magie = d.clone();
    fremde_magie[..8].copy_from_slice(b"RDIF1\0\0\0");
    assert!(delta::anwende(&alte, &fremde_magie).is_err());
    let mut luege = d.clone();
    luege[8..16].copy_from_slice(&9000u64.to_le_bytes()); // neue Länge hochstapeln
    assert!(delta::anwende(&alte, &luege).is_err());
    // Kein Delta: Müll als Delta.
    assert!(delta::anwende(&alte, b"kein delta").is_err());
}

#[test]
fn muell_als_basis_und_delta_panikt_nicht() {
    let alte = rausch(31, 2000);
    let neue = rausch(32, 2500);
    let d = delta::delta(&alte, &neue).unwrap();
    // Jede Kürzung und jede Byte-Kippe an 50 Stellen: nur Fehler, nie Panic.
    for k in (0..d.len()).step_by(d.len() / 50).filter(|k| *k > 0) {
        let _ = delta::anwende(&alte, &d[..k]);
    }
    for stelle in (0..d.len()).step_by(d.len() / 50) {
        let mut kaputt = d.clone();
        kaputt[stelle] = kaputt[stelle].wrapping_add(97);
        let _ = delta::anwende(&alte, &kaputt);
        let _ = delta::anwende(&kaputt, &d);
    }
    // Und die Müll-Basis gegen ein echtes Delta.
    assert!(delta::anwende(b"voellig fremd", &d).is_err());
}

#[test]
fn ganze_datei_als_delta_moeglich() {
    // Von leer nach voll und zurück: der Ausnahmefall, den jede Kette
    // zuerst trifft (neue Datei, gelöschte Datei).
    let neue = rausch(41, 60_000);
    let d = delta::delta(b"", &neue).unwrap();
    assert_eq!(delta::anwende(b"", &d).unwrap(), neue);
    let ruck = delta::delta(&neue, b"").unwrap();
    assert!(delta::anwende(&neue, &ruck).unwrap().is_empty());
}
