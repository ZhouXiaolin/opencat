
use anyhow::{Result, anyhow};
use ash::vk::Handle;
use skia_safe::gpu::vk;

pub fn bootstrap_icd() {
    if std::env::var_os("VK_ICD_FILENAMES").is_some() {
        return;
    }
    if !crate::gpu::angle::swiftshader_requested() {
        return;
    }
    let Some(dir) = std::env::var_os("OC_ANGLE_DIR") else {
        return;
    };
    let icd = std::path::Path::new(&dir).join("vk_swiftshader_icd.json");
    if !icd.exists() {
        tracing::warn!(
            path = %icd.display(),
            "OC_ANGLE_DIR 下无 vk_swiftshader_icd.json：Skia/wgpu 的 Vulkan loader \
             将回退系统默认 ICD"
        );
        return;
    }
    unsafe {
        std::env::set_var("VK_ICD_FILENAMES", &icd);
    }
    tracing::debug!(icd = %icd.display(), "已设 VK_ICD_FILENAMES");
}

pub struct VkSession {
    inner: Box<SessionInner>,
}

struct SessionInner {
    owned: Option<OwnedSession>,
    physical_device: vk::PhysicalDevice,
    queue: vk::Queue,
    queue_index: usize,
    backend: vk::BackendContext<'static>,
}

struct OwnedSession {
    _instance: std::sync::Arc<ash::Instance>,
    _device: ash::Device,
}

impl Drop for SessionInner {
    fn drop(&mut self) {
        if self.owned.is_none() {
        }
        let _ = &self.owned;
    }
}
impl VkSession {
    pub fn new() -> Result<Self> {
        bootstrap_icd();
        let entry = unsafe { ash::Entry::load() }
            .map_err(|e| anyhow!("Vulkan loader 加载失败（检查 VK_ICD_FILENAMES）: {e}"))?;

        let app_name = ash::vk::ApplicationInfo::default()
            .application_name(c"opencat")
            .application_version(1)
            .engine_name(c"opencat")
            .engine_version(1)
            .api_version(ash::vk::API_VERSION_1_1);
        let create_info = ash::vk::InstanceCreateInfo::default().application_info(&app_name);
        let instance = unsafe { entry.create_instance(&create_info, None) }
            .map_err(|e| anyhow!("Vulkan create_instance 失败: {e}"))?;

        let phys = unsafe { instance.enumerate_physical_devices() }
            .map_err(|e| anyhow!("Vulkan enumerate_physical_devices 失败: {e}"))?;
        let devices: Vec<_> = phys
            .iter()
            .map(|p| {
                let props = unsafe { instance.get_physical_device_properties(*p) };
                let name = unsafe {
                    std::ffi::CStr::from_ptr(props.device_name.as_ptr())
                        .to_string_lossy()
                        .into_owned()
                };
                (name, props.device_type)
            })
            .collect();
        let selected = choose_physical_device(
            &devices,
            crate::gpu::angle::swiftshader_requested(),
            crate::gpu::angle::hardware_requested(),
        )?;
        let physical = phys[selected];
        {
            let (name, kind) = &devices[selected];
            tracing::debug!(device = %name, ?kind, "vulkan 物理设备");
        }

        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        let queue_index = families
            .iter()
            .position(|f| f.queue_flags.contains(ash::vk::QueueFlags::GRAPHICS))
            .ok_or_else(|| anyhow!("Vulkan 无 graphics 队列族"))? as u32;

        let priority = [1.0f32];
        let queue_info = ash::vk::DeviceQueueCreateInfo::default()
            .queue_family_index(queue_index)
            .queue_priorities(&priority);
        let device_info = ash::vk::DeviceCreateInfo::default()
            .queue_create_infos(std::slice::from_ref(&queue_info));
        let device = unsafe { instance.create_device(physical, &device_info, None) }
            .map_err(|e| anyhow!("Vulkan create_device 失败: {e}"))?;
        let queue = unsafe { device.get_device_queue(queue_index, 0) };

        let instance = std::sync::Arc::new(instance);
        let instance_handle = instance.handle();
        let device_handle = device.handle();
        let get_proc_instance = instance.clone();
        let get_proc = move |of: vk::GetProcOf| -> vk::GetProcResult {
            let name = unsafe { of.name() };
            let name = name.to_str().unwrap_or("");
            match of {
                vk::GetProcOf::Instance(_, _) => unsafe {
                    entry
                        .get_instance_proc_addr(instance_handle, name.as_ptr() as *const i8)
                        .map(|f| f as *const std::ffi::c_void)
                        .unwrap_or(std::ptr::null())
                },
                vk::GetProcOf::Device(_, _) => unsafe {
                    get_proc_instance
                        .get_device_proc_addr(device_handle, name.as_ptr() as *const i8)
                        .map(|f| f as *const std::ffi::c_void)
                        .unwrap_or(std::ptr::null())
                },
            }
        };

        let get_proc: &'static _ = Box::leak(Box::new(get_proc));

        let backend = unsafe {
            vk::BackendContext::new_builder(
                instance_handle.as_raw() as *mut std::ffi::c_void as vk::Instance,
                physical.as_raw() as *mut std::ffi::c_void as vk::PhysicalDevice,
                device_handle.as_raw() as *mut std::ffi::c_void as vk::Device,
                (
                    queue.as_raw() as *mut std::ffi::c_void as vk::Queue,
                    queue_index as usize,
                ),
                get_proc,
                Some(vk::Version::new(1, 1, 0)),
            )
            .build()
        };

        Ok(Self {
            inner: Box::new(SessionInner {
                owned: Some(OwnedSession {
                    _instance: instance,
                    _device: device,
                }),
                physical_device: physical.as_raw() as *mut std::ffi::c_void as vk::PhysicalDevice,
                queue: queue.as_raw() as *mut std::ffi::c_void as vk::Queue,
                queue_index: queue_index as usize,
                backend,
            }),
        })
    }

