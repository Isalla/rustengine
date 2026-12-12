//! Beweis für M14 Kasten 4b (scrollendes Spektralblatt) und Kasten 5a
//! (Schaumdecke): der f32-Abtaster aus `re_render::ocean` läuft durch
//! den WGSL-Spiegel `meer.wgsl` (getrieben von `re_wgpu::MeerGpu`) —
//! tap für tap. Tor 1: die
//! Gitterpunkte (Masche + Schiebevektor) müssen BITGENAU den
//! Upload-Wert zurückgeben — die mix-Form ist bei Faktor 0 die
//! Identität, hier gibt es nichts zu verhandeln. Tor 2: ein dichter
//! Schwung Nichtgitter-Sonden (LCG, beidseits des Ursprungs) muss
//! innerhalb der Rechenpfad-Ulps sitzen (FMA-Kontraktion, Doktrin wie
//! im Clipmap-Tor) — inklusive periodischer Wicklung: -8 m und 248 m
//! sind dieselbe Stelle. Der Schaum (Kiste 5a) laeuft durch GENAU
//! denselben Geraet-Kern: die Paritaet gilt fuer jedes hochgeladene
//! f32-Blatt, nicht nur fuer die Hoehe. Läuft headless auf dem Pi und
//! in der CI (Software-Adapter llvmpipe).

use re_render::ocean::{abtasten, schaum_abtasten};
use re_wgpu::MeerGpu;

/// Toleranz wie in den übrigen Spiegeln: FMA-Kontraktion kostet
/// Rechenpfad-Ulps.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Deterministisches Strict-positiv-Feld (kein -0.0 — sonst wäre die
/// Gitter-Bitgleichheit eine Vorzeichen-Laune): hash-gesteuert.
fn feldwert(i: u32) -> f32 {
    let mut h = i.wrapping_mul(2_654_435_761) ^ 0x9e37_79b9;
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    ((h % 2001) as f32) * 5e-4 + 0.25
}

#[test]
fn meer_abtaster_lauft_tap_fuer_tap() {
    let be = match MeerGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    let n = 16u32;
    let l = 256.0f32;
    let masche = l / n as f32;
    let feld: Vec<f32> = (0..n * n).map(feldwert).collect();
    let schieb = (8.0f32, 0.0f32);

    // Tor 1: das volle Gitter, verschoben um die Schiebung — 8.0 und
    // Masche 16.0 sind in f32 exakt, die Sonden treffen die Texel bitgenau.
    let mut orte: Vec<[f32; 2]> = Vec::new();
    for z in 0..n {
        for x in 0..n {
            orte.push([schieb.0 + x as f32 * masche, schieb.1 + z as f32 * masche]);
        }
    }
    let gitter = orte.len();

    // Tor 2: dichte Nichtgitter-Sonden per LCG, beidseits des
    // Ursprungs (wickelt also auch), plus zwei Wicklungs-Zwillinge.
    let mut r = 0x1234_5678u32;
    for _ in 0..997 {
        r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let x = (r >> 8) as f32 * (1.0 / 16_777_216.0) * 512.0 - 256.0;
        let y = (r >> 4) as f32 * (1.0 / 16_777_216.0) * 512.0 - 256.0;
        orte.push([x, y]);
    }
    orte.push([-8.0, 3.25]);
    orte.push([248.0, 3.25]);

    let out = be.abtasten(&feld, n, l, schieb, &orte).unwrap();
    assert_eq!(out.len(), orte.len());

    for (i, p) in orte.iter().enumerate() {
        let soll = abtasten(&feld, n as usize, l, schieb.0, schieb.1, p[0], p[1]).unwrap();
        if i < gitter {
            assert_eq!(out[i], soll, "Gitterparity bei Probe {i} {:?}", p);
        } else {
            assert!(
                within(out[i], soll),
                "Rechenpfad-Fehlschuss Probe {i} {:?}: GPU {} vs CPU {}",
                p,
                out[i],
                soll
            );
        }
    }
    // Wicklung: die beiden Zwillingssonden treffen bitgleich dieselbe
    // Stelle — auf dem Gerät und auf dem Kern.
    let e = out.len() - 1;
    assert_eq!(out[e - 1], out[e], "periodische Wicklung auf dem Geraet");
}

