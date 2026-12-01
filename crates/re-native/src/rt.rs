//! Hardware-RT über ash/Vulkan: `VK_KHR_ray_query` im Compute-Shader.
//!
//! Bauweise (Arbeitsauftrag M6, Phase 0/1): eigenes `VkDevice` auf der
//! RT-fähigen Physischen GPU, BLAS aus einer Dreieckssuppe (eine
//! Geometrie, Welt-raum-Beträge — Instanz-Transform ist Identität, wenn
//! die Szene bereits Weltkoordinaten trägt), ein TLAS, Compute-Pässe für
//! Sonden-Strahlen (`rt_cast`) und das Spike-Bild (`rt_render`).
//! Austausch mit wgpu über host-koherenten Wirtsspeicher — der Treiber
//! hält alle Puffer wirtssichtbar; für eine Einsammel-Textur in halber
//! Auflösung ehrlich und genug, der Geschwindigkeitsausbau gehört in
//! Phase 3.
//!
//! `libvulkan` wird zur Laufzeit geladen (wie libGL, ADR-0004-konform);
//! fehlt die Bibliothek oder ein RT-fähiger Adapter, meldet
//! [`available`] false — nie einen Panic.

mod accel;
mod ops;
mod pipe;

use std::ffi::{c_char, c_void, CStr};
use std::rc::Rc;
use std::sync::OnceLock;

use ash::vk::{self, Handle};
use ash::{Entry, Instance};

pub use accel::{RtTri, Scene};
pub use ops::{Camera, GiPoint, Hit, Probe};

/// Fehler des nativen Pfads — der String trägt die Vulkan-Meldung.
#[derive(Debug, Clone)]
pub struct RtError(pub String);

impl std::fmt::Display for RtError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "re-native/rt: {}", self.0)
    }
}
impl std::error::Error for RtError {}

pub type R<T> = Result<T, RtError>;

fn err(where_: &str, e: vk::Result) -> RtError {
    RtError(format!("{where_}: {e:?}"))
}
fn msg(where_: &str) -> RtError {
    RtError(where_.to_string())
}

/// Die drei Pflicht-Erweiterungen des RT-Zweigs.
const RT_EXTS: [&CStr; 3] = [
    vk::KHR_ACCELERATION_STRUCTURE_NAME,
    vk::KHR_RAY_QUERY_NAME,
    vk::KHR_DEFERRED_HOST_OPERATIONS_NAME,
];

/// Es gibt einen RT-fähigen Adapter (Ergebnis pro Prozess gecached).
/// false bedeutet: der Software-Pfad muss laufen — dann ändert sich am
/// Bild bitgenau nichts.
pub fn available() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| Ctx::probe().is_ok())
}

/// Billig kopierbarer Griff auf den Kontext: Szenen halten einen
/// `Weak` darauf und geben ihre Vulkan-Objekte nur zurück, solange der
/// Kontext noch lebt (sonst holt das Gerät sie ohnehin ein).
#[derive(Clone)]
pub struct RtCtx(Rc<Ctx>);

impl std::ops::Deref for RtCtx {
    type Target = Ctx;
    fn deref(&self) -> &Ctx {
        &self.0
    }
}

impl RtCtx {
    /// Eigenes Gerät auf dem besten RT-fähigen Adapter.
    pub fn new() -> R<Self> {
        Ctx::new().map(|c| Self(Rc::new(c)))
    }

    /// Dreieckssuppe → Szene (BLAS/TLAS + Dreieckstabelle).
    pub fn build_scene(&self, tris: &[RtTri]) -> R<Scene> {
        Ctx::build_scene(self.0.clone(), tris)
    }
}

