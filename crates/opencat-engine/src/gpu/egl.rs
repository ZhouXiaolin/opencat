
use std::ffi::{CString, c_char, c_void};
use std::sync::OnceLock;

use anyhow::{Result, anyhow};
use khronos_egl as egl;

pub fn load_proc(name: &str) -> *const c_void {
    let Ok(cname) = CString::new(name) else {
        return std::ptr::null();
    };

    let libgl = libgl();
    if libgl != 0 {
        let sym = unsafe { libc::dlsym(libgl as *mut c_void, cname.as_ptr()) };
        if !sym.is_null() {
            return sym as *const c_void;
        }
    }

    if let Some(proc) = egl_proc_address(&cname) {
        let raw = proc as *const () as usize;
        if !matches!(raw, 0 | 1 | 2 | 3 | usize::MAX) {
            return proc;
        }
    }

    std::ptr::null()
}

static LIBGL: OnceLock<usize> = OnceLock::new();

fn libgl() -> usize {
    *LIBGL.get_or_init(|| {
        for soname in [b"libGL.so.1\0".as_ptr(), b"libGL.so\0".as_ptr()] {
            let handle =
                unsafe { libc::dlopen(soname as *const _, libc::RTLD_LAZY | libc::RTLD_GLOBAL) };
            if !handle.is_null() {
                return handle as usize;
            }
        }
        0
    })
}

static LIBXCB: OnceLock<usize> = OnceLock::new();

fn libxcb() -> usize {
    *LIBXCB.get_or_init(|| {
        let soname = b"libxcb.so.1\0".as_ptr();
        let handle =
            unsafe { libc::dlopen(soname as *const _, libc::RTLD_LAZY | libc::RTLD_GLOBAL) };
        if !handle.is_null() {
            return handle as usize;
        }
        0
    })
}

fn xcb_open() -> Option<(*mut c_void, i32)> {
    let h = libxcb();
    if h == 0 {
        return None;
    }
    let sym = unsafe { libc::dlsym(h as *mut c_void, b"xcb_connect\0".as_ptr() as *const _) };
    if sym.is_null() {
        return None;
    }
    let connect: unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void =
        unsafe { std::mem::transmute(sym) };
    let mut screen: i32 = -1;
    let conn = unsafe { connect(std::ptr::null(), &mut screen) };
    if conn.is_null() {
        return None;
    }
    let sym = unsafe {
        libc::dlsym(h as *mut c_void, b"xcb_connection_has_error\0".as_ptr() as *const _)
    };
    if !sym.is_null() {
        let has_err: unsafe extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(sym) };
        if unsafe { has_err(conn) } != 0 {
            xcb_close(conn);
            return None;
        }
    }
    Some((conn, screen))
}

fn xcb_close(conn: *mut c_void) {
    let h = libxcb();
    if h == 0 {
        return;
    }
    let sym = unsafe { libc::dlsym(h as *mut c_void, b"xcb_disconnect\0".as_ptr() as *const _) };
    if !sym.is_null() {
        let disconnect: unsafe extern "C" fn(*mut c_void) = unsafe { std::mem::transmute(sym) };
        unsafe { disconnect(conn) };
    }
}

static EGL: OnceLock<Option<egl::DynamicInstance<egl::EGL1_5>>> = OnceLock::new();

fn egl_proc_address(cname: &CString) -> Option<*const c_void> {
    let egl = EGL
        .get_or_init(|| unsafe { egl::DynamicInstance::<egl::EGL1_5>::load_required().ok() })
        .as_ref()?;
    egl.get_proc_address(cname.to_str().ok()?)
        .map(|p| p as *const () as *const c_void)
}

fn initialize_and_choose(
    egl: &egl::DynamicInstance<egl::EGL1_5>,
    display: egl::Display,
    attrs: &[egl::Int; 13],
) -> Result<Option<egl::Config>> {
    egl.initialize(display)
        .map_err(|e| anyhow!("eglInitialize failed: {e}"))?;
    egl.choose_first_config(display, attrs)
        .map_err(|e| anyhow!("eglChooseConfig failed: {e}"))
}

