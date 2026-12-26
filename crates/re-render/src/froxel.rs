//! Foxel-Nebel (M6, Box 3): Sichtfrm-Foxel-Raster als CPU-Referenz —
//! der Kern, gegen den der WGSL-Spiegel in `deferred.wgsl`
//! (`cs_froxel` + `march_fog` in `fs_light`) Tap für Tap geprüft wird
//! (dieselbe Doktrin wie bei den Radiance Cascades, Schatten, FSR1 und
//! dem SDF-GI-Kern).
//!
//! Das Raster spannt die Sicht-Pyramide auf: `x` und `y` teilen die
//! Frustum-Scheibe gleichmäßig, die `z`-Schichten quadratisch in der
//! Sichttiefe — `bound(i) = far · (i/fz)²` endet exakt bei `far` und
//! beginnt bei 0 (kein `pow`/`exp` auf der Gleitspur, damit CPU und GPU
//! bitgenau dieselben Grenzen rechnen; die Feinheit vorne ist für
//! Höhennebel gut genug). Die Dichte kommt aus einem exponentiellen
//! Höhenfeld, eingesammelt wird pro Foxel: Sonne und Punktlichter über
//! eine Henyey-Greenstein-Phasenfunktion entlang der Kamerastrahl-
//! Richtung (die übliche Ein-Richtungs-Näherung der Foxel-Verfahren),
//! Ambient wirkt skalar. Integriert wird von vorn nach hinten über
//! jede geschnittene Schicht: Streuung mal Transmittanz, dann
//! optische Tiefe — `T ← T · exp(−σ·Δ)`; abbrochen wird, wenn die
//! Transmittanz unter 1/255 fällt (optische Tiefe entscheidet, nicht
//! Pixelzahl — dieselbe Doktrin wie im Roadmap-Kasten).
//!
//! Alle Rechnung läuft in `f32` mit festgelegter Auswertungs-
//! Reihenfolge (Klammerung wie in WGSL gespiegelt), damit der
//! GPU-Zweig Zug für Zug dieselbe Spur laufen kann — dieselbe Regel
//! wie in [`crate::sdf`] und [`crate::gi`].

use crate::camera::Camera;
use crate::sdf::V3;

/// Konstante π für die Phasenfunktion — derselbe f32-Wert, den die
/// WGSL-Literall `3.141592653589793` ergibt.
const PI: f32 = std::f32::consts::PI;

/// Ein Nebel-Lichtfeld: exponentielle Höhe, Albedo, Ambient, Sonne.
/// Die Felder sind 1:1 das Uniform der Live-Stufe (`FogUni` in
/// `deferred.wgsl`) — deshalb hier flache `f32`-Felder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogField {
    /// Höhe der Nebel-Ebene: darunter volle Dichte, darüber Falloff.
    pub plane_y: f32,
    /// Dichte auf der Ebene (vor dem Nähe-Aufblenden).
    pub base_density: f32,
    /// Exponentieller Höhen-Falloff pro Meter über `plane_y`.
    pub falloff: f32,
    /// Extinktion pro Dichte-Einheit (optische Tiefe = Dichte·σ·Δ).
    pub extinction: f32,
    /// Streualbedo (RGB) für Sonne und Punktlichter.
    pub albedo: V3,
    /// Skalarer Ambient-Streuanteil pro Dichte-Einheit (RGB).
    pub ambient: V3,
    /// Vorwärts-Streue-Asymmetrie der HG-Phasenfunktion (|g| < 1).
    pub phase_g: f32,
    /// Intensität der Sonnenrichtung (Welt, zum Licht hin, aus dem
    /// Frame — identisch zu `cam.light_dir_time.xyz` der Kette).
    pub sun_intensity: f32,
    /// Entfernung, ab der der Nebel bei 0 anfängt aufzublenden.
    pub fog_start: f32,
    /// Entfernung, ab der die volle Dichte greift (`> fog_start`).
    pub fog_end: f32,
}

/// Ein Punktlicht für die Injektion — dieselben Felder wie
/// `LightGpu.pos_range/color_intensity` der Kette (Welt-Position).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogLight {
    pub pos: V3,
    pub range: f32,
    pub color: V3,
    pub intensity: f32,
}

/// Ein Kegel-Produzent für Lichtschächte (Roadmap: „die Produzenten
/// unterscheiden sich je Merkmal") — Weltposition, Achsenrichtung und
/// zwei Rand-Winkel als Cosinus (`cos_outer < cos_inner`, beide in
/// `−1..1`), Reichweite, Farbe, Intensität. Die Blende ist ein
/// Smoothstep über den Cosinus-Abstand von der Achse: voller Wert
/// innerhalb `cos_inner`, null außerhalb `cos_outer`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogSpot {
    pub pos: V3,
    /// Achsenrichtung des Kegels (Welt) — wird vor Gebrauch normiert.
    pub dir: V3,
    /// Cosinus des inneren, scharfen Randwinkels.
    pub cos_inner: f32,
    /// Cosinus des äußeren, weichen Randwinkels (`< cos_inner`).
    pub cos_outer: f32,
    pub range: f32,
    pub color: V3,
    pub intensity: f32,
}

/// Das Foxel-Raster: Schichtgrenzen, Zell-Inhalte und die zwei
/// Operatoren Injektion und Marsch. Zellen-layout: `x` am schnellsten,
/// dann `y`, dann Schicht — identisch zur 2D-Array-Textur der GPU.
#[derive(Clone, Debug)]
pub struct FroxelGrid {
    pub fx: u32,
    pub fy: u32,
    pub fz: u32,
    /// Linearer Sichttiefe-Radius der Scheibe — Schicht `i` läuft von
    /// `bound(i)` bis `bound(i+1)`; die Grenze ist Teil des Kerns,
    /// nicht der Aufrufer, damit GPU und CPU dieselbe rechnen.
    pub far: f32,
    /// Je Zelle RGBA: rgb = Streuung (In-Scatter), a = Extinktion σ.
    pub cells: Vec<[f32; 4]>,
}

impl FroxelGrid {
    /// Raster mit `fx·fy` Zellen und `fz` quadratischen Schichten bis
    /// `far`; alle Zellen beginnen leer (σ = 0, Streuung schwarz).
    pub fn new(fx: u32, fy: u32, fz: u32, far: f32) -> Self {
        Self {
            fx,
            fy,
            fz,
            far,
            cells: vec![[0.0; 4]; (fx * fy * fz) as usize],
        }
    }

