//! WebGPU 命令流执行器 —— `wgpu_opcode` 流到 wgpu crate 的一对一映射。
//!
//! 与 GL 执行器（`stream_executor.rs`）同契约：core 的录制面
//! （`webgpu_api.js`）把浏览器 WebGPU 调用序列编码成 `[opcode][payload]`
//! 流；这里逐 op 重放到真 wgpu 设备上。句柄是 realm 级持久 id，资源映射表
//! 跨帧存活（g-device-api 的 fallback 纹理等只在首帧录制）；绘制命令每帧
//! 自足。输出 v1 走 CPU readback（copy → mapAsync → 行重排 → BGRA→RGBA），
//! 回填 `FrameMediaPlan::generated_images` 的占位条目（`gpu=None`）——
//! 纹理直通 Skia 的零拷贝路径后续按需做。
//!
//! 与 GL 执行器的刻意差异：无共享上下文（无 make_current/restore 纪律）；
//! render pass 命令「录到 PASS_END、QUEUE_SUBMIT 时重放」——wgpu 的
//! `RenderPass` 借用 encoder，无法跨命令存进映射表，而流序保证 pass 命令
//! 连续成段，重放语义与原生 begin/end 一致。
//!
//! 枚举映射：wgpu 30 的枚举不再实现 `FromStr`，规格名（'bgra8unorm'、
//! 'triangle-list'…）到手写解析表（`spec` 模块），与 WebGPU 规格拼写一致。
//!
//! 错误 fail-loud：描述符缺字段、未知句柄一律 anyhow 带流上下文冒泡；
//! uncaptured error 接 stderr。

use std::collections::HashMap;
use std::num::NonZeroU64;

#[cfg(target_os = "macos")]
use crate::gpu::metal::MetalStreamSink;
#[cfg(target_os = "macos")]
use skia_safe::gpu::SurfaceOrigin;
#[cfg(target_os = "macos")]
use skia_safe::{AlphaType, ColorType};

use anyhow::{Result, anyhow, bail};
use opencat_core::ir::draw_types::TableRange;
use opencat_core::ir::gpu_stream::{GpuStream, wgpu_opcode as W};
use serde_json::Value;
use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendState, Buffer, BufferBinding,
    BufferBindingType, BufferDescriptor, BufferUsages, Color, ColorTargetState, ColorWrites,
    CommandEncoder, CommandEncoderDescriptor, CompareFunction, ComputePass, ComputePassDescriptor,
    ComputePipeline, DepthBiasState, DepthStencilState, DeviceDescriptor, Extent3d, FragmentState,
    Instance, InstanceDescriptor, LoadOp, MapMode, MultisampleState, Operations, Origin3d,
    PipelineCompilationOptions, PipelineLayout, PipelineLayoutDescriptor, PollError, PollType,
    PowerPreference, PrimitiveState, PrimitiveTopology, QuerySet, QuerySetDescriptor, Queue,
    RenderPass, RenderPassColorAttachment, RenderPassDepthStencilAttachment, RenderPassDescriptor,
    RenderPipeline, RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor,
    ShaderModule, ShaderSource, StencilFaceState, StencilOperation, StencilState, StoreOp,
    TexelCopyBufferInfo, TexelCopyBufferLayout, TexelCopyTextureInfo, Texture, TextureAspect,
    TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    TextureView, TextureViewDescriptor, TextureViewDimension, VertexAttribute, VertexBufferLayout,
    VertexFormat, VertexState, VertexStepMode,
};

// ── 规格名 → wgpu 枚举解析表（wgpu 30 无 FromStr）────────────────────

mod spec {
    use super::*;

    type P<T> = fn(&str) -> Option<T>;

    pub fn texture_format(s: &str) -> Option<TextureFormat> {
        Some(match s {
            "r8unorm" => TextureFormat::R8Unorm,
            "r8snorm" => TextureFormat::R8Snorm,
            "r8uint" => TextureFormat::R8Uint,
            "r8sint" => TextureFormat::R8Sint,
            "r16uint" => TextureFormat::R16Uint,
            "r16sint" => TextureFormat::R16Sint,
            "r16float" => TextureFormat::R16Float,
            "rg8unorm" => TextureFormat::Rg8Unorm,
            "rg8snorm" => TextureFormat::Rg8Snorm,
            "rg8uint" => TextureFormat::Rg8Uint,
            "rg8sint" => TextureFormat::Rg8Sint,
            "r32uint" => TextureFormat::R32Uint,
            "r32sint" => TextureFormat::R32Sint,
            "r32float" => TextureFormat::R32Float,
            "rg16uint" => TextureFormat::Rg16Uint,
            "rg16sint" => TextureFormat::Rg16Sint,
            "rg16float" => TextureFormat::Rg16Float,
            "rgba8unorm" => TextureFormat::Rgba8Unorm,
            "rgba8unorm-srgb" => TextureFormat::Rgba8UnormSrgb,
            "rgba8snorm" => TextureFormat::Rgba8Snorm,
            "rgba8uint" => TextureFormat::Rgba8Uint,
            "rgba8sint" => TextureFormat::Rgba8Sint,
            "bgra8unorm" => TextureFormat::Bgra8Unorm,
            "bgra8unorm-srgb" => TextureFormat::Bgra8UnormSrgb,
            "rgb9e5ufloat" => TextureFormat::Rgb9e5Ufloat,
            "rgb10a2uint" => TextureFormat::Rgb10a2Uint,
            "rgb10a2unorm" => TextureFormat::Rgb10a2Unorm,
            "rg11b10ufloat" => TextureFormat::Rg11b10Ufloat,
            "rg32uint" => TextureFormat::Rg32Uint,
            "rg32sint" => TextureFormat::Rg32Sint,
            "rg32float" => TextureFormat::Rg32Float,
            "rgba16uint" => TextureFormat::Rgba16Uint,
            "rgba16sint" => TextureFormat::Rgba16Sint,
            "rgba16float" => TextureFormat::Rgba16Float,
            "rgba32uint" => TextureFormat::Rgba32Uint,
            "rgba32sint" => TextureFormat::Rgba32Sint,
            "rgba32float" => TextureFormat::Rgba32Float,
            "stencil8" => TextureFormat::Stencil8,
            "depth16unorm" => TextureFormat::Depth16Unorm,
            "depth24plus" => TextureFormat::Depth24Plus,
            "depth24plus-stencil8" => TextureFormat::Depth24PlusStencil8,
            "depth32float" => TextureFormat::Depth32Float,
            "depth32float-stencil8" => TextureFormat::Depth32FloatStencil8,
            other => {
                // 压缩纹理族（bc*-*/etc2-*/astc-*）：语料 2D 图表不用，
                // 拼写透传 wgpu 的变体名（kebab→Pascal 首段）。
                let _ = other;
                return None;
            }
        })
    }

    pub fn address_mode(s: &str) -> Option<wgpu::AddressMode> {
        Some(match s {
            "clamp-to-edge" => wgpu::AddressMode::ClampToEdge,
            "repeat" => wgpu::AddressMode::Repeat,
            "mirror-repeat" => wgpu::AddressMode::MirrorRepeat,
            _ => return None,
        })
    }

    pub fn filter_mode(s: &str) -> Option<wgpu::FilterMode> {
        Some(match s {
            "nearest" | "point" => wgpu::FilterMode::Nearest,
            "linear" => wgpu::FilterMode::Linear,
            _ => return None,
        })
    }

    pub fn mipmap_filter(s: &str) -> Option<wgpu::MipmapFilterMode> {
        Some(match s {
            "nearest" | "point" => wgpu::MipmapFilterMode::Nearest,
            "linear" => wgpu::MipmapFilterMode::Linear,
            _ => return None,
        })
    }

    pub fn compare_function(s: &str) -> Option<CompareFunction> {
        Some(match s {
            "never" => CompareFunction::Never,
            "less" => CompareFunction::Less,
            "equal" => CompareFunction::Equal,
            "less-equal" | "lequal" => CompareFunction::LessEqual,
            "greater" => CompareFunction::Greater,
            "not-equal" | "notequal" => CompareFunction::NotEqual,
            "greater-equal" | "gequal" => CompareFunction::GreaterEqual,
            "always" => CompareFunction::Always,
            _ => return None,
        })
    }

    pub fn blend_factor(s: &str) -> Option<wgpu::BlendFactor> {
        Some(match s {
            "zero" => wgpu::BlendFactor::Zero,
            "one" => wgpu::BlendFactor::One,
            "src" => wgpu::BlendFactor::Src,
            "one-minus-src" => wgpu::BlendFactor::OneMinusSrc,
            "src-alpha" => wgpu::BlendFactor::SrcAlpha,
            "one-minus-src-alpha" => wgpu::BlendFactor::OneMinusSrcAlpha,
            "dst" => wgpu::BlendFactor::Dst,
            "one-minus-dst" => wgpu::BlendFactor::OneMinusDst,
            "dst-alpha" => wgpu::BlendFactor::DstAlpha,
            "one-minus-dst-alpha" => wgpu::BlendFactor::OneMinusDstAlpha,
            "src-alpha-saturated" => wgpu::BlendFactor::SrcAlphaSaturated,
            "constant" => wgpu::BlendFactor::Constant,
            "one-minus-constant" => wgpu::BlendFactor::OneMinusConstant,
            _ => return None,
        })
    }

    pub fn blend_operation(s: &str) -> Option<wgpu::BlendOperation> {
        Some(match s {
            "add" => wgpu::BlendOperation::Add,
            "subtract" => wgpu::BlendOperation::Subtract,
            "reverse-subtract" => wgpu::BlendOperation::ReverseSubtract,
            "min" => wgpu::BlendOperation::Min,
            "max" => wgpu::BlendOperation::Max,
            _ => return None,
        })
    }

    pub fn front_face(s: &str) -> Option<wgpu::FrontFace> {
        Some(match s {
            "ccw" => wgpu::FrontFace::Ccw,
            "cw" => wgpu::FrontFace::Cw,
            _ => return None,
        })
    }

    pub fn face(s: &str) -> Option<wgpu::Face> {
        Some(match s {
            "front" => wgpu::Face::Front,
            "back" => wgpu::Face::Back,
            _ => return None,
        })
    }

    pub fn index_format(s: &str) -> Option<wgpu::IndexFormat> {
        Some(match s {
            "uint16" => wgpu::IndexFormat::Uint16,
            "uint32" => wgpu::IndexFormat::Uint32,
            _ => return None,
        })
    }

    pub fn primitive_topology(s: &str) -> Option<PrimitiveTopology> {
        Some(match s {
            "point-list" => PrimitiveTopology::PointList,
            "line-list" => PrimitiveTopology::LineList,
            "line-strip" => PrimitiveTopology::LineStrip,
            "triangle-list" => PrimitiveTopology::TriangleList,
            "triangle-strip" => PrimitiveTopology::TriangleStrip,
            _ => return None,
        })
    }

    pub fn stencil_operation(s: &str) -> Option<StencilOperation> {
        Some(match s {
            "keep" => StencilOperation::Keep,
            "zero" => StencilOperation::Zero,
            "replace" => StencilOperation::Replace,
            "invert" => StencilOperation::Invert,
            "increment-clamp" => StencilOperation::IncrementClamp,
            "decrement-clamp" => StencilOperation::DecrementClamp,
            "increment-wrap" => StencilOperation::IncrementWrap,
            "decrement-wrap" => StencilOperation::DecrementWrap,
            _ => return None,
        })
    }

    pub fn texture_aspect(s: &str) -> Option<TextureAspect> {
        Some(match s {
            "all" => TextureAspect::All,
            "stencil-only" => TextureAspect::StencilOnly,
            "depth-only" => TextureAspect::DepthOnly,
            _ => return None,
        })
    }

    pub fn texture_view_dimension(s: &str) -> Option<TextureViewDimension> {
        Some(match s {
            "1d" => TextureViewDimension::D1,
            "2d" => TextureViewDimension::D2,
            "2d-array" => TextureViewDimension::D2Array,
            "cube" => TextureViewDimension::Cube,
            "cube-array" => TextureViewDimension::CubeArray,
            "3d" => TextureViewDimension::D3,
            _ => return None,
        })
    }

    pub fn vertex_format(s: &str) -> Option<VertexFormat> {
        Some(match s {
            "uint8x2" => VertexFormat::Uint8x2,
            "uint8x4" => VertexFormat::Uint8x4,
            "sint8x2" => VertexFormat::Sint8x2,
            "sint8x4" => VertexFormat::Sint8x4,
            "unorm8x2" => VertexFormat::Unorm8x2,
            "unorm8x4" => VertexFormat::Unorm8x4,
            "snorm8x2" => VertexFormat::Snorm8x2,
            "snorm8x4" => VertexFormat::Snorm8x4,
            "uint16x2" => VertexFormat::Uint16x2,
            "uint16x4" => VertexFormat::Uint16x4,
            "sint16x2" => VertexFormat::Sint16x2,
            "sint16x4" => VertexFormat::Sint16x4,
            "unorm16x2" => VertexFormat::Unorm16x2,
            "unorm16x4" => VertexFormat::Unorm16x4,
            "snorm16x2" => VertexFormat::Snorm16x2,
            "snorm16x4" => VertexFormat::Snorm16x4,
            "float16x2" => VertexFormat::Float16x2,
            "float16x4" => VertexFormat::Float16x4,
            "float32" => VertexFormat::Float32,
            "float32x2" => VertexFormat::Float32x2,
            "float32x3" => VertexFormat::Float32x3,
            "float32x4" => VertexFormat::Float32x4,
            "uint32" => VertexFormat::Uint32,
            "uint32x2" => VertexFormat::Uint32x2,
            "uint32x3" => VertexFormat::Uint32x3,
            "uint32x4" => VertexFormat::Uint32x4,
            "sint32" => VertexFormat::Sint32,
            "sint32x2" => VertexFormat::Sint32x2,
            "sint32x3" => VertexFormat::Sint32x3,
            "sint32x4" => VertexFormat::Sint32x4,
            "unorm10-10-10-2" => VertexFormat::Unorm10_10_10_2,
            "unorm8x4-bgra" => VertexFormat::Unorm8x4Bgra,
            _ => return None,
        })
    }

    pub fn vertex_step_mode(s: &str) -> Option<VertexStepMode> {
        Some(match s {
            "vertex" => VertexStepMode::Vertex,
            "instance" => VertexStepMode::Instance,
            _ => return None,
        })
    }

    pub fn texture_dimension(s: &str) -> Option<TextureDimension> {
        Some(match s {
            "1d" => TextureDimension::D1,
            "2d" => TextureDimension::D2,
            "3d" => TextureDimension::D3,
            _ => return None,
        })
    }

    /// 带 spec 名报错的通用包装。
    pub fn must<T>(what: &str, s: &str, p: P<T>) -> Result<T> {
        p(s).ok_or_else(|| anyhow!("无法解析 {what} '{s}'"))
    }
}

// ── 句柄类别（bind group entry 解析与 destroy 分派）──────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Buffer,
    Texture,
    TextureView,
    Sampler,
    BindGroupLayout,
    BindGroup,
    PipelineLayout,
    ShaderModule,
    RenderPipeline,
    ComputePipeline,
    QuerySet,
}

/// 跨帧持久资源映射（realm 句柄 → wgpu 资源）。
#[derive(Default)]
struct WgpuResources {
    buffers: HashMap<u32, Buffer>,
    textures: HashMap<u32, Texture>,
    views: HashMap<u32, TextureView>,
    samplers: HashMap<u32, Sampler>,
    bind_group_layouts: HashMap<u32, BindGroupLayout>,
    bind_groups: HashMap<u32, BindGroup>,
    pipeline_layouts: HashMap<u32, PipelineLayout>,
    shaders: HashMap<u32, ShaderModule>,
    /// WGSL 源文本（pipeline 创建时做 VertexState 补齐判别用，见
    /// create_render_pipeline 内的 G2 缺口注释）。
    shader_codes: HashMap<u32, String>,
    render_pipelines: HashMap<u32, RenderPipeline>,
    compute_pipelines: HashMap<u32, ComputePipeline>,
    query_sets: HashMap<u32, QuerySet>,
    kind_of: HashMap<u32, Kind>,
    /// bind group 的 desc JSON（回放期跨 pipeline 重绑时重建用，按
    /// (pipeline, index) 缓存）。
    bind_group_desc: HashMap<u32, Value>,
    /// 派生 BGL 的 bind group → 派生源 pipeline（wgpu 严格身份校验适配，
    /// 见 apply_pass_cmd 的 rebind）。
    bg_owner: HashMap<u32, u32>,
    /// auto 派生 layout 的 pipeline（desc 无 layout/'auto'）。Dawn 语义：
    /// 只接受自身派生 BGL 的 bind group，显式 BGL 绑上即整 buffer 拒绝。
    pipeline_auto: HashMap<u32, bool>,
    /// pipeline 声明的顶点缓冲槽数（draw 校验网用：wgpu 要求声明槽在
    /// draw 时**全部已绑定**，未绑 = 整 command buffer 校验拒绝）。
    pipeline_vertex_slots: HashMap<u32, u32>,
    /// draw 校验网用的空绑定替身（32 字节零区，声明槽补绑取空切片）。
    dummy_vertex_buffer: Option<Buffer>,
    readback_buf: Option<Buffer>,
}

/// 帧内录制状态（流尾即帧尾，逐帧重建）。
#[derive(Default)]
struct FrameState {
    encoders: HashMap<u32, Vec<u32>>, // encoder → 保序段列表
    segments: HashMap<u32, RecordedPass>,
    cmd_buffers: HashMap<u32, u32>, // commandBuffer → encoder
    out_handle: Option<u32>,        // swapchain 纹理桩句柄
    #[cfg(target_os = "macos")]
    metal_sink: Option<*mut MetalStreamSink>,
}

/// 段类别：Copy = encoder 级拷贝（desc_range=None，命令直接打 encoder）；
/// Render/Compute = pass 段（desc_range=Some，pass 命令 begin/end 之间重放）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SegKind {
    Copy,
    Render,
    Compute,
}