/// Schaumfeld (Kiste 5a): streng zwischen 0 und 1, kammartig — die
/// Mehrheit glatt (0.0), einzelne volle Hauben (1.0), dazwischen das
/// Raster 1/8 — alles in f32 exakt, kein -0.0 (Gitterbitgleichheit).
fn schaumwert(i: u32) -> f32 {
    let mut h = i.wrapping_mul(2_654_435_761) ^ 0x5bf0_3635;
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    match h % 8 {
        0..=4 => 0.0,
        5 => 1.0,
        r => (r as f32 - 5.0) * 0.33333334,
    }
}

#[test]
fn schaum_lauft_durch_denselben_geraet_kern() {
    // Kiste 5a: das Schaumblatt (Werte 0..=1) laeuft durch GENAU den
    // WGSL-Kern der Hoehe — der Geraet-Spiegel sampelt jedes
    // hochgeladene f32-Blatt; die Paritaet muss auf der Schaumdecke
    // ebenso gelten: Gitter bitgenau, Nichtgitter innerhalb Ulps,
    // Wicklung Zwilling.
    let be = match MeerGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    let n = 16u32;
    let l = 256.0f32;
    let masche = l / n as f32;
    let feld: Vec<f32> = (0..n * n).map(schaumwert).collect();
    let schieb = (8.0f32, 0.0f32);

    let mut orte: Vec<[f32; 2]> = Vec::new();
    for z in 0..n {
        for x in 0..n {
            orte.push([schieb.0 + x as f32 * masche, schieb.1 + z as f32 * masche]);
        }
    }
    let gitter = orte.len();

    let mut r = 0x0bad_f00du32;
    for _ in 0..997 {
        r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let x = (r >> 8) as f32 * (1.0 / 16_777_216.0) * 512.0 - 256.0;
        let y = (r >> 4) as f32 * (1.0 / 16_777_216.0) * 512.0 - 256.0;
        orte.push([x, y]);
    }
    orte.push([-8.0, 3.25]);
    orte.push([248.0, 3.25]);

    let out = be.abtasten(&feld, n, l, schieb, &orte).unwrap();
    assert_eq!(out.len(), orte.len());

    for (i, p) in orte.iter().enumerate() {
        let soll = schaum_abtasten(&feld, n as usize, l, schieb.0, schieb.1, p[0], p[1]).unwrap();
        if i < gitter {
            assert_eq!(out[i], soll, "Schaum-Gitterparity bei Probe {i} {:?}", p);
        } else {
            assert!(
                within(out[i], soll),
                "Schaum-Rechenpfad-Fehlschuss Probe {i} {:?}: GPU {} vs CPU {}",
                p,
                out[i],
                soll
            );
        }
    }
    let e = out.len() - 1;
    assert_eq!(out[e - 1], out[e], "Schaum-Wicklung auf dem Geraet");
}

#[test]
fn meer_abtaster_huetet_eingaben() {
    let be = match MeerGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    let feld = vec![0.25f32; 4];
    let orte = [[1.0f32, 2.0]];
    assert!(be.abtasten(&feld, 3, 10.0, (0.0, 0.0), &orte).is_err()); // keine Zweierpotenz
    assert!(be
        .abtasten(&[0.25f32; 5], 2, 10.0, (0.0, 0.0), &orte)
        .is_err()); // Feld passt nicht
    assert_eq!(
        be.abtasten(&feld, 2, 10.0, (0.0, 0.0), &[]).unwrap(),
        Vec::<f32>::new()
    ); // leere Sonnentafel: ehrliches Nichts
       // Der Kern (nicht das Geraet) hueltet zusaendlich die Laenge:
    assert!(abtasten(&[0.25f32; 4], 2, 0.0, 0.0, 0.0, 1.0, 1.0).is_err());
}
