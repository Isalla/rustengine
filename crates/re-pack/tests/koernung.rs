//! Messung der Datei-Körnung auf echten Daten (M24 Kiste 5): Was
//! bewegt die Kette (ganze Datei) gegen das Delta? Laeuft im
//! Release-Profil: cargo test --release -p re-pack --test koernung

use re_pack::delta;

/// Deterministischer Xorshift64* — echte Zufalls-Koerner ohne Periode.
struct Rauschen(u64);

impl Rauschen {
    fn neuer(saat: u64) -> Self {
        Rauschen(saat | 1)
    }

    fn next(&mut self) -> u8 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        ((x.wrapping_mul(0x2545F4914F6CDD1D)) >> 40) as u8
    }

    fn fuellen(&mut self, puffer: &mut [u8]) {
        for b in puffer.iter_mut() {
            *b = self.next();
        }
    }
}

fn pruef(name: &str, alte: &[u8], neue: &[u8], max_pm: u64) -> re_pack::delta::Messung {
    let m = delta::messen(alte, neue).unwrap();
    let pm = m.anteil_pro_mille();
    println!(
        "{name}: datei={}B delta={}B anteil={pm}promille",
        m.datei_bytes, m.delta_bytes
    );
    // Roundtrip muss bei jeder Messung ehrlich durchgehen.
    let d = delta::delta(alte, neue).unwrap();
    assert_eq!(delta::anwende(alte, &d).unwrap(), neue, "roundtrip {name}");
    assert!(
        pm <= max_pm,
        "{name}: Koernung zu grob ({pm} promille ueber {max_pm})"
    );
    m
}

#[test]
fn koernung_auf_echten_daten() {
    // 1) Bild mit leichter Aenderung: das echte 512px-Master-Icon, ein
    //    Block von 64 Bytes im Strom gekippt — der Kompressor dahinter
    //    richtet Schaden an, das Delta muss die Aenderung trotzdem
    //    effizient um den Schaden herumdecken.
    let wurzel = concat!(env!("CARGO_MANIFEST_DIR"), "/../../");
    let master = std::fs::read(format!("{wurzel}media/icons/icon-512.png")).unwrap();
    let mut geaendert = master.clone();
    let mitte = geaendert.len() / 2;
    for b in &mut geaendert[mitte..mitte + 64] {
        *b ^= 0xA5;
    }
    // PNG-Strom: hinter dem Schaden ist alles neu komprimiert — das
    // Delta darf hier nur einen Bruchteil sparen, die Latte ist locker.
    pruef("png-gekippt", &master, &geaendert, 900);

    // 2) Quellcode-Blob: Editor-Quellen aneinandergereiht, zwei
    //    Aenderungen — wie ein Datenblob mit einem geaenderten Satz.
    let mut quell = Vec::new();
    for pfad in [
        "crates/re-editor/src/terrain.rs",
        "crates/re-editor/src/wasser.rs",
        "crates/re-editor/src/meer.rs",
        "crates/re-editor/src/seq.rs",
    ] {
        quell.extend_from_slice(&std::fs::read(format!("{wurzel}{pfad}")).unwrap());
    }
    let mut v2 = quell.clone();
    let zeile = v2.len() / 2;
    v2[zeile] = b'X';
    v2.splice(zeile + 100..zeile + 140, std::iter::repeat_n(b'Y', 40));
    let m2 = pruef("quell-2aenderungen", &quell, &v2, 20);
    assert!(m2.delta_bytes < 1024, "zwei Aenderungen müssen klein sein");

    // 3) Verschobener Blob: 512 KB Rauschen, davor 100 KB neuer Stoff,
    //    die alten 4 KB am Ende fehlen — eine Umzugskiste (Mesh mit
    //    neuen Vertexdaten vorn).
    let mut rauschen = vec![0u8; 512 * 1024];
    Rauschen::neuer(0xDEADBEEF).fuellen(&mut rauschen);
    let mut v3 = vec![0u8; 100 * 1024];
    Rauschen::neuer(0x1234567).fuellen(&mut v3);
    v3.extend_from_slice(&rauschen[..rauschen.len() - 4096]);
    let m3 = pruef("blob-vorgeschaltet", &rauschen, &v3, 250);
    assert!(
        m3.delta_bytes < m3.datei_bytes / 4,
        "Verschiebung muss kopieren"
    );

    // 4) 2 MB-Mesh-Rohdaten (Rauschen), alle 20.000 Bytes ein Wert
    //    geaendert — 0,005 Prozent echte Aenderung.
    let mut mesh = vec![0u8; 2 * 1024 * 1024];
    Rauschen::neuer(42).fuellen(&mut mesh);
    let mut neu = mesh.clone();
    for i in (0..neu.len()).step_by(20000) {
        neu[i] = neu[i].wrapping_add(1);
    }
    let m4 = delta::messen(&mesh, &neu).unwrap();
    println!(
        "mesh-anderungen: datei={}B delta={}B anteil={}promille",
        m4.datei_bytes,
        m4.delta_bytes,
        m4.anteil_pro_mille()
    );
    assert!(
        m4.anteil_pro_mille() < 50,
        "Delta muss weit unter 5 Prozent bleiben"
    );
    // Beweis der Grobheit: die Kette (Kisten 1-4) bewegt hier die ganze Datei.
    assert_eq!(m4.datei_bytes, 2 * 1024 * 1024);
}