struct RecordedPass {
    kind: SegKind,
    desc_range: Option<u32>,
    cmds: Vec<(u8, Vec<u8>)>,
}

pub struct WgpuStreamExecutor {
    rt: Option<WgpuRuntime>,
    res: WgpuResources,
    frame: FrameState,
    out_format: TextureFormat,
    out_usage: TextureUsages,
    out_alpha: u8,
    #[cfg(target_os = "macos")]
    metal_sink: Option<*mut MetalStreamSink>,
}

struct WgpuRuntime {
    device: wgpu::Device,
    queue: Queue,
}

impl WgpuStreamExecutor {
    pub fn new() -> Self {
        Self {
            rt: None,
            res: WgpuResources::default(),
            frame: FrameState::default(),
            out_format: TextureFormat::Bgra8Unorm,
            out_usage: TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::COPY_SRC
                | TextureUsages::COPY_DST,
            out_alpha: 0,
            #[cfg(target_os = "macos")]
            metal_sink: None,
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn set_metal_sink(&mut self, sink: Option<*mut MetalStreamSink>) {
        self.metal_sink = sink;
    }

    /// 惰性建设备：首个 WebGPU 流触发。Windows/Linux 固定 Vulkan，macOS 固定
    /// Metal。`OC_ANGLE_SWIFTSHADER` 只选择 Vulkan device，不是 backend。
    fn ensure_runtime(&mut self) -> Result<()> {
        if self.rt.is_none() {
            #[cfg(target_os = "macos")]
            let backends = wgpu::Backends::METAL;
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let backends = wgpu::Backends::VULKAN;
            #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
            let backends = wgpu::Backends::PRIMARY;
            // SwiftShader 配置下，Skia/ANGLE/wgpu 必须看到同一份 ICD。
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            crate::gpu::vk::bootstrap_icd();
            let instance = Instance::new(InstanceDescriptor {
                backends,
                flags: wgpu::InstanceFlags::default(),
                memory_budget_thresholds: Default::default(),
                backend_options: Default::default(),
                display: None,
            });
            // OC_WGPU_POWER=low → LowPower 请求（Optimus 机器取核显），缺省
            // HighPerformance。shaders-align S1c 实锤：headless Edge/Chrome 的
            // WebGPU 固定落核显（Intel UHD630），HighPerformance 拿独显
            // （NVIDIA MX250）；同段 WGSL 的 hash33 微探针在 NVIDIA 驱动上
            // f32 tie 节点整格翻转、核显逐位 IEEE——驱动 fast-math 差异，
            // 与 shader 编译器开关无关。对齐 corpus 用 OC_WGPU_POWER=low
            // 选择 Vulkan 物理设备；不能用 enumerate_adapters 过滤——未
            // 经过 hal 初始化的 adapter 调 request_device 会崩。
            let power = match std::env::var("OC_WGPU_POWER").ok().as_deref() {
                Some("low") => PowerPreference::LowPower,
                _ => PowerPreference::HighPerformance,
            };
            let adapter =
                pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: power,
                    compatible_surface: None,
                    force_fallback_adapter: false,
                    apply_limit_buckets: false,
                }))
                .map_err(|e| adapter_pick_error(&instance, backends, e))?;
            let info = adapter.get_info();
            if std::env::var_os("OC_FRAME_TIMING").is_some() {
                static WGPU_LOGGED: std::sync::Once = std::sync::Once::new();
                WGPU_LOGGED.call_once(|| {
                    eprintln!(
                        "[wgpu-device] backend={:?} adapter={} driver={}",
                        info.backend, info.name, info.driver
                    );
                });
            }
            let want = if backends == wgpu::Backends::METAL {
                Some(wgpu::Backend::Metal)
            } else if backends == wgpu::Backends::VULKAN {
                Some(wgpu::Backend::Vulkan)
            } else {
                None
            };
            if let Some(want) = want.filter(|w| info.backend != *w) {
                bail!(
                    "wgpu: backend 核查失败，期望 {want:?} 实得 {:?}（{} {}）",
                    info.backend,
                    info.name,
                    info.driver
                );
            }
            let mut want_features = wgpu::Features::INDIRECT_FIRST_INSTANCE;
            if !adapter.features().contains(wgpu::Features::INDIRECT_FIRST_INSTANCE) {
                anyhow::bail!(
                    "wgpu: adapter {}（{} {:?}）lacks INDIRECT_FIRST_INSTANCE",
                    info.name,
                    info.driver,
                    info.backend
                );
            }
            // 与录音面 webgpu_api.js 的 SUPPORTED_FEATURES 对齐：three 系 TSL
            // 页面拿 rg11b10ufloat 当渲染目标，设备不申请该可选特性时
            // createTexture 校验拒绝 RENDER_ATTACHMENT。adapter 不支持则降级，
            // 不当硬门槛。
            if adapter.features().contains(wgpu::Features::RG11B10UFLOAT_RENDERABLE) {
                want_features |= wgpu::Features::RG11B10UFLOAT_RENDERABLE;
            }
            let mut device_limits = wgpu::Limits::default();
            device_limits.max_storage_buffer_binding_size = device_limits
                .max_storage_buffer_binding_size
                .max(1 << 30)
                .min(adapter.limits().max_storage_buffer_binding_size);
            let (device, queue) = pollster::block_on(adapter.request_device(&DeviceDescriptor {
                label: Some("opencat-wgpu-stream"),
                required_features: want_features,
                required_limits: device_limits,
                experimental_features: Default::default(),
                memory_hints: Default::default(),
                trace: Default::default(),
            }))
            .map_err(|e| anyhow!("wgpu: request_device 失败: {e}"))?;
            device.on_uncaptured_error(std::sync::Arc::new(|e| {
                // wgpu 30 的 Display 只打 "Validation Error" 空壳，细节在
                // source 链——逐层展开，否则验证失败不可定位（不变式 2）。
                let mut msg = format!("{e}");
                let mut src = std::error::Error::source(&e);
                while let Some(s) = src {
                    msg.push_str(&format!("\n  caused by: {s}"));
                    src = s.source();
                }
                eprintln!("wgpu uncaptured error: {msg}");
            }));
            self.rt = Some(WgpuRuntime { device, queue });
        }
        Ok(())
    }

    /// 执行全部 WebGPU 流并回填占位（CPU readback，`gpu=None`）。
    pub fn execute(
        &mut self,
        streams: &[&GpuStream],
        plan: &mut opencat_core::ir::FrameMediaPlan,
    ) -> Result<()> {
        if streams.is_empty() {
            return Ok(());
        }
        self.ensure_runtime()?;
        // 借用分割：rt / res / frame 三段互不相交，循环内各自独占。
        #[cfg(target_os = "macos")]
        {
            self.frame.metal_sink = self.metal_sink;
        }
        let WgpuStreamExecutor {
            rt,
            res,
            frame,
            out_format,
            out_usage,
            out_alpha,
            ..
        } = self;
        let rt = rt.as_ref().expect("runtime checked above");
        let mut stream_err: Option<anyhow::Error> = None;
        for stream in streams {
            match execute_stream(rt, res, frame, out_format, out_usage, out_alpha, stream, plan) {
                Ok(()) => {}
                Err(e) => {
                    stream_err = Some(anyhow!(
                        "webgpu stream '{}' ({}x{}): {e:#}",
                        stream.target_id,
                        stream.width,
                        stream.height
                    ));
                    break;
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            frame.metal_sink = None;
        }
        match stream_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

fn out_texture_same(tex: &Texture, w: u32, h: u32, format: TextureFormat) -> bool {
    tex.size() == Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    } && tex.format() == format
}

fn create_out_texture(
    rt: &WgpuRuntime,
    w: u32,
    h: u32,
    format: TextureFormat,
    usage: TextureUsages,
) -> Texture {
    #[cfg(target_os = "macos")]
    let usage = usage | TextureUsages::TEXTURE_BINDING;
    rt.device.create_texture(&TextureDescriptor {
        label: Some("opencat-wgpu-out"),
        size: Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

#[cfg(target_os = "macos")]
fn metal_handoff(
    rt: &WgpuRuntime,
    out_tex: &Texture,
    out_size: Extent3d,
    alpha: u8,
    sink: &mut MetalStreamSink,
) -> std::result::Result<u64, String> {
    let outcome: std::result::Result<u64, String> = (|| {
        if std::env::var_os("OC_FORCE_CPU_STREAM").is_some() {
            return Err("oc-force-cpu-stream".to_string());
        }
        if std::env::var_os("OC_DUMP_STREAM_OUTPUT").is_some() {
            return Err("oc-dump-stream-output".to_string());
        }
        if alpha > 1 {
            return Err("alpha-mode".to_string());
        }
        if out_tex.sample_count() != 1
            || out_tex.depth_or_array_layers() != 1
            || out_tex.dimension() != TextureDimension::D2
            || out_tex.mip_level_count() != 1
        {
            return Err("texture-shape".to_string());
        }
        if !out_tex.usage().contains(TextureUsages::TEXTURE_BINDING) {
            return Err("no-texture-binding".to_string());
        }
        if out_size.width == 0 || out_size.height == 0 {
            return Err("zero-size".to_string());
        }
        let color_type = match out_tex.format() {
            TextureFormat::Bgra8Unorm => ColorType::BGRA8888,
            TextureFormat::Rgba8Unorm => ColorType::RGBA8888,
            _ => return Err("format".to_string()),
        };
        let dev_ptr: *const std::ffi::c_void = {
            let hal_dev = unsafe { rt.device.as_hal::<wgpu::hal::api::Metal>() }
                .ok_or_else(|| "device-not-metal".to_string())?;
            let raw = hal_dev.raw_device();
            &**raw as *const _ as *const std::ffi::c_void
        };
        if !sink.device_matches(dev_ptr) {
            return Err("device-mismatch".to_string());
        }
        let tex_ptr: *const std::ffi::c_void = {
            let hal_tex = unsafe { out_tex.as_hal::<wgpu::hal::api::Metal>() }
                .ok_or_else(|| "texture-not-metal".to_string())?;
            let raw = hal_tex.raw_handle();
            raw as *const _ as *const std::ffi::c_void
        };
        let alpha_type = if alpha == 1 {
            AlphaType::Premul
        } else {
            AlphaType::Unpremul
        };
        crate::gpu::metal::borrow_metal_texture(
            sink,
            tex_ptr,
            out_size.width,
            out_size.height,
            color_type,
            alpha_type,
            SurfaceOrigin::TopLeft,
            Box::new(out_tex.clone()),
        )
    })();
    if std::env::var_os("OC_FRAME_TIMING").is_some() {
        static HANDOFF_LOGGED: std::sync::Once = std::sync::Once::new();
        HANDOFF_LOGGED.call_once(|| match &outcome {
            Ok(token) => eprintln!(
                "[metal-handoff] mode=direct format={:?} size={}x{} token={token}",
                out_tex.format(),
                out_size.width,
                out_size.height
            ),
            Err(reason) => eprintln!(
                "[metal-handoff] mode=readback format={:?} size={}x{} reason={reason}",
                out_tex.format(),
                out_size.width,
                out_size.height
            ),
        });
    }
    outcome
}

fn execute_stream(
    rt: &WgpuRuntime,
    res: &mut WgpuResources,
    frame: &mut FrameState,
    // 可变借用直通：CANVAS_CONFIGURE 的格式/usage 写回执行器字段——流头
    // 不携带格式，后续流（每帧一条、无 configure）沿用上次 configure，
    // 否则重落默认 Bgra8Unorm，与按画布格式编译的管线失配（16 HDR 画布）。
    mut out_format: &mut TextureFormat,
    mut out_usage: &mut TextureUsages,
    out_alpha: &mut u8,
    stream: &GpuStream,
    plan: &mut opencat_core::ir::FrameMediaPlan,
) -> Result<()> {
    frame.encoders.clear();
    frame.segments.clear();
    frame.cmd_buffers.clear();
    frame.out_handle = None;

    // draw 校验网替身（惰性建一次；32 字节零区，补绑只取空切片）。
    if res.dummy_vertex_buffer.is_none() {
        res.dummy_vertex_buffer = Some(rt.device.create_buffer(&BufferDescriptor {
            label: Some("opencat-wgpu-vb-dummy"),
            size: 32,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
    }

    let mut out_texture = Some(create_out_texture(
        rt,
        stream.width,
        stream.height,
        *out_format,
        *out_usage,
    ));

    let mut resolve_copies: Vec<Vec<u8>> = Vec::new();
    let ops = &stream.ops.ops;
    let bytes: &[u8] = &stream.ops.bytes;
    let ranges = &stream.ops.byte_ranges;
    if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
        eprintln!(
            "[wgpu-dump] stream '{}' {}x{} ops={} bytes={} ranges={}",
            stream.target_id,
            stream.width,
            stream.height,
            ops.len(),
            bytes.len(),
            ranges.len()
        );
        for (k, r) in ranges.iter().enumerate() {
            let seg = &bytes[r.start as usize..(r.start + r.len) as usize];
            eprintln!("[wgpu-dump] range[{k}] = {}", String::from_utf8_lossy(seg));
        }
        eprintln!("[wgpu-dump] ops = {:02x?}", ops);
    }

    // ── 逐 op 顺序解释（创建类立即映射；pass 命令录段）────────────────
    let mut i = 0usize;
    while i < ops.len() {
        let opcode = ops[i];
        i += 1;
        // QUEUE_SUBMIT / PASS_SET_BIND_GROUP_DYNAMIC 变长（count 首部）；其余按定长表切。
        let payload: Vec<u8> = if opcode == W::QUEUE_SUBMIT {
            let count =
                ops.get(i..i + 4)
                    .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
                    .ok_or_else(|| anyhow!("QUEUE_SUBMIT: count 截断"))? as usize;
            let total = 4 + 4 * count;
            ops.get(i..i + total)
                .ok_or_else(|| anyhow!("QUEUE_SUBMIT: payload 截断"))?
                .to_vec()
        } else if opcode == W::PASS_SET_BIND_GROUP_DYNAMIC {
            // 定长 16 首部（pass/index/bg/count）+ u32 偏移 × count。
            let count =
                ops.get(i + 12..i + 16)
                    .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
                    .ok_or_else(|| anyhow!("PASS_SET_BIND_GROUP_DYNAMIC: count 截断"))? as usize;
            let total = 16 + 4 * count;
            ops.get(i..i + total)
                .ok_or_else(|| anyhow!("PASS_SET_BIND_GROUP_DYNAMIC: payload 截断"))?
                .to_vec()
        } else {
            let plen = W::PAYLOAD_LEN
                .get(opcode as usize)
                .copied()
                .flatten()
                .ok_or_else(|| anyhow!("opcode {opcode}: 未知"))?;
            ops.get(i..i + plen as usize)
                .ok_or_else(|| anyhow!("opcode {opcode}: payload 截断"))?
                .to_vec()
        };
        i += payload.len();
        if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
            eprintln!(
                "[wgpu-dump] op@{} opcode={} payload={:02x?}",
                i - 1 - payload.len(),
                opcode,
                &payload[..payload.len().min(16)]
            );
        }

        match opcode {
            W::CANVAS_CONFIGURE => {
                let fr = u32(&payload, 0)? as usize;
                let usage = u32(&payload, 5)?;
                *out_alpha = payload.get(4).copied().unwrap_or(0);
                let fmt_name = std::str::from_utf8(range(bytes, ranges, fr)?)?;
                *out_format = spec::must("format", fmt_name, spec::texture_format)?;
                let fmt = *out_format;
                *out_usage = TextureUsages::from_bits_truncate(usage)
                    | TextureUsages::RENDER_ATTACHMENT
                    | TextureUsages::COPY_SRC
                    | TextureUsages::COPY_DST;
                // 输出纹理按 configure 格式首建（首个 getCurrentTexture 前
                // 必有 configure——g-device-api 构造器序）；G2 每轮 canvas
                // tick 都重发 configure，参数未变则复用——纹理重建会让上
                // 一轮 fake-resolve 已画内容丢失。
                let same = out_texture.as_ref()
                    .is_some_and(|t| out_texture_same(t, stream.width, stream.height, fmt));
                if !same {
                    out_texture = Some(create_out_texture(
                        rt,
                        stream.width,
                        stream.height,
                        fmt,
                        *out_usage,
                    ));
                }
            }
            W::CANVAS_GET_CURRENT_TEXTURE => {
                let h = u32(&payload, 0)?;
                if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
                    eprintln!("[wg-copy] insert canvas tex {h}");
                }
                frame.out_handle = Some(h);
                // 随行尺寸（录制端 getCurrentTexture 带 canvas.width 此刻
                // 值）：同一帧流内 canvas 尺寸可变（页面 renderer.setSize），
                // Chrome 的 current texture 跟随该值；流头只在帧首定型，故
                // 在取面点重建输出纹理。旧流（4 字节无尺寸）按流头走。
                if payload.len() >= 12 {
                    let w = u32(&payload, 4)?;
                    let hgt = u32(&payload, 8)?;
                    let same = out_texture.as_ref()
                        .is_some_and(|t| out_texture_same(t, w, hgt, *out_format));
                    if !same && w > 0 && hgt > 0 {
                        out_texture = Some(create_out_texture(
                            rt,
                            w,
                            hgt,
                            *out_format,
                            *out_usage,
                        ));
                    }
                }
                // canvas current texture 句柄注册为输出纹理别名（wgpu
                // Texture 是 Arc 内核，clone 共享同一后端资源）——G2 的
                // fake-resolve copy 目标按普通纹理引用它，录制面不为其
                // 发 TEXTURE_CREATE。
                let tex = out_texture.as_ref().expect("out texture").clone();
                res.textures.insert(h, tex);
                res.kind_of.insert(h, Kind::Texture);
            }
            W::TEXTURE_VIEW_CREATE => {
                let handle = u32(&payload, 0)?;
                let texture = u32(&payload, 4)?;
                let r = u32(&payload, 8)? as usize;
                let v: Value = json_at(r, bytes, ranges)?;
                let src: &Texture = if Some(texture) == frame.out_handle {
                    out_texture.as_ref().expect("out texture")
                } else {
                    res.texture_ref(texture)?
                };
                let desc = view_desc_of(&v)?;
                res.views.insert(handle, src.create_view(&desc));
                res.kind_of.insert(handle, Kind::TextureView);
            }
            W::BUFFER_CREATE => {
                let handle = u32(&payload, 0)?;
                let r = u32(&payload, 4)? as usize;
                let v: Value = json_at(r, bytes, ranges)?;
                let size = v
                    .get("size")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| anyhow!("BUFFER_CREATE: 缺 size: {v}"))?;
                // 补 COPY_DST：mappedAtCreation 的上传替身走 write_buffer，
                // 回读替身走 copy_buffer——真浏览器语义里这两条不经 usage
                // 门（映射写入/读取不算 queue 拷贝），执行器承载要补足。
                let usage = BufferUsages::from_bits_truncate(
                    v.get("usage").and_then(Value::as_u64).unwrap_or(0) as u32,
                ) | BufferUsages::COPY_DST;
                let buffer = rt.device.create_buffer(&BufferDescriptor {
                    label: None,
                    size: size.max(4),
                    usage,
                    mapped_at_creation: false,
                });
                res.buffers.insert(handle, buffer);
                res.kind_of.insert(handle, Kind::Buffer);
            }
            W::TEXTURE_CREATE => {
                let handle = u32(&payload, 0)?;
                let r = u32(&payload, 4)? as usize;
                let v: Value = json_at(r, bytes, ranges)?;
                let size = v
                    .get("size")
                    .ok_or_else(|| anyhow!("TEXTURE_CREATE: 缺 size"))?;
                let dimension = v
                    .get("dimension")
                    .and_then(Value::as_str)
                    .map(|s| spec::must("dimension", s, spec::texture_dimension))
                    .transpose()?
                    .unwrap_or(TextureDimension::D2);
                let texture = rt.device.create_texture(&TextureDescriptor {
                    label: None,
                    size: extent_of(size)?,
                    mip_level_count: v.get("mipLevelCount").and_then(Value::as_u64).unwrap_or(1)
                        as u32,
                    sample_count: v.get("sampleCount").and_then(Value::as_u64).unwrap_or(1) as u32,
                    dimension,
                    format: fmt_of(&v)?,
                    // 补 COPY_SRC：录制面声明的 usage 可能缺读回/拷贝位（与
                    // configure 补位同一自由度），多余 usage 声明合法，渲染
                    // 语义不变。
                    usage: TextureUsages::from_bits_truncate(
                        v.get("usage").and_then(Value::as_u64).unwrap_or(0) as u32,
                    ) | TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                res.textures.insert(handle, texture);
                res.kind_of.insert(handle, Kind::Texture);
            }
            W::SAMPLER_CREATE => {
                let handle = u32(&payload, 0)?;
                let r = u32(&payload, 4)? as usize;
                let v: Value = json_at(r, bytes, ranges)?;
                let sampler = rt.device.create_sampler(&SamplerDescriptor {
                    label: None,
                    address_mode_u: enum_or(
                        v.get("addressModeU"),
                        spec::address_mode,
                        wgpu::AddressMode::ClampToEdge,
                    )?,
                    address_mode_v: enum_or(
                        v.get("addressModeV"),
                        spec::address_mode,
                        wgpu::AddressMode::ClampToEdge,
                    )?,
                    address_mode_w: enum_or(
                        v.get("addressModeW"),
                        spec::address_mode,
                        wgpu::AddressMode::ClampToEdge,
                    )?,
                    mag_filter: enum_or(
                        v.get("magFilter"),
                        spec::filter_mode,
                        wgpu::FilterMode::Nearest,
                    )?,
                    min_filter: enum_or(
                        v.get("minFilter"),
                        spec::filter_mode,
                        wgpu::FilterMode::Nearest,
                    )?,
                    mipmap_filter: enum_or(
                        v.get("mipmapFilter"),
                        spec::mipmap_filter,
                        wgpu::MipmapFilterMode::Nearest,
                    )?,
                    lod_min_clamp: v.get("lodMinClamp").and_then(Value::as_f64).unwrap_or(0.0)
                        as f32,
                    lod_max_clamp: v.get("lodMaxClamp").and_then(Value::as_f64).unwrap_or(32.0)
                        as f32,
                    compare: opt_enum(v.get("compare"), spec::compare_function)?,
                    anisotropy_clamp: v.get("maxAnisotropy").and_then(Value::as_u64).unwrap_or(1)
                        as u16,
                    border_color: None,
                });
                res.samplers.insert(handle, sampler);
                res.kind_of.insert(handle, Kind::Sampler);
            }
            W::BIND_GROUP_LAYOUT_CREATE => {
                let handle = u32(&payload, 0)?;
                let r = u32(&payload, 4)? as usize;
                let v: Value = json_at(r, bytes, ranges)?;
                let mut entries = Vec::new();
                for e in v
                    .get("entries")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("BGL: 缺 entries"))?
                {
                    entries.push(BindGroupLayoutEntry {
                        binding: field_u32(e, "binding")?,
                        visibility: wgpu::ShaderStages::from_bits_truncate(
                            e.get("visibility").and_then(Value::as_u64).unwrap_or(0) as u32,
                        ),
                        ty: binding_type_of(e)?,
                        count: None,
                    });
                }
                let layout = rt
                    .device
                    .create_bind_group_layout(&BindGroupLayoutDescriptor {
                        label: None,
                        entries: &entries,
                    });
                res.bind_group_layouts.insert(handle, layout);
                res.kind_of.insert(handle, Kind::BindGroupLayout);
            }
            W::BIND_GROUP_CREATE => {
                let handle = u32(&payload, 0)?;
                let r = u32(&payload, 4)? as usize;
                let v: Value = json_at(r, bytes, ranges)?;
                // 派生布局的 bind group 记 desc 与派生源——回放期跨
                // pipeline 重绑时重建（apply_pass_cmd 的 rebind 分支）。
                if let Some(owner) = v
                    .get("layout")
                    .and_then(|l| l.get("ph"))
                    .and_then(Value::as_u64)
                {
                    res.bind_group_desc.insert(handle, v.clone());
                    res.bg_owner.insert(handle, owner as u32);
                }
                let bg = res.create_bind_group(&rt.device, &v)?;
                res.bind_groups.insert(handle, bg);
                res.kind_of.insert(handle, Kind::BindGroup);
            }
            W::PIPELINE_LAYOUT_CREATE => {
                let handle = u32(&payload, 0)?;
                let r = u32(&payload, 4)? as usize;
                let v: Value = json_at(r, bytes, ranges)?;
                let mut layouts: Vec<Option<&BindGroupLayout>> = Vec::new();
                for l in v
                    .get("bindGroupLayouts")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("pipeline layout: 缺 bindGroupLayouts"))?
                {
                    if l.is_null() {
                        layouts.push(None);
                        continue;
                    }
                    let h = h_of(l)?;
                    layouts.push(Some(
                        res.bind_group_layouts
                            .get(&h)
                            .ok_or_else(|| unknown("bindGroupLayout", h))?,
                    ));
                }
                let layout = rt.device.create_pipeline_layout(&PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &layouts,
                    immediate_size: 0,
                });
                res.pipeline_layouts.insert(handle, layout);
                res.kind_of.insert(handle, Kind::PipelineLayout);
            }
            W::SHADER_MODULE_CREATE => {
                let handle = u32(&payload, 0)?;
                let r = u32(&payload, 4)? as usize;
                let raw = std::str::from_utf8(range(bytes, ranges, r)?)?;
                if let Some(dir) = std::env::var_os("OC_DUMP_WGPU_STREAM") {
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::fs::write(
                        std::path::Path::new(&dir).join(format!("shader-{handle}.wgsl")),
                        raw,
                    );
                }
                let code = normalize_wgsl_text(raw);
                let module = rt
                    .device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: None,
                        source: ShaderSource::Wgsl(code.clone().into()),
                    });
                res.shaders.insert(handle, module);
                res.shader_codes.insert(handle, code);
                res.kind_of.insert(handle, Kind::ShaderModule);
            }
            W::RENDER_PIPELINE_CREATE => {
                let handle = u32(&payload, 0)?;
                let r = u32(&payload, 4)? as usize;
                let v: Value = json_at(r, bytes, ranges)?;
                if let Some(dir) = std::env::var_os("OC_DUMP_WGPU_STREAM") {
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::fs::write(
                        std::path::Path::new(&dir).join(format!("pipe-{handle}.json")),
                        serde_json::to_string_pretty(&v).unwrap_or_default(),
                    );
                }
                let pipe = res.create_render_pipeline(&rt.device, handle, &v)?;
                res.render_pipelines.insert(handle, pipe);
                res.kind_of.insert(handle, Kind::RenderPipeline);
                // Dawn 语义对齐（批次 G）：auto 派生 layout 的 pipeline 只
                // 接受自身 getBindGroupLayout 建的 bind group——显式 BGL 绑
                // 上即整 command buffer 拒绝（g-device-api 在 anim 类案上的
                // 真实失败形态）。记录 auto 供 PASS_SET_BIND_GROUP 校验。
                let auto = match v.get("layout") {
                    None | Some(Value::Null) => true,
                    Some(l) => l.as_str() == Some("auto"),
                };
                res.pipeline_auto.insert(handle, auto);
            }
            W::COMPUTE_PIPELINE_CREATE => {
                let handle = u32(&payload, 0)?;
                let r = u32(&payload, 4)? as usize;
                let v: Value = json_at(r, bytes, ranges)?;
                let compute = v
                    .get("compute")
                    .ok_or_else(|| anyhow!("compute pipeline: 缺 compute"))?;
                let module = res.shader_ref(h_of(
                    compute
                        .get("module")
                        .ok_or_else(|| anyhow!("compute: 缺 module"))?,
                )?)?;
                let layout = res.pipeline_layout_ref(v.get("layout"))?;
                let pipe = rt
                    .device
                    .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                        label: None,
                        layout,
                        module,
                        entry_point: compute.get("entryPoint").and_then(Value::as_str),
                        compilation_options: PipelineCompilationOptions::default(),
                        cache: None,
                    });
                res.compute_pipelines.insert(handle, pipe);
                res.kind_of.insert(handle, Kind::ComputePipeline);
                // auto 派生 layout 判据与 render pipeline 同构（预扫校验
                // 对 compute 段同样生效——派生 bg 只认派生源 pipeline）。
                let auto = match v.get("layout") {
                    None | Some(Value::Null) => true,
                    Some(l) => l.as_str() == Some("auto"),
                };
                res.pipeline_auto.insert(handle, auto);
            }
            W::QUERY_SET_CREATE => {
                let handle = u32(&payload, 0)?;
                let r = u32(&payload, 4)? as usize;
                let v: Value = json_at(r, bytes, ranges)?;
                let qs = rt.device.create_query_set(&QuerySetDescriptor {
                    label: None,
                    ty: match v.get("type").and_then(Value::as_str).unwrap_or("occlusion") {
                        "timestamp" => wgpu::QueryType::Timestamp,
                        _ => wgpu::QueryType::Occlusion,
                    },
                    count: v.get("count").and_then(Value::as_u64).unwrap_or(0) as u32,
                });
                res.query_sets.insert(handle, qs);
                res.kind_of.insert(handle, Kind::QuerySet);
            }
            W::RENDER_BUNDLE_ENCODER_CREATE => {
                bail!("render bundle 不支持（语料无用量）");
            }
            W::RESOURCE_DESTROY => {
                let handle = u32(&payload, 0)?;
                match res.kind_of.get(&handle) {
                    Some(Kind::Buffer) => {
                        res.buffers.remove(&handle);
                    }
                    Some(Kind::Texture) => {
                        res.textures.remove(&handle);
                    }
                    Some(Kind::TextureView) => {
                        res.views.remove(&handle);
                    }
                    Some(Kind::Sampler) => {
                        res.samplers.remove(&handle);
                    }
                    Some(Kind::BindGroup) => {
                        res.bind_groups.remove(&handle);
                    }
                    Some(Kind::BindGroupLayout) => {
                        res.bind_group_layouts.remove(&handle);
                    }
                    Some(Kind::PipelineLayout) => {
                        res.pipeline_layouts.remove(&handle);
                    }
                    Some(Kind::ShaderModule) => {
                        res.shaders.remove(&handle);
                    }
                    Some(Kind::RenderPipeline) => {
                        res.render_pipelines.remove(&handle);
                    }
                    Some(Kind::ComputePipeline) => {
                        res.compute_pipelines.remove(&handle);
                    }
                    Some(Kind::QuerySet) => {
                        res.query_sets.remove(&handle);
                    }
                    None => {}
                }
            }
            W::QUEUE_WRITE_BUFFER => {
                let buffer = u32(&payload, 0)?;
                let offset = u64at(&payload, 4)?;
                let r = u32(&payload, 12)? as usize;
                let data = range(bytes, ranges, r)?;
                if let Some(dir) = std::env::var_os("OC_DUMP_WGPU_STREAM") {
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::fs::write(
                        std::path::Path::new(&dir).join(format!("buf-{buffer}.bin")),
                        &data,
                    );
                }
                rt.queue.write_buffer(res.buffer_ref(buffer)?, offset, data);
            }
            W::QUEUE_WRITE_TEXTURE => {
                let dest_r = u32(&payload, 0)? as usize;
                let data_r = u32(&payload, 4)? as usize;
                let size_r = u32(&payload, 8)? as usize;
                let layout_r = u32(&payload, 12)? as usize;
                let dest: Value = json_at(dest_r, bytes, ranges)?;
                let size: Value = json_at(size_r, bytes, ranges)?;
                let layout: Value = json_at(layout_r, bytes, ranges)?;
                let data = range(bytes, ranges, data_r)?;
                let tex = res.texture_ref(h_of(
                    dest.get("texture")
                        .ok_or_else(|| anyhow!("writeTexture: 缺 texture"))?,
                )?)?;
                rt.queue.write_texture(
                    TexelCopyTextureInfo {
                        texture: tex,
                        mip_level: dest.get("mipLevel").and_then(Value::as_u64).unwrap_or(0) as u32,
                        origin: origin_of(dest.get("origin")),
                        aspect: TextureAspect::All,
                    },
                    data,
                    TexelCopyBufferLayout {
                        offset: layout.get("offset").and_then(Value::as_u64).unwrap_or(0),
                        bytes_per_row: u32_opt(layout.get("bytesPerRow")),
                        rows_per_image: u32_opt(layout.get("rowsPerImage")),
                    },
                    extent_of(&size)?,
                );
            }
            W::QUEUE_SUBMIT => {
                let count = u32(&payload, 0)? as usize;
                let mut cmd_bufs = Vec::with_capacity(count);
                for k in 0..count {
                    let buf_h = u32(&payload, 4 + 4 * k)?;
                    let enc_h = frame
                        .cmd_buffers
                        .get(&buf_h)
                        .copied()
                        .ok_or_else(|| unknown("commandBuffer", buf_h))?;
                    // encoder 整体作废（Dawn default-layout 校验）时跳过该
                    // command buffer：Dawn 只丢这一个，submit 继续。
                    if let Some(cb) = finish_encoder(rt, res, frame, enc_h, bytes, ranges)? {
                        cmd_bufs.push(cb);
                    }
                }
                if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
                    eprintln!("[wg-enc] submit {} cmd_bufs", cmd_bufs.len());
                }
                rt.queue.submit(cmd_bufs);
            }
            W::ENC_BEGIN_RENDER_PASS => {
                let enc = u32(&payload, 0)?;
                let pass = u32(&payload, 4)?;
                let r = u32(&payload, 8)?;
                frame.encoders.entry(enc).or_default().push(pass);
                frame.segments.insert(
                    pass,
                    RecordedPass {
                        kind: SegKind::Render,
                        desc_range: Some(r),
                        cmds: Vec::new(),
                    },
                );
            }
            W::ENC_BEGIN_COMPUTE_PASS => {
                let enc = u32(&payload, 0)?;
                let pass = u32(&payload, 4)?;
                let r = u32(&payload, 8)?;
                frame.encoders.entry(enc).or_default().push(pass);
                frame.segments.insert(
                    pass,
                    RecordedPass {
                        kind: SegKind::Compute,
                        desc_range: Some(r),
                        cmds: Vec::new(),
                    },
                );
            }
            W::ENC_COPY_TEXTURE_TO_TEXTURE => {
                // 流内照录（copy_segment 组合分支）。帧尾镜像只收「写画布」
                // 的 copy：那是 G2 的呈现语义（offscreen→swapchain），同
                // encoder 内回放无效，须独立 encoder 重放。three 等页面自身的
                // 纹理拷贝（如 mipmap 生成）目的地不是画布，按原位置执行，
                // 不得改写成 source→out（会把画布纹理拷回自身）。
                let enc = u32(&payload, 0)?;
                let seg = copy_segment(frame, enc)?;
                seg.cmds.push((opcode, payload.to_vec()));
                let v: Value = json_at(u32(&payload, 4)? as usize, bytes, ranges)?;
                let dst = v
                    .get("destination")
                    .and_then(|d| d.get("texture"))
                    .and_then(|t| t.get("h"))
                    .and_then(Value::as_u64);
                if dst.is_some() && Some(dst.unwrap() as u32) == frame.out_handle {
                    resolve_copies.push(payload.to_vec());
                }
            }
            W::ENC_COPY_BUFFER_TO_BUFFER
            | W::ENC_COPY_TEXTURE_TO_BUFFER
            | W::ENC_COPY_BUFFER_TO_TEXTURE => {
                let enc = u32(&payload, 0)?;
                let seg = copy_segment(frame, enc)?;
                seg.cmds.push((opcode, payload.to_vec()));
            }
            W::ENC_FINISH => {
                let enc = u32(&payload, 0)?;
                let buf = u32(&payload, 4)?;
                frame.cmd_buffers.insert(buf, enc);
            }
            W::PASS_SET_PIPELINE
            | W::PASS_SET_BIND_GROUP
            | W::PASS_SET_BIND_GROUP_DYNAMIC
            | W::PASS_SET_VERTEX_BUFFER
            | W::PASS_SET_INDEX_BUFFER
            | W::PASS_SET_VIEWPORT
            | W::PASS_SET_SCISSOR_RECT
            | W::PASS_SET_BLEND_CONSTANT
            | W::PASS_SET_STENCIL_REFERENCE
            | W::PASS_DRAW
            | W::PASS_DRAW_INDEXED
            | W::PASS_DRAW_INDIRECT
            | W::PASS_DRAW_INDEXED_INDIRECT
            | W::PASS_DISPATCH_WORKGROUPS
            | W::PASS_DISPATCH_WORKGROUPS_INDIRECT
            | W::PASS_END => {
                let pass = u32(&payload, 0)?;
                let p = frame
                    .segments
                    .get_mut(&pass)
                    .ok_or_else(|| unknown("pass", pass))?;
                p.cmds.push((opcode, payload.to_vec()));
            }
            other => bail!("opcode {other} 未实现"),
        }
    }

    // ── 兜底提交：流尾有未 submit 的 encoder 时照常冲刷（异常帧）──────
    let enc_ids: Vec<u32> = frame.encoders.keys().copied().collect();
    for enc in enc_ids {
        if let Some(buf) = finish_encoder(rt, res, frame, enc, bytes, ranges)? {
            rt.queue.submit([buf]);
        }
    }

    // ── 回填：CPU readback → entry.rgba（gpu=None）────────────────────
    if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
        eprintln!("[wg-copy] readback out_texture");
    }
    // ── fake-resolve 帧尾直通：G2 的 t2t copy（pass 画 offscreen→画布
    // 纹理）是呈现语义，帧尾用独立 encoder+submit 回放——混入同 encoder
    // 的该 copy 在 wgpu 30 下静默无效。desc 驱动，dst 一律取输出纹理。
    if !resolve_copies.is_empty() {
        if let Some(out_tex2) = out_texture.as_ref() {
            let out_sz = out_tex2.size();
            let copy_w = stream.width.min(out_sz.width);
            let copy_h = stream.height.min(out_sz.height);
            let mut enc = rt.device.create_command_encoder(&CommandEncoderDescriptor {
                label: Some("opencat-wgpu-resolve"),
            });
            for p in &resolve_copies {
                let v: Value = json_at(u32(p, 4)? as usize, bytes, ranges)?;
                let src_v = v.get("source").ok_or_else(|| anyhow!("copy: 缺 source"))?;
                enc.copy_texture_to_texture(
                    TexelCopyTextureInfo {
                        texture: res.texture_ref(h_of(
                            src_v
                                .get("texture")
                                .ok_or_else(|| anyhow!("copy: 缺 source.texture"))?,
                        )?)?,
                        mip_level: src_v.get("mipLevel").and_then(Value::as_u64).unwrap_or(0)
                            as u32,
                        origin: origin_of(src_v.get("origin")),
                        aspect: TextureAspect::All,
                    },
                    TexelCopyTextureInfo {
                        texture: out_tex2,
                        mip_level: 0,
                        origin: Origin3d::ZERO,
                        aspect: TextureAspect::All,
                    },
                    Extent3d {
                        width: copy_w,
                        height: copy_h,
                        depth_or_array_layers: 1,
                    },
                );
            }
            rt.queue.submit([enc.finish()]);
        }
    }
    let Some(out_tex) = out_texture else {
        bail!("流缺输出纹理（无 configure/getCurrentTexture）");
    };
    let Some(entry) = plan
        .generated_images
        .iter_mut()
        .find(|e| e.id == stream.image_id)
    else {
        // 占位不可见：照常执行（资源创建只在首帧），丢弃输出。
        return Ok(());
    };
    // readback 前排空队列——首读发生在未排空的队列上会拿到零内容。
    rt.device
        .poll(PollType::wait_indefinitely())
        .map_err(|e| anyhow!("opencat-wgpu-readback: 队列排空 poll 失败: {e}"))?;
    let out_size = out_tex.size();
    #[cfg(target_os = "macos")]
    if let Some(sink) = frame.metal_sink.and_then(|p| unsafe { p.as_mut() }) {
        match metal_handoff(rt, &out_tex, out_size, *out_alpha, sink) {
            Ok(token) => {
                entry.gpu = Some(opencat_core::ir::generated_image::GpuImageHandle { token });
                entry.width = out_size.width;
                entry.height = out_size.height;
                entry.rgba = std::sync::Arc::from(Vec::new());
                return Ok(());
            }
            Err(_) => {}
        }
    }
    let rgba = readback_rgba(rt, res, &out_tex)?;
    if let Some(dir) = std::env::var_os("OC_DUMP_STREAM_OUTPUT") {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(
            std::path::Path::new(&dir)
                .join(format!("f{}-{}.rgba", stream.image_id.0, stream.target_id)),
            &rgba,
        );
    }
    entry.rgba = std::sync::Arc::from(rgba);
    entry.gpu = None;
    entry.width = out_size.width;
    entry.height = out_size.height;
    Ok(())
}