    pub fn physical_device(&self) -> vk::PhysicalDevice {
        self.inner.physical_device
    }

    pub fn queue(&self) -> vk::Queue {
        self.inner.queue
    }

    pub fn queue_index(&self) -> usize {
        self.inner.queue_index
    }

    pub fn backend(&self) -> &vk::BackendContext<'static> {
        &self.inner.backend
    }

    pub fn from_angle(handles: &super::angle::AngleVulkanHandles) -> Result<Self> {
        let instance = ash::vk::Instance::from_raw(handles.instance as u64);
        let physical = ash::vk::PhysicalDevice::from_raw(handles.physical_device as u64);
        let device = ash::vk::Device::from_raw(handles.device as u64);
        let queue = ash::vk::Queue::from_raw(handles.queue as u64);
        let queue_index = handles.queue_family_index;

        if handles.get_instance_proc_addr.is_null() {
            return Err(anyhow!("ANGLE 未提供 vkGetInstanceProcAddr"));
        }
        type PfnGetInstanceProcAddr =
            unsafe extern "system" fn(ash::vk::Instance, *const i8) -> *const std::ffi::c_void;
        let gipa: PfnGetInstanceProcAddr =
            unsafe { std::mem::transmute(handles.get_instance_proc_addr) };
        #[cfg(target_os = "windows")]
        fn angle_loader() -> windows_sys::Win32::Foundation::HMODULE {
            use windows_sys::Win32::System::LibraryLoader as W;
            unsafe {
                let egl = W::GetModuleHandleA(c"libEGL.dll".as_ptr() as *const u8);
                if egl.is_null() {
                    return std::ptr::null_mut();
                }
                let mut buf = [0u8; 512];
                let n = W::GetModuleFileNameA(egl, buf.as_mut_ptr(), buf.len() as u32) as usize;
                let path = String::from_utf8_lossy(&buf[..n.min(buf.len())]).into_owned();
                let dir = match path.rfind('\\') {
                    Some(i) => &path[..i],
                    None => return std::ptr::null_mut(),
                };
                let full = format!("{dir}\\vulkan-1.dll");
                let mut cname: Vec<u8> = full.bytes().chain(std::iter::once(0)).collect();
                W::LoadLibraryA(cname.as_ptr())
            }
        };
        const GLOBAL_COMMANDS: [&str; 5] = [
            "vkEnumerateInstanceExtensionProperties",
            "vkEnumerateInstanceLayerProperties",
            "vkEnumerateInstanceVersion",
            "vkCreateInstance",
            "vkGetInstanceProcAddr",
        ];
        let dlsym_global = move |name: &str| -> *const std::ffi::c_void {
            if !GLOBAL_COMMANDS.contains(&name) {
                return std::ptr::null();
            }
            #[cfg(target_os = "linux")]
            unsafe {
                let Ok(cname) = std::ffi::CString::new(name) else {
                    return std::ptr::null();
                };
                let handle = libc::dlopen(
                    c"libvulkan.so.1".as_ptr().cast(),
                    libc::RTLD_LAZY | libc::RTLD_LOCAL | libc::RTLD_NOLOAD,
                );
                let handle = if handle.is_null() {
                    libc::dlopen(
                        c"libvulkan.so.1".as_ptr().cast(),
                        libc::RTLD_LAZY | libc::RTLD_LOCAL,
                    )
                } else {
                    handle
                };
                if handle.is_null() {
                    return std::ptr::null();
                }
                let p = libc::dlsym(handle, cname.as_ptr());
                if p.is_null() {
                    std::ptr::null()
                } else {
                    p as *const std::ffi::c_void
                }
            }
            #[cfg(target_os = "windows")]
            unsafe {
                let mut handle = (angle_loader)();
                if handle.is_null() {
                    handle = windows_sys::Win32::System::LibraryLoader::LoadLibraryA(
                        c"vulkan-1.dll".as_ptr() as *const u8,
                    );
                }
                if handle.is_null() {
                    return std::ptr::null();
                }
                let cname: Vec<u8> = name.bytes().chain(std::iter::once(0)).collect();
                windows_sys::Win32::System::LibraryLoader::GetProcAddress(handle, cname.as_ptr())
                    .map(|f| {
                        std::mem::transmute::<
                            unsafe extern "system" fn() -> isize,
                            *const std::ffi::c_void,
                        >(f)
                    })
                    .unwrap_or(std::ptr::null())
            }
            #[cfg(not(any(target_os = "linux", target_os = "windows")))]
            {
                let _ = name;
                std::ptr::null()
            }
        };
        type PfnGetDeviceProcAddr =
            unsafe extern "system" fn(ash::vk::Device, *const i8) -> *const std::ffi::c_void;
        let loader_gdpa: Option<PfnGetDeviceProcAddr> = unsafe {
            #[cfg(target_os = "linux")]
            {
                let handle = libc::dlopen(
                    c"libvulkan.so.1".as_ptr().cast(),
                    libc::RTLD_LAZY | libc::RTLD_LOCAL | libc::RTLD_NOLOAD,
                );
                let handle = if handle.is_null() {
                    libc::dlopen(
                        c"libvulkan.so.1".as_ptr().cast(),
                        libc::RTLD_LAZY | libc::RTLD_LOCAL,
                    )
                } else {
                    handle
                };
                if handle.is_null() {
                    None
                } else {
                    let p = libc::dlsym(handle, c"vkGetDeviceProcAddr".as_ptr());
                    if p.is_null() {
                        None
                    } else {
                        Some(std::mem::transmute::<
                            *mut std::ffi::c_void,
                            PfnGetDeviceProcAddr,
                        >(p))
                    }
                }
            }
            #[cfg(target_os = "windows")]
            {
                let mut handle = (angle_loader)();
                if handle.is_null() {
                    handle = windows_sys::Win32::System::LibraryLoader::LoadLibraryA(
                        c"vulkan-1.dll".as_ptr() as *const u8,
                    );
                }
                if handle.is_null() {
                    None
                } else {
                    windows_sys::Win32::System::LibraryLoader::GetProcAddress(
                        handle,
                        c"vkGetDeviceProcAddr".as_ptr() as *const u8,
                    )
                    .map(|f| {
                        std::mem::transmute::<
                            unsafe extern "system" fn() -> isize,
                            PfnGetDeviceProcAddr,
                        >(f)
                    })
                }
            }
            #[cfg(not(any(target_os = "linux", target_os = "windows")))]
            {
                let _ = &gipa;
                let _ = instance;
                None
            }
        };

        let get_proc = move |of: vk::GetProcOf| -> vk::GetProcResult {
            let name = unsafe { of.name() };
            let name = name.to_str().unwrap_or("");
            match of {
                vk::GetProcOf::Instance(_, _) => unsafe {
                    let p = gipa(instance, name.as_ptr() as *const i8);
                    let p = if p.is_null() {
                        dlsym_global(name)
                    } else {
                        p as *const std::ffi::c_void
                    };
                    if p.is_null() {
                        std::ptr::null()
                    } else {
                        p as *const std::ffi::c_void
                    }
                },
                vk::GetProcOf::Device(_, _) => unsafe {
                    let p = match loader_gdpa {
                        Some(f) => f(device, name.as_ptr() as *const i8),
                        None => {
                            let p = gipa(instance, c"vkGetDeviceProcAddr".as_ptr());
                            if p.is_null() {
                                std::ptr::null()
                            } else {
                                let f: PfnGetDeviceProcAddr = std::mem::transmute(p);
                                f(device, name.as_ptr() as *const i8)
                            }
                        }
                    };
                    if p.is_null() {
                        std::ptr::null()
                    } else {
                        p as *const std::ffi::c_void
                    }
                },
            }
        };
        let get_proc: &'static _ = Box::leak(Box::new(get_proc));

        let backend = unsafe {
            vk::BackendContext::new_builder(
                instance.as_raw() as *mut std::ffi::c_void as vk::Instance,
                physical.as_raw() as *mut std::ffi::c_void as vk::PhysicalDevice,
                device.as_raw() as *mut std::ffi::c_void as vk::Device,
                (
                    queue.as_raw() as *mut std::ffi::c_void as vk::Queue,
                    queue_index as usize,
                ),
                get_proc,
                Some(vk::Version::new(1, 1, 0)),
            )
            .build()
        };

        Ok(Self {
            inner: Box::new(SessionInner {
                owned: None,
                physical_device: physical.as_raw() as *mut std::ffi::c_void as vk::PhysicalDevice,
                queue: queue.as_raw() as *mut std::ffi::c_void as vk::Queue,
                queue_index: queue_index as usize,
                backend,
            }),
        })
    }
}

