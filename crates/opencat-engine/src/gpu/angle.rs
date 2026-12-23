
use std::ffi::{CString, c_char, c_void};
use std::sync::{Mutex, OnceLock};

use anyhow::{Result, anyhow};

static SESSION_INIT_LOCK: Mutex<()> = Mutex::new(());

type Display = *const c_void;
type Config = *const c_void;
type Context = *const c_void;
type Surface = *const c_void;

static SESSION_ALIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

const EGL_NONE: i32 = 0x3038;
const EGL_VULKAN_INSTANCE_ANGLE: i32 = 0x34A9;
const EGL_VULKAN_PHYSICAL_DEVICE_ANGLE: i32 = 0x34AB;
const EGL_VULKAN_DEVICE_ANGLE: i32 = 0x34AC;
const EGL_VULKAN_QUEUE_ANGLE: i32 = 0x34AF;
const EGL_VULKAN_QUEUE_FAMILY_INDEX_ANGLE: i32 = 0x34D0;
const EGL_VULKAN_GET_INSTANCE_PROC_ADDR: i32 = 0x34D1;
const EGL_PLATFORM_ANGLE_ANGLE: u32 = 0x3202;
const EGL_PLATFORM_ANGLE_TYPE_ANGLE: i32 = 0x3203;
#[cfg(not(target_os = "macos"))]
const EGL_PLATFORM_ANGLE_DEVICE_TYPE_ANGLE: i32 = 0x3209;
#[cfg(not(target_os = "macos"))]
const EGL_PLATFORM_ANGLE_DEVICE_TYPE_HARDWARE_ANGLE: i32 = 0x320A;
#[cfg(not(target_os = "macos"))]
const EGL_PLATFORM_ANGLE_TYPE_VULKAN_ANGLE: i32 = 0x3450;
const EGL_PLATFORM_ANGLE_TYPE_METAL_ANGLE: i32 = 0x3489;
// `EGL_ANGLE_metal_texture_client_buffer`：eglCreateImageKHR 的 target，
// 把 id<MTLTexture> 包成 EGLImage（ANGLE Metal backend）。
const EGL_METAL_TEXTURE_ANGLE: u32 = 0x34A7;
#[cfg(not(target_os = "macos"))]
const EGL_PLATFORM_ANGLE_DEVICE_TYPE_SWIFTSHADER_ANGLE: i32 = 0x3487;
const EGL_SURFACE_TYPE: i32 = 0x3033;
const EGL_PBUFFER_BIT: i32 = 0x0001;
const EGL_RENDERABLE_TYPE: i32 = 0x3040;
const EGL_OPENGL_ES3_BIT: i32 = 0x0040;
const EGL_RED_SIZE: i32 = 0x3024;
const EGL_GREEN_SIZE: i32 = 0x3023;
const EGL_BLUE_SIZE: i32 = 0x3022;
const EGL_CONTEXT_MAJOR_VERSION: i32 = 0x3098;
const EGL_CONTEXT_MINOR_VERSION: i32 = 0x30FB;
const EGL_WIDTH: i32 = 0x3057;
const EGL_HEIGHT: i32 = 0x3056;
const EGL_DRAW: i32 = 0x3059;
const EGL_READ: i32 = 0x305A;
const EGL_DEVICE_EXT: i32 = 0x322C;