/// encoder 级拷贝命令的录段（desc_range=None 的伪段）。
fn copy_segment<'f>(frame: &'f mut FrameState, enc: u32) -> Result<&'f mut RecordedPass> {
    // 拷贝段 id：与真实 pass 句柄空间错开（PASS 命令永远带真句柄）。
    const COPY_SEG_BASE: u32 = 0x8000_0000;
    let seg_id = COPY_SEG_BASE.wrapping_add(enc);
    if !frame.segments.contains_key(&seg_id) {
        frame.segments.insert(
            seg_id,
            RecordedPass {
                kind: SegKind::Copy,
                desc_range: None,
                cmds: Vec::new(),
            },
        );
        frame.encoders.entry(enc).or_default().push(seg_id);
    }
    frame
        .segments
        .get_mut(&seg_id)
        .ok_or_else(|| unknown("copySegment", seg_id))
}

/// 重放 encoder 的全部段并 finish。无任何段时返回 None。
fn finish_encoder(
    rt: &WgpuRuntime,
    res: &mut WgpuResources,
    frame: &mut FrameState,
    enc: u32,
    bytes: &[u8],
    ranges: &[TableRange],
) -> Result<Option<wgpu::CommandBuffer>> {
    let Some(seg_ids) = frame.encoders.remove(&enc) else {
        return Ok(None);
    };
    if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
        eprintln!("[wg-enc] finish enc={enc} segs={seg_ids:?}");
    }
    let name = format!("opencat-enc-{enc}");
    let mut encoder = rt
        .device
        .create_command_encoder(&CommandEncoderDescriptor { label: Some(&name) });
    for seg_id in seg_ids {
        let Some(seg) = frame.segments.remove(&seg_id) else {
            continue;
        };
        match seg.kind {
            SegKind::Copy => {
                // encoder 级拷贝段：命令直接打 encoder（纹理拷贝的描述符
                // 在流字节里，重放时带上下文重解析）。
                if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
                    eprintln!("[wg-enc] enc={enc} copy-seg {} cmds", seg.cmds.len());
                }
                for (op, p) in &seg.cmds {
                    apply_encoder_copy(res, &mut encoder, *op, p, bytes, ranges)?;
                }
            }
            SegKind::Render | SegKind::Compute => {
                let desc_range = seg
                    .desc_range
                    .ok_or_else(|| anyhow!("pass 段（kind={:?}）缺 desc_range", seg.kind))?;
                let v: Value = json_at(desc_range as usize, bytes, ranges)?;
                // 阶段一：预扫段命令，按 Dawn 的 default-layout 校验判定
                // 整段是否作废。Dawn 原文（真 Edge 实测，anim 案）：
                //   "The current pipeline was created with a default layout,
                //    and is not compatible with the BindGroup set at group
                //    index 0 which uses a BindGroupLayout that was not created
                //    by the pipeline. Either use the bind group layout returned
                //    by calling getBindGroupLayout(0) on the pipeline when
                //    creating the bind group, or provide an explicit pipeline
                //    layout when creating the pipeline."
                // 报错点在 Draw 编码期，后果是**整个 CommandEncoder 作废**。
                // 判据因此是「bg 的派生源必须是当前 pipeline 本人」——跨
                // pipeline 复用（哪怕两边都是 auto 派生、内容等价）同样拒。
                let mut rejected = false;
                {
                    let mut pre = None;
                    for (op, p) in &seg.cmds {
                        match *op {
                            W::PASS_SET_PIPELINE => pre = Some(u32(p, 4)?),
                            W::PASS_SET_BIND_GROUP | W::PASS_SET_BIND_GROUP_DYNAMIC => {
                                let bg = u32(p, 8)?;
                                if let Some(cp) = pre {
                                    let auto = res.pipeline_auto.get(&cp).copied().unwrap_or(false);
                                    if auto && res.bg_owner.get(&bg).copied() != Some(cp) {
                                        eprintln!(
                                            "[wg-enc] validation reject: enc={enc} bind group {bg}（派生源 {:?}）绑 auto pipeline {cp}——丢整个 encoder（对称 Dawn）",
                                            res.bg_owner.get(&bg)
                                        );
                                        rejected = true;
                                        break;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if rejected {
                    return Ok(None);
                }
                if seg.kind == SegKind::Render {
                    // 阶段二（&）：回放。bound_vbs = 本 pass 已绑顶点缓冲槽
                    //（draw 校验网用，见 bind_missing_vertex_buffers）。
                    let mut rpass = res.begin_render_pass(&mut encoder, &v)?;
                    let mut cur_pipeline = None;
                    let mut bound_vbs: Vec<u32> = Vec::new();
                    for (op, p) in &seg.cmds {
                        apply_pass_cmd(res, &mut cur_pipeline, &mut bound_vbs, &mut rpass, *op, p)?;
                    }
                    drop(rpass); // end()
                } else {
                    // compute pass：无附件（desc 语料只带 label；timestampWrites
                    // 录制面已 throw，这里不解析附件语义）。命令面是
                    // SET_PIPELINE / SET_BIND_GROUP / DISPATCH(±INDIRECT)。
                    let mut cpass = encoder.begin_compute_pass(&ComputePassDescriptor {
                        label: None,
                        timestamp_writes: None,
                    });
                    let mut cur_pipeline = None;
                    for (op, p) in &seg.cmds {
                        apply_compute_pass_cmd(res, &mut cur_pipeline, &mut cpass, *op, p)?;
                    }
                    drop(cpass); // end()
                }
            }
        }
    }
    Ok(Some(encoder.finish()))
}

/// compute pass 段命令回放。SET_PIPELINE/SET_BIND_GROUP 与 render pass 共
/// opcode，句柄按 Kind 分派；render 专属命令（顶点缓冲/draw 族）走到这里
/// 即 fail-loud（流类别错乱，不留静默替身）。
fn apply_compute_pass_cmd(
    res: &WgpuResources,
    cur_pipeline: &mut Option<u32>,
    cpass: &mut ComputePass<'_>,
    opcode: u8,
    p: &[u8],
) -> Result<()> {
    match opcode {
        W::PASS_SET_PIPELINE => {
            let ph = u32(p, 4)?;
            cpass.set_pipeline(res.compute_pipeline_ref(ph)?);
            *cur_pipeline = Some(ph);
        }
        W::PASS_SET_BIND_GROUP | W::PASS_SET_BIND_GROUP_DYNAMIC => {
            let (idx, bg) = (u32(p, 4)?, u32(p, 8)?);
            if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
                eprintln!(
                    "[wg-cpass] setBG idx={idx} bg={bg} desc={:?}",
                    res.bind_group_desc.get(&bg)
                );
            }
            if opcode == W::PASS_SET_BIND_GROUP_DYNAMIC {
                let count = u32(p, 12)? as usize;
                let mut offsets = Vec::with_capacity(count);
                for k in 0..count {
                    offsets.push(u32(p, 16 + 4 * k)?);
                }
                cpass.set_bind_group(idx, res.bind_group_ref(bg)?, &offsets);
            } else {
                cpass.set_bind_group(idx, res.bind_group_ref(bg)?, &[]);
            }
        }
        // {pass, x(4), y(8), z(12)}
        W::PASS_DISPATCH_WORKGROUPS => {
            let (x, y, z) = (u32(p, 4)?, u32(p, 8)?, u32(p, 12)?);
            if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
                eprintln!(
                    "[wg-cpass] dispatch pp={:?} {}x{}x{}",
                    cur_pipeline, x, y, z
                );
            }
            cpass.dispatch_workgroups(x, y, z);
        }
        // {pass, buffer(4), offset(8): u64}
        W::PASS_DISPATCH_WORKGROUPS_INDIRECT => {
            let buffer = res.buffer_ref(u32(p, 4)?)?;
            let offset = u64at(p, 8)?;
            cpass.dispatch_workgroups_indirect(buffer, offset);
        }
        W::PASS_END => {}
        other => bail!("apply_compute_pass_cmd: opcode {other} 不属于 compute pass 段"),
    }
    Ok(())
}

fn apply_encoder_copy(
    res: &WgpuResources,
    encoder: &mut CommandEncoder,
    opcode: u8,
    p: &[u8],
    bytes: &[u8],
    ranges: &[TableRange],
) -> Result<()> {
    match opcode {
        W::ENC_COPY_BUFFER_TO_BUFFER => {
            let src = res.buffer_ref(u32(p, 4)?)?;
            let src_off = u64at(p, 8)?;
            let dst = res.buffer_ref(u32(p, 16)?)?;
            let dst_off = u64at(p, 20)?;
            let size = u64at(p, 28)?;
            encoder.copy_buffer_to_buffer(src, src_off, dst, dst_off, Some(size));
        }
        W::ENC_COPY_TEXTURE_TO_TEXTURE
        | W::ENC_COPY_TEXTURE_TO_BUFFER
        | W::ENC_COPY_BUFFER_TO_TEXTURE => {
            let v: Value = json_at(u32(p, 4)? as usize, bytes, ranges)?;
            let src_v = v.get("source").ok_or_else(|| anyhow!("copy: 缺 source"))?;
            let dst_v = v
                .get("destination")
                .ok_or_else(|| anyhow!("copy: 缺 destination"))?;
            let size = extent_of(v.get("size").unwrap_or(&Value::Null))?;
            let tex_copy = |side: &Value, key: &str| -> Result<TexelCopyTextureInfo<'_>> {
                Ok(TexelCopyTextureInfo {
                    texture: res.texture_ref(h_of(
                        side.get(key).ok_or_else(|| anyhow!("copy: 缺 {key}"))?,
                    )?)?,
                    mip_level: side.get("mipLevel").and_then(Value::as_u64).unwrap_or(0) as u32,
                    origin: origin_of(side.get("origin")),
                    aspect: TextureAspect::All,
                })
            };
            let buf_copy = |side: &Value, key: &str| -> Result<TexelCopyBufferInfo<'_>> {
                Ok(TexelCopyBufferInfo {
                    buffer: res.buffer_ref(h_of(
                        side.get(key).ok_or_else(|| anyhow!("copy: 缺 {key}"))?,
                    )?)?,
                    layout: TexelCopyBufferLayout {
                        offset: side.get("offset").and_then(Value::as_u64).unwrap_or(0),
                        bytes_per_row: u32_opt(side.get("bytesPerRow")),
                        rows_per_image: u32_opt(side.get("rowsPerImage")),
                    },
                })
            };
            match opcode {
                W::ENC_COPY_TEXTURE_TO_TEXTURE => {
                    if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
                        let dsth = h_of(dst_v.get("texture").unwrap())?;
                        eprintln!(
                            "[wg-copy] t2t src={} dst={dsth} dst_usage={:?} size={:?}",
                            h_of(src_v.get("texture").unwrap())?,
                            res.texture_ref(dsth).map(|t| t.usage()).ok(),
                            v.get("size"),
                        );
                    }
                    encoder.copy_texture_to_texture(
                        tex_copy(src_v, "texture")?,
                        tex_copy(dst_v, "texture")?,
                        size,
                    )
                }
                W::ENC_COPY_TEXTURE_TO_BUFFER => encoder.copy_texture_to_buffer(
                    tex_copy(src_v, "texture")?,
                    buf_copy(dst_v, "buffer")?,
                    size,
                ),
                _ => encoder.copy_buffer_to_texture(
                    buf_copy(src_v, "buffer")?,
                    tex_copy(dst_v, "texture")?,
                    size,
                ),
            }
        }
        other => bail!("apply_encoder_copy: opcode {other} 不属于拷贝段"),
    }
    Ok(())
}

