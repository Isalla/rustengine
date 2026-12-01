//! Beschleunigungsstrukturen: Dreieckssuppe → BLAS (eine Geometrie,
//! Weltkoordinaten) → TLAS (eine Instanz, Identitäts-Transform).
//!
//! Die Dreiecke liegen zusätzlich als Wirt-tabelle im Speicher (je
//! Dreieck `a,b,c,emis` als `vec4`), damit der Shader Flächenlagen und
//! Emissionen ohne zweiten Pfad nachschlagen kann.

use std::rc::{Rc, Weak};

use ash::vk::{self, Handle};

use super::{err, msg, Buf, Ctx, R};

/// Ein Strahl-Welt-Dreieck mit Emissionsfarbe (Spiegel = dunkel).
#[derive(Debug, Clone, Copy, Default)]
pub struct RtTri {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub c: [f32; 3],
    pub emis: [f32; 3],
}

/// Eine fertige Szene (BLAS + TLAS + Dreieckstabelle). Lebt sie länger
/// als ihr Kontext, ruht sie kampflos — das Gerät nimmt alles mit.
pub struct Scene {
    pub(crate) ctx: Weak<Ctx>,
    pub(crate) tlas: vk::AccelerationStructureKHR,
    tlas_mem: Option<Buf>,
    blas: vk::AccelerationStructureKHR,
    blas_mem: Option<Buf>,
    pub(crate) tris: Option<Buf>,
    pub(crate) tri_count: u32,
    /// CPU-Kopie der Dreieckssuppe — der Sammel-Kern schlägt hier
    /// Emissionen nach (die GPU-Tabelle trägt dieselben Werte).
    pub(crate) tris_cpu: Vec<RtTri>,
}

impl Scene {
    /// Anzahl Dreiecke der Szene.
    pub fn tri_count(&self) -> u32 {
        self.tri_count
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        let Some(ctx) = self.ctx.upgrade() else {
            return;
        };
        unsafe {
            if !self.tlas.is_null() {
                ctx.accel_ext
                    .destroy_acceleration_structure(self.tlas, None);
            }
            if !self.blas.is_null() {
                ctx.accel_ext
                    .destroy_acceleration_structure(self.blas, None);
            }
        }
        for b in [&mut self.tlas_mem, &mut self.blas_mem, &mut self.tris].iter_mut() {
            if let Some(b) = b.take() {
                ctx.free(&b);
            }
        }
    }
}

fn as_u8<T>(v: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), std::mem::size_of_val(v)) }
}

fn write_host(buf: &Buf, data: &[u8]) -> R<()> {
    if buf.ptr.is_null() || (data.len() as u64) > buf.size {
        return Err(msg("write_host: Puffer zu klein oder nicht gewidmet"));
    }
    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), buf.ptr.cast::<u8>(), data.len()) };
    Ok(())
}