/// Physischen Adapter auswählen, der RT+Compute bietet; gibt Instance und
/// Index zurück. Mit `validate` läuft die Khronos-Validations-Schicht
/// mit (Diagnose hinter `RE_RT_VALIDATE=1`, nie im Normalbetrieb).
fn pick_physical(entry: &Entry, validate: bool) -> R<(Instance, u32)> {
    let app = vk::ApplicationInfo {
        api_version: vk::make_api_version(0, 1, 3, 0),
        ..Default::default()
    };
    // Zeiger-Typen über `c_char` (plattformabhängig: x86 i8, ARM u8) und
    // `CStr::as_ptr` (immer u8) mit `.cast()` — hartes `i8` bricht den
    // Build auf aarch64.
    let layer: Vec<*const c_char> = if validate {
        vec![c"VK_LAYER_KHRONOS_validation".as_ptr().cast()]
    } else {
        Vec::new()
    };
    let ext: Vec<*const c_char> = if validate {
        vec![vk::EXT_DEBUG_UTILS_NAME.as_ptr().cast()]
    } else {
        Vec::new()
    };
    let instance = unsafe {
        entry
            .create_instance(
                &vk::InstanceCreateInfo {
                    p_application_info: &app,
                    enabled_layer_count: layer.len() as u32,
                    pp_enabled_layer_names: layer.as_ptr(),
                    enabled_extension_count: ext.len() as u32,
                    pp_enabled_extension_names: ext.as_ptr(),
                    ..Default::default()
                },
                None,
            )
            .map_err(|e| err("vkCreateInstance", e))?
    };
    let devices = match unsafe { instance.enumerate_physical_devices() } {
        Ok(d) => d,
        Err(e) => {
            unsafe { instance.destroy_instance(None) };
            return Err(err("vkEnumeratePhysicalDevices", e));
        }
    };
    let mut best: Option<(usize, i32)> = None; // (Index, Bevorzugung)
    for (i, ph) in devices.iter().enumerate() {
        let exts = match unsafe { instance.enumerate_device_extension_properties(*ph) } {
            Ok(e) => e,
            Err(_) => continue,
        };
        let have = RT_EXTS.iter().all(|w| {
            exts.iter()
                .any(|e| unsafe { CStr::from_ptr(e.extension_name.as_ptr()) } == *w)
        });
        if !have {
            continue;
        }
        let mut root = vk::PhysicalDeviceFeatures2::default();
        let mut vk12 = vk::PhysicalDeviceVulkan12Features::default();
        let mut accel = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default();
        let mut rq = vk::PhysicalDeviceRayQueryFeaturesKHR::default();
        vk12.p_next = std::ptr::from_mut(&mut accel).cast();
        accel.p_next = std::ptr::from_mut(&mut rq).cast();
        root.p_next = std::ptr::from_mut(&mut vk12).cast();
        unsafe { instance.get_physical_device_features2(*ph, &mut root) };
        if vk12.buffer_device_address == 0 || accel.acceleration_structure == 0 || rq.ray_query == 0
        {
            continue;
        }
        let queues = unsafe { instance.get_physical_device_queue_family_properties(*ph) };
        if !queues
            .iter()
            .any(|q| q.queue_flags.intersects(vk::QueueFlags::COMPUTE))
        {
            continue;
        }
        let props = unsafe { instance.get_physical_device_properties(*ph) };
        let score = match props.device_type {
            vk::PhysicalDeviceType::DISCRETE_GPU => 2,
            vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
            _ => 0,
        };
        if best.is_none_or(|(_, s)| score > s) {
            best = Some((i, score));
        }
    }
    let (idx, _) = best.ok_or_else(|| {
        unsafe { instance.destroy_instance(None) };
        msg("kein RT-fähiger Adapter")
    })?;
    Ok((instance, idx as u32))
}

/// Wirtssichtbarer oder geräte-lokaler Puffer mit Adresse und Abbild.
pub(crate) struct Buf {
    pub buf: vk::Buffer,
    pub mem: vk::DeviceMemory,
    pub size: u64,
    pub addr: u64,
    pub ptr: *mut c_void, // null bei geräte-lokal
}