    /// Schichtgrenze `i` (für `i` in `0..=fz`): `far · (i/fz)²` —
    /// dieselbe Klammer wie `fog_bound` in `deferred.wgsl`.
    pub fn bound(&self, i: u32) -> f32 {
        let r = (i as f32) / (self.fz as f32);
        self.far * (r * r)
    }

    /// Zelle bei `(x, y, Schicht)` — `x` am schnellsten, dann `y`.
    pub fn cell(&self, x: u32, y: u32, z: u32) -> [f32; 4] {
        self.cells[((z * self.fy + y) * self.fx + x) as usize]
    }

    fn set_cell(&mut self, x: u32, y: u32, z: u32, v: [f32; 4]) {
        self.cells[((z * self.fy + y) * self.fx + x) as usize] = v;
    }

    /// Temporaler Accumulator: faltet `incoming` mit Gewicht `alpha` in
    /// sich (das bisherige Raster = Vergangenheit) hinein —
    /// `zelle ← zelle + (neu − zelle)·alpha`, Zug für Zug die
    /// Blend-Endung von `cs_froxel` in `deferred.wgsl`. `alpha = 1`
    /// übernimmt hart (Reset), `alpha = 0` hält das Alte. Gleiche
    /// Achsen voraus.
    pub fn accumulate(&mut self, incoming: &FroxelGrid, alpha: f32) {
        for (me, ne) in self.cells.iter_mut().zip(incoming.cells.iter()) {
            *me = [
                me[0] + (ne[0] - me[0]) * alpha,
                me[1] + (ne[1] - me[1]) * alpha,
                me[2] + (ne[2] - me[2]) * alpha,
                me[3] + (ne[3] - me[3]) * alpha,
            ];
        }
    }

    /// Reine Variante von [`Self::accumulate`]: die Mischung aus
    /// `prev` und `fresh` als neues Raster (für Tore und Tests).
    pub fn accumulated(prev: &FroxelGrid, fresh: &FroxelGrid, alpha: f32) -> FroxelGrid {
        let mut out = prev.clone();
        out.accumulate(fresh, alpha);
        out
    }

    /// Lineares `t` (0..1) der Sichttiefe `d` in der quadratischen
    /// Schichtteilung: `sqrt(d/far)` — Umkehrung von `bound`, beide
    /// Seiten korrekt gerundete `sqrt`, dieselbe Spur.
    fn t_of(&self, d: f32) -> f32 {
        (d / self.far).sqrt()
    }

    /// Schichtindex, der `d` enthält: die größte Schicht `z` mit
    /// `bound(z) < d` (Grenzen selbst gehören eine Schicht tiefer —
    /// dieselbe Konvention wie [`crate::cluster::ClusterGrid::slice_of`]).
    pub fn slice_of(&self, d: f32) -> u32 {
        let q = self.t_of(d.clamp(0.0, self.far)) * (self.fz as f32);
        ((q.ceil() as i32) - 1).clamp(0, self.fz as i32 - 1) as u32
    }

    /// Trilineare Abtastung in Raster-Texelkoordinaten (Zellmittelpunkte
    /// bei `+0.5`), Rand klemmend — gespiegeltes `fog_sample` der GPU.
    pub fn sample(&self, gx: f32, gy: f32, gz: f32) -> [f32; 4] {
        let (fx, fy, fz) = (self.fx as f32, self.fy as f32, self.fz as f32);
        let px = (gx - 0.5).clamp(0.0, fx - 1.0);
        let py = (gy - 0.5).clamp(0.0, fy - 1.0);
        let pz = (gz - 0.5).clamp(0.0, fz - 1.0);
        let i0 = px as u32;
        let j0 = py as u32;
        let k0 = pz as u32;
        let i1 = (i0 + 1).min(self.fx - 1);
        let j1 = (j0 + 1).min(self.fy - 1);
        let k1 = (k0 + 1).min(self.fz - 1);
        let tx = px - i0 as f32;
        let ty = py - j0 as f32;
        let tz = pz - k0 as f32;
        let mut out = [0.0f32; 4];
        for (k, wz) in [(k0, 1.0 - tz), (k1, tz)] {
            for (j, wy) in [(j0, 1.0 - ty), (j1, ty)] {
                for (i, wx) in [(i0, 1.0 - tx), (i1, tx)] {
                    let w = wz * (wy * wx);
                    let v = self.cell(i, j, k);
                    for ch in 0..4 {
                        out[ch] += w * v[ch];
                    }
                }
            }
        }
        out
    }

    /// Welt-Mittelpunkt einer Zelle — dieselbe Kette wie `cs_froxel`:
    /// NDC der Zelle, lineare Tiefe der Schichtmitte in nicht-lineares
    /// Depth gewandelt, rekonstruiert über `inv_view_proj`.
    pub(crate) fn cell_world(&self, x: u32, y: u32, z: u32, cam: &Camera) -> V3 {
        let (near, far) = cam.depth_range().expect("Perspektiv-Kamera nötig");
        let ndc_x = ((x as f32) + 0.5) * 2.0 / (self.fx as f32) - 1.0;
        let ndc_y = 1.0 - ((y as f32) + 0.5) * 2.0 / (self.fy as f32);
        let dm = 0.5 * (self.bound(z) + self.bound(z + 1));
        let zn = far * (dm - near) / (dm * (far - near));
        let wh = cam.view_proj().inverse() * glam::Vec4::new(ndc_x, ndc_y, zn, 1.0);
        let w3 = glam::Vec3::new(wh.x, wh.y, wh.z) / wh.w;
        [w3.x, w3.y, w3.z]
    }

    /// Füllt alle Zellen: Dichte aus dem Höhenfeld, Streuung aus
    /// Ambient + Sonne + Lichtern (HG-Phase entlang der Kamerastrahl-
    /// Richtung), Extinktion `σ = dichte · extinction`. Ohne Kegel —
    /// dieselbe Spur wie `inject_with_spots` mit leerer Spot-Liste.
    pub fn inject(&mut self, fog: &FogField, lights: &[FogLight], cam: &Camera, sun_dir: V3) {
        self.inject_with_spots(fog, lights, &[], cam, sun_dir);
    }

    /// Wie [`Self::inject`], sammelt aber zusätzlich Kegel-Produzenten
    /// (Lichtschächte) ein: Reichweiten-Abklingen wie die Lichter, mal
    /// einer glatten Kegel-Blende um die Achse, mal HG-Phase — dieselbe
    /// Spur wie [`Self::inject_with_clouds`] mit leerer Spot-Liste und
    /// ohne Wolke.
    pub fn inject_with_spots(
        &mut self,
        fog: &FogField,
        lights: &[FogLight],
        spots: &[FogSpot],
        cam: &Camera,
        sun_dir: V3,
    ) {
        self.inject_with_clouds(fog, lights, spots, None, cam, sun_dir);
    }