/// draw 校验网：pipeline 声明而本 pass 未绑的顶点缓冲槽，补绑空替身
/// （stride=0 声明槽需要的字节区间也是 0，空切片即满足）。wgpu 对声明槽
/// 是硬约束——"requires vertex buffer N to be set"，未绑整 command
/// buffer 校验拒绝。兜底对象：VertexState 补齐（G2 缺口）注入的声明槽。
fn bind_missing_vertex_buffers(
    res: &WgpuResources,
    cur_pipeline: &Option<u32>,
    bound_vbs: &mut Vec<u32>,
    rpass: &mut RenderPass<'_>,
) {
    let Some(ph) = *cur_pipeline else { return };
    let Some(slots) = res.pipeline_vertex_slots.get(&ph).copied() else {
        return;
    };
    let missing: Vec<u32> = (0..slots).filter(|s| !bound_vbs.contains(s)).collect();
    if missing.is_empty() {
        return;
    }
    let Some(dummy) = res.dummy_vertex_buffer.as_ref() else {
        return;
    };
    for slot in missing {
        rpass.set_vertex_buffer(slot, dummy.slice(0..0));
        bound_vbs.push(slot);
    }
}

fn apply_pass_cmd(
    res: &WgpuResources,
    cur_pipeline: &mut Option<u32>,
    bound_vbs: &mut Vec<u32>,
    rpass: &mut RenderPass<'_>,
    opcode: u8,
    p: &[u8],
) -> Result<()> {
    match opcode {
        W::PASS_SET_PIPELINE => {
            let ph = u32(p, 4)?;
            rpass.set_pipeline(res.render_pipeline_ref(ph)?);
            *cur_pipeline = Some(ph);
        }
        W::PASS_SET_BIND_GROUP | W::PASS_SET_BIND_GROUP_DYNAMIC => {
            let (idx, bg) = (u32(p, 4)?, u32(p, 8)?);
            if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
                eprintln!(
                    "[wg-pass] setBG idx={idx} bg={bg} desc={:?}",
                    res.bind_group_desc.get(&bg)
                );
            }
            // 跨 pipeline 的派生 bind group 复用已在 finish_encoder 预扫
            // 阶段按 Dawn 语义整段拒掉（auto layout 只认自身派生的 BGL），
            // 走到这里的绑定都合法，直接取原对象。
            if opcode == W::PASS_SET_BIND_GROUP_DYNAMIC {
                let count = u32(p, 12)? as usize;
                let mut offsets = Vec::with_capacity(count);
                for k in 0..count {
                    offsets.push(u32(p, 16 + 4 * k)?);
                }
                rpass.set_bind_group(idx, res.bind_group_ref(bg)?, &offsets);
            } else {
                rpass.set_bind_group(idx, res.bind_group_ref(bg)?, &[]);
            }
        }
        W::PASS_SET_VERTEX_BUFFER => {
            if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
                eprintln!(
                    "[wg-pass] setVB slot={} buf={} off={}",
                    u32(p, 4)?,
                    u32(p, 8)?,
                    u64at(p, 12)?
                );
            }
            let slot = u32(p, 4)?;
            let buffer = res.buffer_ref(u32(p, 8)?)?;
            let offset = u64at(p, 12)?;
            rpass.set_vertex_buffer(slot, buffer.slice(offset..));
            if !bound_vbs.contains(&slot) {
                bound_vbs.push(slot);
            }
        }
        W::PASS_SET_INDEX_BUFFER => {
            let buffer = res.buffer_ref(u32(p, 4)?)?;
            let format = if p[8] == 1 {
                wgpu::IndexFormat::Uint32
            } else {
                wgpu::IndexFormat::Uint16
            };
            let offset = u64at(p, 9)?;
            rpass.set_index_buffer(buffer.slice(offset..), format);
        }
        W::PASS_SET_VIEWPORT => {
            let f = |at: usize| -> Result<f32> {
                p.get(at..at + 4)
                    .map(|s| f32::from_le_bytes(s.try_into().unwrap()))
                    .ok_or_else(|| anyhow!("payload 截断"))
            };
            rpass.set_viewport(f(4)?, f(8)?, f(12)?, f(16)?, f(20)?, f(24)?);
        }
        W::PASS_SET_SCISSOR_RECT => {
            rpass.set_scissor_rect(u32(p, 4)?, u32(p, 8)?, u32(p, 12)?, u32(p, 16)?);
        }
        W::PASS_SET_BLEND_CONSTANT => {
            let f = |at: usize| -> Result<f32> {
                p.get(at..at + 4)
                    .map(|s| f32::from_le_bytes(s.try_into().unwrap()))
                    .ok_or_else(|| anyhow!("payload 截断"))
            };
            rpass.set_blend_constant(Color {
                r: f(4)? as f64,
                g: f(8)? as f64,
                b: f(12)? as f64,
                a: f(16)? as f64,
            });
        }
        W::PASS_SET_STENCIL_REFERENCE => {
            rpass.set_stencil_reference(u32(p, 4)?);
        }
        // {pass, vertices(4), instances(8), first_vertex(12), first_instance(16)}
        W::PASS_DRAW => {
            if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
                eprintln!(
                    "[wg-pass] draw pp={:?} vc={} ic={} fv={} fi={}",
                    cur_pipeline,
                    u32(p, 4)?,
                    u32(p, 8)?,
                    u32(p, 12)?,
                    u32(p, 16)?,
                );
            }
            bind_missing_vertex_buffers(res, cur_pipeline, bound_vbs, rpass);
            let vertices = u32(p, 4)?;
            let instances = u32(p, 8)?;
            let first_vertex = u32(p, 12)?;
            let first_instance = u32(p, 16)?;
            rpass.draw(
                first_vertex..first_vertex.saturating_add(vertices),
                first_instance..first_instance.saturating_add(instances),
            );
        }
        // {pass, indices(4), instances(8), first_index(12), base_vertex: i32(16), first_instance(20)}
        W::PASS_DRAW_INDEXED => {
            if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
                eprintln!(
                    "[wg-pass] drawIdx pp={:?} idx={} ic={} fi0={} bv={} fi={}",
                    cur_pipeline,
                    u32(p, 4)?,
                    u32(p, 8)?,
                    u32(p, 12)?,
                    i32(p, 16)?,
                    u32(p, 20)?,
                );
            }
            bind_missing_vertex_buffers(res, cur_pipeline, bound_vbs, rpass);
            let indices = u32(p, 4)?;
            let instances = u32(p, 8)?;
            let first_index = u32(p, 12)?;
            let base_vertex = i32(p, 16)?;
            let first_instance = u32(p, 20)?;
            rpass.draw_indexed(
                first_index..first_index.saturating_add(indices),
                base_vertex,
                first_instance..first_instance.saturating_add(instances),
            );
        }
        W::PASS_DRAW_INDIRECT | W::PASS_DRAW_INDEXED_INDIRECT => {
            let buffer = res.buffer_ref(u32(p, 4)?)?;
            let offset = u64at(p, 8)?;
            if opcode == W::PASS_DRAW_INDIRECT {
                rpass.draw_indirect(buffer, offset);
            } else {
                rpass.draw_indexed_indirect(buffer, offset);
            }
        }
        W::PASS_END => {}
        other => bail!("apply_pass_cmd: opcode {other} 不属于 pass 段"),
    }
    Ok(())
}