fn prefer_mesa_vendor() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        if std::env::var_os("WAYLAND_DISPLAY").is_none()
            && std::env::var_os("XDG_SESSION_TYPE").map(|v| v != *"wayland").unwrap_or(true)
        {
            return;
        }
        if std::env::var_os("__EGL_VENDOR_LIBRARY_FILENAMES").is_some() {
            return;
        }
        let mesa = "/usr/share/glvnd/egl_vendor.d/50_mesa.json";
        if !std::path::Path::new(mesa).is_file() {
            return;
        }
        let key = CString::new("__EGL_VENDOR_LIBRARY_FILENAMES").expect("ascii env key");
        let val = CString::new(mesa).expect("ascii env value");
        unsafe { libc::setenv(key.as_ptr(), val.as_ptr(), 1) };
    });
}

pub struct EglContext {
    display: egl::Display,
    _config: egl::Config,
    context: egl::Context,
    surface: egl::Surface,
    _egl: egl::DynamicInstance<egl::EGL1_5>,
    x11_conn: *mut c_void,
}

unsafe impl Send for EglContext {}

impl EglContext {
    pub fn from_window(x11_display: *mut c_void, x11_window: u64) -> Result<Self> {
        if x11_display.is_null() {
            return Err(anyhow!("X11 display handle is null"));
        }
        if x11_window == 0 {
            return Err(anyhow!("X11 window id is zero"));
        }

        let egl = unsafe { egl::DynamicInstance::<egl::EGL1_5>::load_required() }
            .map_err(|e| anyhow!("failed to load libEGL.so.1: {e}"))?;
        prefer_mesa_vendor();

        egl.bind_api(egl::OPENGL_API)
            .map_err(|e| anyhow!("eglBindAPI(OPENGL) failed: {e}"))?;

        const PLATFORM_X11: egl::Enum = 0x31DC; // EGL_PLATFORM_X11_EXT
        let display = unsafe {
            egl.get_platform_display(PLATFORM_X11, x11_display as egl::NativeDisplayType, &[egl::NONE as egl::Attrib])
        }
        .map_err(|e| anyhow!("eglGetPlatformDisplay(X11) failed: {e}"))?;
        let (_major, _minor) = egl
            .initialize(display)
            .map_err(|e| anyhow!("eglInitialize failed: {e}"))?;

        let config_attrs: [egl::Int; 13] = [
            egl::SURFACE_TYPE,
            egl::WINDOW_BIT,
            egl::RENDERABLE_TYPE,
            egl::OPENGL_BIT,
            egl::RED_SIZE,
            8,
            egl::GREEN_SIZE,
            8,
            egl::BLUE_SIZE,
            8,
            egl::ALPHA_SIZE,
            8,
            egl::NONE,
        ];
        let config = egl
            .choose_first_config(display, &config_attrs)
            .map_err(|e| anyhow!("eglChooseConfig failed: {e}"))?
            .ok_or_else(|| anyhow!("no matching EGL config (need RGBA8 + OPENGL_BIT)"))?;

        let context_attrs: [egl::Int; 7] = [
            egl::CONTEXT_MAJOR_VERSION,
            4,
            egl::CONTEXT_MINOR_VERSION,
            6,
            egl::CONTEXT_OPENGL_PROFILE_MASK,
            egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
            egl::NONE,
        ];
        let context = egl
            .create_context(display, config, None, &context_attrs)
            .map_err(|e| anyhow!("eglCreateContext failed: {e}"))?;

        let surface = unsafe {
            egl.create_window_surface(display, config, x11_window as egl::NativeWindowType, None)
                .map_err(|e| anyhow!("eglCreateWindowSurface failed: {e}"))?
        };

        egl.make_current(display, Some(surface), Some(surface), Some(context))
            .map_err(|e| anyhow!("eglMakeCurrent failed: {e}"))?;

        Ok(Self {
            display,
            _config: config,
            context,
            surface,
            _egl: egl,
            x11_conn: std::ptr::null_mut(),
        })
    }

    pub fn make_current(&self) -> Result<()> {
        self._egl
            .make_current(
                self.display,
                Some(self.surface),
                Some(self.surface),
                Some(self.context),
            )
            .map_err(|e| anyhow!("eglMakeCurrent failed for Linux render target: {e}"))
    }

    pub fn get_current_context() -> Option<(egl::Display, egl::Surface, egl::Surface, egl::Context)>
    {
        let egl = EGL
            .get_or_init(|| unsafe { egl::DynamicInstance::<egl::EGL1_5>::load_required().ok() })
            .as_ref()?;
        let display = egl.get_current_display()?;
        let draw = egl.get_current_surface(egl::DRAW)?;
        let read = egl.get_current_surface(egl::READ)?;
        let context = egl.get_current_context()?;
        Some((display, draw, read, context))
    }

