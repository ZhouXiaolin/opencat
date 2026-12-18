
use std::ffi::{CString, c_void};

use anyhow::{Result, anyhow};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE, HWND},
    Graphics::{
        Gdi::{GetDC, HDC, ReleaseDC},
        OpenGL::{
            ChoosePixelFormat, HGLRC, PFD_DOUBLEBUFFER, PFD_DRAW_TO_WINDOW, PFD_MAIN_PLANE,
            PFD_SUPPORT_OPENGL, PFD_TYPE_RGBA, PIXELFORMATDESCRIPTOR, SetPixelFormat, SwapBuffers,
            wglCreateContext, wglDeleteContext, wglGetCurrentContext, wglGetCurrentDC,
            wglGetProcAddress, wglMakeCurrent,
        },
    },
    System::LibraryLoader::{GetProcAddress, LoadLibraryA},
};

pub struct WglContext {
    hwnd: HWND,
    hdc: HDC,
    glrc: HGLRC,
    opengl32: HMODULE,
}

impl WglContext {
    pub unsafe fn from_window(hwnd: *mut c_void) -> Result<Self> {
        unsafe { Self::create_on_hwnd(hwnd as HWND) }
    }

    unsafe fn create_on_hwnd(hwnd: HWND) -> Result<Self> {
        if hwnd.is_null() {
            return Err(anyhow!("Win32 window handle is null"));
        }

        let hdc = unsafe { GetDC(hwnd) };
        if hdc.is_null() {
            return Err(anyhow!("GetDC returned null for Win32 window"));
        }

        let pixel_format_descriptor = PIXELFORMATDESCRIPTOR {
            nSize: std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as u16,
            nVersion: 1,
            dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
            iPixelType: PFD_TYPE_RGBA,
            cColorBits: 32,
            cAlphaBits: 8,
            cDepthBits: 24,
            cStencilBits: 8,
            iLayerType: PFD_MAIN_PLANE as u8,
            ..Default::default()
        };

        let pixel_format = unsafe { ChoosePixelFormat(hdc, &pixel_format_descriptor) };
        if pixel_format == 0 {
            unsafe { ReleaseDC(hwnd, hdc) };
            return Err(anyhow!("ChoosePixelFormat failed for Win32 OpenGL window"));
        }

        if unsafe { SetPixelFormat(hdc, pixel_format, &pixel_format_descriptor) } == 0 {
            unsafe { ReleaseDC(hwnd, hdc) };
            return Err(anyhow!("SetPixelFormat failed for Win32 OpenGL window"));
        }

        let glrc = unsafe { wglCreateContext(hdc) };
        if glrc.is_null() {
            unsafe { ReleaseDC(hwnd, hdc) };
            return Err(anyhow!("wglCreateContext failed for Win32 window"));
        }

        if unsafe { wglMakeCurrent(hdc, glrc) } == 0 {
            unsafe {
                wglDeleteContext(glrc);
                ReleaseDC(hwnd, hdc);
            }
            return Err(anyhow!(
                "wglMakeCurrent failed while creating Win32 context"
            ));
        }

        let opengl32 = unsafe { LoadLibraryA(c"opengl32.dll".as_ptr() as *const u8) };
        if opengl32.is_null() {
            unsafe {
                wglMakeCurrent(hdc, std::ptr::null_mut());
                wglDeleteContext(glrc);
                ReleaseDC(hwnd, hdc);
            }
            return Err(anyhow!("LoadLibraryA(opengl32.dll) failed"));
        }

        Ok(Self {
            hwnd,
            hdc,
            glrc,
            opengl32,
        })
    }

    pub fn make_current(&self) -> Result<()> {
        if unsafe { wglMakeCurrent(self.hdc, self.glrc) } == 0 {
            return Err(anyhow!("wglMakeCurrent failed for Win32 context"));
        }
        Ok(())
    }

    pub fn get_current_context() -> Option<(HDC, HGLRC)> {
        let hdc = unsafe { wglGetCurrentDC() };
        let glrc = unsafe { wglGetCurrentContext() };
        if hdc.is_null() || glrc.is_null() {
            None
        } else {
            Some((hdc, glrc))
        }
    }

    pub unsafe fn make_current_raw(hdc: HDC, glrc: HGLRC) -> Result<()> {
        if unsafe { wglMakeCurrent(hdc, glrc) } == 0 {
            return Err(anyhow!("wglMakeCurrent failed (context restore)"));
        }
        Ok(())
    }

    pub fn load_proc(&self, name: &str) -> *const c_void {
        let Ok(name) = CString::new(name) else {
            return std::ptr::null();
        };

        if let Some(proc) = unsafe { wglGetProcAddress(name.as_ptr() as *const u8) } {
            let raw = proc as *const () as usize;
            if !matches!(raw, 1 | 2 | 3 | usize::MAX) {
                return proc as *const () as *const c_void;
            }
        }

        unsafe { GetProcAddress(self.opengl32, name.as_ptr() as *const u8) }
            .map(|proc| proc as *const () as *const c_void)
            .unwrap_or(std::ptr::null())
    }

    pub fn swap_buffers(&self) -> Result<()> {
        if unsafe { SwapBuffers(self.hdc) } == 0 {
            return Err(anyhow!("SwapBuffers failed for Win32 window"));
        }
        Ok(())
    }
}

impl Drop for WglContext {
    fn drop(&mut self) {
        unsafe {
            wglMakeCurrent(self.hdc, std::ptr::null_mut());
            if !self.glrc.is_null() {
                wglDeleteContext(self.glrc);
            }
            if !self.hdc.is_null() {
                ReleaseDC(self.hwnd, self.hdc);
            }
            if !self.opengl32.is_null() {
                FreeLibrary(self.opengl32);
            }
        }
    }
}