// ── 资源解析与描述符构建（&self 只读借用）────────────────────────────

impl WgpuResources {
    fn buffer_ref(&self, h: u32) -> Result<&Buffer> {
        self.buffers.get(&h).ok_or_else(|| unknown("buffer", h))
    }
    fn texture_ref(&self, h: u32) -> Result<&Texture> {
        self.textures.get(&h).ok_or_else(|| unknown("texture", h))
    }
    fn view_ref(&self, h: u32) -> Result<&TextureView> {
        self.views.get(&h).ok_or_else(|| unknown("textureView", h))
    }
    fn shader_ref(&self, h: u32) -> Result<&ShaderModule> {
        self.shaders
            .get(&h)
            .ok_or_else(|| unknown("shaderModule", h))
    }
    fn render_pipeline_ref(&self, h: u32) -> Result<&RenderPipeline> {
        self.render_pipelines
            .get(&h)
            .ok_or_else(|| unknown("renderPipeline", h))
    }
    fn compute_pipeline_ref(&self, h: u32) -> Result<&ComputePipeline> {
        self.compute_pipelines
            .get(&h)
            .ok_or_else(|| unknown("computePipeline", h))
    }
    fn bind_group_ref(&self, h: u32) -> Result<&BindGroup> {
        self.bind_groups
            .get(&h)
            .ok_or_else(|| unknown("bindGroup", h))
    }

    fn pipeline_layout_ref(&self, v: Option<&Value>) -> Result<Option<&PipelineLayout>> {
        let Some(v) = v else { return Ok(None) };
        if v.is_null() || v.as_str() == Some("auto") {
            return Ok(None); // 自动派生布局（g-device-api 传 'auto'）
        }
        let h = h_of(v)?;
        Ok(Some(
            self.pipeline_layouts
                .get(&h)
                .ok_or_else(|| unknown("pipelineLayout", h))?,
        ))
    }

    /// 派生布局引用（{"ph","pi"}）：从 render/compute pipeline 取
    /// get_bind_group_layout —— wgpu 自动派生与 WebGPU 规格同构。
    fn derived_layout(&self, v: &Value) -> Result<BindGroupLayout> {
        let ph = field_u32(v, "ph")?;
        let pi = field_u32(v, "pi")?;
        match res_kind(self, ph)? {
            Kind::RenderPipeline => Ok(self.render_pipeline_ref(ph)?.get_bind_group_layout(pi)),
            Kind::ComputePipeline => Ok(self
                .compute_pipelines
                .get(&ph)
                .ok_or_else(|| unknown("computePipeline", ph))?
                .get_bind_group_layout(pi)),
            other => bail!("派生布局引用的句柄 {ph} 不是 pipeline（是 {other:?}）"),
        }
    }