/// Der native RT-Kontext: eigenes Gerät, Pipelines, Kommando-Pool.
/// Kein `Sync` — ein Besitzer zur Zeit (wie die wgpu-Geräte der Engine).
pub struct Ctx {
    /// hält den `dlopen`-Anker von `libvulkan` übers Geräte-Leben.
    entry: Entry,
    instance: Instance,
    /// nur gesetzt bei `RE_RT_VALIDATE=1`.
    debug_messenger: vk::DebugUtilsMessengerEXT,
    pub(crate) device: ash::Device,
    pub(crate) physical: vk::PhysicalDevice,
    pub(crate) queue: vk::Queue,
    pub(crate) accel_ext: ash::khr::acceleration_structure::Device,
    cmd_pool: vk::CommandPool,
    // von `pipe::build` gefüllt:
    pub(crate) layout: vk::PipelineLayout,
    pub(crate) set_layout: vk::DescriptorSetLayout,
    pub(crate) pipe_cast: vk::Pipeline,
    pub(crate) pipe_render: vk::Pipeline,
    pub(crate) ds_pool: vk::DescriptorPool,
    pub(crate) modules: Vec<vk::ShaderModule>,
    /// 16-null-Wort-Uniform für Bindings, die ein Shader nicht nutzt.
    dummy_uniform: Buf,
}

impl Ctx {
    /// Prüft nur die Eignung (ohne Gerät) — Triebfeder von [`available`].
    pub fn probe() -> R<()> {
        let entry = unsafe { Entry::load() }.map_err(|_| msg("libvulkan nicht ladbar"))?;
        let (instance, _idx) = pick_physical(&entry, false)?;
        unsafe { instance.destroy_instance(None) };
        Ok(())
    }

