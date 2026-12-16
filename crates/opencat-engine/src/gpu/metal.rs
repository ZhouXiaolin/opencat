use anyhow::{Result, anyhow};
use foreign_types::ForeignType;
use skia_safe::gpu::{self, mtl};

pub struct MetalSession {
    backend: mtl::BackendContext,
    _queue: metal::CommandQueue,
    _device: metal::Device,
}

impl MetalSession {
    pub fn new() -> Result<Self> {
        let device = metal::Device::system_default()
            .ok_or_else(|| anyhow!("MTLDevice: system_default 返回 None（无可用 Metal 设备？）"))?;
        let queue = device.new_command_queue();
        let backend = unsafe {
            mtl::BackendContext::new(
                device.as_ptr() as mtl::Handle,
                queue.as_ptr() as mtl::Handle,
            )
        };
        Ok(Self {
            backend,
            _queue: queue,
            _device: device,
        })
    }

    pub fn make_skia_context(&self) -> Result<gpu::DirectContext> {
        gpu::direct_contexts::make_metal(&self.backend, None).ok_or_else(|| {
            anyhow!(
                "Skia make_metal 失败（device={} id={}）",
                self._device.name(),
                self._device.registry_id()
            )
        })
    }

    pub fn describe(&self) -> String {
        format!("{} (id={})", self._device.name(), self._device.registry_id())
    }

    pub fn device_ptr(&self) -> *const std::ffi::c_void {
        ForeignType::as_ptr(&self._device) as *const std::ffi::c_void
    }
}

/// 流输出纹理的 GPU 直传收集器：wgpu 与 GL 两条执行链共用。
///
/// 生产方（wgpu 执行器 / GL 执行器）把一张已在共享 MTLDevice 上的纹理交给
/// [`borrow_metal_texture`]，Skia 借它建 image；合成采样期间由 entry 保活
/// 底层纹理。`arm`/`release` 由渲染会话按帧调用：`release` 在上一帧像素已
/// 回读（GPU 已同步）后清空 entry。
pub struct MetalStreamSink {
    device: *const std::ffi::c_void,
    metal_device: Option<metal::Device>,
    skia: *mut skia_safe::gpu::DirectContext,
    entries: Vec<MetalStreamEntry>,
}

pub struct MetalStreamEntry {
    image: skia_safe::Image,
    _owner: Box<dyn std::any::Any>,
}

impl MetalStreamSink {
    pub fn new(device: *const std::ffi::c_void) -> Self {
        Self {
            device,
            metal_device: metal::Device::system_default(),
            skia: std::ptr::null_mut(),
            entries: Vec::new(),
        }
    }

    pub fn arm(&mut self, skia: *mut skia_safe::gpu::DirectContext) {
        self.skia = skia;
    }

    pub fn release(&mut self) {
        self.entries.clear();
    }

    /// GL 直传用的输出纹理：共享 device 上可采样可渲染的 BGRA8。
    pub fn create_stream_texture(&self, width: u32, height: u32) -> Option<metal::Texture> {
        let device = self.metal_device.as_ref()?;
        if width == 0 || height == 0 {
            return None;
        }
        let descriptor = metal::TextureDescriptor::new();
        descriptor.set_texture_type(metal::MTLTextureType::D2);
        descriptor.set_pixel_format(metal::MTLPixelFormat::BGRA8Unorm);
        descriptor.set_width(width.into());
        descriptor.set_height(height.into());
        descriptor.set_mipmap_level_count(1);
        descriptor.set_sample_count(1);
        descriptor.set_usage(
            metal::MTLTextureUsage::ShaderRead | metal::MTLTextureUsage::RenderTarget,
        );
        Some(device.new_texture(&descriptor))
    }

    pub fn device_matches(&self, ptr: *const std::ffi::c_void) -> bool {
        !self.device.is_null() && ptr == self.device
    }
}

impl crate::render::frame::GpuImageResolver for MetalStreamSink {
    fn import(
        &mut self,
        id: crate::gpu::TextureId,
        _width: u32,
        _height: u32,
    ) -> anyhow::Result<skia_safe::Image> {
        let idx = id
            .raw()
            .checked_sub(1)
            .and_then(|v| usize::try_from(v).ok())
            .ok_or_else(|| anyhow!("纹理凭据 {id:?} 非法（金属交接）"))?;
        self.entries
            .get(idx)
            .map(|e| e.image.clone())
            .ok_or_else(|| anyhow!("纹理凭据 {id:?} 不在本帧金属收集器里"))
    }

}

/// 把一张 MTLTexture 借成 Skia image 压进收集器，返回 token（entry 序，
/// 从 1 起）。`tex_ptr` 是 MTLTexture 对象指针；`owner` 保活底层纹理直到
/// [`MetalStreamSink::release`]。skia 未 arm / 指针空 / 借用失败都返回 Err。
pub fn borrow_metal_texture(
    sink: &mut MetalStreamSink,
    tex_ptr: *const std::ffi::c_void,
    width: u32,
    height: u32,
    color_type: skia_safe::ColorType,
    alpha_type: skia_safe::AlphaType,
    origin: skia_safe::gpu::SurfaceOrigin,
    owner: Box<dyn std::any::Any>,
) -> std::result::Result<u64, String> {
    if sink.skia.is_null() {
        return Err("skia-unarmed".to_string());
    }
    if tex_ptr.is_null() {
        return Err("texture-handle-null".to_string());
    }
    let image = unsafe {
        let skia = &mut *sink.skia;
        let info = mtl::TextureInfo::new(tex_ptr as mtl::Handle);
        let backend = gpu::backend_textures::make_mtl(
            (width as i32, height as i32),
            gpu::Mipmapped::No,
            &info,
            "stream-output",
        );
        gpu::images::borrow_texture_from(skia, &backend, origin, color_type, alpha_type, None)
    };
    match image {
        Some(image) => {
            sink.entries.push(MetalStreamEntry { image, _owner: owner });
            Ok(sink.entries.len() as u64)
        }
        None => Err("borrow-failed".to_string()),
    }
}