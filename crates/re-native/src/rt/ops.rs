//! Compute-Pässe: `cast_probes` (Sonden-Strahlen für die Parity) und
//! `render` (Spike-Bild mit Primär- und Reflexionsstrahl).
//!
//! Alle Übergabepuffer sind host-koherent — keine Staging-Kopien, kein
//! Fence-Spiel außer dem einen pro Aufruf. Für Phase 1 (Parity) und die
//! halbe Auflösung der Einsammel-Textur ist das die ehrliche, einfache
//! Stufe.

use ash::vk;

use super::pipe::{BIND_HITS, BIND_IMAGE, BIND_PROBES, BIND_TLAS, BIND_TRIS, BIND_UC, BIND_UR};
use super::Scene;
use super::{err, R};

/// Ein Sonden-Strahl: Ursprung und (bereits CPU-seitig normierte!)
/// Richtung. Die Normierung ist auf der CPU-Absicht geschuldet —
/// `inversesqrt`-Näherungen auf Vendor-Hardware wären nicht
/// paritätstauglich.
#[derive(Debug, Clone, Copy)]
pub struct Probe {
    pub origin: [f32; 3],
    pub dir: [f32; 3],
}

/// Treffer eines Sonden-Strahls: `t` = -1 bei Nicht-Treffer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub t: f32,
    pub prim: u32,
    pub front: bool,
    pub point: [f32; 3],
}

/// Löcher in der Tabelle: Emission nahe 0 gilt als Spiegelfläche.
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub eye: [f32; 3],
    pub fwd: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub tan_h: f32,
    pub aspect: f32,
    /// Rückgabe-Faktor der Spiegelung (Helligkeit des Reflexionsstrahls).
    pub mirror: f32,
}

/// Puffer-Descriptor-Info (lebt bis `update_descriptor_sets`).
type Slot = vk::DescriptorBufferInfo;

fn slot(buf: vk::Buffer) -> Slot {
    vk::DescriptorBufferInfo {
        buffer: buf,
        offset: 0,
        range: vk::WHOLE_SIZE,
    }
}

impl Scene {
    fn parts(&self) -> R<(vk::AccelerationStructureKHR, vk::Buffer)> {
        let ctx = self
            .ctx
            .upgrade()
            .ok_or_else(|| super::msg("Kontext schon gegangen"))?;
        drop(ctx);
        let tris = self
            .tris
            .as_ref()
            .ok_or_else(|| super::msg("Szene-Puffer frei"))?;
        Ok((self.tlas, tris.buf))
    }

    /// Einsammel-Pass: n Strahlen durch den TLAS, Treffer als [`Hit`].
    pub fn cast_probes(
        &self,
        ctx: &super::RtCtx,
        probes: &[Probe],
        tmin: f32,
        tmax: f32,
    ) -> R<Vec<Hit>> {
        let n = probes.len();
        if n == 0 {
            return Ok(Vec::new());
        }
        let (tlas, tri_buf) = self.parts()?;

        // pb: n Ursprünge, dann n Richtungen (je vec4, xyz genutzt).
        let pb = ctx.alloc(
            (2 * n * 16) as u64,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            true,
        )?;
        let hb = ctx.alloc(
            (2 * n * 16) as u64,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            true,
        )?;
        let uc = ctx.alloc(16, vk::BufferUsageFlags::UNIFORM_BUFFER, true)?;
        unsafe {
            let p = pb.ptr.cast::<f32>();
            for (i, pr) in probes.iter().enumerate() {
                *p.add(i * 4) = pr.origin[0];
                *p.add(i * 4 + 1) = pr.origin[1];
                *p.add(i * 4 + 2) = pr.origin[2];
                *p.add(n * 4 + i * 4) = pr.dir[0];
                *p.add(n * 4 + i * 4 + 1) = pr.dir[1];
                *p.add(n * 4 + i * 4 + 2) = pr.dir[2];
            }
            let u = uc.ptr.cast::<u32>();
            *u = n as u32;
            *(u.add(1) as *mut f32) = tmin;
            *(u.add(2) as *mut f32) = tmax;
            *u.add(3) = 0;
        }

        let slots = [
            slot(pb.buf),
            slot(uc.buf),
            slot(tri_buf),
            slot(hb.buf),
            slot(ctx.dummy_uniform.buf),
            slot(ctx.dummy_uniform.buf),
        ];
        let set = self.make_set(ctx, tlas, &slots)?;
        let r = ctx.exec(|cb| unsafe {
            ctx.device
                .cmd_bind_pipeline(cb, vk::PipelineBindPoint::COMPUTE, ctx.pipe_cast);
            ctx.device.cmd_bind_descriptor_sets(
                cb,
                vk::PipelineBindPoint::COMPUTE,
                ctx.layout,
                0,
                &[set],
                &[],
            );
            ctx.device.cmd_dispatch(cb, n.div_ceil(64) as u32, 1, 1);
        });
        let out = r.map(|()| unsafe {
            let h = hb.ptr.cast::<f32>();
            (0..n)
                .map(|i| {
                    let t = *h.add(i * 8);
                    Hit {
                        t,
                        prim: (if t >= 0.0 { *h.add(i * 8 + 1) } else { 0.0 }) as u32,
                        front: *h.add(i * 8 + 2) > 0.0,
                        point: [*h.add(i * 8 + 4), *h.add(i * 8 + 5), *h.add(i * 8 + 6)],
                    }
                })
                .collect::<Vec<_>>()
        });
        unsafe { ctx.device.free_descriptor_sets(ctx.ds_pool, &[set]) }
            .map_err(|e| err("free_set", e))?;
        ctx.free(&pb);
        ctx.free(&hb);
        ctx.free(&uc);
        out
    }