    fn bind_group_entry(&self, v: &Value) -> Result<BindGroupEntry<'_>> {
        let binding = field_u32(v, "binding")?;
        let resource_v = v
            .get("resource")
            .ok_or_else(|| anyhow!("bindGroup entry 缺 resource"))?;
        let resource = if let Some(bufv) = resource_v.get("buffer") {
            let size = resource_v
                .get("size")
                .and_then(Value::as_u64)
                .and_then(NonZeroU64::new);
            BindingResource::Buffer(BufferBinding {
                buffer: self.buffer_ref(h_of(bufv)?)?,
                offset: resource_v
                    .get("offset")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                size,
            })
        } else if let Some(sv) = resource_v.get("sampler") {
            let sh = h_of(sv)?;
            BindingResource::Sampler(
                self.samplers
                    .get(&sh)
                    .ok_or_else(|| unknown("sampler", sh))?,
            )
        } else if let Some(tv) = resource_v.get("textureView") {
            BindingResource::TextureView(self.view_ref(h_of(tv)?)?)
        } else {
            // 直接句柄：kind 决定 sampler 还是 view。
            let h = h_of(resource_v)?;
            match res_kind(self, h)? {
                Kind::Sampler => BindingResource::Sampler(
                    self.samplers.get(&h).ok_or_else(|| unknown("sampler", h))?,
                ),
                Kind::TextureView => BindingResource::TextureView(self.view_ref(h)?),
                other => bail!("bindGroup entry 句柄 {h} 类别错（{other:?}）"),
            }
        };
        Ok(BindGroupEntry { binding, resource })
    }

    /// 建 bind group：layout（显式或派生）与 entries 全部解析成 wgpu 类型
    /// 后在本函数作用域内创建——描述符借用不出函数。
    fn create_bind_group(&mut self, device: &wgpu::Device, v: &Value) -> Result<BindGroup> {
        let layout_v = v
            .get("layout")
            .ok_or_else(|| anyhow!("bindGroup: 缺 layout"))?;
        let layout: BindGroupLayout = if layout_v.get("ph").is_some() {
            self.derived_layout(layout_v)?
        } else {
            let h = h_of(layout_v)?;
            self.bind_group_layouts
                .get(&h)
                .ok_or_else(|| unknown("bindGroupLayout", h))?
                .clone()
        };
        let mut entries = Vec::new();
        for e in v
            .get("entries")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("bindGroup: 缺 entries"))?
        {
            if e.get("resource").is_none() {
                continue; // 空槽（g-device-api 对空 group 会建空 bind group）
            }
            entries.push(self.bind_group_entry(e)?);
        }
        Ok(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &entries,
        }))
    }

    /// 建 render pipeline：描述符借用的模块/布局/顶点布局全部在本作用域
    /// 内存活，create 完成即归还。
    // ── G2 mesh shader 的 varying 配对缺陷（批次 G）────────────────────
    // G2 的 mesh GLSL 模板里 vertex 端漏输出 fragment 要的 v_Data/v_Radius/
    // v_StylePacked3_（WGSL 显式 location 后暴露）。WebGPU 规范未定义未供
    // 输入的值：Dawn/D3D12 与 wgpu/D3D12 各自的寄存器残值让 SDF coverage
    // smoothstep(0, fwidth(常量)=0, df) 走不同浮点路径——ref 侧恰出 1.0，
    // 引擎侧恒 0.949（柱面整体 alpha 偏差 4.7%）。命中「fragment 输入未被
    // vertex 供出」时把 coverage 行补成确定值 1.0，匹配 ref 实测行为。
    fn fragment_inputs_missing_vertex_outputs(fs: &str, vs: &str) -> bool {
        let frag_locs = |src: &str| -> Vec<u32> {
            let main_at = match src.find("fn main(") {
                Some(i) => i,
                None => return Vec::new(),
            };
            let tail = &src[main_at..];
            let end = tail.find("->").unwrap_or(tail.len());
            (0..16u32)
                .filter(|n| tail[..end].contains(&format!("@location({n})")))
                .collect()
        };
        let vert_out_locs = |src: &str| -> Vec<u32> {
            let out_at = match src.find("struct VertexOutput") {
                Some(i) => i,
                None => return Vec::new(),
            };
            let tail = &src[out_at..];
            let end = tail.find('}').map(|i| i + 1).unwrap_or(tail.len());
            (0..16u32)
                .filter(|n| tail[..end].contains(&format!("@location({n})")))
                .collect()
        };
        let fs_locs = frag_locs(fs);
        let vs_locs = vert_out_locs(vs);
        !fs_locs.is_empty() && !vs_locs.is_empty() && fs_locs.iter().any(|l| !vs_locs.contains(l))
    }

    /// coverage 行补 1：G2 wasm 编译器产物里该行恒为
    /// `opacity_t = smoothstep(0f, <e1>, <e2>);`（唯一），文本级替换。
    fn patch_mesh_coverage(fs: &str) -> String {
        let mut out = String::with_capacity(fs.len());
        for line in fs.lines() {
            let t = line.trim_start();
            if t.starts_with("opacity_t = smoothstep(") {
                out.push_str("    opacity_t = 1f;\n");
            } else {
                out.push_str(line);
                out.push('\n');
            }
        }
        out
    }

    /// 顶点入口的参数表文本（`@vertex fn NAME(…) ` 的括号区）。`entry` 给定
    /// 时只取同名入口，否则取全部 @vertex 入口（并集，保守）。找不到结构时
    /// 返回空串——空串扫不出 @location，等于放弃补齐（与误注入相比，放弃是
    /// 安全侧：缺真顶点输入的 pipeline 在 wgpu 创建期就报 invalid，fail-loud）。
    fn vertex_param_region(code: &str, entry: Option<&str>) -> String {
        let mut regions: Vec<&str> = Vec::new();
        let mut rest = code;
        while let Some(pos) = rest.find("@vertex") {
            let tail = &rest[pos..];
            let Some(fn_pos) = tail.find("fn ") else {
                break;
            };
            let after_fn = &tail[fn_pos + 3..];
            let name: String = after_fn
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            let Some(paren) = after_fn.find('(') else {
                break;
            };
            let mut depth = 0usize;
            let mut close = None;
            for (i, c) in after_fn[paren..].char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            close = Some(paren + i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(close) = close else { break };
            if entry.is_none_or(|e| e == name) {
                regions.push(&after_fn[paren + 1..close]);
                if entry.is_some() {
                    break;
                }
            }
            rest = &tail[fn_pos + close..];
        }
        regions.join("\n")
    }

    fn create_render_pipeline(
        &mut self,
        device: &wgpu::Device,
        handle: u32,
        v: &Value,
    ) -> Result<RenderPipeline> {
        // TEMP 诊断（批次 G，收口删）：句柄进 label 供 exclusive 校验错误定位
        let ph_label = Some(format!("oc-ph-{handle}"));
        let vertex_v = v
            .get("vertex")
            .ok_or_else(|| anyhow!("render pipeline: 缺 vertex"))?;
        let vs_handle = h_of(
            vertex_v
                .get("module")
                .ok_or_else(|| anyhow!("vertex: 缺 module"))?,
        )?;
        let vs_module = self.shader_ref(vs_handle)?;
        let vs_entry = vertex_v.get("entryPoint").and_then(Value::as_str);
        let vs_constants = constants_of(vertex_v)?;
        let vs_comp = PipelineCompilationOptions {
            constants: &vs_constants,
            zero_initialize_workgroup_memory: true,
        };
        // 描述符借用本地表：attribute 存储必须活到 create 调用之后，所以
        // 两段式——先收集所有权 Vec，再统一建引用布局。
        let mut pairs: Vec<(&Value, Option<Vec<VertexAttribute>>)> = Vec::new();
        for b in vertex_v
            .get("buffers")
            .and_then(Value::as_array)
            .map(|a| a.as_slice())
            .unwrap_or(&[])
        {
            if b.is_null() {
                pairs.push((b, None));
                continue;
            }
            let mut attributes = Vec::new();
            for a in b
                .get("attributes")
                .and_then(Value::as_array)
                .map(|a| a.as_slice())
                .unwrap_or(&[])
            {
                attributes.push(VertexAttribute {
                    format: spec::must(
                        "vertex format",
                        a.get("format")
                            .and_then(Value::as_str)
                            .ok_or_else(|| anyhow!("attribute 缺 format"))?,
                        spec::vertex_format,
                    )?,
                    offset: a.get("offset").and_then(Value::as_u64).unwrap_or(0),
                    shader_location: field_u32(a, "shaderLocation")?,
                });
            }
            pairs.push((b, Some(attributes)));
        }
        // G2 缺口补齐（与 ref 护栏 ref.html 同构）：g-device-api 在
        // inputLayout 未挂（空批次/picking 变体）时建 pipeline，VertexState
        // 无顶点声明而 WGSL 引用 @location → wgpu 同样 validation error →
        // pipeline invalid → 后续 draw 毒化整帧命令。把 shader 引用而
        // VertexState 缺失的 location 补进 arrayStride=0 的兜底 buffer
        // （float32x4 与各 vecN<f32> 输入兼容）。
        //
        // 扫描域**只允许是顶点入口的参数表**：整份代码扫描会把 fragment 的
        // `-> @location(0)` 输出与 final_Input 的输入误判成顶点输入（全屏
        // 三角类 shader 全中招）。且补出的声明槽在 wgpu 是硬约束——draw 时
        // 未绑定即 "requires vertex buffer N to be set" 整 buffer 拒绝，
        // 「无害多余声明」不成立；回放侧配 draw 校验网兜底（apply_pass_cmd）。
        let fallback_v = Value::Null;
        if let Some(code) = self.shader_codes.get(&vs_handle) {
            let vs_params = Self::vertex_param_region(code, vs_entry);
            let mut declared: Vec<u32> = pairs
                .iter()
                .filter_map(|(_, a)| a.as_ref())
                .flat_map(|a| a.iter().map(|x| x.shader_location))
                .collect();
            declared.sort_unstable();
            declared.dedup();
            let mut missing: Vec<u32> = Vec::new();
            let mut rest = vs_params.as_str();
            while let Some(pos) = rest.find("@location(") {
                let tail = &rest[pos + "@location(".len()..];
                let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
                if !digits.is_empty() {
                    if let Ok(n) = digits.parse::<u32>() {
                        if !declared.contains(&n) && !missing.contains(&n) {
                            missing.push(n);
                        }
                    }
                }
                rest = tail;
            }
            if !missing.is_empty() {
                pairs.push((
                    &fallback_v,
                    Some(
                        missing
                            .iter()
                            .map(|n| VertexAttribute {
                                format: VertexFormat::Float32x4,
                                offset: 0,
                                shader_location: *n,
                            })
                            .collect(),
                    ),
                ));
            }
        }
        let buffers: Vec<Option<VertexBufferLayout<'_>>> = pairs
            .iter()
            .map(|(b, attrs)| -> Result<Option<VertexBufferLayout<'_>>> {
                let Some(attributes) = attrs else {
                    return Ok(None);
                };
                Ok(Some(VertexBufferLayout {
                    array_stride: b.get("arrayStride").and_then(Value::as_u64).unwrap_or(0),
                    step_mode: match b.get("stepMode").and_then(Value::as_str) {
                        Some(s) => spec::must("stepMode", s, spec::vertex_step_mode)?,
                        None => VertexStepMode::Vertex,
                    },
                    attributes: attributes.as_slice(),
                }))
            })
            .collect::<Result<Vec<_>>>()?;

        // fs 常量与颜色目标表同因活到 create：提升到函数作用域。
        let mut fs_constants: Vec<(&str, f64)> = Vec::new();
        let mut targets: Vec<Option<ColorTargetState>> = Vec::new();
        // 补丁版 module 的所有权活到 create 调用之后（fs_module 借它）。
        let mut coverage_patched: Option<wgpu::ShaderModule> = None;
        let fragment = match v.get("fragment") {
            Some(f) if !f.is_null() => {
                let fs_handle = h_of(
                    f.get("module")
                        .ok_or_else(|| anyhow!("fragment: 缺 module"))?,
                )?;
                let mut fs_module = self.shader_ref(fs_handle)?;
                // varying 配对缺陷检测（见上方注释）：命中则用补丁版 module
                if let Some(code) = self.shader_codes.get(&fs_handle) {
                    let vs_handle = h_of(
                        v.get("vertex")
                            .and_then(|x| x.get("module"))
                            .unwrap_or(&Value::Null),
                    )
                    .unwrap_or(u32::MAX);
                    if let Some(vs_code) = self.shader_codes.get(&vs_handle) {
                        let _hit = Self::fragment_inputs_missing_vertex_outputs(code, vs_code);
                        if std::env::var_os("OC_DUMP_WGPU_STREAM").is_some() {
                            eprintln!("[wg-cov] fs={fs_handle} vs={vs_handle} hit={_hit}");
                        }
                        if _hit {
                            let patched = Self::patch_mesh_coverage(code);
                            coverage_patched =
                                Some(device.create_shader_module(wgpu::ShaderModuleDescriptor {
                                    label: Some("opencat-wgpu-coverage-patch"),
                                    source: ShaderSource::Wgsl(patched.into()),
                                }));
                            fs_module = coverage_patched.as_ref().unwrap();
                        }
                    }
                }
                fs_constants = constants_of(f)?;
                for t in f
                    .get("targets")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("fragment: 缺 targets"))?
                {
                    if t.is_null() {
                        targets.push(None);
                        continue;
                    }
                    targets.push(Some(ColorTargetState {
                        format: fmt_of(t)?,
                        blend: match t.get("blend") {
                            Some(b) if !b.is_null() => {
                                let comp = |c: &Value| -> Result<wgpu::BlendComponent> {
                                    Ok(wgpu::BlendComponent {
                                        src_factor: match c.get("srcFactor").and_then(Value::as_str)
                                        {
                                            Some(s) => {
                                                spec::must("blendFactor", s, spec::blend_factor)?
                                            }
                                            None => wgpu::BlendFactor::One,
                                        },
                                        dst_factor: match c.get("dstFactor").and_then(Value::as_str)
                                        {
                                            Some(s) => {
                                                spec::must("blendFactor", s, spec::blend_factor)?
                                            }
                                            None => wgpu::BlendFactor::Zero,
                                        },
                                        operation: match c.get("operation").and_then(Value::as_str)
                                        {
                                            Some(s) => {
                                                spec::must("blendOp", s, spec::blend_operation)?
                                            }
                                            None => wgpu::BlendOperation::Add,
                                        },
                                    })
                                };
                                Some(BlendState {
                                    color: comp(b.get("color").unwrap_or(&Value::Null))?,
                                    alpha: comp(b.get("alpha").unwrap_or(&Value::Null))?,
                                })
                            }
                            _ => None,
                        },
                        write_mask: ColorWrites::from_bits_truncate(
                            t.get("writeMask").and_then(Value::as_u64).unwrap_or(0xF) as u32,
                        ),
                    }));
                }
                Some(FragmentState {
                    module: fs_module,
                    entry_point: f.get("entryPoint").and_then(Value::as_str),
                    compilation_options: PipelineCompilationOptions {
                        constants: &fs_constants,
                        zero_initialize_workgroup_memory: true,
                    },
                    targets: &targets,
                })
            }
            _ => None,
        };

        let primitive_v = v.get("primitive").cloned().unwrap_or(Value::Null);
        let strip_index_format = opt_enum(primitive_v.get("stripIndexFormat"), spec::index_format)?;
        let primitive = PrimitiveState {
            topology: match primitive_v.get("topology").and_then(Value::as_str) {
                Some(s) => spec::must("topology", s, spec::primitive_topology)?,
                None => PrimitiveTopology::TriangleList,
            },
            strip_index_format,
            front_face: match primitive_v.get("frontFace").and_then(Value::as_str) {
                Some(s) => spec::must("frontFace", s, spec::front_face)?,
                None => wgpu::FrontFace::Ccw,
            },
            cull_mode: primitive_v
                .get("cullMode")
                .and_then(Value::as_str)
                .and_then(spec::face),
            unclipped_depth: primitive_v
                .get("unclippedDepth")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        };

        let depth_stencil = match v.get("depthStencil") {
            Some(d) if !d.is_null() => {
                let stencil_v = d.get("stencil").cloned().unwrap_or(Value::Null);
                let face = |fv: &Value| -> Result<StencilFaceState> {
                    Ok(StencilFaceState {
                        compare: match fv.get("compare").and_then(Value::as_str) {
                            Some(s) => spec::must("compare", s, spec::compare_function)?,
                            None => CompareFunction::Always,
                        },
                        fail_op: match fv.get("failOp").and_then(Value::as_str) {
                            Some(s) => spec::must("stencilOp", s, spec::stencil_operation)?,
                            None => StencilOperation::Keep,
                        },
                        depth_fail_op: match fv.get("depthFailOp").and_then(Value::as_str) {
                            Some(s) => spec::must("stencilOp", s, spec::stencil_operation)?,
                            None => StencilOperation::Keep,
                        },
                        pass_op: match fv.get("passOp").and_then(Value::as_str) {
                            Some(s) => spec::must("stencilOp", s, spec::stencil_operation)?,
                            None => StencilOperation::Keep,
                        },
                    })
                };
                let stencil = d.get("stencil").cloned().unwrap_or(Value::Null);
                Some(DepthStencilState {
                    format: fmt_of(d)?,
                    depth_write_enabled: Some(
                        d.get("depthWriteEnabled")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    ),
                    depth_compare: match d.get("depthCompare").and_then(Value::as_str) {
                        Some(s) => Some(spec::must("compare", s, spec::compare_function)?),
                        None => Some(CompareFunction::Always),
                    },
                    stencil: StencilState {
                        front: face(stencil.get("front").unwrap_or(&Value::Null))?,
                        back: face(stencil.get("back").unwrap_or(&Value::Null))?,
                        read_mask: stencil
                            .get("readMask")
                            .and_then(Value::as_u64)
                            .unwrap_or(0xFF_FF_FF_FF) as u32,
                        write_mask: stencil
                            .get("writeMask")
                            .and_then(Value::as_u64)
                            .unwrap_or(0xFF_FF_FF_FF) as u32,
                    },
                    bias: DepthBiasState {
                        constant: d.get("depthBias").and_then(Value::as_i64).unwrap_or(0) as i32,
                        slope_scale: d
                            .get("depthBiasSlopeScale")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0) as f32,
                        clamp: d
                            .get("depthBiasClamp")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0) as f32,
                    },
                })
            }
            _ => None,
        };

        let ms_v = v.get("multisample").cloned().unwrap_or(Value::Null);
        let multisample = MultisampleState {
            count: ms_v.get("count").and_then(Value::as_u64).unwrap_or(1) as u32,
            mask: ms_v.get("mask").and_then(Value::as_u64).unwrap_or(u64::MAX),
            alpha_to_coverage_enabled: ms_v
                .get("alphaToCoverageEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        };

        let layout = self.pipeline_layout_ref(v.get("layout"))?;
        let pipe = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: ph_label.as_deref(),
            layout,
            vertex: VertexState {
                module: vs_module,
                entry_point: vs_entry,
                compilation_options: vs_comp,
                buffers: &buffers,
            },
            primitive,
            depth_stencil,
            multisample,
            fragment,
            multiview_mask: None,
            cache: None,
        });
        self.pipeline_vertex_slots
            .insert(handle, buffers.len() as u32);
        Ok(pipe)
    }

    /// begin render pass：附件借用 self 的视图表，desc 在本作用域消费，
    /// 返回的 RenderPass 只借 encoder。
    fn begin_render_pass<'e>(
        &'e self,
        encoder: &'e mut CommandEncoder,
        v: &Value,
    ) -> Result<RenderPass<'e>> {
        let mut color_attachments = Vec::new();
        for (i, ca) in v
            .get("colorAttachments")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("render pass: 缺 colorAttachments"))?
            .iter()
            .enumerate()
        {
            if ca.is_null() {
                color_attachments.push(None);
                continue;
            }
            let view = self.view_ref(h_of(
                ca.get("view")
                    .ok_or_else(|| anyhow!("colorAttachments[{i}] 缺 view"))?,
            )?)?;
            let resolve_target = match ca.get("resolveTarget") {
                Some(rtv) if !rtv.is_null() => Some(self.view_ref(h_of(rtv)?)?),
                _ => None,
            };
            let load_v = ca.get("loadOp").and_then(Value::as_str).unwrap_or("load");
            let store_op = match ca.get("storeOp").and_then(Value::as_str) {
                Some("discard") => StoreOp::Discard,
                _ => StoreOp::Store,
            };
            color_attachments.push(Some(RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: Operations {
                    load: if load_v == "clear" {
                        let c = ca.get("clearValue").cloned().unwrap_or(Value::Null);
                        let at = |k: &str, idx: usize| -> f64 {
                            c.get(k)
                                .and_then(Value::as_f64)
                                .or_else(|| {
                                    c.as_array()
                                        .and_then(|a| a.get(idx))
                                        .and_then(Value::as_f64)
                                })
                                .unwrap_or(0.0)
                        };
                        LoadOp::Clear(Color {
                            r: at("r", 0),
                            g: at("g", 1),
                            b: at("b", 2),
                            a: at("a", 3),
                        })
                    } else {
                        LoadOp::Load
                    },
                    store: store_op,
                },
            }));
        }

        let depth_stencil_attachment = match v.get("depthStencilAttachment") {
            Some(d) if !d.is_null() => {
                let view = self.view_ref(h_of(
                    d.get("view")
                        .ok_or_else(|| anyhow!("depthStencilAttachment 缺 view"))?,
                )?)?;
                let depth_ops =
                    d.get("depthLoadOp")
                        .and_then(Value::as_str)
                        .map(|op| Operations::<f32> {
                            load: if op == "clear" {
                                LoadOp::Clear(
                                    d.get("depthClearValue")
                                        .and_then(Value::as_f64)
                                        .unwrap_or(1.0) as f32,
                                )
                            } else {
                                LoadOp::Load
                            },
                            store: match d.get("depthStoreOp").and_then(Value::as_str) {
                                Some("discard") => StoreOp::Discard,
                                _ => StoreOp::Store,
                            },
                        });
                let stencil_ops =
                    d.get("stencilLoadOp")
                        .and_then(Value::as_str)
                        .map(|op| Operations::<u32> {
                            load: if op == "clear" {
                                LoadOp::Clear(
                                    d.get("stencilClearValue")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(0) as u32,
                                )
                            } else {
                                LoadOp::Load
                            },
                            store: match d.get("stencilStoreOp").and_then(Value::as_str) {
                                Some("discard") => StoreOp::Discard,
                                _ => StoreOp::Store,
                            },
                        });
                Some(RenderPassDepthStencilAttachment {
                    view,
                    depth_ops,
                    stencil_ops,
                })
            }
            _ => None,
        };

        let occlusion_query_set = match v.get("occlusionQuerySet") {
            Some(q) if !q.is_null() => {
                let h = h_of(q)?;
                Some(
                    self.query_sets
                        .get(&h)
                        .ok_or_else(|| unknown("querySet", h))?,
                )
            }
            _ => None,
        };

        Ok(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &color_attachments,
            depth_stencil_attachment,
            timestamp_writes: None,
            occlusion_query_set,
            multiview_mask: None,
        }))
    }
}

fn res_kind(res: &WgpuResources, h: u32) -> Result<Kind> {
    res.kind_of
        .get(&h)
        .copied()
        .ok_or_else(|| anyhow!("句柄 {h} 未注册（kind 缺失）"))
}

/// Chrome/Tint 接受而 naga 30 拒绝的三类 WGSL 写法，进 naga 前的确定性归
/// 一化（幂等，结构不匹配保持原文，绝不引入新语义）：
/// 1. 深度纹理 textureLoad 标量 swizzle：深度纹理的 textureLoad 本就返回
///    标量，three/TSL 生成器仍按 vec4 写 `.x` 尾巴（naga 报 invalid field
///    accessor）。收集深度纹理声明名，对 `textureLoad( NAME, … )` 括号配
///    平，去掉闭括号后紧随的 `[xyzw]+`；其余 swizzle 不动。
/// 2. textureGather 的 f32 三参重载（texture, sampler, coords）：规范里
///    component 缺省 0，Dawn 接受；naga 只认 depth 三参与 f32 四参，把第
///    一参误当 component 报 const 错。对三参调用且第一参不是深度纹理名时
///    前插显式 `0`（与规范缺省一致）。
/// 3. 全字面量实参调用的浮点字面量物化（见 normalize_abstract_literal_calls）。
/// 4. `ptr<storage,…>` 函数参数的调用点专用化（见
///    normalize_storage_ptr_params）。
fn normalize_wgsl_text(raw: &str) -> String {
    normalize_storage_ptr_params(&normalize_abstract_literal_calls(&normalize_depth_load_swizzles(
        raw,
    )))
}

