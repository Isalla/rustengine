//! Wolken als begehbares Volumen auf dem geteilten Volumetrics-Kern
//! (M6, Box 5): Nebel und Wolken teilen sich Dichte-Injektion, einen
//! Ray-Integrator und den temporalen Accumulator — nur die Dichtequelle
//! unterscheidet sich. Die Quelle hier ist eine globale Huelle: eine
//! Schicht zwischen `base_y` und `top_y` mit getasteter Basis- plus
//! Fractal-Detail (drei Oktaven Value-Noise ueber einem bitgenauen
//! Integer-Hash) und Vorwaertsstreuung mit billiger
//! Multi-Scatter-Naeherung. Bewusst keine Himmelbox-Malerei — der
//! nahtlose Perspektivwechsel verlangt Wolken, in die man hinein
//! fliegen kann.
//!
//! Spiegel-Pflicht: jeder Kernel hier hat eine Zug-fuer-Zug-Kopie in
//! `deferred.wgsl` (`cloud_hash`, `cloud_noise`, `cloud_fbm`,
//! `cloud_density`); die Injektion selbst wohnt als
//! `FroxelGrid::inject_with_clouds` im Nebelkern und endet im
//! Wolkenzweig von `cs_froxel`. Das Parity-Tor `re-wgpu/tests/clouds.rs`
//! beweist beides an denselben Werten. Mit Wind liest die Vollspur
//! [`crate::froxel::FroxelGrid::inject_with_cloud_wind`] die Dichte durch
//! [`crate::wolkenform`] verformt — Spiegel: `wolken_dichte_wind` in
//! `deferred.wgsl`, Parity-Tor `re-wgpu/tests/wolkenwind.rs`.

use crate::sdf::V3;

/// Eine globale Wolkenschicht (Huelle): Untergrenze und Obergrenze mit
/// weichen Raendern der Dicke `band`, Bewoelkungsgrad `coverage` (0..1),
/// Maximaldichte `density`, Rastermaß des Basisfeldes `scale` in
/// Metern, Vorwaerts-Asymmetrie `g` der Phase, Multi-Scatter-Verstaerkung
/// `ms` (Naeherung: Streuung ins Eigene als Zusatzterm zur Sonne),
/// Albedo und Seed des Noise-Feldes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudLayer {
    pub base_y: f32,
    pub top_y: f32,
    pub band: f32,
    pub coverage: f32,
    pub density: f32,
    pub scale: f32,
    pub g: f32,
    pub ms: f32,
    pub albedo: V3,
    pub seed: u32,
}

/// Bitgenauer 2D-Gitter-Hash (Murmur-artige Mischkette) — Zug fuer Zug
/// `cloud_hash` in `deferred.wgsl`: dieselben u32-Operationen in
/// derselben Reihenfolge (WGSL-Ganzzahlen rechnen modulo, wie die
/// Rust-`wrapping`-Kette).
pub fn cloud_hash(ix: i32, iz: i32, seed: u32) -> u32 {
    let mut n = (ix as u32).wrapping_mul(0x27d4eb2d) ^ (iz as u32).wrapping_mul(0x165667b1) ^ seed;
    n ^= n >> 15;
    n = n.wrapping_mul(0x2c1b3c6d);
    n ^= n >> 12;
    n = n.wrapping_mul(0x297a2d39);
    n ^= n >> 15;
    n
}

/// Wert-Rauschen 0..1: bilinear ueber Smoothstep-Gewichten auf dem
/// Gitter des Hashes — Zug fuer Zug `cloud_noise` in `deferred.wgsl`.
pub fn cloud_noise(x: f32, z: f32, seed: u32) -> f32 {
    let bx = x.floor();
    let bz = z.floor();
    let fx = x - bx;
    let fz = z - bz;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let h = |a: f32, b: f32| -> f32 {
        (cloud_hash(a as i32, b as i32, seed) >> 8) as f32 * (1.0 / 16777216.0)
    };
    let a00 = h(bx, bz);
    let a10 = h(bx + 1.0, bz);
    let a01 = h(bx, bz + 1.0);
    let a11 = h(bx + 1.0, bz + 1.0);
    let s0 = a00 + (a10 - a00) * ux;
    let s1 = a01 + (a11 - a01) * ux;
    s0 + (s1 - s0) * uz
}

