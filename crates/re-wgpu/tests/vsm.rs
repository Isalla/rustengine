//! Parity-Tor M18 Kiste 5: der VSM-Spiegel `cs_vsm` gegen den
//! CPU-Kern `re_render::vsm` — Adressierung (Platz, Kachel-Texel) Wort
//! für Wort, Sichtbarkeit (kachelbegrenzter 3×3-PCF) Zug für Zug mit
//! der Doktrin-Toleranz (`1e-3 + 1e-5·max`, FMA-Ansammlungen auf der
//! GPU ausgenommen). Der Tabellenbau läuft über den Kern-Einzug, der
//! Pool ist gesetzt wie im Kern-Test: Wände, Fugen, gestellte und
//! ungestellte Seiten. Ohne Adapter wird übersprungen, nie gefälscht.

use re_render::vsm::{
    adressieren, pool_index, sichtbarkeit, uv_in_seite, Seitentabelle, VirtuelleKarte, VERLETZT,
};
use re_wgpu::VsmGpu;

/// Obergrenze — dieselbe Doktrin wie im Glanz-Tor.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

fn karte() -> VirtuelleKarte {
    VirtuelleKarte {
        seite: 16,
        rand: 2,
        kanten: 4,
        pool: 6,
    }
}

/// Der Pool, wie der Kern ihn stellen würde: je gestellte Seite eine
/// Kachel mit einer Wand bei wandernder Kante und einer waagrechten
/// Fuge — integer-arithmetisch, ohne Transzendente.
fn setze_pool(k: &VirtuelleKarte, table: &Seitentabelle) -> Vec<f32> {
    let mut pool = vec![0.0f32; k.pool_texel()];
    let kk = k.kachel() as usize;
    for (seite, &platz) in table.platz.iter().enumerate() {
        if platz == VERLETZT {
            continue;
        }
        let kante_wand = (seite * 3) % kk;
        for row in 0..kk {
            for col in 0..kk {
                let d = if row % 5 == 0 {
                    0.5
                } else if col < kante_wand {
                    0.15
                } else {
                    0.85
                };
                let i = pool_index(k, platz, [col as u32, row as u32]);
                pool[i] = d;
            }
        }
    }
    pool
}

#[test]
fn vsm_spur_und_sicht_eine_rechnung() {
    let mut faelle = 0;
    let gpu = match VsmGpu::neu() {
        Ok(g) => g,
        Err(_) => {
            eprintln!("kein Adapter — Test übersprungen");
            return;
        }
    };
    let k = karte();
    let mut t = Seitentabelle::neu(&k);
    t.einziehen(&k, &[0, 1, 4, 5, 9, 13]);
    let pool = setze_pool(&k, &t);
    // Ein Raster von Licht-UVs ueber die ganze Karte (1024 Anfragen,
    // gestellt und ungestellt, Wand und Helle) plus drei Randfaelle:
    // zwei ausserhalb, einer hart an der Randkante.
    let r = 32usize;
    let mut anfragen: Vec<[f32; 3]> = Vec::new();
    for i in 0..r {
        for j in 0..r {
            let tiefe = if (i / 4 + j / 4) % 3 == 0 { 0.25 } else { 0.5 };
            anfragen.push([
                (j as f32 + 0.5) / r as f32,
                (i as f32 + 0.5) / r as f32,
                tiefe,
            ]);
        }
    }
    anfragen.push([1.0, 0.5, 0.3]);
    anfragen.push([-0.25, 0.5, 0.6]);
    anfragen.push([0.9999999, 0.9999999, 0.45]);

    let (sicht, spur) = gpu.spiegel(&k, &t, &pool, &anfragen).expect("Spiegel");
    for (q, anfrage) in anfragen.iter().enumerate() {
        let uv = [anfrage[0], anfrage[1]];
        let ad = adressieren(&k, &t, uv);
        let erwartet_sicht = match (ad.as_ref(), uv_in_seite(&k, uv)) {
            (Some(a), Some(u)) => sichtbarkeit(&pool, &k, Some(a), u, anfrage[2]),
            _ => 1.0,
        };
        if !within(erwartet_sicht, sicht[q]) {
            faelle += 1;
        }
        let erwartet_spur = match ad {
            Some(a) => [a.platz, a.texel[0], a.texel[1]],
            None => [VERLETZT, 0, 0],
        };
        if erwartet_spur != spur[q] {
            faelle += 1;
        }
    }
    assert_eq!(faelle, 0, "Spur und Sicht mussten Zug fuer Zug passen");
}