fn is_software_device(name: &str, kind: ash::vk::PhysicalDeviceType) -> bool {
    kind == ash::vk::PhysicalDeviceType::CPU
        || ["SwiftShader", "lavapipe", "llvmpipe"]
            .iter()
            .any(|needle| name.contains(needle))
}

fn hardware_rank(kind: ash::vk::PhysicalDeviceType) -> u8 {
    match kind {
        ash::vk::PhysicalDeviceType::DISCRETE_GPU => 4,
        ash::vk::PhysicalDeviceType::INTEGRATED_GPU => 3,
        ash::vk::PhysicalDeviceType::VIRTUAL_GPU => 2,
        ash::vk::PhysicalDeviceType::OTHER => 1,
        _ => 0,
    }
}

fn choose_physical_device(
    devices: &[(String, ash::vk::PhysicalDeviceType)],
    require_swiftshader: bool,
    require_hardware: bool,
) -> Result<usize> {
    if devices.is_empty() {
        return Err(anyhow!("Vulkan 无可用物理设备"));
    }
    if require_swiftshader {
        return devices
            .iter()
            .position(|(name, _)| name.contains("SwiftShader"))
            .ok_or_else(|| anyhow!("请求了 SwiftShader，但 Vulkan 未提供 SwiftShader device"));
    }
    let hardware = devices
        .iter()
        .enumerate()
        .filter(|(_, (name, kind))| !is_software_device(name, *kind))
        .max_by_key(|(_, (_, kind))| hardware_rank(*kind))
        .map(|(index, _)| index);
    if require_hardware {
        return hardware.ok_or_else(|| anyhow!("请求了硬件 Vulkan，但 Vulkan 未提供硬件 device"));
    }
    hardware
        .or_else(|| {
            devices
                .iter()
                .position(|(name, kind)| is_software_device(name, *kind))
        })
        .ok_or_else(|| anyhow!("Vulkan 无可用物理设备"))
}