/// Fractal-Feld 0..1: drei Oktaven (Amplitude 0.5, Luecke 2, Gewinn
/// 0.5) — Zug fuer Zug `cloud_fbm` in `deferred.wgsl`.
pub fn cloud_fbm(x: f32, z: f32, seed: u32) -> f32 {
    let mut amp = 0.5f32;
    let mut freq = 1.0f32;
    let mut sum = 0.0f32;
    let mut norm = 0.0f32;
    for k in 0..3u32 {
        sum += amp * cloud_noise(x * freq, z * freq, seed.wrapping_add(k));
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    sum / norm
}

/// Smoothstep mit eigener Klammer (die Built-ins duerfen CPU und GPU
/// nicht auseinanderlaufen) — Zug fuer Zug `cloud_ss` in
/// `deferred.wgsl`.
pub(crate) fn cloud_ss(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Dichte der Huelle in einem Weltpunkt: weiche Schichtmaske mal
/// Bewoelkungsblende des Fractal-Feldes — Zug fuer Zug `cloud_density`
/// in `deferred.wgsl`.
pub fn cloud_density(l: &CloudLayer, w: V3) -> f32 {
    let e = l.band.max(1e-3);
    let lower = cloud_ss(l.base_y, l.base_y + e, w[1]);
    let upper = 1.0 - cloud_ss(l.top_y - e, l.top_y, w[1]);
    let shell = lower * upper;
    let fbm = cloud_fbm(w[0] / l.scale, w[2] / l.scale, l.seed);
    let cover = ((fbm - (1.0 - l.coverage)) / l.coverage.max(0.02)).clamp(0.0, 1.0);
    l.density * (shell * cover)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use crate::froxel::{FogField, FroxelGrid};

    fn layer() -> CloudLayer {
        CloudLayer {
            base_y: 18.0,
            top_y: 40.0,
            band: 6.0,
            coverage: 0.5,
            density: 0.8,
            scale: 90.0,
            g: 0.6,
            ms: 0.15,
            albedo: [1.0, 1.0, 1.0],
            seed: 7,
        }
    }

    /// Nebelfeld ohne Sonne und ohne Ambient — nur dann laesst sich
    /// die Wolke allein an den Zellen ablesen.
    fn dark_fog() -> FogField {
        FogField {
            plane_y: 0.0,
            base_density: 0.0,
            falloff: 0.35,
            extinction: 1.0,
            albedo: [0.8, 0.85, 0.9],
            ambient: [0.0, 0.0, 0.0],
            phase_g: 0.4,
            sun_intensity: 0.0,
            fog_start: 2.0,
            fog_end: 40.0,
        }
    }

    #[test]
    fn hash_ist_stabil_und_die_felder_bleiben_in_0_bis_1() {
        assert_eq!(cloud_hash(3, -5, 7), cloud_hash(3, -5, 7));
        assert_ne!(cloud_hash(3, -5, 7), cloud_hash(3, -5, 8));
        assert_ne!(cloud_hash(3, -5, 7), cloud_hash(4, -5, 7));
        for i in 0..64 {
            let x = i as f32 * 0.37 - 11.0;
            let z = i as f32 * -0.53 + 5.0;
            let n = cloud_noise(x, z, 7);
            assert!((0.0..=1.0).contains(&n), "Rauschen außerhalb: {n}");
            let f = cloud_fbm(x, z, 7);
            assert!((0.0..=1.0).contains(&f), "FBM außerhalb: {f}");
        }
        // Auf Gitterpunkten holt das Rauschen exakt den Zellwert —
        // die Smoothstep-Gewichte sind dort 0 oder 1.
        let erw = (cloud_hash(4, -2, 7) >> 8) as f32 * (1.0 / 16777216.0);
        assert_eq!(cloud_noise(4.0, -2.0, 7), erw);
    }

    #[test]
    fn huelle_laesst_nur_zwischen_boden_und_grenze_dichte_zu() {
        let l = layer();
        for i in 0..40 {
            let x = i as f32 * 13.0 - 250.0;
            assert_eq!(
                cloud_density(&l, [x, 10.0, x * 0.5]),
                0.0,
                "unter der Huelle ist Wolke"
            );
            assert_eq!(
                cloud_density(&l, [x, 60.0, x * 0.5]),
                0.0,
                "ueber der Huelle ist Wolke"
            );
        }
        // In der Mitte der Schicht muss es irgendwo Dichte geben —
        // Bewoelkung 0.5 laesst genug Feld durch.
        let any = (0..200).any(|i| {
            let x = i as f32 * 7.0;
            cloud_density(&l, [x, 29.0, x * -0.3]) > 0.0
        });
        assert!(any, "kein Wolkenfleck in der Schicht");
        // Bewoelkung 0 macht die Huuelle komplett leer — das Feld kann
        // nie ueber 1 steigen, die Blende bleibt bei null.
        let kahl = CloudLayer { coverage: 0.0, ..l };
        for i in 0..200 {
            let x = i as f32 * 7.0;
            assert_eq!(
                cloud_density(&kahl, [x, 29.0, x * -0.3]),
                0.0,
                "Bewoelkung 0 laesst Dichte durch"
            );
        }
        // Dichte bleibt stets unter dem Maximum.
        for i in 0..200 {
            let x = i as f32 * 3.0 - 300.0;
            let d = cloud_density(&l, [x, 29.0, x * 0.7]);
            assert!(d <= l.density + 1e-6, "Dichte ueber Maximum: {d}");
        }
    }

    #[test]
    fn injektion_traegt_wolkenzellen_und_laesst_leere_zellen_ruhen() {
        let l = layer();
        let cam = Camera::perspective(
            glam::Vec3::new(0.0, 2.0, 10.0),
            glam::Vec3::new(0.0, 29.0, -20.0),
            glam::Vec3::Y,
            std::f32::consts::FRAC_PI_3,
            1.5,
        );
        let far = cam.depth_range().expect("Perspektiv-Kamera").1;
        let fog = dark_fog();
        let mut ohne = FroxelGrid::new(6, 6, 12, far);
        ohne.inject(&fog, &[], &cam, [0.4, 0.8, 0.3]);
        let mut mit = FroxelGrid::new(6, 6, 12, far);
        mit.inject_with_clouds(&fog, &[], &[], Some(&l), &cam, [0.4, 0.8, 0.3]);
        // Ohne Nebeldichte, Sonne und Ambient schreibt nur die Wolke.
        let wolke = (0..mit.cells.len())
            .filter(|i| mit.cells[*i][3] > 0.0)
            .count();
        let vorher = (0..ohne.cells.len())
            .filter(|i| ohne.cells[*i][3] > 0.0)
            .count();
        assert_eq!(vorher, 0, "Nebel ohne Dichtequelle streut doch");
        assert!(wolke > 0, "die Huuelle injiziert keine Zelle");
        assert!(
            mit.cells.iter().all(|c| c[0] >= 0.0 && c[3] >= 0.0),
            "Injektion wird negativ"
        );
        // Die Zellen ueber der Huelle bleiben strikt leer.
        for z in 0..mit.fz {
            for y in 0..mit.fy {
                for x in 0..mit.fx {
                    let w = mit.cell_world(x, y, z, &cam);
                    if w[1] >= l.top_y || w[1] <= l.base_y {
                        assert_eq!(mit.cell(x, y, z), [0.0, 0.0, 0.0, 0.0]);
                    }
                }
            }
        }
    }
}