struct Egl {
    get_proc: unsafe extern "system" fn(*const c_char) -> *const c_void,
    get_platform_display: unsafe extern "system" fn(u32, *mut c_void, *const i32) -> Display,
    initialize: unsafe extern "system" fn(Display, *mut i32, *mut i32) -> u32,
    query_display_attrib: Option<unsafe extern "system" fn(Display, i32, *mut c_void) -> u32>,
    query_device_attrib: Option<unsafe extern "system" fn(*mut c_void, i32, *mut c_void) -> u32>,
    choose_config:
        unsafe extern "system" fn(Display, *const i32, *mut Config, i32, *mut i32) -> u32,
    create_context: unsafe extern "system" fn(Display, Config, Context, *const i32) -> Context,
    create_pbuffer_surface: unsafe extern "system" fn(Display, Config, *const i32) -> Surface,
    make_current: unsafe extern "system" fn(Display, Surface, Surface, Context) -> u32,
    get_error: unsafe extern "system" fn() -> i32,
    destroy_surface: unsafe extern "system" fn(Display, Surface) -> u32,
    destroy_context: unsafe extern "system" fn(Display, Context) -> u32,
    terminate: unsafe extern "system" fn(Display) -> u32,
    release_thread: unsafe extern "system" fn() -> u32,
    get_current_display: unsafe extern "system" fn() -> Display,
    get_current_surface: unsafe extern "system" fn(i32) -> Surface,
    get_current_context: unsafe extern "system" fn() -> Context,
    destroy_image: unsafe extern "system" fn(Display, *mut c_void) -> u32,
    device: AngleDevice,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AngleDevice {
    #[cfg(not(target_os = "macos"))]
    VulkanHardware,
    #[cfg(not(target_os = "macos"))]
    VulkanSwiftShader,
    #[cfg(target_os = "macos")]
    Metal,
}

static EGL: OnceLock<std::result::Result<Egl, String>> = OnceLock::new();

fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .map(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

pub(crate) fn swiftshader_requested() -> bool {
    env_flag("OC_ANGLE_SWIFTSHADER")
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn hardware_requested() -> bool {
    env_flag("OC_ANGLE_GPU") && !swiftshader_requested()
}

fn egl() -> Result<&'static Egl> {
    EGL.get_or_init(load_egl)
        .as_ref()
        .map_err(|e| anyhow!("{e}"))
}

fn load_dynamic_angle(
    dir: &std::path::Path,
) -> std::result::Result<
    (
        unsafe extern "system" fn(*const c_char) -> *const c_void,
        usize,
    ),
    String,
> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::LibraryLoader::{
            GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
        };
        let path = dir.join("libEGL.dll");
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let module = unsafe {
            LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                LOAD_WITH_ALTERED_SEARCH_PATH,
            )
        };
        if module.is_null() {
            return Err(format!("angle: failed to load {}", path.display()));
        }
        let sym = unsafe { GetProcAddress(module, c"eglGetProcAddress".as_ptr().cast()) }
            .ok_or_else(|| format!("angle: eglGetProcAddress missing in {}", path.display()))?;
        let get_proc = unsafe {
            std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "system" fn(*const c_char) -> *const c_void,
            >(sym)
        };
        Ok((get_proc, module as usize))
    }
    #[cfg(unix)]
    {
        let lib = if cfg!(target_os = "macos") {
            "libEGL.dylib"
        } else {
            "libEGL.so"
        };
        let path = dir.join(lib);
        let cpath = CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(|_| format!("angle: bad path {}", path.display()))?;
        let module = unsafe { libc::dlopen(cpath.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if module.is_null() {
            let err = unsafe {
                let p = libc::dlerror();
                if p.is_null() {
                    "unknown".to_string()
                } else {
                    std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
                }
            };
            return Err(format!("angle: failed to load {}: {err}", path.display()));
        }
        let sym = unsafe { libc::dlsym(module, c"eglGetProcAddress".as_ptr()) };
        if sym.is_null() {
            return Err(format!(
                "angle: eglGetProcAddress missing in {}",
                path.display()
            ));
        }
        let get_proc = unsafe {
            std::mem::transmute::<
                *mut c_void,
                unsafe extern "system" fn(*const c_char) -> *const c_void,
            >(sym)
        };
        Ok((get_proc, module as usize))
    }
}

#[cfg(target_os = "macos")]
fn angle_dir_has_libs(dir: &std::path::Path) -> bool {
    dir.join("libEGL.dylib").is_file() && dir.join("libGLESv2.dylib").is_file()
}

#[cfg(target_os = "macos")]
fn angle_libs_in_chrome_app(app: &std::path::Path) -> Option<std::path::PathBuf> {
    let Ok(frameworks) = std::fs::read_dir(app.join("Contents/Frameworks")) else {
        return None;
    };
    for fw in frameworks.filter_map(|e| e.ok()).map(|e| e.path()) {
        if !fw.is_dir() {
            continue;
        }
        let direct = fw.join("Libraries");
        if angle_dir_has_libs(&direct) {
            return Some(direct);
        }
        let Ok(versions) = std::fs::read_dir(fw.join("Versions")) else {
            continue;
        };
        for v in versions.filter_map(|e| e.ok()).map(|e| e.path()) {
            let libs = v.join("Libraries");
            if angle_dir_has_libs(&libs) {
                return Some(libs);
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn discover_angle_dir() -> Option<std::path::PathBuf> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.to_path_buf());
        candidates.push(dir.join("angle"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("angle"));
        candidates.push(cwd.join("tools/angle-mac"));
    }
    if let Some(found) = candidates.into_iter().find(|c| angle_dir_has_libs(c)) {
        return Some(found);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let cache = std::path::Path::new(&home).join("Library/Caches/ms-playwright");
        if let Ok(entries) = std::fs::read_dir(&cache) {
            let mut builds: Vec<std::path::PathBuf> = entries
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && p.file_name()
                            .map(|n| n.to_string_lossy().starts_with("chromium"))
                            .unwrap_or(false)
                })
                .collect();
            builds.sort();
            builds.reverse();
            for build in builds {
                let Ok(platforms) = std::fs::read_dir(&build) else {
                    continue;
                };
                let mut subs: Vec<std::path::PathBuf> = platforms
                    .filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                subs.sort();
                subs.reverse();
                for sub in subs {
                    if angle_dir_has_libs(&sub) {
                        return Some(sub);
                    }
                    let Ok(inner) = std::fs::read_dir(&sub) else {
                        continue;
                    };
                    for e in inner.filter_map(|e| e.ok()).map(|e| e.path()) {
                        if e.is_dir()
                            && let Some(libs) = angle_libs_in_chrome_app(&e)
                        {
                            return Some(libs);
                        }
                    }
                }
            }
        }
    }
    angle_libs_in_chrome_app(std::path::Path::new("/Applications/Google Chrome.app"))
}

fn load_egl() -> std::result::Result<Egl, String> {
    /// 取 `eglQueryDisplayAttrib`（EGL 1.5 核心函数）。
    ///
    /// ANGLE 的 `EGL_ANGLE_device_vulkan` 用它取 Vulkan 句柄；部分构建
    /// 只导出 `eglQueryDisplayAttribKHR` 别名。两个都取不到时返回
    /// `None`——此时拿不到 ANGLE 的 Vulkan 句柄（但 ANGLE 本身仍可用）。
    unsafe fn resolve_opt_query_display_attrib(
        get_proc: unsafe extern "system" fn(*const c_char) -> *const c_void,
    ) -> Option<unsafe extern "system" fn(Display, i32, *mut c_void) -> u32> {
        let core = unsafe { get_proc(c"eglQueryDisplayAttrib".as_ptr().cast()) };
        let khr = unsafe { get_proc(c"eglQueryDisplayAttribKHR".as_ptr().cast()) };
        let sym = if core.is_null() { khr } else { core };
        if sym.is_null() {
            return None;
        }
        Some(unsafe {
            std::mem::transmute::<
                *const c_void,
                unsafe extern "system" fn(Display, i32, *mut c_void) -> u32,
            >(sym)
        })
    }
    #[cfg(target_os = "windows")]
    unsafe fn resolve_module_sym(module: usize, name: &str) -> Option<*const c_void> {
        if module == 0 {
            return None;
        }
        let cname: Vec<u8> = name.bytes().chain(std::iter::once(0)).collect();
        let p = windows_sys::Win32::System::LibraryLoader::GetProcAddress(
            module as *mut _,
            cname.as_ptr(),
        );
        if p.is_none() {
            None
        } else {
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                *const c_void,
            >(p.unwrap()))
        }
    }
    #[cfg(unix)]
    unsafe fn module_dlsym(module: usize, name: &str) -> Option<*const c_void> {
        if module == 0 {
            return None;
        }
        let cname = std::ffi::CString::new(name).ok()?;
        let p = unsafe { libc::dlsym(module as *mut c_void, cname.as_ptr()) };
        if p.is_null() {
            None
        } else {
            Some(p)
        }
    }
    let get_proc: unsafe extern "system" fn(*const c_char) -> *const c_void;
    let module: usize;
    let device;
    let dir: Option<std::path::PathBuf> = match std::env::var_os("OC_ANGLE_DIR") {
        Some(dir) => Some(std::path::PathBuf::from(dir)),
        None => {
            #[cfg(target_os = "macos")]
            {
                discover_angle_dir()
            }
            #[cfg(not(target_os = "macos"))]
            {
                None
            }
        }
    };
    match dir {
        Some(dir) => {
            let (gp, m) = load_dynamic_angle(&dir)?;
            get_proc = gp;
            module = m;
            #[cfg(target_os = "macos")]
            {
                device = AngleDevice::Metal;
            }
            #[cfg(not(target_os = "macos"))]
            {
                device = if swiftshader_requested() {
                    AngleDevice::VulkanSwiftShader
                } else {
                    AngleDevice::VulkanHardware
                };
            }
        }
        None => {
            return Err(
                "angle: 须设 OC_ANGLE_DIR 指向含 libEGL/libGLESv2/vk_swiftshader 的目录"
                    .to_string(),
            );
        }
    }
    macro_rules! resolve {
        ($name:literal, $t:ty) => {{
            let p = unsafe { get_proc(concat!($name, "\0").as_ptr().cast()) };
            if p.is_null() {
                return Err(format!("angle: {} unresolved", $name));
            }
            unsafe { std::mem::transmute::<*const c_void, $t>(p) }
        }};
    }
    #[cfg(unix)]
    let query_display_attrib =
        unsafe { resolve_opt_query_display_attrib(get_proc) }.or_else(|| {
            unsafe { module_dlsym(module, "eglQueryDisplayAttribEXT") }.map(|p| unsafe {
                std::mem::transmute::<
                    *const c_void,
                    unsafe extern "system" fn(Display, i32, *mut c_void) -> u32,
                >(p)
            })
        });
    #[cfg(unix)]
    let query_device_attrib =
        unsafe { module_dlsym(module, "eglQueryDeviceAttribEXT") }.map(|p| unsafe {
            std::mem::transmute::<
                *const c_void,
                unsafe extern "system" fn(*mut c_void, i32, *mut c_void) -> u32,
            >(p)
        });
    #[cfg(target_os = "windows")]
    let query_display_attrib = unsafe {
        let core = get_proc(c"eglQueryDisplayAttrib".as_ptr().cast());
        let khr = get_proc(c"eglQueryDisplayAttribKHR".as_ptr().cast());
        let sym = if core.is_null() { khr } else { core };
        if sym.is_null() {
            resolve_module_sym(module, "eglQueryDisplayAttribEXT")
        } else {
            Some(sym)
        }
    }
    .map(|p| unsafe {
        std::mem::transmute::<
            *const c_void,
            unsafe extern "system" fn(Display, i32, *mut c_void) -> u32,
        >(p)
    });
    #[cfg(target_os = "windows")]
    let query_device_attrib =
        unsafe { resolve_module_sym(module, "eglQueryDeviceAttribEXT") }.map(|p| unsafe {
            std::mem::transmute::<
                *const c_void,
                unsafe extern "system" fn(*mut c_void, i32, *mut c_void) -> u32,
            >(p)
        });
    Ok(Egl {
        get_proc,
        get_platform_display: resolve!(
            "eglGetPlatformDisplayEXT",
            unsafe extern "system" fn(u32, *mut c_void, *const i32) -> Display
        ),
        initialize: resolve!(
            "eglInitialize",
            unsafe extern "system" fn(Display, *mut i32, *mut i32) -> u32
        ),
        query_display_attrib,
        query_device_attrib,
        choose_config: resolve!(
            "eglChooseConfig",
            unsafe extern "system" fn(Display, *const i32, *mut Config, i32, *mut i32) -> u32
        ),
        create_context: resolve!(
            "eglCreateContext",
            unsafe extern "system" fn(Display, Config, Context, *const i32) -> Context
        ),
        create_pbuffer_surface: resolve!(
            "eglCreatePbufferSurface",
            unsafe extern "system" fn(Display, Config, *const i32) -> Surface
        ),
        make_current: resolve!(
            "eglMakeCurrent",
            unsafe extern "system" fn(Display, Surface, Surface, Context) -> u32
        ),
        get_error: resolve!("eglGetError", unsafe extern "system" fn() -> i32),
        destroy_surface: resolve!(
            "eglDestroySurface",
            unsafe extern "system" fn(Display, Surface) -> u32
        ),
        destroy_context: resolve!(
            "eglDestroyContext",
            unsafe extern "system" fn(Display, Context) -> u32
        ),
        terminate: resolve!("eglTerminate", unsafe extern "system" fn(Display) -> u32),
        release_thread: resolve!("eglReleaseThread", unsafe extern "system" fn() -> u32),
        get_current_display: resolve!(
            "eglGetCurrentDisplay",
            unsafe extern "system" fn() -> Display
        ),
        get_current_surface: resolve!(
            "eglGetCurrentSurface",
            unsafe extern "system" fn(i32) -> Surface
        ),
        get_current_context: resolve!(
            "eglGetCurrentContext",
            unsafe extern "system" fn() -> Context
        ),
        destroy_image: resolve!(
            "eglDestroyImageKHR",
            unsafe extern "system" fn(Display, *mut c_void) -> u32
        ),
        device,
    })
}