    pub fn make_current_raw(
        display: egl::Display,
        draw: egl::Surface,
        read: egl::Surface,
        context: egl::Context,
    ) -> Result<()> {
        let egl = EGL
            .get_or_init(|| unsafe { egl::DynamicInstance::<egl::EGL1_5>::load_required().ok() })
            .as_ref()
            .ok_or_else(|| anyhow!("failed to load libEGL.so.1 (context restore)"))?;
        egl.make_current(display, Some(draw), Some(read), Some(context))
            .map_err(|e| anyhow!("eglMakeCurrent failed (context restore): {e}"))
    }

    pub fn swap_buffers(&self) -> Result<()> {
        self._egl
            .swap_buffers(self.display, self.surface)
            .map_err(|e| anyhow!("eglSwapBuffers failed: {e}"))
    }

    pub fn offscreen() -> Result<Self> {
        let egl = unsafe { egl::DynamicInstance::<egl::EGL1_5>::load_required() }
            .map_err(|e| anyhow!("failed to load libEGL.so.1: {e}"))?;
        prefer_mesa_vendor();

        egl.bind_api(egl::OPENGL_API)
            .map_err(|e| anyhow!("eglBindAPI(OPENGL) failed: {e}"))?;

        let config_attrs: [egl::Int; 13] = [
            egl::SURFACE_TYPE,
            egl::PBUFFER_BIT,
            egl::RENDERABLE_TYPE,
            egl::OPENGL_BIT,
            egl::RED_SIZE,
            8,
            egl::GREEN_SIZE,
            8,
            egl::BLUE_SIZE,
            8,
            egl::ALPHA_SIZE,
            8,
            egl::NONE,
        ];

        const PLATFORM_XCB: egl::Enum = 0x31DC; // EGL_PLATFORM_XCB_EXT（与 X11_EXT 同值）
        const PLATFORM_XCB_SCREEN: egl::Attrib = 0x31DE; // EGL_PLATFORM_XCB_SCREEN_EXT
        let (display, x11_conn, config) = 'open: {
            if let Some((c, screen)) = xcb_open() {
                let d = unsafe {
                    egl.get_platform_display(
                        PLATFORM_XCB,
                        c as egl::NativeDisplayType,
                        &[PLATFORM_XCB_SCREEN, screen as egl::Attrib, egl::NONE as egl::Attrib],
                    )
                }
                .ok();
                if let Some(d) = d {
                    if let Some(cfg) = initialize_and_choose(&egl, d, &config_attrs)? {
                        break 'open (d, c, cfg);
                    }
                    let _ = egl.terminate(d);
                }
                xcb_close(c);
            }
            let d = unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }
                .ok_or_else(|| anyhow!("eglGetDisplay(EGL_DEFAULT_DISPLAY) returned EGL_NO_DISPLAY"))?;
            let c = initialize_and_choose(&egl, d, &config_attrs)?
                .ok_or_else(|| anyhow!("no matching EGL config (need RGBA8 pbuffer + OPENGL_BIT)"))?;
            (d, std::ptr::null_mut(), c)
        };

        let context_attrs: [egl::Int; 7] = [
            egl::CONTEXT_MAJOR_VERSION,
            4,
            egl::CONTEXT_MINOR_VERSION,
            6,
            egl::CONTEXT_OPENGL_PROFILE_MASK,
            egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
            egl::NONE,
        ];
        let context = egl
            .create_context(display, config, None, &context_attrs)
            .map_err(|e| anyhow!("eglCreateContext failed: {e}"))?;

        let surface = egl
            .create_pbuffer_surface(display, config, &[egl::WIDTH, 1, egl::HEIGHT, 1, egl::NONE])
            .map_err(|e| anyhow!("eglCreatePbufferSurface failed: {e}"))?;

        egl.make_current(display, Some(surface), Some(surface), Some(context))
            .map_err(|e| anyhow!("eglMakeCurrent failed: {e}"))?;

        Ok(Self {
            display,
            _config: config,
            context,
            surface,
            _egl: egl,
            x11_conn,
        })
    }
}

impl Drop for EglContext {
    fn drop(&mut self) {
        let _ = self._egl.make_current(self.display, None, None, None);
        let _ = self._egl.destroy_context(self.display, self.context);
        let _ = self._egl.destroy_surface(self.display, self.surface);
        let _ = self._egl.terminate(self.display);
        if !self.x11_conn.is_null() {
            xcb_close(self.x11_conn);
        }
    }
}