    /// Vollspur der Injektion: Nebelfeld, Punktlichter, Kegel-Produzenten
    /// und optional ein Wolken-Produzent (`crate::clouds::CloudLayer`).
    /// Die Wolke ergänzt pro Zelle eine eigene Dichte mit eigener
    /// Vorwärtsphase und Multi-Scatter-Verstärkung; die Extinktion der
    /// Zelle trägt beide Dichten — Marsch, Accumulator und `march_fog`
    /// bleiben unverändert. Zug-für-Zug-Spiegelung: `cs_froxel` in
    /// `deferred.wgsl`. Windlos — mit Wind kennt die
    /// [`Self::inject_with_cloud_wind`]-Vollspur die Verformung.
    pub fn inject_with_clouds(
        &mut self,
        fog: &FogField,
        lights: &[FogLight],
        spots: &[FogSpot],
        cloud: Option<&crate::clouds::CloudLayer>,
        cam: &Camera,
        sun_dir: V3,
    ) {
        // Die windlose Vollspur — ohne Wind kann die Wolken-Vorpruefung
        // nicht fehlen, die Zellspur ist bitidentisch zur alten.
        let _ = self.inject_with_cloud_wind(fog, lights, spots, cloud, None, cam, sun_dir);
    }

    /// Wie [`Self::inject_with_clouds`], aber mit optionalem Wolkenwind
    /// (Wolkenkasten, zweiter Schlag: die Szene als Verbraucher): bei
    /// gesetztem Wind liest der Wolkenzweig die Dichte durch
    /// [`crate::wolkenform::wolken_dichte`] — Wirbel, Drift, Dehnung und
    /// Riss-Blende verformen die Decke, und die Zelle trägt die
    /// verformte Dichte. Ohne Wind (`None`) ist die Spur bitidentisch
    /// zu `inject_with_clouds`. Eine Schicht, die der Wind-Kern nicht
    /// gelten lässt, meldet `Err`, bevor eine Zelle geschrieben wird —
    /// der Nebelkern selbst prüft die Schicht nicht. Zug-für-Zug-
    /// Spiegelung: der Windzweig von `cs_froxel` in `deferred.wgsl`
    /// (Parity-Tor `re-wgpu/tests/wolkenwind.rs`).
    #[allow(clippy::too_many_arguments)]
    pub fn inject_with_cloud_wind(
        &mut self,
        fog: &FogField,
        lights: &[FogLight],
        spots: &[FogSpot],
        cloud: Option<&crate::clouds::CloudLayer>,
        wind: Option<&crate::wolkenform::Wolkenwind>,
        cam: &Camera,
        sun_dir: V3,
    ) -> Result<(), String> {
        if let (Some(l), Some(wd)) = (cloud, wind) {
            // Die Schicht prueft der Wind-Kern, nicht der Nebelkern —
            // ein Blick auf einen endlichen Punkt genuegt vorab.
            crate::wolkenform::wolken_dichte(wd, l, [0.0, 0.0, 0.0])
                .map_err(|e| format!("froxel: {e}"))?;
        }
        let eye_v = cam.view.inverse();
        let eye = eye_v.transform_point3(glam::Vec3::ZERO);
        let sun = {
            let l = (sun_dir[0] * sun_dir[0] + sun_dir[1] * sun_dir[1] + sun_dir[2] * sun_dir[2])
                .sqrt();
            [sun_dir[0] / l, sun_dir[1] / l, sun_dir[2] / l]
        };
        // Achsen einmal normieren — die GPU-Seite liest normierte
        // Richtungen aus dem Storage (derselbe Wert, dieselbe Spur).
        let dirs: Vec<V3> = spots
            .iter()
            .map(|s| {
                let l = (s.dir[0] * s.dir[0] + s.dir[1] * s.dir[1] + s.dir[2] * s.dir[2]).sqrt();
                [s.dir[0] / l, s.dir[1] / l, s.dir[2] / l]
            })
            .collect();
        for z in 0..self.fz {
            for y in 0..self.fy {
                for x in 0..self.fx {
                    let w = self.cell_world(x, y, z, cam);
                    let d0 = self.bound(z);
                    let d1 = self.bound(z + 1);
                    let dm = 0.5 * (d0 + d1);
                    let dens = fog_density(fog, w, dm);
                    let rx = w[0] - eye.x;
                    let ry = w[1] - eye.y;
                    let rz = w[2] - eye.z;
                    let rl = (rx * rx + ry * ry + rz * rz).sqrt().max(1e-7);
                    let ox = rx / rl;
                    let oy = ry / rl;
                    let oz = rz / rl;
                    // Ambient skalar, Sonne über die Phasenfunktion.
                    let ph = fog_hg(ox * sun[0] + oy * sun[1] + oz * sun[2], fog.phase_g);
                    let sunc = dens * (fog.sun_intensity * ph);
                    let mut sc = [
                        fog.ambient[0] * dens + fog.albedo[0] * sunc,
                        fog.ambient[1] * dens + fog.albedo[1] * sunc,
                        fog.ambient[2] * dens + fog.albedo[2] * sunc,
                    ];
                    for li in lights {
                        let lx = li.pos[0] - w[0];
                        let ly = li.pos[1] - w[1];
                        let lz = li.pos[2] - w[2];
                        let dist = (lx * lx + ly * ly + lz * lz).sqrt();
                        // Abklingen wie die Kette: t = 1 − d/r, att = t².
                        let t = (1.0 - dist / li.range).clamp(0.0, 1.0);
                        let att = t * t;
                        if att > 0.0 {
                            let dl = dist.max(1e-7);
                            let c = ox * (lx / dl) + oy * (ly / dl) + oz * (lz / dl);
                            let p = fog_hg(c, fog.phase_g);
                            let k = dens * (att * p);
                            sc[0] += fog.albedo[0] * (li.color[0] * (li.intensity * k));
                            sc[1] += fog.albedo[1] * (li.color[1] * (li.intensity * k));
                            sc[2] += fog.albedo[2] * (li.color[2] * (li.intensity * k));
                        }
                    }
                    // Kegel-Produzenten (Lichtschächte): dieselbe
                    // Reichweiten-Spur wie die Lichter, zusätzlich um
                    // eine glatte Kegel-Blende geblendet.
                    for (si, sp) in spots.iter().enumerate() {
                        let lx = sp.pos[0] - w[0];
                        let ly = sp.pos[1] - w[1];
                        let lz = sp.pos[2] - w[2];
                        let dist = (lx * lx + ly * ly + lz * lz).sqrt();
                        let t = (1.0 - dist / sp.range).clamp(0.0, 1.0);
                        let att = t * t;
                        if att > 0.0 {
                            let dl = dist.max(1e-7);
                            let d = dirs[si];
                            // Cosinus des Winkels zur Kegelachse — die
                            // Richtung VOM Licht zur Zelle, auf die
                            // Achse geworfen (der Kegel öffnet sich
                            // entlang der Achse, nicht gegen sie).
                            let cv = ((w[0] - sp.pos[0]) * d[0]
                                + (w[1] - sp.pos[1]) * d[1]
                                + (w[2] - sp.pos[2]) * d[2])
                                / dl;
                            let cone = fog_cone(cv, sp.cos_inner, sp.cos_outer);
                            let c = ox * (lx / dl) + oy * (ly / dl) + oz * (lz / dl);
                            let p = fog_hg(c, fog.phase_g);
                            let k = dens * (att * (cone * p));
                            sc[0] += fog.albedo[0] * (sp.color[0] * (sp.intensity * k));
                            sc[1] += fog.albedo[1] * (sp.color[1] * (sp.intensity * k));
                            sc[2] += fog.albedo[2] * (sp.color[2] * (sp.intensity * k));
                        }
                    }
                    // Wolken-Produzent: eigene Dichte, eigene Phase
                    // (Vorwaertsstreuung), Multi-Scatter als Zusatzterm
                    // zur Sonne — die Extinktion traegt beide Dichten.
                    // Mit Wind liest die Verformung durch
                    // `wolken_dichte` (die Vorpruefung gelten gelassene
                    // Schicht, nicht endliche Zellpunkte ruhen lassen).
                    let mut cd = 0.0f32;
                    if let Some(l) = cloud {
                        cd = match wind {
                            Some(wd) => crate::wolkenform::wolken_dichte(wd, l, w).unwrap_or(0.0),
                            None => crate::clouds::cloud_density(l, w),
                        };
                        if cd > 0.0 {
                            let pc = fog_hg(ox * sun[0] + oy * sun[1] + oz * sun[2], l.g);
                            let k = cd * ((fog.sun_intensity * pc) + l.ms);
                            sc[0] += l.albedo[0] * k;
                            sc[1] += l.albedo[1] * k;
                            sc[2] += l.albedo[2] * k;
                        }
                    }
                    self.set_cell(x, y, z, [sc[0], sc[1], sc[2], (dens + cd) * fog.extinction]);
                }
            }
        }
        Ok(())
    }