pub struct AngleContext {
    display: Display,
    context: Context,
    surface: Surface,
}

pub struct AngleVulkanHandles {
    pub instance: *mut std::ffi::c_void,
    pub physical_device: *mut std::ffi::c_void,
    pub device: *mut std::ffi::c_void,
    pub queue: *mut std::ffi::c_void,
    pub queue_family_index: u32,
    pub get_instance_proc_addr: *mut std::ffi::c_void,
}

impl AngleContext {
    pub fn offscreen() -> Result<Self> {
        let _init_guard = SESSION_INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let egl = egl()?;
        #[cfg(target_os = "macos")]
        let device = egl.device;
        #[cfg(not(target_os = "macos"))]
        let device = if hardware_requested() {
            AngleDevice::VulkanHardware
        } else {
            egl.device
        };
        let attribs: Vec<i32> = match device {
            #[cfg(not(target_os = "macos"))]
            AngleDevice::VulkanHardware => vec![
                EGL_PLATFORM_ANGLE_TYPE_ANGLE,
                EGL_PLATFORM_ANGLE_TYPE_VULKAN_ANGLE,
                EGL_PLATFORM_ANGLE_DEVICE_TYPE_ANGLE,
                EGL_PLATFORM_ANGLE_DEVICE_TYPE_HARDWARE_ANGLE,
                EGL_NONE,
            ],
            #[cfg(not(target_os = "macos"))]
            AngleDevice::VulkanSwiftShader => vec![
                EGL_PLATFORM_ANGLE_TYPE_ANGLE,
                EGL_PLATFORM_ANGLE_TYPE_VULKAN_ANGLE,
                EGL_PLATFORM_ANGLE_DEVICE_TYPE_ANGLE,
                EGL_PLATFORM_ANGLE_DEVICE_TYPE_SWIFTSHADER_ANGLE,
                EGL_NONE,
            ],
            #[cfg(target_os = "macos")]
            AngleDevice::Metal => vec![
                EGL_PLATFORM_ANGLE_TYPE_ANGLE,
                EGL_PLATFORM_ANGLE_TYPE_METAL_ANGLE,
                EGL_NONE,
            ],
        };
        unsafe {
            let display = (egl.get_platform_display)(
                EGL_PLATFORM_ANGLE_ANGLE,
                std::ptr::null_mut(),
                attribs.as_ptr(),
            );
            if display.is_null() {
                return Err(anyhow!(
                    "angle: eglGetPlatformDisplayEXT failed ({:#x})",
                    (egl.get_error)()
                ));
            }
            let (mut major, mut minor) = (0, 0);
            if (egl.initialize)(display, &mut major, &mut minor) == 0 {
                return Err(anyhow!(
                    "angle: eglInitialize failed ({:#x})",
                    (egl.get_error)()
                ));
            }

            let config_attrs = [
                EGL_SURFACE_TYPE,
                EGL_PBUFFER_BIT,
                EGL_RENDERABLE_TYPE,
                EGL_OPENGL_ES3_BIT,
                EGL_RED_SIZE,
                8,
                EGL_GREEN_SIZE,
                8,
                EGL_BLUE_SIZE,
                8,
                EGL_NONE,
            ];
            let mut config: Config = std::ptr::null();
            let mut num_config = 0;
            if (egl.choose_config)(
                display,
                config_attrs.as_ptr(),
                &mut config,
                1,
                &mut num_config,
            ) == 0
                || num_config < 1
            {
                return Err(anyhow!(
                    "angle: no GLES3 RGBA8 pbuffer config ({:#x})",
                    (egl.get_error)()
                ));
            }

            let context_attrs = [
                EGL_CONTEXT_MAJOR_VERSION,
                3,
                EGL_CONTEXT_MINOR_VERSION,
                0,
                EGL_NONE,
            ];
            let context =
                (egl.create_context)(display, config, std::ptr::null(), context_attrs.as_ptr());
            if context.is_null() {
                return Err(anyhow!(
                    "angle: eglCreateContext failed ({:#x})",
                    (egl.get_error)()
                ));
            }

            let surface_attrs = [EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE];
            let surface = (egl.create_pbuffer_surface)(display, config, surface_attrs.as_ptr());
            if surface.is_null() {
                return Err(anyhow!(
                    "angle: eglCreatePbufferSurface failed ({:#x})",
                    (egl.get_error)()
                ));
            }
            let ctx = Self {
                display,
                context,
                surface,
            };
            ctx.make_current()?;
            SESSION_ALIVE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(ctx)
        }
    }