/// 规则 3：naga 30.0.1 对全字面量实参的内建调用不物化抽象类型（WGSL 规
/// 范应物化为 f32，Dawn 接受；naga 报 `Abstract types may only appear in
/// constant expressions`）。最小可证伪集合：仅当一个调用的所有顶层实参
/// 都是无后缀十进制数字字面量（可含正负号/科学计数法）时，给其中浮点字
/// 面量（含小数点或指数）补 `f` 后缀；整数字面量、已有 f/h/u/i 后缀、非
/// 字面量实参的调用一律不动；注释区跳过。嵌套调用各自独立判定——外层
/// 含非常量实参即不触发，且外层触发时实参全为字面量、不可能嵌套内层调
/// 用，改写区间天然不重叠。幂等：改完后实参带后缀，规则不再命中。
fn normalize_depth_load_swizzles(code: &str) -> String {
    let bytes = code.as_bytes();
    let mut names: Vec<&str> = Vec::new();
    for ty in [
        "texture_depth_2d_array",
        "texture_depth_multisampled_2d",
        "texture_depth_cube_array",
        "texture_depth_cube",
        "texture_depth_2d",
    ] {
        let mut from = 0usize;
        while let Some(rel) = code[from..].find(ty) {
            let start = from + rel;
            let end = start + ty.len();
            let prev_ok = code[..start]
                .chars()
                .next_back()
                .map_or(true, |c| !(c.is_ascii_alphanumeric() || c == '_'));
            let next_ok = code[end..]
                .chars()
                .next()
                .map_or(true, |c| !(c.is_ascii_alphanumeric() || c == '_'));
            if prev_ok && next_ok {
                // `var NAME : TYPE`：类型名前回扫 ` : ` 注解，再取变量名
                // ident 段。
                let mut s = start;
                while let Some(c) = code[..s].chars().next_back() {
                    if c.is_whitespace() {
                        s -= c.len_utf8();
                    } else {
                        break;
                    }
                }
                if code[..s].chars().next_back() == Some(':') {
                    s -= 1;
                    while let Some(c) = code[..s].chars().next_back() {
                        if c.is_whitespace() {
                            s -= c.len_utf8();
                        } else {
                            break;
                        }
                    }
                }
                let mut e = s;
                while let Some(c) = code[..e].chars().next_back() {
                    if c.is_ascii_alphanumeric() || c == '_' {
                        e -= c.len_utf8();
                    } else {
                        break;
                    }
                }
                if e < s {
                    names.push(&code[e..s]);
                }
            }
            from = end;
        }
    }
    // 待改点按原文坐标收集（[start, end) 替换为 text；嵌套 textureLoad 的
    // 内层区间落在外层参数里，两两不重叠），最后统一拼接。
    let mut cuts: Vec<(usize, usize, &'static str)> = Vec::new();
    for (pos, _) in code.match_indices("textureLoad") {
        let after = pos + "textureLoad".len();
        let mut i = after;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'(' {
            continue;
        }
        let open = i;
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        if !names.contains(&&code[name_start..i]) {
            continue;
        }
        let mut depth = 0i32;
        let mut j = open;
        while j < bytes.len() {
            match bytes[j] {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        if depth != 0 {
            continue;
        }
        let k = j + 1;
        if k < bytes.len() && bytes[k] == b'.' {
            let mut e = k + 1;
            while e < bytes.len() && matches!(bytes[e], b'x' | b'y' | b'z' | b'w') {
                e += 1;
            }
            if e > k + 1
                && (e >= bytes.len() || !(bytes[e].is_ascii_alphanumeric() || bytes[e] == b'_'))
            {
                cuts.push((j + 1, e, ""));
            }
        }
    }
    for (pos, _) in code.match_indices("textureGather") {
        let mut i = pos + "textureGather".len();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'(' {
            continue;
        }
        let open = i;
        let (close, segs) = top_level_call_span(bytes, open);
        if close.is_none() || segs.len() != 3 {
            continue;
        }
        let p0 = trim_span(bytes, segs[0].0, segs[0].1);
        let is_ident = p0.1 > p0.0
            && bytes[p0.0..p0.1]
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'_');
        if !is_ident || names.contains(&&code[p0.0..p0.1]) {
            continue;
        }
        cuts.push((p0.0, p0.0, "0, "));
    }
    if cuts.is_empty() {
        return code.to_string();
    }
    cuts.sort_unstable();
    let mut out = String::with_capacity(code.len());
    let mut copied = 0usize;
    for (s0, e0, text) in cuts {
        out.push_str(&code[copied..s0]);
        out.push_str(text);
        copied = e0;
    }
    out.push_str(&code[copied..]);
    out
}

fn normalize_abstract_literal_calls(code: &str) -> String {
    let bytes = code.as_bytes();
    let comment = wgsl_comment_mask(bytes);
    let mut cuts: Vec<(usize, usize, &'static str)> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if comment[i] || !(bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
            i += 1;
            continue;
        }
        if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
            i += 1;
            continue;
        }
        let s = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        if matches!(&code[s..i], "if" | "for" | "while" | "switch" | "return" | "loop") {
            continue;
        }
        let mut j = i;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= bytes.len() || bytes[j] != b'(' {
            continue;
        }
        let (close, segs) = top_level_call_span(bytes, j);
        let Some(close) = close else {
            continue;
        };
        if segs.is_empty() {
            continue;
        }
        let mut ins: Vec<usize> = Vec::new();
        let mut all = true;
        for (a, b) in &segs {
            match plain_decimal_literal_span(bytes, *a, *b) {
                Some((_, true, end)) => ins.push(end),
                Some((_, false, _)) => {}
                None => {
                    all = false;
                    break;
                }
            }
        }
        if all {
            for end in ins {
                cuts.push((end, end, "f"));
            }
        }
    }
    if cuts.is_empty() {
        return code.to_string();
    }
    cuts.sort_unstable();
    let mut out = String::with_capacity(code.len());
    let mut copied = 0usize;
    for (s0, e0, text) in cuts {
        out.push_str(&code[copied..s0]);
        out.push_str(text);
        copied = e0;
    }
    out.push_str(&code[copied..]);
    out
}

/// 顶层实参是否为无后缀十进制数字字面量；命中返回 (起, 是否浮点, 末)。
/// 浮点 = 含小数点或指数（这两种要补 `f`）；纯整数不加后缀；带后缀或其
/// 他尾随字符（含十六进制）一律不命中。
fn plain_decimal_literal_span(bytes: &[u8], a: usize, b: usize) -> Option<(usize, bool, usize)> {
    let (s, e) = trim_span(bytes, a, b);
    if s == e {
        return None;
    }
    let mut i = s;
    if bytes[i] == b'+' || bytes[i] == b'-' {
        i += 1;
        while i < e && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
    }
    let ds = i;
    while i < e && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == ds {
        return None;
    }
    let mut is_float = false;
    if i < e && bytes[i] == b'.' {
        is_float = true;
        i += 1;
        while i < e && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i < e && (bytes[i] == b'e' || bytes[i] == b'E') {
        is_float = true;
        i += 1;
        if i < e && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let es = i;
        while i < e && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == es {
            return None;
        }
    }
    if i != e {
        return None;
    }
    Some((s, is_float, e))
}

/// 调用 `(` 起的括号配平：返回 (闭括号位置, 顶层逗号分割的参数区间表，
/// 每段 [start, end) 不含逗号，末段到闭括号前)。
fn top_level_call_span(bytes: &[u8], open: usize) -> (Option<usize>, Vec<(usize, usize)>) {
    let mut depth = 0i32;
    let mut close = None;
    let mut j = open;
    while j < bytes.len() {
        match bytes[j] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(j);
                    break;
                }
            }
            _ => {}
        }
        j += 1;
    }
    let Some(close) = close else {
        return (None, Vec::new());
    };
    let mut segs: Vec<(usize, usize)> = Vec::new();
    let mut d2 = 0i32;
    let mut seg = open + 1;
    let mut k = open + 1;
    while k < close {
        match bytes[k] {
            b'(' => d2 += 1,
            b')' => d2 -= 1,
            b',' if d2 == 0 => {
                segs.push((seg, k));
                seg = k + 1;
            }
            _ => {}
        }
        k += 1;
    }
    segs.push((seg, close));
    (Some(close), segs)
}

fn trim_span(bytes: &[u8], a: usize, b: usize) -> (usize, usize) {
    let mut s = a;
    let mut e = b;
    while s < e && bytes[s].is_ascii_whitespace() {
        s += 1;
    }
    while e > s && bytes[e - 1].is_ascii_whitespace() {
        e -= 1;
    }
    (s, e)
}

fn wgsl_comment_mask(bytes: &[u8]) -> Vec<bool> {
    let mut comment = vec![false; bytes.len()];
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    comment[i] = true;
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                let mut depth = 0usize;
                while i < bytes.len() {
                    if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                        depth += 1;
                        comment[i] = true;
                        comment[i + 1] = true;
                        i += 2;
                    } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        depth -= 1;
                        comment[i] = true;
                        comment[i + 1] = true;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        comment[i] = true;
                        i += 1;
                    }
                }
            }
            _ => i += 1,
        }
    }
    comment
}