impl Ctx {
    /// Baut BLAS/TLAS aus der Dreieckssuppe; ein einziger Kommando-Lauf.
    /// Als Freie-Methode auf dem `Rc`, damit die Szene einen `Weak`-Anker
    /// behalten kann (über `RtCtx::build_scene` erreichbar).
    pub(crate) fn build_scene(self: Rc<Self>, tris: &[RtTri]) -> R<Scene> {
        if tris.is_empty() {
            return Err(msg("leere Szene"));
        }
        let n = tris.len() as u32;

        // Seiten-Laengen: 3 Eckpunkte a 12 B, Indizes 3 a 4 B, Tabelle 4 a 16 B je Dreieck.
        let verts: Vec<[f32; 3]> = tris.iter().flat_map(|t| [t.a, t.b, t.c]).collect();
        let idx: Vec<u32> = (0..n).flat_map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect();
        let table: Vec<[f32; 4]> = tris
            .iter()
            .flat_map(|t| {
                [
                    [t.a[0], t.a[1], t.a[2], 0.0],
                    [t.b[0], t.b[1], t.b[2], 0.0],
                    [t.c[0], t.c[1], t.c[2], 0.0],
                    [t.emis[0], t.emis[1], t.emis[2], 0.0],
                ]
            })
            .collect();

        let vert_bytes = as_u8(&verts);
        let idx_bytes = as_u8(&idx);

        let v_stage = self.alloc(
            vert_bytes.len() as u64,
            vk::BufferUsageFlags::TRANSFER_SRC,
            true,
        )?;
        let i_stage = self.alloc(
            idx_bytes.len() as u64,
            vk::BufferUsageFlags::TRANSFER_SRC,
            true,
        )?;
        write_host(&v_stage, vert_bytes)?;
        write_host(&i_stage, idx_bytes)?;

        let build_input = vk::BufferUsageFlags::TRANSFER_DST
            | vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR;
        let v_buf = self.alloc(vert_bytes.len() as u64, build_input, false)?;
        let i_buf = self.alloc(idx_bytes.len() as u64, build_input, false)?;

        let tris_buf = self.alloc(
            table.len() as u64 * 16,
            vk::BufferUsageFlags::STORAGE_BUFFER,
            true,
        )?;
        write_host(&tris_buf, as_u8(&table))?;

        // ── Geometrie-Beschreibung ──────────────────────────────────────
        let geom = vk::AccelerationStructureGeometryKHR {
            geometry_type: vk::GeometryTypeKHR::TRIANGLES,
            flags: vk::GeometryFlagsKHR::default(),
            geometry: vk::AccelerationStructureGeometryDataKHR {
                triangles: vk::AccelerationStructureGeometryTrianglesDataKHR {
                    vertex_format: vk::Format::R32G32B32_SFLOAT,
                    vertex_data: vk::DeviceOrHostAddressConstKHR {
                        device_address: v_buf.addr,
                    },
                    vertex_stride: 12,
                    max_vertex: 3 * n - 1,
                    index_type: vk::IndexType::UINT32,
                    index_data: vk::DeviceOrHostAddressConstKHR {
                        device_address: i_buf.addr,
                    },
                    transform_data: vk::DeviceOrHostAddressConstKHR { device_address: 0 },
                    ..Default::default()
                },
            },
            ..Default::default()
        };
        let mut blas_info = vk::AccelerationStructureBuildGeometryInfoKHR {
            ty: vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL,
            flags: vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE,
            mode: vk::BuildAccelerationStructureModeKHR::BUILD,
            geometry_count: 1,
            p_geometries: &geom,
            ..Default::default()
        };
        let blas_sizes = self.query_sizes(
            vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL,
            &mut blas_info,
            &[n],
        )?;

        // TLAS: eine Instanz, Identitäts-Transform, Maske 0xFF.
        let mut inst = vk::AccelerationStructureInstanceKHR {
            transform: vk::TransformMatrixKHR {
                matrix: [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            },
            instance_custom_index_and_mask: vk::Packed24_8::new(0, 0xFF),
            instance_shader_binding_table_record_offset_and_flags: vk::Packed24_8::new(0, 0),
            acceleration_structure_reference: vk::AccelerationStructureReferenceKHR {
                device_handle: 0,
            }, // folgt nach BLAS-Adresse
        };
        let inst_geom = vk::AccelerationStructureGeometryKHR {
            geometry_type: vk::GeometryTypeKHR::INSTANCES,
            flags: vk::GeometryFlagsKHR::default(),
            geometry: vk::AccelerationStructureGeometryDataKHR {
                instances: vk::AccelerationStructureGeometryInstancesDataKHR {
                    array_of_pointers: 0,
                    data: vk::DeviceOrHostAddressConstKHR {
                        host_address: std::ptr::null(),
                    }, // folgt
                    ..Default::default()
                },
            },
            ..Default::default()
        };

        // AS-Objekte + Scratch.
        let (blas, blas_mem) = self.mk_as(
            vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL,
            blas_sizes.acceleration_structure_size,
        )?;
        let blas_addr = unsafe {
            self.accel_ext.get_acceleration_structure_device_address(
                &vk::AccelerationStructureDeviceAddressInfoKHR {
                    acceleration_structure: blas,
                    ..Default::default()
                },
            )
        };
        inst.acceleration_structure_reference.device_handle = blas_addr;

        let mut tlas_info = vk::AccelerationStructureBuildGeometryInfoKHR {
            ty: vk::AccelerationStructureTypeKHR::TOP_LEVEL,
            flags: vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE,
            mode: vk::BuildAccelerationStructureModeKHR::BUILD,
            geometry_count: 1,
            p_geometries: &inst_geom,
            ..Default::default()
        };
        let tlas_sizes = self.query_sizes(
            vk::AccelerationStructureTypeKHR::TOP_LEVEL,
            &mut tlas_info,
            &[1],
        )?;
        let (tlas, tlas_mem) = self.mk_as(
            vk::AccelerationStructureTypeKHR::TOP_LEVEL,
            tlas_sizes.acceleration_structure_size,
        )?;

        let scratch_len = blas_sizes
            .build_scratch_size
            .max(tlas_sizes.build_scratch_size)
            .max(256)
            + 256;
        let scratch = self.alloc(scratch_len, vk::BufferUsageFlags::STORAGE_BUFFER, false)?;
        let scratch_addr = scratch.addr.div_ceil(256) * 256;

        // Instanz-Daten ins Geräte-Puffer: HOST-Zeiger bräuchten 64-B-
        // Alignierung (Rust-Lokale liefern die nicht garantiert — und ein
        // NVIDIA-Kontext verliert daran den CTX). Der Umweg über ein
        // Geräte-Puffer mit Build-Input-Würde ist sicher.
        let inst_bytes = unsafe {
            std::slice::from_raw_parts(
                std::ptr::from_ref(&inst).cast::<u8>(),
                std::mem::size_of_val(&inst),
            )
        };
        let inst_stage = self.alloc(
            inst_bytes.len() as u64,
            vk::BufferUsageFlags::TRANSFER_SRC,
            true,
        )?;
        write_host(&inst_stage, inst_bytes)?;
        let inst_dev = self.alloc(
            inst_bytes.len() as u64,
            vk::BufferUsageFlags::TRANSFER_DST
                | vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR,
            false,
        )?;
        let inst_geom_live = vk::AccelerationStructureGeometryKHR {
            geometry: vk::AccelerationStructureGeometryDataKHR {
                instances: vk::AccelerationStructureGeometryInstancesDataKHR {
                    array_of_pointers: 0,
                    data: vk::DeviceOrHostAddressConstKHR {
                        device_address: inst_dev.addr,
                    },
                    ..Default::default()
                },
            },
            ..inst_geom
        };

        let blas_range = [vk::AccelerationStructureBuildRangeInfoKHR {
            primitive_count: n,
            ..Default::default()
        }];
        let tlas_range = [vk::AccelerationStructureBuildRangeInfoKHR {
            primitive_count: 1,
            ..Default::default()
        }];

        let blas_build = vk::AccelerationStructureBuildGeometryInfoKHR {
            dst_acceleration_structure: blas,
            scratch_data: vk::DeviceOrHostAddressKHR {
                device_address: scratch_addr,
            },
            ..blas_info
        };
        let tlas_build = vk::AccelerationStructureBuildGeometryInfoKHR {
            dst_acceleration_structure: tlas,
            p_geometries: &inst_geom_live,
            scratch_data: vk::DeviceOrHostAddressKHR {
                device_address: scratch_addr,
            },
            ..tlas_info
        };

        self.exec(|cb| unsafe {
            // Hochladen der Vertex-/Index-Daten.
            let copy = [
                vk::BufferCopy {
                    src_offset: 0,
                    dst_offset: 0,
                    size: vert_bytes.len() as u64,
                },
                vk::BufferCopy {
                    src_offset: 0,
                    dst_offset: 0,
                    size: idx_bytes.len() as u64,
                },
            ];
            self.device
                .cmd_copy_buffer(cb, v_stage.buf, v_buf.buf, &copy[0..1]);
            self.device
                .cmd_copy_buffer(cb, i_stage.buf, i_buf.buf, &copy[1..2]);
            self.device.cmd_copy_buffer(
                cb,
                inst_stage.buf,
                inst_dev.buf,
                &[vk::BufferCopy {
                    src_offset: 0,
                    dst_offset: 0,
                    size: inst_bytes.len() as u64,
                }],
            );
            Self::barrier_read(
                &self.device,
                cb,
                vk::PipelineStageFlags2::TRANSFER,
                vk::AccessFlags2::TRANSFER_WRITE,
                &[v_buf.buf, i_buf.buf, inst_dev.buf],
            );
            self.accel_ext
                .cmd_build_acceleration_structures(cb, &[blas_build], &[&blas_range]);
            Self::barrier_read(
                &self.device,
                cb,
                vk::PipelineStageFlags2::ACCELERATION_STRUCTURE_BUILD_KHR,
                vk::AccessFlags2::ACCELERATION_STRUCTURE_WRITE_KHR,
                &[blas_mem.buf],
            );
            self.accel_ext
                .cmd_build_acceleration_structures(cb, &[tlas_build], &[&tlas_range]);
        })?;

        // Zwischenpuffer werden nicht mehr gebraucht — der Build hat sie
        // gelesen, das Zäuneln ist durch.
        for b in [
            v_stage, i_stage, v_buf, i_buf, scratch, inst_stage, inst_dev,
        ] {
            self.free(&b);
        }

        Ok(Scene {
            ctx: Rc::downgrade(&self),
            tlas,
            tlas_mem: Some(tlas_mem),
            blas,
            blas_mem: Some(blas_mem),
            tris: Some(tris_buf),
            tri_count: n,
            tris_cpu: tris.to_vec(),
        })
    }

    fn query_sizes(
        &self,
        ty: vk::AccelerationStructureTypeKHR,
        info: &mut vk::AccelerationStructureBuildGeometryInfoKHR<'_>,
        counts: &[u32],
    ) -> R<vk::AccelerationStructureBuildSizesInfoKHR<'_>> {
        let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
        unsafe {
            self.accel_ext.get_acceleration_structure_build_sizes(
                vk::AccelerationStructureBuildTypeKHR::DEVICE,
                info,
                counts,
                &mut sizes,
            )
        };
        if sizes.acceleration_structure_size == 0 {
            return Err(msg("AS-Größenabfrage lieferte 0"));
        }
        let _ = ty;
        Ok(sizes)
    }