    pub fn make_current(&self) -> Result<()> {
        let egl = egl()?;
        unsafe {
            if (egl.make_current)(self.display, self.surface, self.surface, self.context) == 0 {
                return Err(anyhow!(
                    "angle: make_current failed ({:#x})",
                    (egl.get_error)()
                ));
            }
        }
        Ok(())
    }

    pub fn vulkan_handles(&self) -> Option<AngleVulkanHandles> {
        let egl = egl().ok()?;
        let query_device_attrib = egl.query_device_attrib?;
        unsafe {
            let mut dev_handle: u64 = 0;
            let query_display = egl.query_display_attrib?;
            if query_display(
                self.display,
                EGL_DEVICE_EXT,
                &mut dev_handle as *mut u64 as *mut c_void,
            ) == 0
            {
                return None;
            }
            let device = dev_handle as *mut c_void;
            let mut instance: u64 = 0;
            let mut physical_device: u64 = 0;
            let mut vk_device: u64 = 0;
            let mut queue: u64 = 0;
            let mut queue_family: u64 = 0;
            let mut gipa: u64 = 0;
            let ok = |attr: i32, out: *mut c_void| query_device_attrib(device, attr, out) != 0;
            let i = &mut instance as *mut u64 as *mut c_void;
            let p = &mut physical_device as *mut u64 as *mut c_void;
            let d = &mut vk_device as *mut u64 as *mut c_void;
            let q = &mut queue as *mut u64 as *mut c_void;
            let f = &mut queue_family as *mut u64 as *mut c_void;
            let g = &mut gipa as *mut u64 as *mut c_void;
            if !ok(EGL_VULKAN_GET_INSTANCE_PROC_ADDR, g)
                || !ok(EGL_VULKAN_INSTANCE_ANGLE, i)
                || !ok(EGL_VULKAN_PHYSICAL_DEVICE_ANGLE, p)
                || !ok(EGL_VULKAN_DEVICE_ANGLE, d)
                || !ok(EGL_VULKAN_QUEUE_ANGLE, q)
                || !ok(EGL_VULKAN_QUEUE_FAMILY_INDEX_ANGLE, f)
            {
                return None;
            }
            Some(AngleVulkanHandles {
                instance: instance as *mut c_void,
                physical_device: physical_device as *mut c_void,
                device: vk_device as *mut c_void,
                queue: queue as *mut c_void,
                queue_family_index: queue_family as u32,
                get_instance_proc_addr: gipa as *mut c_void,
            })
        }
    }
}