    /// Marsch von der Kamera zur Sichttiefe `dist` entlang des
    /// Pixelstrahls (`ndc` = NDC des Pixels): vorn nach hinten über
    /// die geschnittenen Schichten, Zellwert trilinear an der
    /// Segmentmitte. Liefert (In-Streuung, Transmittanz) — gespiegeltes
    /// `march_fog` in `fs_light`. Die Raster-Geometrie steckt komplett
    /// in Schichtgrenzen und NDC, die Kamera ist nicht nötig.
    pub fn march(&self, ndc: (f32, f32), dist: f32) -> (V3, f32) {
        let gx = (ndc.0 * 0.5 + 0.5) * (self.fx as f32);
        let gy = (0.5 - ndc.1 * 0.5) * (self.fy as f32);
        let zs = self.slice_of(dist);
        let mut sum = [0.0f32; 3];
        let mut t = 1.0f32;
        for z in 0..=zs {
            let d0 = self.bound(z);
            let d1 = self.bound(z + 1).min(dist);
            if d1 <= d0 {
                continue;
            }
            let dm = 0.5 * (d0 + d1);
            let w = z as f32 + (dm - d0) / (d1 - d0);
            let c = self.sample(gx, gy, w);
            for ch in 0..3 {
                sum[ch] += c[ch] * ((d1 - d0) * t);
            }
            t *= (-c[3] * (d1 - d0)).exp();
            if t < 1.0 / 255.0 {
                break;
            }
        }
        (sum, t)
    }
}

/// Dichte des Höhennebelfelds im Welt-Punkt bei linearer Sichttiefe
/// `d` — Zug für Zug `fog_density` in `deferred.wgsl`: exponentieller
/// Falloff über `plane_y` mal Nähe-Aufblende; der Exponent wird
/// geklemmt, damit eine dichte Ebene unter der Kamera nicht explodiert.
pub(crate) fn fog_density(fog: &FogField, world: V3, d: f32) -> f32 {
    let span = fog.fog_end - fog.fog_start;
    let u = if span > 1e-6 {
        ((d - fog.fog_start) / span).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let e = -fog.falloff * (world[1] - fog.plane_y).max(0.0);
    let h = e.clamp(-20.0, 20.0).exp();
    fog.base_density * (h * u)
}

/// Henyey-Greenstein, normiert — Zug für Zug `fog_hg` in
/// `deferred.wgsl`. Beide Ausdrücke bleiben endlich, solange
/// `|g| < 1` ist; die Nenner-Klemme fängt degenerative Anfragen ab.
pub(crate) fn fog_hg(cos: f32, g: f32) -> f32 {
    let a = 1.0 - g * g;
    let b = 1.0 + 2.0 * g * cos + g * g;
    a / (4.0 * PI * (b * b.sqrt())).max(1e-6)
}

/// Kegel-Blende eines Lichtschacht-Produzenten: Smoothstep des
/// Achsen-Cosinus zwischen `cos_outer` (null) und `cos_inner` (eins);
/// entartete Spanne wird zum harten Sprung — Zug für Zug
/// `fog_cone` in `deferred.wgsl`.
fn fog_cone(cos_v: f32, cos_inner: f32, cos_outer: f32) -> f32 {
    let span = cos_inner - cos_outer;
    let t = if span > 1e-6 {
        ((cos_v - cos_outer) / span).clamp(0.0, 1.0)
    } else if cos_v >= cos_inner {
        1.0
    } else {
        0.0
    };
    t * t * (3.0 - 2.0 * t)
}

// ── Treppen-Stufe (M18, Kiste 2) ──────────────────────────────────────

/// Eine Stufe der Nebel-Treppe: volle Volumetrics auf dem Desktop,
/// halbes Raster mit Zeitmittelung im Browser, Screen-Space-God-Rays
/// als billiger Web-Boden. Die Regel ist eine reine Funktion —
/// dieselben Knöpfe, zweimal aufgerufen, zweimal dasselbe Wort.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stufe {
    /// Desktop: Raster in Grundauflösung, 32 Schichten, ohne
    /// Zeitmittelung (die volle Stufe braucht sie nicht).
    Voll,
    /// Browser: halbes Raster (nach oben aufgerundet), 24 Schichten,
    /// Zeitmittelung an — sie bügelt die gröbere Zelle weich.
    Halb,
    /// Web-Boden: kein Raster überhaupt, nur der Radial-Tritt
    /// ([`crate::godrays`]) — ein Compute-Pass auf Puffern, läuft
    /// überall, wo Compute läuft.
    Boden,
}

