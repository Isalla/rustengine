//! Parity-Tor M18 Kiste 6: die sechs Film-Pfade `film.wgsl` gegen den
//! CPU-Kern `re_render::film` — Texel für Texel mit der
//! Doktrin-Toleranz (`1e-3 + 1e-5·max`, FMA-Ansammlungen auf der GPU
//! ausgenommen); wo der Kern bitgleichen Durchgriff geht (Fokalebene,
//! FXAA-Spanne null, Vignette-Mitte) muss die GPU dasselbe Wort
//! liefern. Ohne Adapter wird übersprungen, nie gefälscht.

use re_render::film::{
    bloom, fxaa, korn_wert, nachtgrund, rand, schergesch, tiefenrampe, unschaerfe, zug, Bild,
};
use re_wgpu::FilmGpu;

/// Obergrenze — dieselbe Doktrin wie im Glanz- und VSM-Tor.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

fn vergleiche(
    erwartet: &re_render::film::Bild,
    got: &re_render::film::Bild,
    fall: &str,
    faelle: &mut usize,
) {
    assert_eq!(got.texel.len(), erwartet.texel.len(), "{fall}: Groesse");
    for (i, (e, g)) in erwartet.texel.iter().zip(&got.texel).enumerate() {
        for k in 0..3 {
            if !within(e[k], g[k]) {
                *faelle += 1;
                if *faelle <= 5 {
                    eprintln!("{fall} #{i}[{k}]: Kern {} GPU {}", e[k], g[k]);
                }
            }
        }
    }
}

#[test]
fn film_sechs_pfade_eine_rechnung() {
    let mut faelle = 0;
    let gpu = match FilmGpu::neu() {
        Ok(g) => g,
        Err(_) => {
            eprintln!("kein Adapter — Test übersprungen");
            return;
        }
    };
    let b = nachtgrund();

    // 1) Bloom: Zelt-Kreuz bei zwei Radien und Schwellen.
    for (schwelle, rand, staeke) in [(1.0f32, 3u32, 1.0f32), (0.5, 5, 0.5), (2.0, 2, 2.0)] {
        let k = bloom(&b, schwelle, rand, staeke).unwrap();
        let g = gpu.bloom(&b, schwelle, rand, staeke).expect("bloom");
        vergleiche(
            &k,
            &g,
            &format!("bloom {schwelle}/{rand}/{staeke}"),
            &mut faelle,
        );
    }

    // 2) Tiefenunschärfe: Rampe, Fokus mittig — die Fokalebene muss
    //    auf beiden Seiten bitgleich bleiben.
    let t = tiefenrampe(&b);
    let k = unschaerfe(&b, &t, 0.5, 4.0, 3).unwrap();
    let g = gpu.schaerfe(&b, &t, 0.5, 4.0, 3).expect("schaerfe");
    vergleiche(&k, &g, "schaerfe", &mut faelle);
    for (i, (e, w)) in k.texel.iter().zip(&g.texel).enumerate() {
        let x = (i as u32) % b.breite;
        let coc = (t[i] - 0.5).abs() * 4.0;
        if coc < 1.0 {
            assert_eq!(*w, *e, "Fokalebene x={x} divergiert wortweit");
        }
    }

    // 3) Bewegungsunschärfe: Scherung bei zwei Schrittahlen.
    for schritte in [1u32, 4] {
        let gs = schergesch(&b, 1.5);
        let k = zug(&b, &gs, schritte).unwrap();
        let g = gpu.zug(&b, &gs, schritte).expect("zug");
        vergleiche(&k, &g, &format!("zug {schritte}"), &mut faelle);
    }

    // 4) Kantenauftritt: Korn wortgetreu, Vignette und Aberration
    //    binnen Toleranz.
    for (st, ko, saat, ab) in [(0.3f32, 0.05f32, 7u32, 0.2f32), (0.6, 0.0, 991, 0.0)] {
        let k = rand(&b, st, ko, saat, ab).unwrap();
        let g = gpu.korn(&b, st, ko, saat, ab).expect("korn");
        vergleiche(&k, &g, &format!("korn {st}/{ko}/{saat}/{ab}"), &mut faelle);
    }
    // Das Kornwort selbst: ganzzahlig, also wortgetreu.
    for (x, y) in [(0u32, 0u32), (17, 23), (47, 31)] {
        assert_eq!(
            korn_wert(7, x, y).to_bits(),
            korn_wort_gpu(&gpu, x, y),
            "Kornwort divergiert"
        );
    }

    // 5) FXAA-Boden: Treppe — und die glatte Fläche bleibt bitgleich.
    let tp = re_render::film::treppenbild();
    let k = fxaa(&tp).unwrap();
    let g = gpu.fxaa(&tp).expect("fxaa");
    vergleiche(&k, &g, "fxaa", &mut faelle);
    for y in 1..9u32 {
        for x in 29..39u32 {
            assert_eq!(
                g.texel[tp.index(x, y)],
                tp.texel[tp.index(x, y)],
                "GPU rubert die glatte Flaeche"
            );
        }
    }

    assert_eq!(faelle, 0, "Film-Pfade divergierten in {faelle} Faellen");
}

/// Das Kornwort der GPU: ein Korn-Durchgang durchs schwarze Feld,
/// ausgelesen am Pixel — bei Grund 0, stoerung 0 und aberration 0
/// bleibt als Summand nur das Korn (exakte Float-Addition an Null).
fn korn_wort_gpu(gpu: &FilmGpu, x: u32, y: u32) -> u32 {
    let b = Bild::neu(48, 32, [0.0; 3]).unwrap();
    let g = gpu.korn(&b, 0.0, 1.0, 7, 0.0).expect("kornwort");
    g.texel[b.index(x, y)][0].to_bits()
}