impl Drop for AngleContext {
    fn drop(&mut self) {
        let Ok(egl) = egl() else { return };
        let init_guard = SESSION_INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            (egl.make_current)(
                self.display,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            );
            (egl.destroy_surface)(self.display, self.surface);
            (egl.destroy_context)(self.display, self.context);
            if SESSION_ALIVE.fetch_sub(1, std::sync::atomic::Ordering::Relaxed) == 1 {
                (egl.terminate)(self.display);
            }
            (egl.release_thread)();
        }
        drop(init_guard);
    }
}

pub struct CurrentBinding {
    display: Display,
    draw: Surface,
    read: Surface,
    context: Context,
}

impl CurrentBinding {
    pub fn save() -> Option<Self> {
        let egl = egl().ok()?;
        unsafe {
            let context = (egl.get_current_context)();
            if context.is_null() {
                return None;
            }
            Some(Self {
                display: (egl.get_current_display)(),
                draw: (egl.get_current_surface)(EGL_DRAW),
                read: (egl.get_current_surface)(EGL_READ),
                context,
            })
        }
    }

    pub fn restore(self) -> Result<()> {
        let egl = egl()?;
        unsafe {
            if (egl.make_current)(self.display, self.draw, self.read, self.context) == 0 {
                return Err(anyhow!(
                    "angle: restore current failed ({:#x})",
                    (egl.get_error)()
                ));
            }
        }
        Ok(())
    }
}