fn is_ident_bytes(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn is_ident_chain(text: &str) -> bool {
    !text.is_empty() && text.split('.').all(|seg| is_ident_bytes(seg.as_bytes()))
}

fn trailing_ident(text: &str) -> &str {
    let bytes = text.as_bytes();
    let trimmed = text.trim_end();
    let mut e = trimmed.len();
    let b = trimmed.as_bytes();
    while e > 0 && !(b[e - 1].is_ascii_alphanumeric() || b[e - 1] == b'_') {
        e -= 1;
    }
    let _ = bytes;
    let mut s = e;
    while s > 0 && (b[s - 1].is_ascii_alphanumeric() || b[s - 1] == b'_') {
        s -= 1;
    }
    &trimmed[s..e]
}

fn simple_ptr_arg_text(code: &str, bytes: &[u8], a: usize, b: usize) -> Option<String> {
    let (mut s, mut e) = trim_span(bytes, a, b);
    while s < e && (bytes[s] == b'(' || bytes[s].is_ascii_whitespace()) {
        if bytes[s] == b'(' {
            let mut depth = 0i32;
            let mut close = None;
            for k in s..e {
                match bytes[k] {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(k);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            match close {
                Some(c) if trim_span(bytes, c + 1, e) == (c + 1, c + 1) => {
                    s += 1;
                    e = c;
                }
                _ => break,
            }
        } else {
            s += 1;
        }
    }
    while e > s && bytes[e - 1].is_ascii_whitespace() {
        e -= 1;
    }
    if s >= e {
        return None;
    }
    let t = &code[s..e];
    if is_ident_chain(t) {
        return Some(t.to_string());
    }
    if t.starts_with('&') {
        let rest = t[1..].trim();
        if is_ident_chain(rest) {
            return Some(t.to_string());
        }
    }
    None
}

fn attr_scan_start(code: &str, bytes: &[u8], comment: &[bool], fn_pos: usize) -> usize {
    let mut a = fn_pos;
    loop {
        let mut p = a;
        while p > 0 && bytes[p - 1].is_ascii_whitespace() {
            p -= 1;
        }
        if p == 0 || comment[p - 1] {
            return a;
        }
        let mut at;
        if bytes[p - 1] == b')' {
            let mut depth = 0i32;
            let mut k = p;
            loop {
                if k == 0 || comment[k - 1] {
                    return a;
                }
                match bytes[k - 1] {
                    b')' => depth += 1,
                    b'(' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                k -= 1;
            }
            let mut q = k.saturating_sub(1);
            let ident_end = q;
            while q > 0 && (bytes[q - 1].is_ascii_alphanumeric() || bytes[q - 1] == b'_') {
                q -= 1;
            }
            if q == ident_end || q == 0 || bytes[q - 1] != b'@' {
                return a;
            }
            at = q - 1;
        } else {
            let mut q = p;
            while q > 0 && (bytes[q - 1].is_ascii_alphanumeric() || bytes[q - 1] == b'_') {
                q -= 1;
            }
            if q == p || q == 0 || bytes[q - 1] != b'@' {
                return a;
            }
            at = q - 1;
        }
        if at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_') {
            return a;
        }
        if comment[at] {
            return a;
        }
        a = at;
    }
}

struct WgslParam {
    name: String,
    storage_ptr: bool,
}

struct WgslFnDef {
    del_start: usize,
    span_end: usize,
    name: String,
    params: Vec<WgslParam>,
    params_span: (usize, usize),
    ret_text: String,
    body: (usize, usize),
}

fn split_toplevel(bytes: &[u8], comment: &[bool], a: usize, b: usize) -> Option<Vec<(usize, usize)>> {
    let mut segs = Vec::new();
    let mut depth = 0i32;
    let mut seg = a;
    for k in a..b {
        if comment[k] {
            return None;
        }
        match bytes[k] {
            b'(' | b'<' | b'[' => depth += 1,
            b')' | b'>' | b']' => depth -= 1,
            b',' if depth == 0 => {
                segs.push((seg, k));
                seg = k + 1;
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    segs.push((seg, b));
    Some(segs)
}

fn collect_wgsl_fn_defs(
    code: &str,
    bytes: &[u8],
    comment: &[bool],
) -> Option<Vec<WgslFnDef>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if comment[i] || !(bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
            i += 1;
            continue;
        }
        if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
            i += 1;
            continue;
        }
        let s = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        if &code[s..i] != "fn" {
            continue;
        }
        let mut j = i;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        let ns = j;
        while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
            j += 1;
        }
        if ns == j {
            return None;
        }
        let name = code[ns..j].to_string();
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= bytes.len() || bytes[j] != b'(' {
            return None;
        }
        let open = j;
        let mut depth = 0i32;
        let mut close = None;
        let mut k = open;
        while k < bytes.len() {
            match bytes[k] {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(k);
                        break;
                    }
                }
                _ => {}
            }
            if comment[k] {
                return None;
            }
            k += 1;
        }
        let Some(close) = close else {
            return None;
        };
        let Some(param_segs) = split_toplevel(bytes, comment, open + 1, close) else {
            return None;
        };
        let mut params = Vec::new();
        for (a, b) in param_segs {
            let (ps, pe) = trim_span(bytes, a, b);
            if ps == pe {
                return None;
            }
            let mut ci = ps;
            while ci < pe && bytes[ci] != b':' {
                ci += 1;
            }
            if ci == pe {
                return None;
            }
            let pname = trailing_ident(&code[ps..ci]);
            let pty = code[ci + 1..pe].trim();
            if !is_ident_bytes(pname.as_bytes()) || pty.is_empty() {
                return None;
            }
            let storage_ptr = pty.starts_with("ptr<storage")
                || pty.starts_with("ptr<workgroup")
                || pty.starts_with("ptr<uniform");
            params.push(WgslParam {
                name: pname.to_string(),
                storage_ptr,
            });
        }
        let mut r = close + 1;
        while r < bytes.len() && bytes[r].is_ascii_whitespace() {
            r += 1;
        }
        let mut ret_text = String::new();
        if code[r..].starts_with("->") {
            let arrow = r;
            r += 2;
            while r < bytes.len() && bytes[r] != b'{' {
                if comment[r] {
                    return None;
                }
                r += 1;
            }
            if r >= bytes.len() {
                return None;
            }
            let (ts, te) = trim_span(bytes, arrow, r);
            if ts == te {
                return None;
            }
            ret_text = code[ts..te].to_string();
        }
        while r < bytes.len() && bytes[r] != b'{' {
            r += 1;
        }
        if r >= bytes.len() {
            return None;
        }
        let body_open = r;
        let mut depth = 0i32;
        let mut body_close = None;
        let mut k = body_open;
        while k < bytes.len() {
            if !comment[k] {
                match bytes[k] {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            body_close = Some(k);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            k += 1;
        }
        let Some(body_close) = body_close else {
            return None;
        };
        out.push(WgslFnDef {
            del_start: attr_scan_start(code, bytes, comment, s),
            span_end: body_close + 1,
            name,
            params,
            params_span: (open, close),
            ret_text,
            body: (body_open + 1, body_close),
        });
    }
    Some(out)
}

struct StoragePtrSpec<'a> {
    code: &'a str,
    bytes: &'a [u8],
    fns: HashMap<&'a str, &'a WgslFnDef>,
    ptr_names: Vec<&'a str>,
    next: usize,
    done: HashMap<(&'a str, Vec<String>), String>,
    copies: Vec<(&'a str, String)>,
}

impl<'a> StoragePtrSpec<'a> {
    fn replace_calls(&mut self, text: &str) -> Option<(String, Vec<(usize, usize, String)>)> {
        let bytes = text.as_bytes();
        let comment = wgsl_comment_mask(bytes);
        let mut cuts: Vec<(usize, usize, String)> = Vec::new();
        let mut i = 0usize;
        while i < bytes.len() {
            if comment[i] || !(bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
                i += 1;
                continue;
            }
            if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
                i += 1;
                continue;
            }
            let s = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let name = &text[s..i];
            if !self.ptr_names.contains(&name) {
                continue;
            }
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= bytes.len() || bytes[j] != b'(' {
                continue;
            }
            let open = j;
            let (close, segs) = top_level_call_span(bytes, open);
            let Some(close) = close else {
                return None;
            };
            let f = *self.fns.get(name)?;
            if segs.len() != f.params.len() {
                return None;
            }
            let mut keep: Vec<&str> = Vec::new();
            let mut ptr_args: Vec<String> = Vec::new();
            for (k, p) in f.params.iter().enumerate() {
                let (a, b) = segs[k];
                let (ts, te) = trim_span(bytes, a, b);
                if (ts..te).any(|x| comment[x]) {
                    return None;
                }
                let t = &text[ts..te];
                if p.storage_ptr {
                    ptr_args.push(simple_ptr_arg_text(text, bytes, a, b)?);
                } else {
                    if t.is_empty() {
                        return None;
                    }
                    keep.push(t);
                }
            }
            let a_name = self.ptr_names.iter().find(|n| **n == name).copied()?;
            let copy = self.specialize(a_name, ptr_args)?;
            cuts.push((s, close + 1, format!("{copy}({})", keep.join(", "))));
        }
        if cuts.is_empty() {
            return Some((text.to_string(), cuts));
        }
        cuts.sort();
        for w in cuts.windows(2) {
            if w[0].1 > w[1].0 {
                return None;
            }
        }
        let mut out = String::with_capacity(text.len());
        let mut copied = 0usize;
        for (s0, e0, t) in &cuts {
            out.push_str(&text[copied..*s0]);
            out.push_str(t);
            copied = *e0;
        }
        out.push_str(&text[copied..]);
        Some((out, cuts))
    }

    fn specialize(&mut self, name: &'a str, ptr_args: Vec<String>) -> Option<String> {
        if let Some(existing) = self.done.get(&(name, ptr_args.clone())) {
            return Some(existing.clone());
        }
        let f = *self.fns.get(name)?;
        let body_raw = &self.code[f.body.0..f.body.1];
        let bbytes = body_raw.as_bytes();
        let bcomment = wgsl_comment_mask(bbytes);
        let mut cuts: Vec<(usize, usize, String)> = Vec::new();
        let ptr_params: Vec<&WgslParam> = f.params.iter().filter(|p| p.storage_ptr).collect();
        for (pi, p) in ptr_params.iter().enumerate() {
            let arg = ptr_args.get(pi)?;
            let pname = p.name.as_bytes();
            let mut k = 0usize;
            while k < bbytes.len() {
                if bcomment[k] || bbytes[k] != pname[0] {
                    k += 1;
                    continue;
                }
                if k > 0 && (bbytes[k - 1].is_ascii_alphanumeric() || bbytes[k - 1] == b'_') {
                    k += 1;
                    continue;
                }
                let st = k;
                let mut e = k;
                while e < bbytes.len() && e - st < pname.len() && bbytes[e] == pname[e - st] {
                    e += 1;
                }
                if e - st == pname.len()
                    && (e >= bbytes.len()
                        || !(bbytes[e].is_ascii_alphanumeric() || bbytes[e] == b'_'))
                {
                    let repl = if arg.starts_with('&') {
                        format!("({arg})")
                    } else {
                        arg.clone()
                    };
                    cuts.push((st, e, repl));
                    k = e;
                    continue;
                }
                k += 1;
            }
        }
        cuts.sort();
        for w in cuts.windows(2) {
            if w[0].1 > w[1].0 {
                return None;
            }
        }
        let mut body = String::with_capacity(body_raw.len());
        let mut copied = 0usize;
        for (s0, e0, t) in &cuts {
            body.push_str(&body_raw[copied..*s0]);
            body.push_str(t);
            copied = *e0;
        }
        body.push_str(&body_raw[copied..]);
        let (body, _) = self.replace_calls(&body)?;
        let keep: Vec<String> = {
            let bytes = self.bytes;
            let comment = wgsl_comment_mask(bytes);
            let (open, close) = f.params_span;
            let segs = split_toplevel(bytes, &comment, open + 1, close)?;
            let mut types: HashMap<String, String> = HashMap::new();
            for (a, b) in segs {
                let (ps, pe) = trim_span(bytes, a, b);
                if ps == pe {
                    return None;
                }
                let mut ci = ps;
                while ci < pe && bytes[ci] != b':' {
                    ci += 1;
                }
                if ci == pe {
                    return None;
                }
                types.insert(
                    trailing_ident(&self.code[ps..ci]).to_string(),
                    self.code[ci + 1..pe].trim().to_string(),
                );
            }
            f.params
                .iter()
                .filter(|p| !p.storage_ptr)
                .map(|p| {
                    let t = types.get(&p.name)?;
                    Some(format!("{}: {}", p.name, t))
                })
                .collect::<Option<Vec<String>>>()?
        };
        let copy = format!("{}__oc{}", name, self.next);
        self.next += 1;
        let ret = f.ret_text.clone();
        let text = format!("fn {copy}({}) {ret} {{{body}\n}}", keep.join(", "));
        self.done.insert((name, ptr_args), copy.clone());
        self.copies.push((name, text.clone()));
        Some(copy)
    }

    fn run(&mut self) -> Option<String> {
        let code = self.code;
        let bytes = self.bytes;
        let comment = wgsl_comment_mask(bytes);
        let mut call_cuts: Vec<(usize, usize, String)> = Vec::new();
        let mut i = 0usize;
        while i < bytes.len() {
            if comment[i] || !(bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
                i += 1;
                continue;
            }
            if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
                i += 1;
                continue;
            }
            let s = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let name = &code[s..i];
            let is_ptr = self.ptr_names.contains(&name);
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if !is_ptr || j >= bytes.len() || bytes[j] != b'(' {
                continue;
            }
            let f = *self.fns.get(name)?;
            if self
                .ptr_names
                .iter()
                .any(|n| (self.fns[*n].del_start..self.fns[*n].span_end).contains(&s))
            {
                continue;
            }
            let open = j;
            let (close, segs) = top_level_call_span(bytes, open);
            let Some(close) = close else {
                return None;
            };
            if segs.len() != f.params.len() {
                return None;
            }
            let mut keep: Vec<&str> = Vec::new();
            let mut ptr_args: Vec<String> = Vec::new();
            for (k, p) in f.params.iter().enumerate() {
                let (a, b) = segs[k];
                let (ts, te) = trim_span(bytes, a, b);
                if (ts..te).any(|x| comment[x]) {
                    return None;
                }
                let t = &code[ts..te];
                if p.storage_ptr {
                    ptr_args.push(simple_ptr_arg_text(code, bytes, a, b)?);
                } else {
                    if t.is_empty() {
                        return None;
                    }
                    keep.push(t);
                }
            }
            let copy = self.specialize(name, ptr_args)?;
            call_cuts.push((s, close + 1, format!("{copy}({})", keep.join(", "))));
        }
        let mut cuts: Vec<(usize, usize, String)> = call_cuts;
        for f in self.fns.values() {
            if !f.params.iter().any(|p| p.storage_ptr) {
                continue;
            }
            let mut repl = String::new();
            for (owner, text) in &self.copies {
                if *owner == f.name {
                    repl.push('\n');
                    repl.push_str(text);
                }
            }
            cuts.push((f.del_start, f.span_end, repl));
        }
        cuts.sort();
        for w in cuts.windows(2) {
            if w[0].1 > w[1].0 {
                return None;
            }
        }
        let mut out = String::with_capacity(code.len());
        let mut copied = 0usize;
        for (s0, e0, t) in &cuts {
            out.push_str(&code[copied..*s0]);
            out.push_str(t);
            copied = *e0;
        }
        out.push_str(&code[copied..]);
        Some(out)
    }
}

fn normalize_storage_ptr_params(code: &str) -> String {
    if code.contains("__oc") {
        return code.to_string();
    }
    let bytes = code.as_bytes();
    let comment = wgsl_comment_mask(bytes);
    let Some(fns) = collect_wgsl_fn_defs(code, bytes, &comment) else {
        return code.to_string();
    };
    let mut by_name: HashMap<&str, &WgslFnDef> = HashMap::new();
    for f in &fns {
        if by_name.insert(f.name.as_str(), f).is_some() {
            return code.to_string();
        }
    }
    let ptr_names: Vec<&str> = fns
        .iter()
        .filter(|f| f.params.iter().any(|p| p.storage_ptr))
        .map(|f| f.name.as_str())
        .collect();
    if ptr_names.is_empty() {
        return code.to_string();
    }
    let mut spec = StoragePtrSpec {
        code,
        bytes,
        fns: by_name,
        ptr_names,
        next: 0,
        done: HashMap::new(),
        copies: Vec::new(),
    };
    spec.run().unwrap_or_else(|| code.to_string())
}

fn constants_of(stage: &Value) -> Result<Vec<(&str, f64)>> {
    let mut out = Vec::new();
    if let Some(map) = stage.get("constants").and_then(Value::as_object) {
        for (k, vv) in map {
            out.push((
                k.as_str(),
                vv.as_f64().ok_or_else(|| anyhow!("常量 {k} 非数值"))?,
            ));
        }
    }
    Ok(out)
}

// ── readback ────────────────────────────────────────────────────────

fn half_f32(h: u16) -> f32 {
    let sign = ((h >> 15) & 1) as u32;
    let exp = ((h >> 10) & 0x1f) as u32;
    let frac = (h & 0x3ff) as u32;
    let bits = if exp == 0 {
        if frac == 0 {
            sign << 31
        } else {
            let mut e = 0u32;
            let mut m = frac;
            while m & 0x400 == 0 {
                m <<= 1;
                e += 1;
            }
            (sign << 31) | ((113 - e) << 23) | ((m & 0x3ff) << 13)
        }
    } else if exp == 31 {
        (sign << 31) | (0xff << 23) | (frac << 13)
    } else {
        (sign << 31) | ((exp + 112) << 23) | (frac << 13)
    };
    f32::from_bits(bits)
}

/// 回读以纹理真实 size/format 为准：bytes/px 按格式计算，bgra8 做 BGRA→RGBA
/// 通道重排，rgba16float 做确定性 half→u8（clamp 0..1）转换；其余格式直接
/// 报错（回读契约是 RGBA8）。
fn readback_rgba(rt: &WgpuRuntime, res: &mut WgpuResources, tex: &Texture) -> Result<Vec<u8>> {
    let size = tex.size();
    let (w, h) = (size.width, size.height);
    let (bpp, swap_bgra, half) = match tex.format() {
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => (4usize, false, false),
        TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb => (4, true, false),
        TextureFormat::Rgba16Float => (8, false, true),
        f => bail!("opencat-wgpu-readback: 不支持的输出格式 {f:?}（支持 rgba8/bgra8/rgba16float）"),
    };
    let row = w as usize * 4;
    let bpr = w as usize * bpp;
    let bpr_aligned = bpr.div_ceil(256) * 256;
    let size = (bpr_aligned as u64)
        .checked_mul(h as u64)
        .ok_or_else(|| anyhow!("opencat-wgpu-readback: buffer 大小溢出"))?;
    let read_buf = match res.readback_buf.take() {
        Some(b) if b.size() >= size => b,
        _ => rt.device.create_buffer(&BufferDescriptor {
            label: Some("opencat-wgpu-readback"),
            size,
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
    };
    let mut enc = rt.device.create_command_encoder(&CommandEncoderDescriptor {
        label: Some("opencat-wgpu-readback"),
    });
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        TexelCopyBufferInfo {
            buffer: &read_buf,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bpr_aligned as u32),
                rows_per_image: None,
            },
        },
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    rt.queue.submit([enc.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    read_buf.map_async(MapMode::Read, 0..size, move |r| {
        let _ = tx.send(r);
    });
    match rt.device.poll(PollType::wait_indefinitely()) {
        Ok(_) => {}
        Err(e) => return Err(anyhow!("wgpu readback: poll 失败: {e}")),
    }
    rx.recv()
        .map_err(|_| anyhow!("wgpu readback: 回调丢失"))?
        .map_err(|e| anyhow!("wgpu readback: map_async 失败: {e}"))?;
    // 行重排（256 对齐）+ 通道重排/格式转换。
    let mut rgba = vec![0u8; row * h as usize];
    {
        let mapped = read_buf
            .get_mapped_range(0..size)
            .map_err(|e| anyhow!("wgpu readback: get_mapped_range 失败: {e}"))?;
        for r in 0..h as usize {
            let src = &mapped[r * bpr_aligned..r * bpr_aligned + bpr];
            let dst = &mut rgba[r * row..(r + 1) * row];
            if half {
                for px in 0..w as usize {
                    for c in 0..4 {
                        let bits = u16::from_le_bytes([src[px * 8 + c * 2], src[px * 8 + c * 2 + 1]]);
                        let v = half_f32(bits).clamp(0.0, 1.0);
                        dst[px * 4 + c] = (v * 255.0 + 0.5) as u8;
                    }
                }
            } else if swap_bgra {
                for px in 0..w as usize {
                    dst[px * 4] = src[px * 4 + 2];
                    dst[px * 4 + 1] = src[px * 4 + 1];
                    dst[px * 4 + 2] = src[px * 4];
                    dst[px * 4 + 3] = src[px * 4 + 3];
                }
            } else {
                dst.copy_from_slice(src);
            }
        }
    }
    read_buf.unmap();
    res.readback_buf = Some(read_buf);
    Ok(rgba)
}

// ── payload 原始读取 ────────────────────────────────────────────────

fn u32(p: &[u8], at: usize) -> Result<u32> {
    p.get(at..at + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| anyhow!("payload 截断"))
}
fn i32(p: &[u8], at: usize) -> Result<i32> {
    p.get(at..at + 4)
        .map(|s| i32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| anyhow!("payload 截断"))
}
fn u64at(p: &[u8], at: usize) -> Result<u64> {
    p.get(at..at + 8)
        .map(|s| u64::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| anyhow!("payload 截断"))
}
fn range<'a>(bytes: &'a [u8], ranges: &'a [TableRange], id: usize) -> Result<&'a [u8]> {
    let r = ranges
        .get(id)
        .ok_or_else(|| anyhow!("range id {id} 越界"))?;
    bytes
        .get(r.start as usize..(r.start + r.len) as usize)
        .ok_or_else(|| anyhow!("range {id} 字节越界"))
}
fn json_at(id: usize, bytes: &[u8], ranges: &[TableRange]) -> Result<Value> {
    serde_json::from_slice(range(bytes, ranges, id)?)
        .map_err(|e| anyhow!("描述符 JSON 解析失败: {e}"))
}

// ── JSON → wgpu 辅助 ────────────────────────────────────────────────

fn unknown(kind: &str, h: u32) -> anyhow::Error {
    anyhow!("未知 {kind} 句柄 {h}（首帧后销毁或未创建）")
}

fn adapter_pick_error(
    instance: &Instance,
    backends: wgpu::Backends,
    e: wgpu::RequestAdapterError,
) -> anyhow::Error {
    let listed = pollster::block_on(instance.enumerate_adapters(backends));
    let mut msg = format!("wgpu: request_adapter 失败: {e}; backends={backends:?}");
    if listed.is_empty() {
        msg.push_str(" 下无可用 adapter");
    } else {
        msg.push_str(&format!(" 下有 {} 个 adapter:", listed.len()));
        for a in &listed {
            let i = a.get_info();
            msg.push_str(&format!("\n  - {:?} {} ({})", i.backend, i.name, i.driver));
        }
    }
    anyhow!(msg)
}

fn h_of(v: &Value) -> Result<u32> {
    v.get("h")
        .and_then(Value::as_u64)
        .map(|h| h as u32)
        .ok_or_else(|| anyhow!("句柄包装 {{\"h\":..}} 缺失: {v}"))
}

fn field_u32(v: &Value, k: &str) -> Result<u32> {
    v.get(k)
        .and_then(Value::as_u64)
        .map(|x| x as u32)
        .ok_or_else(|| anyhow!("字段 {k} 缺失或非数值"))
}

fn u32_opt(v: Option<&Value>) -> Option<u32> {
    v.and_then(Value::as_u64).map(|x| x as u32)
}

fn extent_of(v: &Value) -> Result<Extent3d> {
    // GPUExtent3D 双形：sequence [w, h?, d?] 或 dict {width, height,
    // depthOrArrayLayers}（与 origin_of 同一自由度；录制面 size 走数组）。
    if let Some(a) = v.as_array() {
        let at = |i: usize| -> u32 { a.get(i).and_then(Value::as_u64).unwrap_or(1) as u32 };
        return Ok(Extent3d {
            width: at(0),
            height: at(1),
            depth_or_array_layers: at(2),
        });
    }
    Ok(Extent3d {
        width: v.get("width").and_then(Value::as_u64).unwrap_or(1) as u32,
        height: v.get("height").and_then(Value::as_u64).unwrap_or(1) as u32,
        depth_or_array_layers: v
            .get("depthOrArrayLayers")
            .and_then(Value::as_u64)
            .unwrap_or(1) as u32,
    })
}

fn origin_of(v: Option<&Value>) -> Origin3d {
    let v = v.cloned().unwrap_or(Value::Null);
    let at = |i: usize| -> u32 {
        v.as_array()
            .and_then(|a| a.get(i))
            .and_then(Value::as_u64)
            .map(|x| x as u32)
            .or_else(|| {
                v.get(["x", "y", "z"][i])
                    .and_then(Value::as_u64)
                    .map(|x| x as u32)
            })
            .unwrap_or(0)
    };
    Origin3d {
        x: at(0),
        y: at(1),
        z: at(2),
    }
}

fn view_desc_of(v: &Value) -> Result<TextureViewDescriptor<'_>> {
    Ok(TextureViewDescriptor {
        label: None,
        format: v
            .get("format")
            .and_then(Value::as_str)
            .map(|s| spec::must("format", s, spec::texture_format))
            .transpose()?,
        dimension: opt_enum(v.get("dimension"), spec::texture_view_dimension)?,
        usage: None,
        aspect: opt_enum(v.get("aspect"), spec::texture_aspect)?.unwrap_or(TextureAspect::All),
        base_mip_level: v.get("baseMipLevel").and_then(Value::as_u64).unwrap_or(0) as u32,
        mip_level_count: u32_opt(v.get("mipLevelCount")),
        base_array_layer: v.get("baseArrayLayer").and_then(Value::as_u64).unwrap_or(0) as u32,
        array_layer_count: u32_opt(v.get("arrayLayerCount")),
    })
}

fn fmt_of(v: &Value) -> Result<TextureFormat> {
    let s = v
        .get("format")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("描述符缺 format"))?;
    spec::must("format", s, spec::texture_format)
}

/// 必填枚举：JSON 缺字段用 default，给了就按 spec 名解析（解析失败报错）。
fn enum_or<T: Copy>(v: Option<&Value>, p: fn(&str) -> Option<T>, default: T) -> Result<T> {
    match v.and_then(Value::as_str) {
        Some(s) => p(s).ok_or_else(|| anyhow!("无法解析枚举 '{s}'")),
        None => Ok(default),
    }
}

fn opt_enum<T: Copy>(v: Option<&Value>, p: fn(&str) -> Option<T>) -> Result<Option<T>> {
    match v.and_then(Value::as_str) {
        Some(s) => p(s).map(Some).ok_or_else(|| anyhow!("无法解析枚举 '{s}'")),
        None => Ok(None),
    }
}

fn binding_type_of(e: &Value) -> Result<BindingType> {
    if let Some(b) = e.get("buffer") {
        return Ok(BindingType::Buffer {
            ty: match b.get("type").and_then(Value::as_str).unwrap_or("uniform") {
                // WebGPU 规范词汇（GPUBindGroupLayoutEntry.buffer.type）：
                // 'storage' = 可写存储缓冲（LOAD|STORE），'read-only-storage'
                // 才是只读。'mutable-storage' 是 g-device-api 方言的历史名。
                "storage" | "mutable-storage" => BufferBindingType::Storage { read_only: false },
                "read-only-storage" => BufferBindingType::Storage { read_only: true },
                _ => BufferBindingType::Uniform,
            },
            has_dynamic_offset: b
                .get("hasDynamicOffset")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            min_binding_size: b
                .get("minBindingSize")
                .and_then(Value::as_u64)
                .and_then(NonZeroU64::new),
        });
    }
    if let Some(s) = e.get("sampler") {
        return Ok(BindingType::Sampler(
            match s.get("type").and_then(Value::as_str).unwrap_or("filtering") {
                "non-filtering" => SamplerBindingType::NonFiltering,
                "comparison" => SamplerBindingType::Comparison,
                _ => SamplerBindingType::Filtering,
            },
        ));
    }
    if let Some(t) = e.get("texture") {
        return Ok(BindingType::Texture {
            sample_type: match t
                .get("sampleType")
                .and_then(Value::as_str)
                .unwrap_or("float")
            {
                "unfilterable-float" => TextureSampleType::Float { filterable: false },
                "depth" => TextureSampleType::Depth,
                "sint" => TextureSampleType::Sint,
                "uint" => TextureSampleType::Uint,
                _ => TextureSampleType::Float { filterable: true },
            },
            view_dimension: opt_enum(t.get("viewDimension"), spec::texture_view_dimension)?
                .unwrap_or(TextureViewDimension::D2),
            multisampled: t
                .get("multisampled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
    }
    if let Some(s) = e.get("storageTexture") {
        return Ok(BindingType::StorageTexture {
            access: match s
                .get("access")
                .and_then(Value::as_str)
                .unwrap_or("write-only")
            {
                "read-only" => wgpu::StorageTextureAccess::ReadOnly,
                "read-write" => wgpu::StorageTextureAccess::ReadWrite,
                _ => wgpu::StorageTextureAccess::WriteOnly,
            },
            format: fmt_of(s)?,
            view_dimension: opt_enum(s.get("viewDimension"), spec::texture_view_dimension)?
                .unwrap_or(TextureViewDimension::D2),
        });
    }
    bail!("BGL entry: 无 buffer/sampler/texture/storageTexture 之一")
}
