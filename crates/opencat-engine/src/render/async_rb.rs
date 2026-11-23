use std::mem::ManuallyDrop;
use std::sync::mpsc::Receiver;

use anyhow::{Result, anyhow, bail};
use ash::vk;
use ash::vk::Handle;
use skia_safe::Surface;

pub(crate) fn requested() -> bool {
    matches!(
        std::env::var("OC_RB_ASYNC")
            .ok()
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref(),
        Some("1") | Some("true") | Some("yes") | Some("on")
    )
}

pub(crate) struct AsyncReadback {
    device: ManuallyDrop<ash::Device>,
    queue: vk::Queue,
    cmd_pool: vk::CommandPool,
    cmd_buf: vk::CommandBuffer,
    fence: vk::Fence,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    mapped: *mut u8,
    size: u64,
    width: u32,
    height: u32,
    pending: Option<bool>,
    coherent: bool,
    failed: bool,
}

impl AsyncReadback {
    pub(crate) fn new(
        instance: u64,
        physical_device: u64,
        device: u64,
        queue: u64,
        queue_family: u32,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let size = width as u64 * height as u64 * 4;
        let entry = unsafe { ash::Entry::load() }
            .map_err(|e| anyhow!("Vulkan loader 加载失败: {e}"))?;
        let raw_instance = vk::Instance::from_raw(instance);
        let instance = unsafe { ash::Instance::load(entry.static_fn(), raw_instance) };
        let raw_device = vk::Device::from_raw(device);
        let gdpa = unsafe {
            (entry.static_fn().get_instance_proc_addr)(
                raw_instance,
                c"vkGetDeviceProcAddr".as_ptr(),
            )
        };
        let Some(gdpa) = gdpa else {
            bail!("ANGLE loader 无 vkGetDeviceProcAddr");
        };
        let gdpa: unsafe extern "system" fn(
            vk::Device,
            *const std::ffi::c_char,
        ) -> Option<unsafe extern "system" fn()> = unsafe { std::mem::transmute(gdpa) };
        let device = unsafe {
            ash::Device::load_with(
                |name| match gdpa(raw_device, name.as_ptr()) {
                    Some(f) => f as *const std::ffi::c_void,
                    None => std::ptr::null(),
                },
                raw_device,
            )
        };
        let physical = vk::PhysicalDevice::from_raw(physical_device);
        let mem_props = unsafe { instance.get_physical_device_memory_properties(physical) };

        let buffer = unsafe {
            device.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(size)
                    .usage(vk::BufferUsageFlags::TRANSFER_DST)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )
        }
        .map_err(|e| anyhow!("readback buffer 创建失败: {e}"))?;
        let requirements = unsafe { device.get_buffer_memory_requirements(buffer) };
        let required = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let cached = required | vk::MemoryPropertyFlags::HOST_CACHED;
        let type_index = (0..mem_props.memory_type_count)
            .find(|i| {
                let bits = requirements.memory_type_bits & (1 << i);
                bits != 0
                    && mem_props.memory_types[*i as usize]
                        .property_flags
                        .contains(cached)
            })
            .or_else(|| {
                (0..mem_props.memory_type_count).find(|i| {
                    let bits = requirements.memory_type_bits & (1 << i);
                    bits != 0
                        && mem_props.memory_types[*i as usize]
                            .property_flags
                            .contains(required)
                })
            })
            .ok_or_else(|| anyhow!("无 HOST_VISIBLE 内存类型"))?;
        let coherent = mem_props.memory_types[type_index as usize]
            .property_flags
            .contains(vk::MemoryPropertyFlags::HOST_COHERENT);
        let memory = unsafe {
            device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(requirements.size)
                    .memory_type_index(type_index),
                None,
            )
        }
        .map_err(|e| anyhow!("readback 内存分配失败: {e}"))?;
        unsafe { device.bind_buffer_memory(buffer, memory, 0) }
            .map_err(|e| anyhow!("readback bind 失败: {e}"))?;
        let mapped = unsafe { device.map_memory(memory, 0, requirements.size, vk::MemoryMapFlags::empty()) }
            .map_err(|e| anyhow!("readback map 失败: {e}"))?
            as *mut u8;

        let cmd_pool = unsafe {
            device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(queue_family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )
        }
        .map_err(|e| anyhow!("readback 命令池创建失败: {e}"))?;
        let cmd_buf = unsafe {
            device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(cmd_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )
        }
        .map_err(|e| anyhow!("readback 命令缓冲分配失败: {e}"))?[0];
        let fence = unsafe { device.create_fence(&vk::FenceCreateInfo::default(), None) }
            .map_err(|e| anyhow!("readback fence 创建失败: {e}"))?;

        Ok(Self {
            device: ManuallyDrop::new(device),
            queue: vk::Queue::from_raw(queue),
            cmd_pool,
            cmd_buf,
            fence,
            buffer,
            memory,
            mapped,
            size,
            width,
            height,
            pending: None,
            coherent,
            failed: false,
        })
    }

    pub(crate) fn failed(&self) -> bool {
        self.failed
    }

    pub(crate) fn begin(&mut self, surface: &mut Surface) -> Result<()> {
        if self.failed {
            bail!("readback 已停用");
        }
        if surface.width() as u32 != self.width || surface.height() as u32 != self.height {
            bail!("surface 尺寸与 readback 缓冲不符");
        }
        let texture = match skia_safe::gpu::surfaces::get_backend_texture(
            surface,
            skia_safe::surface::BackendHandleAccess::FlushRead,
        ) {
            Some(t) => t,
            None => bail!("surface 无 backend texture"),
        };
        let info = match skia_safe::gpu::ganesh::vk::backend_textures::get_vk_image_info(&texture) {
            Some(i) => i,
            None => bail!("surface 无 VkImageInfo"),
        };
        if info.sample_count != 1 || info.level_count != 1 {
            bail!("surface image 非单采样单层");
        }
        if info.tiling as i32 != vk::ImageTiling::OPTIMAL.as_raw() {
            bail!("surface image 非 OPTIMAL tiling");
        }
        let format = info.format as i32;
        let bgra = if format == vk::Format::R8G8B8A8_UNORM.as_raw() {
            false
        } else if format == vk::Format::B8G8R8A8_UNORM.as_raw() {
            true
        } else {
            bail!("surface image 格式 {:?} 不支持", info.format);
        };
        let old_layout = vk::ImageLayout::from_raw(info.layout as i32);
        if old_layout == vk::ImageLayout::UNDEFINED {
            bail!("surface image layout UNDEFINED");
        }
        let image = vk::Image::from_raw(*info.image() as u64);
        if image == vk::Image::null() {
            bail!("surface VkImage 句柄为空");
        }

        if self.pending.take().is_some() {
            let device = &self.device;
            unsafe {
                device.wait_for_fences(&[self.fence], true, u64::MAX)?;
                device.reset_fences(&[self.fence])?;
            }
        }

        let device = &self.device;
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .base_mip_level(0)
            .level_count(1)
            .base_array_layer(0)
            .layer_count(1);
        let to_transfer = vk::ImageMemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
            .old_layout(old_layout)
            .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(range);
        let from_transfer = vk::ImageMemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .dst_access_mask(vk::AccessFlags::MEMORY_READ)
            .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
            .new_layout(old_layout)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(range);
        let region = vk::BufferImageCopy::default()
            .buffer_offset(0)
            .buffer_row_length(0)
            .buffer_image_height(0)
            .image_subresource(
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .mip_level(0)
                    .base_array_layer(0)
                    .layer_count(1),
            )
            .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
            .image_extent(vk::Extent3D {
                width: self.width,
                height: self.height,
                depth: 1,
            });

        unsafe {
            device.reset_command_buffer(self.cmd_buf, vk::CommandBufferResetFlags::empty())?;
            device.begin_command_buffer(
                self.cmd_buf,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            device.cmd_pipeline_barrier(
                self.cmd_buf,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_transfer],
            );
            device.cmd_copy_image_to_buffer(
                self.cmd_buf,
                image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                self.buffer,
                &[region],
            );
            device.cmd_pipeline_barrier(
                self.cmd_buf,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[from_transfer],
            );
            device.end_command_buffer(self.cmd_buf)?;
            let submit = vk::SubmitInfo::default().command_buffers(std::slice::from_ref(&self.cmd_buf));
            device.queue_submit(self.queue, &[submit], self.fence)?;
        }

        self.pending = Some(bgra);
        Ok(())
    }

    pub(crate) fn take(&mut self, recycle: Option<&Receiver<Vec<u8>>>) -> Result<Vec<u8>> {
        let Some(bgra) = self.pending.take() else {
            return Ok(Vec::new());
        };
        let device = &self.device;
        unsafe {
            device.wait_for_fences(&[self.fence], true, u64::MAX)?;
            device.reset_fences(&[self.fence])?;
        }
        if !self.coherent {
            let range = vk::MappedMemoryRange::default()
                .memory(self.memory)
                .offset(0)
                .size(self.size);
            unsafe {
                device.invalidate_mapped_memory_ranges(&[range])?;
            }
        }
        let mut out = recycle
            .and_then(|rx| {
                let mut found = None;
                while let Ok(v) = rx.try_recv() {
                    if found.is_none() && v.len() as u64 == self.size {
                        found = Some(v);
                    }
                }
                found
            })
            .unwrap_or_else(|| vec![0u8; self.size as usize]);
        let src = unsafe {
            std::slice::from_raw_parts(self.mapped as *const u8, self.size as usize)
        };
        if bgra {
            for (dst, s) in out.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                dst[0] = s[2];
                dst[1] = s[1];
                dst[2] = s[0];
                dst[3] = s[3];
            }
        } else {
            out.copy_from_slice(src);
        }
        Ok(out)
    }

    pub(crate) fn disable(&mut self) {
        self.failed = true;
    }
}

impl Drop for AsyncReadback {
    fn drop(&mut self) {
        let device = &self.device;
        unsafe {
            let _ = device.device_wait_idle();
            device.unmap_memory(self.memory);
            device.destroy_fence(self.fence, None);
            device.destroy_buffer(self.buffer, None);
            device.free_memory(self.memory, None);
            device.destroy_command_pool(self.cmd_pool, None);
        }
    }
}