pub fn load_proc(name: &str) -> *const c_void {
    let Ok(egl) = egl() else {
        return std::ptr::null();
    };
    let Ok(name) = CString::new(name) else {
        return std::ptr::null();
    };
    unsafe { (egl.get_proc)(name.as_ptr()) }
}

pub struct AngleVulkanImage {
    pub image: *mut std::ffi::c_void,
    pub create_info: [u64; 32],
}

pub fn export_vulkan_image(texture: u32) -> Option<AngleVulkanImage> {
    let egl = egl().ok()?;
    unsafe {
        let create_image = {
            let p = (egl.get_proc)(c"eglCreateImageKHR".as_ptr().cast());
            if p.is_null() {
                return None;
            }
            std::mem::transmute::<
                *const c_void,
                unsafe extern "system" fn(
                    Display,
                    Context,
                    u32,
                    *const c_void,
                    *const i32,
                ) -> *mut c_void,
            >(p)
        };
        let export_vk = {
            let p = (egl.get_proc)(c"eglExportVkImageANGLE".as_ptr().cast());
            if p.is_null() {
                return None;
            }
            std::mem::transmute::<
                *const c_void,
                unsafe extern "system" fn(Display, *mut c_void, *mut c_void, *mut c_void) -> i32,
            >(p)
        };
        let display = (egl.get_current_display)();
        let context = (egl.get_current_context)();
        if display.is_null() || context.is_null() {
            return None;
        }
        const EGL_GL_TEXTURE_2D_KHR: u32 = 0x30B1;
        let mut create_info = [0u64; 32];
        let image = create_image(
            display,
            context,
            EGL_GL_TEXTURE_2D_KHR,
            texture as *const c_void,
            [EGL_NONE].as_ptr(),
        );
        if image.is_null() {
            return None;
        }
        let mut out_image: u64 = 0;
        let ok = export_vk(
            display,
            image,
            &mut out_image as *mut u64 as *mut c_void,
            create_info.as_mut_ptr() as *mut c_void,
        );
        (egl.destroy_image)(display, image);
        if ok == 0 {
            return None;
        }
        Some(AngleVulkanImage {
            image: out_image as *mut c_void,
            create_info,
        })
    }
}