    /// Eigenes Gerät auf dem besten RT-fähigen Adapter.
    pub fn new() -> R<Self> {
        let entry = unsafe { Entry::load() }.map_err(|_| msg("libvulkan nicht ladbar"))?;
        let validate = std::env::var_os("RE_RT_VALIDATE").is_some();
        let (instance, idx) = pick_physical(&entry, validate)?;
        let debug_messenger = if validate {
            let du = ash::ext::debug_utils::Instance::new(&entry, &instance);
            let info = vk::DebugUtilsMessengerCreateInfoEXT {
                message_severity: vk::DebugUtilsMessageSeverityFlagsEXT::ERROR
                    | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING,
                message_type: vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
                    | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION,
                pfn_user_callback: Some(dbg_msg),
                ..Default::default()
            };
            unsafe { du.create_debug_utils_messenger(&info, None) }
                .map_err(|e| err("vkCreateDebugUtilsMessengerEXT", e))?
        } else {
            vk::DebugUtilsMessengerEXT::null()
        };
        let devices =
            unsafe { instance.enumerate_physical_devices() }.map_err(|e| err("enumerate", e))?;
        let physical = devices[idx as usize];

        let queues = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        let queue_family = queues
            .iter()
            .position(|q| q.queue_flags.intersects(vk::QueueFlags::COMPUTE))
            .ok_or_else(|| msg("keine COMPUTE-Warteschlange"))? as u32;
        let prio = [1.0f32];
        let qi = [vk::DeviceQueueCreateInfo {
            queue_family_index: queue_family,
            queue_count: 1,
            p_queue_priorities: prio.as_ptr(),
            ..Default::default()
        }];

        // Feature-Kette (unten nach oben verkettet; die Structs müssen bis
        // zur Geräte-Erzeugung leben).
        let mut rq = vk::PhysicalDeviceRayQueryFeaturesKHR {
            ray_query: 1,
            ..Default::default()
        };
        let mut accel = vk::PhysicalDeviceAccelerationStructureFeaturesKHR {
            acceleration_structure: 1,
            p_next: std::ptr::from_mut(&mut rq).cast(),
            ..Default::default()
        };
        let mut vk12 = vk::PhysicalDeviceVulkan12Features {
            buffer_device_address: 1,
            p_next: std::ptr::from_mut(&mut accel).cast(),
            ..Default::default()
        };
        let root = vk::PhysicalDeviceFeatures2 {
            p_next: std::ptr::from_mut(&mut vk12).cast(),
            ..Default::default()
        };

        let exts: Vec<*const c_char> = RT_EXTS.iter().map(|e| e.as_ptr().cast()).collect();
        let ci = vk::DeviceCreateInfo {
            queue_create_info_count: qi.len() as u32,
            p_queue_create_infos: qi.as_ptr(),
            enabled_extension_count: exts.len() as u32,
            pp_enabled_extension_names: exts.as_ptr(),
            p_next: std::ptr::from_ref(&root).cast(),
            ..Default::default()
        };
        let device = unsafe { instance.create_device(physical, &ci, None) }
            .map_err(|e| err("vkCreateDevice", e))?;
        let queue = unsafe { device.get_device_queue(queue_family, 0) };

        let cmd_pool = unsafe {
            device
                .create_command_pool(
                    &vk::CommandPoolCreateInfo {
                        flags: vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER,
                        queue_family_index: queue_family,
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| err("vkCreateCommandPool", e))?
        };

        let accel_ext = ash::khr::acceleration_structure::Device::new(&instance, &device);
        let mut this = Self {
            entry,
            instance,
            debug_messenger,
            accel_ext,
            device,
            physical,
            queue,
            cmd_pool,
            layout: vk::PipelineLayout::null(),
            set_layout: vk::DescriptorSetLayout::null(),
            pipe_cast: vk::Pipeline::null(),
            pipe_render: vk::Pipeline::null(),
            ds_pool: vk::DescriptorPool::null(),
            modules: Vec::new(),
            dummy_uniform: Buf {
                buf: vk::Buffer::null(),
                mem: vk::DeviceMemory::null(),
                size: 0,
                addr: 0,
                ptr: std::ptr::null_mut(),
            },
        };
        // Dummy dient beiden Binding-Arten (Uniform wie Storage) für
        // vom jeweiligen Kernel ungenutzte Slots.
        this.dummy_uniform = this.alloc(
            16,
            vk::BufferUsageFlags::UNIFORM_BUFFER | vk::BufferUsageFlags::STORAGE_BUFFER,
            true,
        )?;
        pipe::build(&mut this)?;
        Ok(this)
    }

    /// Puffer anlegen; `host_visible` wählt Wirt+kohärent, sonst
    /// Geräte-speicher. Immer mit `DEVICE_ADDRESS`-Würde.
    pub(crate) fn alloc(
        &self,
        size: u64,
        usage: vk::BufferUsageFlags,
        host_visible: bool,
    ) -> R<Buf> {
        let size = size.max(16).div_ceil(16) * 16;
        let bi = vk::BufferCreateInfo {
            size,
            usage: usage | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            sharing_mode: vk::SharingMode::EXCLUSIVE,
            ..Default::default()
        };
        let buf = unsafe { self.device.create_buffer(&bi, None) }
            .map_err(|e| err("vkCreateBuffer", e))?;
        let want = if host_visible {
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT
        } else {
            vk::MemoryPropertyFlags::DEVICE_LOCAL
        };
        let reqs = unsafe { self.device.get_buffer_memory_requirements(buf) };
        let mem_props = unsafe {
            self.instance
                .get_physical_device_memory_properties(self.physical)
        };
        let type_index = (0..32u32)
            .find(|i| {
                reqs.memory_type_bits & (1 << i) != 0
                    && mem_props.memory_types[*i as usize].property_flags & want == want
            })
            .ok_or_else(|| msg("kein passender Speichertyp"))?;
        let mem = unsafe {
            self.device
                .allocate_memory(
                    &vk::MemoryAllocateInfo {
                        allocation_size: size,
                        memory_type_index: type_index,
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| err("vkAllocateMemory", e))?
        };
        unsafe { self.device.bind_buffer_memory(buf, mem, 0) }
            .map_err(|e| err("vkBindBufferMemory", e))?;
        let addr = unsafe {
            self.device
                .get_buffer_device_address(&vk::BufferDeviceAddressInfo {
                    buffer: buf,
                    ..Default::default()
                })
        };
        let ptr = if host_visible {
            unsafe {
                self.device
                    .map_memory(mem, 0, size, vk::MemoryMapFlags::empty())
            }
            .map_err(|e| err("vkMapMemory", e))?
        } else {
            std::ptr::null_mut()
        };
        Ok(Buf {
            buf,
            mem,
            size,
            addr,
            ptr,
        })
    }

    pub(crate) fn free(&self, b: &Buf) {
        unsafe {
            if !b.ptr.is_null() {
                self.device.unmap_memory(b.mem);
            }
            if !b.mem.is_null() {
                self.device.free_memory(b.mem, None);
            }
            if !b.buf.is_null() {
                self.device.destroy_buffer(b.buf, None);
            }
        }
    }

    /// Einmal-Kommandobuffer: aufnehmen, einreichen, bis zum Ende warten.
    pub(crate) fn exec(&self, record: impl FnOnce(vk::CommandBuffer)) -> R<()> {
        let cbs = unsafe {
            self.device
                .allocate_command_buffers(&vk::CommandBufferAllocateInfo {
                    command_pool: self.cmd_pool,
                    level: vk::CommandBufferLevel::PRIMARY,
                    command_buffer_count: 1,
                    ..Default::default()
                })
                .map_err(|e| err("vkAllocateCommandBuffers", e))?
        };
        let cb = cbs[0];
        unsafe {
            self.device
                .begin_command_buffer(
                    cb,
                    &vk::CommandBufferBeginInfo {
                        flags: vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT,
                        ..Default::default()
                    },
                )
                .map_err(|e| err("vkBeginCommandBuffer", e))?;
        }
        record(cb);
        unsafe {
            self.device
                .end_command_buffer(cb)
                .map_err(|e| err("vkEndCommandBuffer", e))?
        };
        let fence = unsafe {
            self.device
                .create_fence(&vk::FenceCreateInfo::default(), None)
        }
        .map_err(|e| err("vkCreateFence", e))?;
        let si = vk::SubmitInfo {
            command_buffer_count: 1,
            p_command_buffers: &cb,
            ..Default::default()
        };
        unsafe {
            self.device
                .queue_submit(self.queue, &[si], fence)
                .map_err(|e| err("vkQueueSubmit", e))?;
            let r = self.device.wait_for_fences(&[fence], true, u64::MAX);
            self.device.destroy_fence(fence, None);
            self.device.free_command_buffers(self.cmd_pool, &cbs);
            r.map_err(|e| err("vkWaitForFences", e))?;
        }
        Ok(())
    }
}

/// Rückgabe der Validations-Schicht auf stderr (nur `RE_RT_VALIDATE=1`).
unsafe extern "system" fn dbg_msg(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _types: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    _user: *mut c_void,
) -> vk::Bool32 {
    if severity.intersects(
        vk::DebugUtilsMessageSeverityFlagsEXT::ERROR
            | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING,
    ) {
        if let Some(d) = unsafe { data.as_ref() } {
            let text = unsafe { CStr::from_ptr(d.p_message) }.to_string_lossy();
            eprintln!("[vulkan] {text}");
        }
    }
    vk::FALSE
}

impl Drop for Ctx {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            if !self.debug_messenger.is_null() {
                let du = ash::ext::debug_utils::Instance::new(&self.entry, &self.instance);
                du.destroy_debug_utils_messenger(self.debug_messenger, None);
            }
            if !self.ds_pool.is_null() {
                self.device.destroy_descriptor_pool(self.ds_pool, None);
            }
            if !self.pipe_render.is_null() {
                self.device.destroy_pipeline(self.pipe_render, None);
            }
            if !self.pipe_cast.is_null() {
                self.device.destroy_pipeline(self.pipe_cast, None);
            }
            if !self.layout.is_null() {
                self.device.destroy_pipeline_layout(self.layout, None);
            }
            if !self.set_layout.is_null() {
                self.device
                    .destroy_descriptor_set_layout(self.set_layout, None);
            }
            for m in &self.modules {
                self.device.destroy_shader_module(*m, None);
            }
            if self.dummy_uniform.size > 0 {
                self.free(&self.dummy_uniform);
            }
            if !self.cmd_pool.is_null() {
                self.device.destroy_command_pool(self.cmd_pool, None);
            }
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}