    /// Spike-Bild: Kamera-Strahlen + ein Reflexionsschritt, RGBA-float
    /// (Zeile 0 oben). Breite/Höhe müssen kein Vielfaches von 16 sein.
    pub fn render(&self, ctx: &super::RtCtx, cam: &Camera, width: u32, height: u32) -> R<Vec<f32>> {
        let (tlas, tri_buf) = self.parts()?;
        // Pixel in usize-Weite rechnen: u32·u32 wrappt bei Riesenformaten
        // (Sicherheitsphase 2026-12-13) — ein gewrapptes px gäbe einen
        // zu kleinen Ziel-Puffer, den der Dispatch über schreibt.
        let px = width as usize * height as usize;
        if px == 0 {
            return Ok(Vec::new());
        }
        // Obergrenze 268 MP (1<<28): schützt auch vor versehentlich
        // absurden Operator-Angaben, die sonst erst in der
        // Geräte-Allokation scheitern würden.
        if px > 1 << 28 {
            return Err(super::msg("Bild zu groß (Breite·Höhe > 2^28)"));
        }
        let ib = ctx.alloc((px * 16) as u64, vk::BufferUsageFlags::STORAGE_BUFFER, true)?;
        let ur = ctx.alloc(80, vk::BufferUsageFlags::UNIFORM_BUFFER, true)?;
        unsafe {
            let u = ur.ptr.cast::<f32>();
            let put = |o: usize, v: [f32; 3]| {
                *u.add(o) = v[0];
                *u.add(o + 1) = v[1];
                *u.add(o + 2) = v[2];
            };
            put(0, cam.eye);
            *u.add(3) = width as f32;
            put(4, cam.fwd);
            *u.add(7) = height as f32;
            put(8, cam.right);
            *u.add(11) = cam.tan_h;
            put(12, cam.up);
            *u.add(15) = cam.aspect;
            *u.add(16) = cam.mirror;
            *u.add(17) = 0.0;
            *u.add(18) = 0.0;
            *u.add(19) = 0.0;
        }

        let slots = [
            slot(ctx.dummy_uniform.buf), // pb ungenutzt
            slot(ctx.dummy_uniform.buf), // uc ungenutzt
            slot(tri_buf),
            slot(ctx.dummy_uniform.buf), // hits ungenutzt
            slot(ur.buf),
            slot(ib.buf),
        ];
        let set = self.make_set(ctx, tlas, &slots)?;
        let r = ctx.exec(|cb| unsafe {
            ctx.device
                .cmd_bind_pipeline(cb, vk::PipelineBindPoint::COMPUTE, ctx.pipe_render);
            ctx.device.cmd_bind_descriptor_sets(
                cb,
                vk::PipelineBindPoint::COMPUTE,
                ctx.layout,
                0,
                &[set],
                &[],
            );
            ctx.device
                .cmd_dispatch(cb, width.div_ceil(16), height.div_ceil(16), 1);
        });
        let out = r.map(|()| unsafe {
            let p = ib.ptr.cast::<f32>();
            std::slice::from_raw_parts(p, px * 4).to_vec()
        });
        unsafe { ctx.device.free_descriptor_sets(ctx.ds_pool, &[set]) }
            .map_err(|e| err("free_set", e))?;
        ctx.free(&ib);
        ctx.free(&ur);
        out
    }