#[derive(Debug)]
pub struct AngleVkImageMeta {
    pub format: u32,
    pub mip_levels: u32,
    pub usage: u32,
    pub tiling: u32,
    pub initial_layout: u32,
}

impl super::angle::AngleVulkanImage {
    pub fn meta(&self) -> Result<AngleVkImageMeta> {
        let info = unsafe {
            (self.create_info.as_ptr() as *const ash::vk::ImageCreateInfo)
                .as_ref()
                .ok_or_else(|| anyhow!("VkImageCreateInfo 指针为空"))?
        };
        if info.s_type != ash::vk::StructureType::IMAGE_CREATE_INFO {
            return Err(anyhow!(
                "ANGLE 写回的 create info sType 异常（{:?}）——缓冲区布局不匹配",
                info.s_type
            ));
        }
        Ok(AngleVkImageMeta {
            format: info.format.as_raw() as u32,
            mip_levels: info.mip_levels,
            usage: info.usage.as_raw(),
            tiling: info.tiling.as_raw() as u32,
            initial_layout: info.initial_layout.as_raw() as u32,
        })
    }
}

pub fn import_stream_texture(
    skia: &mut skia_safe::gpu::DirectContext,
    native: crate::gpu::NativeTexture,
    width: u32,
    height: u32,
    queue_family: u32,
) -> Result<skia_safe::Image> {
    use skia_safe::gpu::{
        SurfaceOrigin, backend_textures, ganesh::vk::vk_types::ImageInfo as SkVkImageInfo, images,
    };

    let exported = super::angle::export_vulkan_image(native.raw() as u32)
        .ok_or_else(|| anyhow!("ANGLE 导出 VkImage 失败（扩展缺失或纹理无效）"))?;
    let meta = exported.meta()?;
    let layout_raw = if meta.initial_layout == ash::vk::ImageLayout::UNDEFINED.as_raw() as u32 {
        ash::vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL.as_raw() as u32
    } else {
        meta.initial_layout
    };
    let mut info = unsafe {
        SkVkImageInfo::new(
            exported.image as vk::Image,
            vk::Alloc::default(),
            std::mem::transmute::<u32, vk::ImageTiling>(meta.tiling),
            std::mem::transmute::<u32, vk::ImageLayout>(layout_raw),
            std::mem::transmute::<u32, vk::Format>(meta.format),
            meta.mip_levels,
            Some(queue_family),
            None,
            None,
            None,
        )
    };
    info.image_usage_flags = meta.usage;

    let backend_tex = unsafe {
        backend_textures::make_vk((width as i32, height as i32), &info, "gpu-stream-output")
    };
    images::borrow_texture_from(
        skia,
        &backend_tex,
        SurfaceOrigin::BottomLeft,
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Premul,
        None,
    )
    .ok_or_else(|| anyhow!("borrow_texture_from 失败（Vulkan backend texture）"))
}

#[cfg(test)]
mod device_selection_tests {
    use super::choose_physical_device;
    use ash::vk::PhysicalDeviceType;

    fn devices() -> Vec<(String, PhysicalDeviceType)> {
        vec![
            ("SwiftShader Device".into(), PhysicalDeviceType::CPU),
            (
                "AMD Radeon 610M (RADV)".into(),
                PhysicalDeviceType::INTEGRATED_GPU,
            ),
            ("Radeon RX Test".into(), PhysicalDeviceType::DISCRETE_GPU),
        ]
    }

    #[test]
    fn default_prefers_discrete_hardware_over_swiftshader() {
        let selected = choose_physical_device(&devices(), false, false).unwrap();
        assert_eq!(selected, 2);
    }

    #[test]
    fn swiftshader_flag_selects_software_device() {
        let selected = choose_physical_device(&devices(), true, false).unwrap();
        assert_eq!(selected, 0);
    }

    #[test]
    fn hardware_request_does_not_silently_select_software() {
        let software_only = vec![("SwiftShader Device".into(), PhysicalDeviceType::CPU)];
        let error = choose_physical_device(&software_only, false, true).unwrap_err();
        assert!(error.to_string().contains("未提供硬件 device"));
    }
}