#[cfg(target_os = "macos")]
pub fn create_metal_image(texture_ptr: *const c_void) -> Option<*mut c_void> {
    let egl = egl().ok()?;
    unsafe {
        let p = (egl.get_proc)(c"eglCreateImageKHR".as_ptr().cast());
        if p.is_null() {
            return None;
        }
        let create_image: unsafe extern "system" fn(
            Display,
            Context,
            u32,
            *const c_void,
            *const i32,
        ) -> *mut c_void = std::mem::transmute(p);
        let display = (egl.get_current_display)();
        if display.is_null() {
            return None;
        }
        let image = create_image(
            display,
            std::ptr::null(),
            EGL_METAL_TEXTURE_ANGLE,
            texture_ptr.cast(),
            [EGL_NONE].as_ptr(),
        );
        if image.is_null() {
            return None;
        }
        Some(image)
    }
}

/// 销毁 create_metal_image 创建的 Metal 纹理 EGLImage。
///
/// # Safety
///
/// `image` 必须是 create_metal_image 返回的、尚未销毁的有效 EGLImage 指针；
/// 传入其它指针属于未定义行为。
#[cfg(target_os = "macos")]
pub unsafe fn destroy_metal_image(image: *mut c_void) {
    if let Ok(egl) = egl() {
        unsafe {
            (egl.destroy_image)((egl.get_current_display)(), image);
        }
    }
}

pub fn gl_info() -> Option<(String, String, String)> {
    let p = load_proc("glGetString");
    if p.is_null() {
        return None;
    }
    let get: unsafe extern "system" fn(u32) -> *const u8 = unsafe { std::mem::transmute(p) };
    let s = |name: u32| -> String {
        let ptr = unsafe { get(name) };
        if ptr.is_null() {
            return "?".to_string();
        }
        let bytes = unsafe { std::ffi::CStr::from_ptr(ptr.cast()) };
        bytes.to_string_lossy().into_owned()
    };
    const VENDOR: u32 = 0x1F00;
    const RENDERER: u32 = 0x1F01;
    const VERSION: u32 = 0x1F02;
    Some((s(VENDOR), s(RENDERER), s(VERSION)))
}
