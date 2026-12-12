//! M14 Kasten 4b — CPU-Kern des scrollenden Spektralblattes (f32):
//! Allein-Wohnort des Abtasters (Muster: `clouds`,
//! deren Hash die WGSL-Operationen Wort für Wort spiegelt).
//!
//! Der Compute-Kernel (`re_wgpu::MeerGpu`) und die Editortür
//! (`meer.strom`) sind beide Spiegel DIESES Kerns — Divergenz ist
//! damit ausgeschlossen, nicht nur verhandelt. Die Misch-Form
//! `x*(1-a)+y*a` ist exakt die WGSL-Schreibweise; auf dem Gitter
//! (Faktor 0) liefert sie den Upload-Wert bit-treu zurück, die
//! Gitter-Parität hält deshalb OHNE Toleranz — abseits des Gitters
//! kostet die FMA-Kontraktion des Shaders Rechenpfad-Ulps, wie es
//! die Clipmap-Tore kennen.
//!
//! Determinismus-Zusagen: gewickelte Indizes in i32-Restrechnung
//! (Halbrichtung wie WGSL), `floor` nach beiden Seiten, keine
//! Transzendenten, keine Bibliotheks-Laune.

/// Betragsobergrenze für Weltkoordinaten der Abtastung (Meter) —
/// jenseits davon verliert das Raster den Sinn (und die Phillips-
/// Periode); ehrliche Absage statt stiller Qualitätsminderung.
pub const POS_MAX_F32: f32 = 1_000_000.0;

/// Zweifache lineare Mischung in `mix`-Form — identisch zur
/// Kernel-`mischen`; bei a == 0 die Identität auf `x`.
fn mischen(x: f32, y: f32, a: f32) -> f32 {
    x * (1.0 - a) + y * a
}

/// Die Höhenader der See an der Weltstelle (x, z): das periodische
/// f32-Blatt `feld` (kanten² Werte, zeilenweise) liegt mit Masche 0 am
/// Ursprung und wandert um (`verschieb_x`, `verschieb_z`); abgetastet
/// wird bilinear mit Wicklung — derselbe Schritt-für-Schritt-Pfad,
/// den der Compute-Kernel geht.
pub fn abtasten(
    feld: &[f32],
    kanten: usize,
    laenge: f32,
    verschieb_x: f32,
    verschieb_z: f32,
    x: f32,
    z: f32,
) -> Result<f32, String> {
    if kanten < 2 || kanten & kanten.saturating_sub(1) != 0 {
        return Err("Abtaster f32: Kantenlaenge muss Zweierpotenz >= 2 sein".into());
    }
    if !(laenge.is_finite() && laenge > 0.0) {
        return Err("Abtaster f32: Fliesenlaenge nicht endlich oder <= 0".into());
    }
    if feld.len() != kanten * kanten {
        return Err(format!(
            "Abtaster f32: {} Hohen passen nicht zur {}x{}-Kachel",
            feld.len(),
            kanten,
            kanten
        ));
    }
    if feld.iter().any(|w| !w.is_finite()) {
        return Err("Abtaster f32: nicht endliche Hohen".into());
    }
    if !(verschieb_x.is_finite() && verschieb_z.is_finite()) {
        return Err("Abtaster f32: Schiebevektor nicht endlich".into());
    }
    if !(x.is_finite() && z.is_finite() && x.abs() <= POS_MAX_F32 && z.abs() <= POS_MAX_F32) {
        return Err("Abtaster f32: Weltstelle jenseits von 1e6 m".into());
    }
    let skalen = kanten as f32 / laenge;
    let u = (x - verschieb_x) * skalen;
    let w = (z - verschieb_z) * skalen;
    let i0 = u.floor();
    let j0 = w.floor();
    let fx = u - i0;
    let fz = w - j0;
    let n = kanten as i32;
    let ix0 = (i0 as i32 % n + n) % n;
    let iz0 = (j0 as i32 % n + n) % n;
    let ix1 = (ix0 + 1) % n;
    let iz1 = (iz0 + 1) % n;
    let h00 = feld[(iz0 * n) as usize + ix0 as usize];
    let h10 = feld[(iz0 * n) as usize + ix1 as usize];
    let h01 = feld[(iz1 * n) as usize + ix0 as usize];
    let h11 = feld[(iz1 * n) as usize + ix1 as usize];
    Ok(mischen(mischen(h00, h10, fx), mischen(h01, h11, fx), fz))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministisches Strict-positiv-Feld (kein -0.0, keine Null):
    /// hash-gesteuert, damit die Gitterparity kein Zufallstreffer ist.
    fn feld(kanten: usize) -> Vec<f32> {
        (0..(kanten * kanten) as u32)
            .map(|i| {
                let mut h = i.wrapping_mul(2_654_435_761) ^ 0x9e37_79b9;
                h ^= h >> 15;
                h = h.wrapping_mul(0x85eb_ca6b);
                h ^= h >> 13;
                ((h % 2001) as f32) * 5e-4 + 0.25
            })
            .collect()
    }

    #[test]
    fn gitter_liefert_upload_wert_bit_treu() {
        let n = 16usize;
        let l = 256.0f32;
        let masche = l / n as f32;
        let f = feld(n);
        for z in 0..n {
            for x in 0..n {
                let h = abtasten(&f, n, l, 0.0, 0.0, x as f32 * masche, z as f32 * masche).unwrap();
                assert_eq!(h, f[z * n + x]);
            }
        }
        // Schiebung 8.0 (exakt darstellbar): Gitterpunkt + Schiebung
        // bleibt bitgenau beim Backwert.
        for z in 0..n {
            for x in 0..n {
                let h = abtasten(
                    &f,
                    n,
                    l,
                    8.0,
                    0.0,
                    8.0 + x as f32 * masche,
                    z as f32 * masche,
                )
                .unwrap();
                assert_eq!(h, f[z * n + x]);
            }
        }
    }

    #[test]
    fn wicklung_und_hueter() {
        let n = 16usize;
        let l = 256.0f32;
        let f = feld(n);
        // -8 m == 248 m (Periode 256), beidseits des Ursprungs.
        assert_eq!(
            abtasten(&f, n, l, 0.0, 0.0, -8.0, 0.0).unwrap(),
            abtasten(&f, n, l, 0.0, 0.0, 248.0, 0.0).unwrap()
        );
        assert!(abtasten(&[0.0f32; 4], 3, 10.0, 0.0, 0.0, 1.0, 1.0).is_err());
        assert!(abtasten(&[0.0f32; 5], 2, 10.0, 0.0, 0.0, 1.0, 1.0).is_err());
        assert!(abtasten(&[f32::NAN, 0.0, 0.0, 0.0], 2, 10.0, 0.0, 0.0, 1.0, 1.0).is_err());
        assert!(abtasten(&[0.0f32; 4], 2, 10.0, 0.0, 0.0, 2e6, 0.0).is_err());
    }
}
