//! Pipeline-Besteck: vorgefertigte SPIR-V-Blöbs, Descriptor-Layouts und
//! die zwei Compute-Pipelines (`rt_cast`, `rt_render`).
//!
//! Die Kernel liegen als GLSL unter `shaders/` und werden mit
//! `scripts/compile-rt-shaders.sh` zu `.spv` vorgebaut (Naga kann keine
//! Ray-Queries) — der Build braucht keinen Shader-Compiler.

use ash::vk;

use super::{err, msg, R};

const RT_CAST_SPV: &[u8] = include_bytes!("../../shaders/rt_cast.spv");
const RT_RENDER_SPV: &[u8] = include_bytes!("../../shaders/rt_render.spv");

/// Set-Layout (beide Kernel teilen sich ein Binding-Raster):
/// 0 TLAS · 1 Sonden · 2 UC-Uniform · 3 Dreieckstabelle · 4 Treffer ·
/// 5 UR-Uniform · 6 Bild.
pub(crate) const BIND_TLAS: u32 = 0;
pub(crate) const BIND_PROBES: u32 = 1;
pub(crate) const BIND_UC: u32 = 2;
pub(crate) const BIND_TRIS: u32 = 3;
pub(crate) const BIND_HITS: u32 = 4;
pub(crate) const BIND_UR: u32 = 5;
pub(crate) const BIND_IMAGE: u32 = 6;

fn spv_words(bytes: &[u8]) -> R<Vec<u32>> {
    if !bytes.len().is_multiple_of(4) {
        return Err(msg("SPIR-V nicht wortaligniert"));
    }
    Ok(bytes
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect())
}

/// Legt Module, Layouts, Pipelines und den Descriptor-Vorrat an `ctx` an.
pub(crate) fn build(ctx: &mut super::Ctx) -> R<()> {
    let d = &ctx.device;

    let mk_module = |name: &str, bytes: &[u8]| -> R<vk::ShaderModule> {
        let words = spv_words(bytes)?;
        unsafe {
            d.create_shader_module(
                &vk::ShaderModuleCreateInfo {
                    code_size: bytes.len(),
                    p_code: words.as_ptr(),
                    ..Default::default()
                },
                None,
            )
            .map_err(|e| err(name, e))
        }
    };
    let m_cast = mk_module("rt_cast.spv", RT_CAST_SPV)?;
    let m_render = mk_module("rt_render.spv", RT_RENDER_SPV)?;
    ctx.modules = vec![m_cast, m_render];

    let binding =
        |binding: u32, ty: vk::DescriptorType, count: u32| vk::DescriptorSetLayoutBinding {
            binding,
            descriptor_type: ty,
            descriptor_count: count,
            stage_flags: vk::ShaderStageFlags::COMPUTE,
            p_immutable_samplers: std::ptr::null(),
            ..Default::default()
        };
    let bindings = [
        binding(BIND_TLAS, vk::DescriptorType::ACCELERATION_STRUCTURE_KHR, 1),
        binding(BIND_PROBES, vk::DescriptorType::STORAGE_BUFFER, 1),
        binding(BIND_UC, vk::DescriptorType::UNIFORM_BUFFER, 1),
        binding(BIND_TRIS, vk::DescriptorType::STORAGE_BUFFER, 1),
        binding(BIND_HITS, vk::DescriptorType::STORAGE_BUFFER, 1),
        binding(BIND_UR, vk::DescriptorType::UNIFORM_BUFFER, 1),
        binding(BIND_IMAGE, vk::DescriptorType::STORAGE_BUFFER, 1),
    ];
    let set_layout = unsafe {
        d.create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo {
                binding_count: bindings.len() as u32,
                p_bindings: bindings.as_ptr(),
                ..Default::default()
            },
            None,
        )
        .map_err(|e| err("vkCreateDescriptorSetLayout", e))?
    };
    ctx.set_layout = set_layout;

    let set_ptrs = [set_layout];
    let layout = unsafe {
        d.create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo {
                set_layout_count: 1,
                p_set_layouts: set_ptrs.as_ptr(),
                ..Default::default()
            },
            None,
        )
        .map_err(|e| err("vkCreatePipelineLayout", e))?
    };
    ctx.layout = layout;

    let mk_pipe = |module: vk::ShaderModule| -> R<vk::Pipeline> {
        let stage = vk::PipelineShaderStageCreateInfo {
            stage: vk::ShaderStageFlags::COMPUTE,
            module,
            p_name: c"main".as_ptr(),
            ..Default::default()
        };
        let out = unsafe {
            d.create_compute_pipelines(
                vk::PipelineCache::null(),
                &[vk::ComputePipelineCreateInfo {
                    stage,
                    layout,
                    ..Default::default()
                }],
                None,
            )
            .map_err(|(_got, e)| err("vkCreateComputePipelines", e))?
        };
        // ash liefert Ok(Err(..)) pro Pipeline bei teilweisem Erfolg.
        out.into_iter()
            .next()
            .ok_or_else(|| msg("keine Pipeline zurück"))
    };
    ctx.pipe_cast = mk_pipe(m_cast)?;
    ctx.pipe_render = mk_pipe(m_render)?;

    let sizes = [
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::ACCELERATION_STRUCTURE_KHR,
            descriptor_count: 64,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::STORAGE_BUFFER,
            descriptor_count: 256,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::UNIFORM_BUFFER,
            descriptor_count: 256,
        },
    ];
    ctx.ds_pool = unsafe {
        d.create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo {
                max_sets: 64,
                pool_size_count: sizes.len() as u32,
                p_pool_sizes: sizes.as_ptr(),
                ..Default::default()
            },
            None,
        )
        .map_err(|e| err("vkCreateDescriptorPool", e))?
    };
    Ok(())
}