    /// Descriptor-Set: Binding 0 ist die Acceleration Structure (eigene
    /// Write-Kette), Rest sind Puffer aus `slots` (Bindings 1..7 in
    /// aufsteigender Reihenfolge).
    fn make_set(
        &self,
        ctx: &super::RtCtx,
        tlas: vk::AccelerationStructureKHR,
        slots: &[Slot],
    ) -> R<vk::DescriptorSet> {
        let set = unsafe {
            ctx.device
                .allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo {
                    descriptor_pool: ctx.ds_pool,
                    descriptor_set_count: 1,
                    p_set_layouts: &ctx.set_layout,
                    ..Default::default()
                })
                .map_err(|e| err("vkAllocateDescriptorSets", e))?
        };
        let as_w = vk::WriteDescriptorSetAccelerationStructureKHR {
            acceleration_structure_count: 1,
            p_acceleration_structures: &tlas,
            ..Default::default()
        };
        let w_tlas = vk::WriteDescriptorSet {
            dst_set: set[0],
            dst_binding: BIND_TLAS,
            descriptor_count: 1,
            descriptor_type: vk::DescriptorType::ACCELERATION_STRUCTURE_KHR,
            p_next: std::ptr::from_ref(&as_w).cast(),
            ..Default::default()
        };
        let binds = [
            BIND_PROBES,
            BIND_UC,
            BIND_TRIS,
            BIND_HITS,
            BIND_UR,
            BIND_IMAGE,
        ];
        let writes_buf: Vec<vk::WriteDescriptorSet> = binds
            .iter()
            .zip(slots.iter())
            .map(|(b, s)| vk::WriteDescriptorSet {
                dst_set: set[0],
                dst_binding: *b,
                descriptor_count: 1,
                descriptor_type: if *b == BIND_UC || *b == BIND_UR {
                    vk::DescriptorType::UNIFORM_BUFFER
                } else {
                    vk::DescriptorType::STORAGE_BUFFER
                },
                p_buffer_info: std::ptr::from_ref(s),
                ..Default::default()
            })
            .collect();
        unsafe { ctx.device.update_descriptor_sets(&[w_tlas], &[]) };
        unsafe { ctx.device.update_descriptor_sets(&writes_buf, &[]) };
        Ok(set[0])
    }
}

/// Ein Sammel-Punkt der Einsammel-Stufe (d-rthw): Welt-Position und
/// Flächennormale — dieselbe Bedeutung wie `re_render::sdf::GatherPoint`
/// (ohne Selbsttreffer-Index: der Ursprung sitzt abgesetzt von der Fläche).
#[derive(Debug, Clone, Copy)]
pub struct GiPoint {
    pub pos: [f32; 3],
    pub n: [f32; 3],
}

impl Scene {
    /// Einsammel-Kern des Hardware-Zweigs (Arbeitsauftrag M6, Phase 2):
    /// pro Punkt `n_dirs` Hemisphären-Strahlen durch den TLAS, Treffer →
    /// Emission des Dreiecks, Fehlschlag → Ambient; Ergebnis ist der
    /// Mittelwert je Punkt — Zug für Zug die Struktur von
    /// `re_render::sdf::gather` (Richtungen aus demselben Kern
    /// `hemi_dir`, Mittelung über `n_dirs`). Nur der Strahl-Rücken ist
    /// ein anderer: hier die Hardware, im CPU-Kern das SDF-Feld.
    ///
    /// Der Treffer-Fächer geht als ein einziger `cast_probes`-Aufruf
    /// raus; die Nachbereitung (Emission nachschlagen, Mitteln) läuft
    /// auf der CPU über die mitgeführte Dreieckstabelle. Für die Einsammel-Textur in
    /// halber Auflösung ist das die ehrliche Stufe — der Ausbau in
    /// den Shader gehört in Phase 3.
    pub fn gather(
        &self,
        ctx: &super::RtCtx,
        pts: &[GiPoint],
        n_dirs: u32,
        ambient: [f32; 3],
        tmin: f32,
        tmax: f32,
    ) -> super::R<Vec<[f32; 3]>> {
        let nd = n_dirs.max(1);
        let mut probes = Vec::with_capacity(pts.len() * nd as usize);
        for p in pts {
            for i in 0..nd {
                let dir = re_render::sdf::hemi_dir(p.n, i);
                probes.push(Probe { origin: p.pos, dir });
            }
        }
        let hits = self.cast_probes(ctx, &probes, tmin, tmax)?;
        let w = nd as f32;
        Ok(pts
            .iter()
            .enumerate()
            .map(|(pi, _)| {
                let mut acc = [0.0f32; 3];
                for k in 0..nd as usize {
                    let h = &hits[pi * nd as usize + k];
                    let col = if h.t >= 0.0 {
                        self.tris_cpu[(h.prim as usize).min(self.tris_cpu.len() - 1)].emis
                    } else {
                        ambient
                    };
                    acc = [acc[0] + col[0], acc[1] + col[1], acc[2] + col[2]];
                }
                [acc[0] / w, acc[1] / w, acc[2] / w]
            })
            .collect())
    }
}
