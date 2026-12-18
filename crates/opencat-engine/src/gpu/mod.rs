
#[cfg(target_os = "linux")]
pub mod egl;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub mod gl;
mod registry;
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub mod vk;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub mod angle;
#[cfg(target_os = "windows")]
pub mod win32;

pub mod compositor;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
pub mod session;
#[cfg(target_os = "macos")]
pub mod metal;
pub mod stream_executor;
pub mod wgpu_executor;
#[cfg(all(test, any(target_os = "windows", target_os = "linux")))]
mod webgpu_realm_tests;

pub use registry::{TextureId, TextureRegistry};

#[cfg(target_os = "linux")]
#[link(name = "GL")]
#[link(name = "EGL")]
unsafe extern "C" {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NativeTexture(u64);

impl NativeTexture {
    pub const NONE: Self = Self(0);

    pub fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    pub fn raw(self) -> u64 {
        self.0
    }

    pub fn is_none(self) -> bool {
        self.0 == 0
    }
}

pub fn requested() -> bool {
    !matches!(
        std::env::var("OC_GPU_PIPELINE").as_deref(),
        Ok("0") | Ok("false") | Ok("off")
    )
}