    fn mk_as(
        &self,
        ty: vk::AccelerationStructureTypeKHR,
        size: u64,
    ) -> R<(vk::AccelerationStructureKHR, Buf)> {
        let mem = self.alloc(
            size,
            vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            false,
        )?;
        let as_ = unsafe {
            self.accel_ext
                .create_acceleration_structure(
                    &vk::AccelerationStructureCreateInfoKHR {
                        buffer: mem.buf,
                        offset: 0,
                        size: mem.size,
                        ty,
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| err("vkCreateAccelerationStructureKHR", e))?
        };
        Ok((as_, mem))
    }

    /// Barriere: `src`-Zugriffe auf `bufs` für nachfolgende Build-Leser
    /// sichtbar (1.3-Core-Form mit Stufen/Zugriffen je Barriere).
    pub(crate) fn barrier_read(
        dev: &ash::Device,
        cb: vk::CommandBuffer,
        src_stage: vk::PipelineStageFlags2,
        src_access: vk::AccessFlags2,
        bufs: &[vk::Buffer],
    ) {
        let bars: Vec<vk::BufferMemoryBarrier2> = bufs
            .iter()
            .map(|b| vk::BufferMemoryBarrier2 {
                src_stage_mask: src_stage,
                src_access_mask: src_access,
                dst_stage_mask: vk::PipelineStageFlags2::ACCELERATION_STRUCTURE_BUILD_KHR,
                dst_access_mask: vk::AccessFlags2::ACCELERATION_STRUCTURE_READ_KHR,
                src_queue_family_index: vk::QUEUE_FAMILY_IGNORED,
                dst_queue_family_index: vk::QUEUE_FAMILY_IGNORED,
                buffer: *b,
                offset: 0,
                size: vk::WHOLE_SIZE,
                ..Default::default()
            })
            .collect();
        let dep = vk::DependencyInfo {
            buffer_memory_barrier_count: bars.len() as u32,
            p_buffer_memory_barriers: bars.as_ptr(),
            ..Default::default()
        };
        unsafe { dev.cmd_pipeline_barrier2(cb, &dep) };
    }
}