/// Was die Treppe dem Frame-Schaltbrett vorgibt: Raster-Achsen
/// (`[0,0,0]` = kein Raster), Zeitmittelung mit Gewicht und der
/// Schalter für den God-Rays-Boden.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NebelStufe {
    /// Die errungene Stufe.
    pub stufe: Stufe,
    /// Foxel-Raster (X, Y, Z-Schichten).
    pub grid: [u32; 3],
    /// Zeitmittelung der Injektion an?
    pub zeit: bool,
    /// Mischungsgewicht der frischen Injektion (nur bei `zeit`).
    pub alpha: f32,
    /// Screen-Space-God-Rays als Leuchten obendrauf?
    pub godrays: bool,
}

/// Grundkante des Rasters: eine Zelle je 16 Pixel, in jede Achse,
/// geklemmt auf 8..=128 — dieselbe Ganzzahl-Spur auf jeder Maschine.
fn zellen(kante: u32) -> u32 {
    let kante = kante.clamp(16, 16384);
    kante.div_ceil(16).clamp(8, 128)
}

/// Die Treppen-Regel (M18, Kiste 2): `browser` sagt, ob WebGPU die
/// Plattform ist, `volumen` ob Speicher-Textur-Raster erreichbar sind
/// (Downlevel ohne Storage-Arrays verneint das). Aus Fenstermaß und
/// zwei Schaltern fällt die Stufe eindeutig — der Editor, die Back-
/// stube und die Tür sehen dieselbe Tabelle.
pub fn stufe_fuer(browser: bool, volumen: bool, breit: u32, hoch: u32) -> NebelStufe {
    match (browser, volumen) {
        (false, _) => NebelStufe {
            stufe: Stufe::Voll,
            grid: [zellen(breit), zellen(hoch), 32],
            zeit: false,
            alpha: 0.0,
            godrays: false,
        },
        (true, true) => NebelStufe {
            stufe: Stufe::Halb,
            grid: [zellen(breit).div_ceil(2), zellen(hoch).div_ceil(2), 24],
            zeit: true,
            alpha: 0.25,
            godrays: false,
        },
        (true, false) => NebelStufe {
            stufe: Stufe::Boden,
            grid: [0, 0, 0],
            zeit: false,
            alpha: 0.0,
            godrays: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nebelfeld ohne Sonne/Ambient-Licht (nur Dichte-Spur im
    /// Alpha-Kanal), naeheunabhaengig (u = 1), auf Hoehe 0.
    fn density_only(plane_y: f32) -> FogField {
        FogField {
            plane_y,
            base_density: 0.4,
            falloff: 0.5,
            extinction: 1.5,
            albedo: [0.8, 0.85, 0.9],
            ambient: [0.0, 0.0, 0.0],
            phase_g: 0.3,
            sun_intensity: 0.0,
            fog_start: 0.0,
            fog_end: 1e-9, // Spanne unter der Klemme — u ist immer 1
        }
    }

    fn camera() -> Camera {
        Camera::perspective(
            glam::Vec3::new(0.0, 2.0, 10.0),
            glam::Vec3::new(0.0, 2.0, -2.0),
            glam::Vec3::Y,
            1.0,
            16.0 / 9.0,
        )
    }

    #[test]
    fn bound_endet_exakt_und_waechst_monoton() {
        // far = 100 bei fz = 8: jede Grenze ist i²·25/16 — in binärer
        // Gleitkommadarstellung exakt, Endpunkte eingeschlossen.
        let g = FroxelGrid::new(2, 2, 8, 100.0);
        assert_eq!(g.bound(0), 0.0);
        assert_eq!(g.bound(8), 100.0);
        for i in 0..8 {
            assert!(
                g.bound(i) < g.bound(i + 1),
                "Schicht {i} nicht streng steiler"
            );
        }
        assert_eq!(g.bound(4), 25.0);
        assert_eq!(g.bound(7), 76.5625);
    }

    #[test]
    fn slice_of_schaetzt_grenzen_eine_schicht_tiefer() {
        // Dieselbe Konvention wie ClusterGrid::slice_of: der Wert einer
        // Grenze gehört in die Schicht darunter. Bei far = 100/fz = 8
        // sind alle Grenzen und ihre Wurzeln binär exakt — die
        // geschlossene Form muss bitfest urteilen.
        let g = FroxelGrid::new(2, 2, 8, 100.0);
        assert_eq!(g.slice_of(0.0), 0, "Start liegt in der ersten Schicht");
        assert_eq!(g.slice_of(100.0), 7, "ferne Scheibe klemmt auf die letzte");
        for i in 1..8 {
            assert_eq!(g.slice_of(g.bound(i)), i - 1, "Grenze {i} rutscht");
        }
        // Schichtmitten liegen mitten drin.
        for z in 0..8 {
            let mid = 0.5 * (g.bound(z) + g.bound(z + 1));
            assert_eq!(g.slice_of(mid), z, "Mitte von Schicht {z} fehlt");
        }
    }

    #[test]
    fn march_auf_konstantem_raster_passt_der_analytik() {
        // Alle Zellen gleich (scat, σ): trilineare Abtastung ist
        // konstant, der Marsch wird die Reihenfolge einer
        // Exponentialdämpfung. Mit feinen Schichten und kleiner
        // Extinktion ist die Mittelpunkt-Summe nah am exakten
        // Integral scat/σ·(1 − e^{−σD}), T = e^{−σD}.
        let mut g = FroxelGrid::new(4, 4, 64, 100.0);
        let scat = [0.04, 0.05, 0.06];
        let sigma = 0.02;
        for c in g.cells.iter_mut() {
            *c = [scat[0], scat[1], scat[2], sigma];
        }
        let dist = 60.0;
        let (sum, t) = g.march((0.13, -0.27), dist);
        let exact = (-(sigma * dist)).exp();
        assert!(within_f(t, exact), "Transmittanz {t} vs {exact}");
        // Linkssumme der Marsch-Variante: je Schicht `scat·Δ·T` mit T
        // beim Schichtbeginn. Referenz in f64, unabhängig nachgerechnet.
        let zs = g.slice_of(dist);
        let mut expected = [0.0f64; 3];
        let mut t64 = 1.0f64;
        for z in 0..=zs {
            let d0 = g.bound(z) as f64;
            let d1 = (g.bound(z + 1) as f64).min(dist as f64);
            if d1 <= d0 {
                continue;
            }
            for ch in 0..3 {
                expected[ch] += scat[ch] as f64 * (d1 - d0) * t64;
            }
            t64 *= (-(sigma as f64) * (d1 - d0)).exp();
        }
        for ch in 0..3 {
            assert!(
                (sum[ch] as f64 - expected[ch]).abs() <= 1e-5 * expected[ch],
                "Summe {ch}: {} vs Referenz {}",
                sum[ch],
                expected[ch]
            );
        }
        // Bis far dieselbe Spur — Abbruch greift bei τ = 1.2 nicht.
        let (_, t_far) = g.march((0.0, 0.0), 100.0);
        assert!(within_f(t_far, (-(sigma * 100.0f32)).exp()));
    }

    fn within_f(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1e-5 + 1e-5 * b.abs()
    }

    #[test]
    fn leeres_raster_laesst_licht_ohne_streuung_durch() {
        let g = FroxelGrid::new(4, 4, 16, 250.0);
        let (sum, t) = g.march((-0.4, 0.9), 250.0);
        assert_eq!(sum, [0.0, 0.0, 0.0]);
        assert_eq!(t, 1.0, "ohne Extinktion bleibt T exakt 1");
    }

    #[test]
    fn inject_dichte_faellt_mit_der_hoehe() {
        // Gleiches Feld, einmal mit Nebel-Ebene auf 0 (oberer
        // Strahlenraum: Falloff), einmal auf 1000 (weit ueber allem —
        // volle Dichte). In der oberen Bildhaelfe muss die Dichte des
        // ersten Rasters klar kleiner sein; ohne Sonne und Ambient ist
        // die Streuung ueberall exakt Null.
        let cam = camera();
        let mut tief = FroxelGrid::new(6, 6, 12, cam.depth_range().unwrap().1);
        let mut flach = FroxelGrid::new(6, 6, 12, cam.depth_range().unwrap().1);
        tief.inject(&density_only(0.0), &[], &cam, [0.0, 1.0, 0.0]);
        flach.inject(&density_only(1e6), &[], &cam, [0.0, 1.0, 0.0]);
        let mut gesehen = 0;
        for z in 0..12 {
            for x in 0..6 {
                // Zeile 0 = oberster Rand (NDC y = +1): Die Zeile 5
                // zeigt nach UNTEN (y-Raster läuft von oben), dort
                // liegt der Vergleich brach.
                let a = tief.cell(x, 0, z);
                let b = flach.cell(x, 0, z);
                assert_eq!([a[0], a[1], a[2]], [0.0, 0.0, 0.0]);
                assert_eq!([b[0], b[1], b[2]], [0.0, 0.0, 0.0]);
                // Flach über allem: sigma = base·extinction, exakt.
                assert!(
                    (b[3] - 0.4 * 1.5).abs() < 1e-5,
                    "Flachfeld ohne Dichte: {}",
                    b[3]
                );
                if a[3] < 0.5 * b[3] {
                    gesehen += 1;
                }
            }
        }
        assert!(
            gesehen > 30,
            "Höhenfalloff trifft die obere Zeile kaum: {gesehen}"
        );
    }

    #[test]
    fn inject_lichter_leuchten_nur_innerhalb_der_reichweite() {
        let cam = camera();
        let far = cam.depth_range().unwrap().1;
        // Volle Dichte im ganzen Volumen, Sonne und Ambient aus — jede
        // Streuung im Raster muss von den injizierten Lichtern kommen.
        let fog = FogField {
            sun_intensity: 0.0,
            ambient: [0.0, 0.0, 0.0],
            ..density_only(1e6) // volle Dichte im ganzen Volumen
        };
        let max = |g: &FroxelGrid| {
            g.cells
                .iter()
                .map(|c| c[0].max(c[1]).max(c[2]))
                .fold(0.0f32, f32::max)
        };
        let mut ohne = FroxelGrid::new(6, 6, 12, far);
        ohne.inject(&fog, &[], &cam, [0.4, 0.8, 0.3]);
        assert_eq!(max(&ohne), 0.0, "ohne Lichter darf nichts streuen");
        let mut mit = FroxelGrid::new(6, 6, 12, far);
        mit.inject(
            &fog,
            &[FogLight {
                pos: [0.0, 2.0, 2.0], // auf der Blickachse, 8 m vor der Kamera
                range: 40.0,
                color: [1.0, 0.5, 0.2],
                intensity: 50.0,
            }],
            &cam,
            [0.4, 0.8, 0.3],
        );
        assert!(max(&mit) > 0.5, "Achsenlicht streut nicht: {}", max(&mit));
        let mut aussen = FroxelGrid::new(6, 6, 12, far);
        aussen.inject(
            &fog,
            &[FogLight {
                pos: [0.0, 2.0, 1200.0], // hinter der Kamera, außer Reichweite
                range: 60.0,
                color: [1.0, 1.0, 1.0],
                intensity: 100.0,
            }],
            &cam,
            [0.4, 0.8, 0.3],
        );
        assert_eq!(max(&aussen), 0.0, "Licht außer Reichweite streut doch");
    }

    #[test]
    fn kegel_blende_weicht_am_rand_und_haelt_die_achse() {
        assert_eq!(fog_cone(0.80, 0.95, 0.85), 0.0, "außerhalb des Außenrandes");
        assert_eq!(fog_cone(0.85, 0.95, 0.85), 0.0, "auf dem Außenrand");
        assert_eq!(fog_cone(0.95, 0.95, 0.85), 1.0, "auf dem Innenrand");
        assert_eq!(fog_cone(1.00, 0.95, 0.85), 1.0, "auf der Achse");
        assert!((fog_cone(0.90, 0.95, 0.85) - 0.5).abs() < 1e-6, "Randmitte");
        let mut prev = -1.0;
        for i in 0..=10 {
            let c = 0.85 + 0.01 * (i as f32);
            let v = fog_cone(c, 0.95, 0.85);
            assert!(v > prev, "Kegel nicht streng monoton bei {c}");
            prev = v;
        }
        // Entartete Spanne: harter Sprung statt Division durch null.
        assert_eq!(fog_cone(0.5, 0.5, 0.5), 1.0);
        assert_eq!(fog_cone(0.4999, 0.5, 0.5), 0.0);
    }

    #[test]
    fn kegel_produzenten_streuen_nur_im_kegel() {
        let cam = camera();
        let far = cam.depth_range().unwrap().1;
        let fog = FogField {
            sun_intensity: 0.0,
            ambient: [0.0, 0.0, 0.0],
            ..density_only(1e6)
        };
        let max = |g: &FroxelGrid| {
            g.cells
                .iter()
                .map(|c| c[0].max(c[1]).max(c[2]))
                .fold(0.0f32, f32::max)
        };
        // Kegel auf der Blickachse: Kamera bei (0,2,10) schaut nach
        // (0,2,−2), der Spot sitzt bei (0,2,8) mit offener Blende nach
        // vorn — Zellen im Kegel streuen, dieselben Zellen mit seitlich
        // gedrehter Achse bleiben dunkel.
        let an = FogSpot {
            pos: [0.0, 2.0, 8.0],
            dir: [0.0, 0.0, -1.0],
            cos_inner: 0.99,
            cos_outer: 0.90,
            range: 40.0,
            color: [1.0, 0.8, 0.5],
            intensity: 60.0,
        };
        let mut weg = an;
        weg.dir = [1.0, 0.0, 0.0];
        let mut ein = FroxelGrid::new(6, 6, 12, far);
        ein.inject_with_spots(&fog, &[], &[an], &cam, [0.4, 0.8, 0.3]);
        assert!(
            max(&ein) > 0.5,
            "Kegel auf der Achse streut nicht: {}",
            max(&ein)
        );
        let mut aus = FroxelGrid::new(6, 6, 12, far);
        aus.inject_with_spots(&fog, &[], &[weg], &cam, [0.4, 0.8, 0.3]);
        assert_eq!(max(&aus), 0.0, "Kegel neben der Achse streut doch");
    }

    #[test]
    fn accumulator_mischt_die_vergangenheit_mit_dem_neuen_wert() {
        let mut prev = FroxelGrid::new(2, 2, 2, 100.0);
        for c in prev.cells.iter_mut() {
            *c = [1.0, 2.0, 3.0, 4.0];
        }
        let mut fresh = FroxelGrid::new(2, 2, 2, 100.0);
        for c in fresh.cells.iter_mut() {
            *c = [0.0, 0.0, 0.0, 0.0];
        }
        // alpha = 0 haelt, alpha = 1 uebernimmt, dazwischen linear.
        let halte = FroxelGrid::accumulated(&prev, &fresh, 0.0);
        assert_eq!(
            halte.cell(0, 0, 0),
            [1.0, 2.0, 3.0, 4.0],
            "alpha 0 verwischt"
        );
        let nimm = FroxelGrid::accumulated(&prev, &fresh, 1.0);
        assert_eq!(
            nimm.cell(1, 1, 1),
            [0.0, 0.0, 0.0, 0.0],
            "alpha 1 uebernimmt nicht"
        );
        let halb = FroxelGrid::accumulated(&prev, &fresh, 0.5);
        assert_eq!(
            halb.cell(0, 0, 0),
            [0.5, 1.0, 1.5, 2.0],
            "alpha 50 % mischt falsch"
        );
        // In-place entspricht der reinen Variante.
        let mut inplace = prev.clone();
        inplace.accumulate(&fresh, 0.5);
        assert_eq!(inplace.cells, halb.cells, "in-place != rein");
    }

    #[test]
    fn treppe_faellt_voll_halb_boden() {
        // Desktop: volles Raster, keine Zeitmittelung, kein Boden-Leuchten.
        let desktop = stufe_fuer(false, true, 1920, 1080);
        assert_eq!(desktop.stufe, Stufe::Voll);
        assert_eq!(desktop.grid, [120, 68, 32]);
        assert!(!desktop.zeit && !desktop.godrays);
        // Browser: exakt die halbe Kante (aufgerundet), 24 Schichten,
        // Zeitmittelung mit exaktem Viertel-Gewicht.
        let browser = stufe_fuer(true, true, 1920, 1080);
        assert_eq!(browser.stufe, Stufe::Halb);
        assert_eq!(browser.grid, [60, 34, 24]);
        assert!(browser.zeit && !browser.godrays);
        assert_eq!(browser.alpha.to_bits(), 0.25f32.to_bits());
        // Web-Boden: kein Raster, nur der Radial-Tritt.
        let boden = stufe_fuer(true, false, 1920, 1080);
        assert_eq!(boden.stufe, Stufe::Boden);
        assert_eq!(boden.grid, [0, 0, 0]);
        assert!(boden.godrays && !boden.zeit);
    }

    #[test]
    fn treppe_klemmt_und_ordnet_sich() {
        // Zwerg-Fenster klemmen auf die Unter- 8, Riese auf die Ober-128.
        let zwerg = stufe_fuer(false, true, 1, 1);
        assert_eq!(zwerg.grid, [8, 8, 32]);
        let riese = stufe_fuer(false, true, 100_000, 100_000);
        assert_eq!(riese.grid, [128, 128, 32]);
        // Groesseres Fenster nie kleinere Stufe im Raster.
        let klein = stufe_fuer(true, true, 640, 360);
        let gross = stufe_fuer(true, true, 1280, 720);
        assert!(gross.grid[0] >= klein.grid[0] && gross.grid[1] >= klein.grid[1]);
        // Dieselben Knöpfe, zweimal gerufen, Zug für Zug dasselbe Wort.
        let a = stufe_fuer(true, true, 800, 600);
        let b = stufe_fuer(true, true, 800, 600);
        assert_eq!(a.grid, b.grid);
        assert_eq!(a.alpha.to_bits(), b.alpha.to_bits());
    }

    // ── Wolkenkasten, zweiter Schlag: die Froxel-Wolke als Wind-Verbraucher ──

    /// Huelle wie im Wolken-Tor: Schicht mit weichen Raendern,
    /// halboffener Himmel, vorwaertsgestreut.
    fn cloud_schicht() -> crate::clouds::CloudLayer {
        crate::clouds::CloudLayer {
            base_y: 6.0,
            top_y: 18.0,
            band: 3.0,
            coverage: 0.6,
            density: 0.9,
            scale: 90.0,
            g: 0.6,
            ms: 0.15,
            albedo: [1.0, 1.0, 1.0],
            seed: 7,
        }
    }

    /// Erhobener Blick — die Huelle liegt mitten im Bildfeld.
    fn kamera_himmel() -> Camera {
        Camera::perspective(
            glam::Vec3::new(0.0, 2.8, 12.0),
            glam::Vec3::new(0.0, 20.0, -30.0),
            glam::Vec3::Y,
            std::f32::consts::FRAC_PI_3,
            2.0,
        )
    }

    #[test]
    fn windstille_weht_bitidentisch_zur_wolkenspur() {
        // Wind unter der WIND_MIN-Waechterin — die Decke ruehrt sich
        // nicht: die Wind-Vollspur traegt bitidentisch dieselben Zellen
        // wie die windlose Spur.
        let fog = density_only(-100.0);
        let cam = kamera_himmel();
        let l = cloud_schicht();
        let stille = crate::wolkenform::Wolkenwind::neu(0.03, 0.0, 3600.0, 0.6, 1.2, 0.4).unwrap();
        let sonne = [0.4, 0.8, 0.3];
        let mut mit = FroxelGrid::new(16, 9, 16, 400.0);
        mit.inject_with_cloud_wind(&fog, &[], &[], Some(&l), Some(&stille), &cam, sonne)
            .unwrap();
        let mut ohne = FroxelGrid::new(16, 9, 16, 400.0);
        ohne.inject_with_clouds(&fog, &[], &[], Some(&l), &cam, sonne);
        for i in 0..mit.cells.len() {
            for ch in 0..4 {
                assert_eq!(
                    mit.cells[i][ch].to_bits(),
                    ohne.cells[i][ch].to_bits(),
                    "Zelle {i} Kanal {ch} weicht bei Windstille ab"
                );
            }
        }
        // Die Huelle muss leben — sonst waere Bitgleichheit von Nullen
        // ein leerer Beweis.
        assert!(ohne.cells.iter().any(|c| c[3] > 0.0));
    }

    #[test]
    fn sturmwind_verformt_die_decke_und_zieht_mit_der_uhr() {
        // Starker Raumwind mit Streckung und Rissen: die verformte
        // Decke traegt andere Dichten als die windlose. Derselbe Sturm
        // spaeter in der Weltzeit: die Drift schiebt das Muster weiter.
        let fog = density_only(-100.0);
        let cam = kamera_himmel();
        let l = cloud_schicht();
        let sonne = [0.4, 0.8, 0.3];
        let mut ruhig = FroxelGrid::new(16, 9, 16, 400.0);
        ruhig
            .inject_with_cloud_wind(&fog, &[], &[], Some(&l), None, &cam, sonne)
            .unwrap();
        let sturm = crate::wolkenform::Wolkenwind::neu(14.0, -9.0, 0.0, 0.6, 2.0, 0.5).unwrap();
        let mut geblasen = FroxelGrid::new(16, 9, 16, 400.0);
        geblasen
            .inject_with_cloud_wind(&fog, &[], &[], Some(&l), Some(&sturm), &cam, sonne)
            .unwrap();
        let anders = (0..ruhig.cells.len())
            .filter(|i| (ruhig.cells[*i][3] - geblasen.cells[*i][3]).abs() > 1e-4)
            .count();
        assert!(
            anders > ruhig.cells.len() / 10,
            "der Sturm verformt kaum eine Zelle: {anders}"
        );
        let spaeter = crate::wolkenform::Wolkenwind::neu(14.0, -9.0, 90.0, 0.6, 2.0, 0.5).unwrap();
        let mut gezoge = FroxelGrid::new(16, 9, 16, 400.0);
        gezoge
            .inject_with_cloud_wind(&fog, &[], &[], Some(&l), Some(&spaeter), &cam, sonne)
            .unwrap();
        let gewandert = (0..geblasen.cells.len())
            .filter(|i| (geblasen.cells[*i][3] - gezoge.cells[*i][3]).abs() > 1e-4)
            .count();
        assert!(
            gewandert > geblasen.cells.len() / 10,
            "die Weltzeit zieht die Decke nicht: {gewandert}"
        );
    }

    #[test]
    fn zyklone_drallt_in_die_zellen() {
        // Wirbelkern unter der Decke: andere Zellen als derselbe Wind
        // ohne Wirbel — Drall, Auge und Trichter malen ins Raster.
        let fog = density_only(-100.0);
        let cam = kamera_himmel();
        let l = cloud_schicht();
        let sonne = [0.4, 0.8, 0.3];
        let klarer_wind =
            crate::wolkenform::Wolkenwind::neu(8.0, -6.0, 0.0, 0.6, 1.2, 0.2).unwrap();
        let mut ohne_wirbel = FroxelGrid::new(16, 9, 16, 400.0);
        ohne_wirbel
            .inject_with_cloud_wind(&fog, &[], &[], Some(&l), Some(&klarer_wind), &cam, sonne)
            .unwrap();
        let wirbel = crate::wolkenform::Wirbel::neu(0.0, -30.0, 2.0, 400.0, 0.9, 0.3).unwrap();
        let zyklone = crate::wolkenform::Wolkenwind {
            wirbel: Some(wirbel),
            ..klarer_wind
        };
        let mut gedreht = FroxelGrid::new(16, 9, 16, 400.0);
        gedreht
            .inject_with_cloud_wind(&fog, &[], &[], Some(&l), Some(&zyklone), &cam, sonne)
            .unwrap();
        let anders = (0..ohne_wirbel.cells.len())
            .filter(|i| (ohne_wirbel.cells[*i][3] - gedreht.cells[*i][3]).abs() > 1e-4)
            .count();
        assert!(
            anders > ohne_wirbel.cells.len() / 10,
            "die Zyklone ruehrt kaum eine Zelle: {anders}"
        );
    }

    #[test]
    fn wind_ungueltige_schicht_meldet_err_vor_der_ersten_zelle() {
        // Die Schicht prueft der Wind-Kern: eine von ihm verworfene
        // Huelle meldet Err, und keine Zelle ist geschrieben.
        let fog = density_only(-100.0);
        let cam = kamera_himmel();
        let bad = crate::clouds::CloudLayer {
            scale: 0.5,
            ..cloud_schicht()
        };
        let sturm = crate::wolkenform::Wolkenwind::neu(10.0, 0.0, 0.0, 0.6, 1.2, 0.0).unwrap();
        let mut g = FroxelGrid::new(16, 9, 16, 400.0);
        let e = g.inject_with_cloud_wind(
            &fog,
            &[],
            &[],
            Some(&bad),
            Some(&sturm),
            &cam,
            [0.4, 0.8, 0.3],
        );
        assert!(e.is_err(), "die Schicht-Waechterin schlaeft: {e:?}");
        assert!(g.cells.iter().all(|c| c.iter().all(|v| *v == 0.0)));
    }
}
