//! WebGPU 录制面回归：V8 realm 驱动 `webgpu_api.js`（生产 runtime 装配链），
//! 覆盖 three.js WebGPURenderer 实测踩出的三个通用缺口：
//!
//! 1. **pre-configure 设备命令 pending**：three 的 `WebGPUBackend` 懒求值
//!    `context`，首帧渲染目标纹理创建先于 `getContext('webgpu')/configure`
//!    （r168+ 起的调用序）。录制面必须把无 canvas 期间的设备命令按调用序
//!    暂存，configure 时 flush 到该 canvas 流头。
//! 2. **重复 blob intern 去重**：pending 伪 range id 与 core 流内容寻址
//!    intern 的首现下标必须一一对应——重复 shader/descriptor blob 复用同
//!    id，flush 断言保底（漂移即抛，不静默错位 payload）。
//! 3. **活尺寸 resize**：页面可先探 `getContext('webgpu')` 后设
//!    `canvas.width/height`（three 的 `renderer.setSize` 任意时刻可调）；
//!    流头必须按最新 drawingBuffer 尺寸重开，否则执行端 depth/color
//!    attachment 尺寸失配（wgpu validation error，输出黑帧）。
//!
//! 执行层走真 wgpu/Vulkan 设备（非替身）：clear 红整帧回填断言。

use opencat_core::ir::draw_types::TableRange;
use opencat_core::ir::generated_image::GeneratedImageId;
use opencat_core::ir::gpu_stream::{GpuOpFrame, GpuSection, GpuStream};
use opencat_core::ir::media_plan::FrameGeneratedImage;
use opencat_core::ir::media_plan::FrameMediaPlan;
use opencat_core::script::host::ScriptHost;
use opencat_core::script::js_context::JsContext;
use opencat_core::script::realm::ScriptRealm;

use crate::gpu::wgpu_executor::WgpuStreamExecutor;
use crate::script::V8JsContext;

/// GPU 回归不许静默 skip：跑它就是要真 Vulkan 设备证据。
fn require_gpu_env() {
    if std::env::var_os("OC_ANGLE_DIR").is_none() {
        panic!(
            "OC_ANGLE_DIR is not set — this regression drives the real wgpu/Vulkan \
             device and must not silently skip. Set OC_ANGLE_DIR=$REPO/tools/angle-linux \
             (and the LD_PRELOAD/VK_ICD_FILENAMES env from scripts/regression-gate.sh) \
             or exclude this test explicitly."
        );
    }
}

/// 同款驱动 JS：模拟 three.js WebGPURenderer 首帧调用序（异步 device 就绪
/// 后：pre-configure 资源创建（含重复 blob）→ 先探 canvas 上下文（300×150
/// 注册）→ 尺寸 re-entry（8×8）→ configure → pass clear → submit）。
const PROBE_JS: &str = r#"
globalThis.__probe = { done: false, error: null };
try {
    navigator.gpu.requestAdapter().then(function (adapter) {
        return adapter.requestDevice({});
    }).then(function (device) {
        // Pre-configure device commands (three order: render-target textures
        // exist before getContext/configure). The WGSL blob is interned twice
        // on purpose: parked intern ids must dedup by content.
        var WGSL = '@vertex fn vs_main(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> { var p = array<vec4<f32>, 3>(vec4<f32>(-1.0, -1.0, 0.5, 1.0), vec4<f32>(3.0, -1.0, 0.5, 1.0), vec4<f32>(-1.0, 3.0, 0.5, 1.0)); return p[vi]; }';
        device.createShaderModule({ code: WGSL });
        device.createShaderModule({ code: WGSL });
        device.createTexture({ size: { width: 4, height: 4 }, format: 'rgba8unorm', usage: 0x10 | 0x4 });
        device.queue.writeBuffer(
            device.createBuffer({ size: 64, usage: 0x40 | 0x8 }),
            0,
            new Uint8Array(64)
        );
        // Canvas context probed BEFORE the page sizes it (300x150 default).
        var cc = globalThis.ctx.getContext('wg-canvas', 'webgpu', {}, 300, 150);
        // Resize re-entry: the element face forwards the new drawingBuffer.
        globalThis.ctx.getContext('wg-canvas', 'webgpu', {}, 8, 8);
        cc.configure({ device: device, format: 'bgra8unorm', alphaMode: 'opaque', usage: 0x40 | 0x4 });
        var view = cc.getCurrentTexture().createView({});
        var enc = device.createCommandEncoder();
        var pass = enc.beginRenderPass({
            colorAttachments: [{
                view: view,
                clearValue: { r: 1, g: 0, b: 0, a: 1 },
                loadOp: 'clear',
                storeOp: 'store',
            }],
        });
        pass.end();
        device.queue.submit([enc.finish()]);
        globalThis.__probe.done = true;
    });
} catch (e) {
    globalThis.__probe.error = String(e);
}
"#;

fn realm_with_js(js: &str) -> ScriptRealm<V8JsContext> {
    let mut realm = ScriptRealm::new(V8JsContext::new().expect("v8 context")).expect("realm");
    // 触发 runtime 装配（RUNTIME_MANIFEST：node_style/dom/webgl/webgpu 全链）。
    let _ = ScriptHost::install(&mut realm, "void 0;").expect("install driver");
    realm.ctx().eval_json(js).expect("probe js eval");
    // requestAdapter→requestDevice 是 promise 链：drain 到链尾（有界，防挂）。
    for _ in 0..8 {
        if realm
            .ctx()
            .eval_json("globalThis.__probe.done === true")
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            break;
        }
        realm.ctx().run_microtasks();
    }
    realm
}

fn realm_with_probe() -> ScriptRealm<V8JsContext> {
    realm_with_js(PROBE_JS)
}

#[test]
fn webgpu_pending_flush_dedup_resize_end_to_end() {
    require_gpu_env();
    let realm = realm_with_probe();

    let probe = realm.ctx().eval_json("globalThis.__probe").expect("probe json");
    assert_eq!(
        probe.get("done").and_then(|v| v.as_bool()),
        Some(true),
        "probe script did not finish: {:?}",
        probe.get("error")
    );
    assert!(
        probe.get("error").and_then(|v| v.as_str()).is_none(),
        "probe threw inside the recording face: {:?}",
        probe.get("error")
    );

    let records = realm.ctx().with_store_mut(|s| s.take_gpu_streams());
    assert_eq!(records.len(), 1, "exactly one webgpu stream expected");
    let record = &records[0];
    assert_eq!(record.backend, 1, "stream must record as WebGPU backend");
    // Resize must win: the stream header carries the LATEST drawingBuffer
    // size (8x8), not the stale first-probe size (300x150).
    assert_eq!((record.width, record.height), (8, 8));

    // 镜像 realm.rs export_gpu_streams 的 record→GpuStream 映射（测试面直喂
    // 执行器；同帧重放语义由 backend_dispatch_tests 覆盖）。
    let image_id = GeneratedImageId::from_key(format!("test:webgpu-realm:{}", record.target_id).as_str());
    let stream = GpuStream {
        image_id,
        target_id: record.target_id.clone(),
        width: record.width,
        height: record.height,
        backend: opencat_core::ir::GpuBackend::WebGPU,
        attrs: opencat_core::ir::gpu_stream::ContextAttrs::unpack(record.attrs_bits),
        ops: GpuOpFrame {
            ops: record.ops.clone(),
            bytes: record.bytes.clone(),
            byte_ranges: record.byte_ranges.clone(),
        },
    };

    let mut plan = FrameMediaPlan::default();
    plan.generated_images.push(FrameGeneratedImage {
        id: image_id,
        width: record.width,
        height: record.height,
        rgba: std::sync::Arc::from(Vec::<u8>::new()),
        gpu: None,
    });
    let mut executor = WgpuStreamExecutor::new();
    executor
        .execute(&[&stream], &mut plan)
        .expect("wgpu executor must replay the recorded stream");

    let entry = &plan.generated_images[0];
    assert_eq!(entry.rgba.len(), (8 * 8 * 4) as usize);
    for px in entry.rgba.chunks_exact(4) {
        assert_eq!(px, &[255, 0, 0, 255], "every pixel must be the clear red");
    }
}

// ── pending intern 去重的 CPU 录制面回归（无 GPU；断言实际流字节）──────
//
// 背景（2026-11-20 主代理真实函数反例）：旧 pendingInternKey 只采样
// length+首48尾48，两个 256 字节零数组仅 [128] 不同即命中同 key——第二个
// blob 不进 flush，静默把第二条命令的 range 接到第一个 blob 的数据上。
// 修复后：采样仅作 bucket，bucket 命中必须逐字节等值才复用 parked id。
//
// 断言直接读 GpuStreamRecord 的 ops/bytes/byte_ranges（实际流字节，非
// 执行端 proxy），不需要 wgpu/Vulkan 设备——可在纯 CPU 环境跑。

use opencat_core::ir::gpu_stream::wgpu_opcode;

/// 解析录制流 ops，按 PAYLOAD_LEN 表步进，返回每条 QUEUE_WRITE_BUFFER 的
/// (buffer_offset, range_id)。（只收 pub 字段切片：GpuStreamRecord 未公开
/// re-export，不为测试扩张 core API。）
fn write_buffer_ops(ops: &[u8]) -> Vec<(u64, u32)> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < ops.len() {
        let opcode = ops[pos];
        let len = wgpu_opcode::PAYLOAD_LEN[opcode as usize]
            .unwrap_or_else(|| panic!("unexpected variable-length opcode {} in probe stream", opcode));
        let payload = &ops[pos + 1..pos + 1 + len as usize];
        if opcode == wgpu_opcode::QUEUE_WRITE_BUFFER {
            let offset = u64::from_le_bytes(payload[4..12].try_into().expect("offset u64"));
            let range = u32::from_le_bytes(payload[12..16].try_into().expect("range u32"));
            out.push((offset, range));
        }
        pos += 1 + len as usize;
    }
    out
}

/// 取 intern 池中 range id 对应的实际字节。
fn range_bytes<'a>(bytes: &'a [u8], ranges: &'a [TableRange], range: u32) -> &'a [u8] {
    let r = ranges
        .get(range as usize)
        .unwrap_or_else(|| panic!("range id {} not in byte_ranges", range));
    &bytes[r.start as usize..(r.start + r.len) as usize]
}

/// 配置前的两次 queue.writeBuffer park 成 pending；configure flush 后流里
/// 必须是两条真实 QUEUE_WRITE_BUFFER。probe 只造 buffer+writeBuffer，不造
/// shader/pass，让 intern 池内容可预测。`$first`/`$second` 是两次写入的
/// JS 变量名（回归 1 传同名 → 完全相同 bytes；回归 2 传 a/b → 仅 [128] 不同）。
macro_rules! write_buffer_probe_js {
    ($first:expr, $second:expr) => {
        concat!(
            r#"
globalThis.__probe = { done: false, error: null };
try {
    navigator.gpu.requestAdapter().then(function (adapter) {
        return adapter.requestDevice({});
    }).then(function (device) {
        var buf = device.createBuffer({ size: 256, usage: 0x40 | 0x8 });
        var a = new Uint8Array(256);
        var b = new Uint8Array(256); b[128] = 1;
        device.queue.writeBuffer(buf, 0, "#,
            $first,
            r#");
        device.queue.writeBuffer(buf, 0, "#,
            $second,
            r#");
        var cc = globalThis.ctx.getContext('wg-cpu', 'webgpu', {}, 8, 8);
        cc.configure({ device: device, format: 'bgra8unorm', alphaMode: 'opaque', usage: 0x40 | 0x4 });
        globalThis.__probe.done = true;
    });
} catch (e) {
    globalThis.__probe.error = String(e);
}
"#
        )
    };
}

fn assert_probe_ok(realm: &ScriptRealm<V8JsContext>) {
    let probe = realm.ctx().eval_json("globalThis.__probe").expect("probe json");
    assert_eq!(
        probe.get("done").and_then(|v| v.as_bool()),
        Some(true),
        "probe script did not finish: {:?}",
        probe.get("error")
    );
    assert!(
        probe.get("error").and_then(|v| v.as_str()).is_none(),
        "probe threw inside the recording face: {:?}",
        probe.get("error")
    );
}

/// 回归 1：两次 writeBuffer 完全相同的 bytes → 内容寻址去重成同一 range，
/// 两条命令都指向它，range 内容就是上传的字节。
#[test]
fn pending_intern_dedups_identical_bytes() {
    let realm = realm_with_js(write_buffer_probe_js!("a", "a"));
    assert_probe_ok(&realm);
    let records = realm.ctx().with_store_mut(|s| s.take_gpu_streams());
    assert_eq!(records.len(), 1, "exactly one webgpu stream expected");
    let record = &records[0];

    let ops = write_buffer_ops(&record.ops);
    assert_eq!(ops.len(), 2, "both writeBuffer calls must reach the stream");
    assert_eq!(ops[0].0, 0, "buffer offset");
    assert_eq!(ops[1].0, 0, "buffer offset");
    assert_eq!(
        ops[0].1, ops[1].1,
        "identical bytes must dedup to one range id, got {:?}",
        ops
    );
    let data = range_bytes(&record.bytes, &record.byte_ranges, ops[0].1);
    assert_eq!(data.len(), 256, "range must carry the full 256-byte upload");
    assert!(
        data.iter().all(|&b| b == 0),
        "range content must be the uploaded zero bytes"
    );
}

/// 回归 2（主代理反例）：同长度、同首 48 尾 48，仅 [128] 不同 → 两个不同
/// range，各命令引用各自的数据；第二条的 [128]=1 必须真实落在流里，第一条
/// 的全零不得被第二条覆盖。
#[test]
fn pending_intern_separates_same_ends_diff_middle() {
    let realm = realm_with_js(write_buffer_probe_js!("a", "b"));
    assert_probe_ok(&realm);
    let records = realm.ctx().with_store_mut(|s| s.take_gpu_streams());
    assert_eq!(records.len(), 1, "exactly one webgpu stream expected");
    let record = &records[0];

    let ops = write_buffer_ops(&record.ops);
    assert_eq!(ops.len(), 2, "both writeBuffer calls must reach the stream");
    assert_ne!(
        ops[0].1, ops[1].1,
        "distinct bytes with identical sampled key must park as separate ranges"
    );
    let first = range_bytes(&record.bytes, &record.byte_ranges, ops[0].1);
    let second = range_bytes(&record.bytes, &record.byte_ranges, ops[1].1);
    assert_eq!(first.len(), 256);
    assert_eq!(second.len(), 256);
    assert!(
        first.iter().all(|&b| b == 0),
        "first upload must stay all-zero"
    );
    assert_eq!(second[128], 1, "second upload's middle byte must be 1");
    assert!(
        second.iter().enumerate().all(|(i, &b)| i == 128 || b == 0),
        "second upload must differ only at byte 128"
    );
}

// ── queue.copyExternalImageToTexture 的 CPU 录制面回归 ────────────────
//
// 覆盖裁切 / flipY / 预乘 / BGRA swizzle / 跨帧视频供帧 / dest origin+mip，
// 以及负路径（不支持语义显式报错且不 emit 命令）。断言读 GpuStreamRecord
// 的实际流字节。视频/图像宿主解码器不在 engine 录制面装配（__video_frame_pixels
// 绑定在完整宿主才注入），故 video/img face 以同款形状协议构造——被测的
// copyExternalImageToTexture 桥本身按形状判定（与 webgl texImage2D 同款），
// 形状协议由 html_std_api 的 attachMediaFace / decodeImgFace 负责。

/// 解析录制流，返回每条 QUEUE_WRITE_TEXTURE 的 [dest, data, size, layout]
/// range id（JS 编码顺序与执行器读取顺序一致）。
fn write_texture_ops(ops: &[u8]) -> Vec<[u32; 4]> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < ops.len() {
        let opcode = ops[pos];
        let len = wgpu_opcode::PAYLOAD_LEN[opcode as usize]
            .unwrap_or_else(|| panic!("unexpected variable-length opcode {} in probe stream", opcode));
        let payload = &ops[pos + 1..pos + 1 + len as usize];
        if opcode == wgpu_opcode::QUEUE_WRITE_TEXTURE {
            let mut ids = [0u32; 4];
            for (k, id) in ids.iter_mut().enumerate() {
                *id = u32::from_le_bytes(payload[k * 4..k * 4 + 4].try_into().expect("range u32"));
            }
            out.push(ids);
        }
        pos += 1 + len as usize;
    }
    out
}

fn desc_json(bytes: &[u8], ranges: &[TableRange], r: u32) -> serde_json::Value {
    let raw = range_bytes(bytes, ranges, r);
    serde_json::from_slice(raw).expect("interned descriptor json")
}

fn assert_cpu_probe_ok(realm: &ScriptRealm<V8JsContext>) {
    let probe = realm.ctx().eval_json("globalThis.__probe").expect("probe json");
    assert_eq!(
        probe.get("done").and_then(|v| v.as_bool()),
        Some(true),
        "probe script did not finish: {:?}",
        probe.get("error")
    );
    assert!(
        probe.get("error").and_then(|v| v.as_str()).is_none(),
        "probe threw inside the recording face: {:?}",
        probe.get("error")
    );
}

#[test]
fn copy_external_image_crops_flips_and_swizzles() {
    // 场景 1：3x2 标记图，origin(1,0) 裁 2x2、flipY、dest origin(2,1)。
    // 目标行0 ← 源行1，目标行1 ← 源行0（flipY 行序倒置，origin 源坐标）。
    let realm = realm_with_js(
        r#"
globalThis.__probe = { done: false, error: null };
try {
    navigator.gpu.requestAdapter().then(function (a) { return a.requestDevice({}); }).then(function (device) {
        var tex = device.createTexture({ size: { width: 8, height: 8 }, format: 'rgba8unorm', usage: 0x40 | 0x2 });
        var px = new Uint8Array(3 * 2 * 4);
        for (var y = 0; y < 2; y++) for (var x = 0; x < 3; x++) {
            var i = (y * 3 + x) * 4;
            px[i] = x * 10 + 1; px[i + 1] = y * 20 + 2; px[i + 2] = x + y; px[i + 3] = 255;
        }
        var img = { width: 3, height: 2, __ocPixels: { width: 3, height: 2, rgba: px } };
        var cc = globalThis.ctx.getContext('wg-cpu', 'webgpu', {}, 8, 8);
        cc.configure({ device: device, format: 'bgra8unorm', alphaMode: 'opaque', usage: 0x40 | 0x4 });
        device.queue.copyExternalImageToTexture(
            { source: img, origin: { x: 1, y: 0 }, flipY: true },
            { texture: tex, origin: { x: 2, y: 1 } },
            { width: 2, height: 2 }
        );
        globalThis.__probe.done = true;
    });
} catch (e) { globalThis.__probe.error = String(e); }
"#,
    );
    assert_cpu_probe_ok(&realm);
    let records = realm.ctx().with_store_mut(|s| s.take_gpu_streams());
    assert_eq!(records.len(), 1, "exactly one webgpu stream expected");
    let record = &records[0];
    let ops = write_texture_ops(&record.ops);
    assert_eq!(ops.len(), 1, "one copy must emit one WRITE_TEXTURE");
    let data = range_bytes(&record.bytes, &record.byte_ranges, ops[0][1]);
    assert_eq!(
        data,
        &[11, 22, 2, 255, 21, 22, 3, 255, 11, 2, 1, 255, 21, 2, 2, 255],
        "crop+flipY: target row0 <- src row1, row1 <- row0, columns x=1..2"
    );
    let dest = desc_json(&record.bytes, &record.byte_ranges, ops[0][0]);
    assert_eq!(dest.get("mipLevel").and_then(serde_json::Value::as_u64), Some(0));
    assert_eq!(dest.get("origin").and_then(|o| o.get("x")).and_then(serde_json::Value::as_u64), Some(2));
    assert_eq!(dest.get("origin").and_then(|o| o.get("y")).and_then(serde_json::Value::as_u64), Some(1));
    let size = desc_json(&record.bytes, &record.byte_ranges, ops[0][2]);
    assert_eq!(size.get("width").and_then(serde_json::Value::as_u64), Some(2));
    assert_eq!(size.get("height").and_then(serde_json::Value::as_u64), Some(2));
    assert_eq!(size.get("depthOrArrayLayers").and_then(serde_json::Value::as_u64), Some(1));
    let layout = desc_json(&record.bytes, &record.byte_ranges, ops[0][3]);
    assert_eq!(layout.get("bytesPerRow").and_then(serde_json::Value::as_u64), Some(8));

    // 场景 2：1x1 [200,150,100,128]，dest bgra8unorm + premultipliedAlpha。
    // 预乘 r=round(200*128/255)=100, g=75, b=50；BGRA swizzle 后 [50,75,100,128]。
    let realm = realm_with_js(
        r#"
globalThis.__probe = { done: false, error: null };
try {
    navigator.gpu.requestAdapter().then(function (a) { return a.requestDevice({}); }).then(function (device) {
        var tex = device.createTexture({ size: { width: 4, height: 4 }, format: 'bgra8unorm', usage: 0x40 | 0x2 });
        var cc = globalThis.ctx.getContext('wg-cpu2', 'webgpu', {}, 8, 8);
        cc.configure({ device: device, format: 'rgba8unorm', alphaMode: 'opaque', usage: 0x40 | 0x4 });
        var img = { width: 1, height: 1, __ocPixels: { width: 1, height: 1, rgba: new Uint8Array([200, 150, 100, 128]) } };
        device.queue.copyExternalImageToTexture(
            { source: img },
            { texture: tex, premultipliedAlpha: true },
            { width: 1, height: 1 }
        );
        globalThis.__probe.done = true;
    });
} catch (e) { globalThis.__probe.error = String(e); }
"#,
    );
    assert_cpu_probe_ok(&realm);
    let records = realm.ctx().with_store_mut(|s| s.take_gpu_streams());
    assert_eq!(records.len(), 1, "exactly one webgpu stream expected");
    let record = &records[0];
    let ops = write_texture_ops(&record.ops);
    assert_eq!(ops.len(), 1);
    let data = range_bytes(&record.bytes, &record.byte_ranges, ops[0][1]);
    assert_eq!(data, &[50, 75, 100, 128], "premultiply + BGRA swizzle");

    // 场景 3：VideoTexture 跨帧供帧。__ocSeekT 0 → 0.5，第二次 copy 必须
    // 重新 ensure 并把新帧落成新的 data range（不同字节、不同 range id）。
    let realm = realm_with_js(
        r#"
globalThis.__probe = { done: false, error: null };
try {
    navigator.gpu.requestAdapter().then(function (a) { return a.requestDevice({}); }).then(function (device) {
        var tex = device.createTexture({ size: { width: 4, height: 4 }, format: 'rgba8unorm', usage: 0x40 | 0x2 });
        var cc = globalThis.ctx.getContext('wg-cpu3', 'webgpu', {}, 8, 8);
        cc.configure({ device: device, format: 'rgba8unorm', alphaMode: 'opaque', usage: 0x40 | 0x4 });
        var frames = { 0: [10, 0, 0, 255], 0.5: [20, 0, 0, 255] };
        var ensureTimes = [];
        var video = {
            __ocVideoFace: true,
            __ocVideoEnsureFrame: function (t) {
                ensureTimes.push(t);
                var px = frames[t] !== undefined ? frames[t] : frames[0.5];
                this.__ocPixels = { width: 1, height: 1, rgba: new Uint8Array(px) };
            },
        };
        device.queue.copyExternalImageToTexture({ source: video }, { texture: tex }, { width: 1, height: 1 });
        globalThis.__ocSeekT = 0.5;
        device.queue.copyExternalImageToTexture({ source: video }, { texture: tex }, { width: 1, height: 1 });
        globalThis.__probe.ensureTimes = ensureTimes;
        globalThis.__probe.done = true;
    });
} catch (e) { globalThis.__probe.error = String(e); }
"#,
    );
    assert_cpu_probe_ok(&realm);
    let times = realm
        .ctx()
        .eval_json("globalThis.__probe.ensureTimes")
        .expect("ensureTimes");
    assert_eq!(
        times.as_array().map(|a| a.iter().map(|v| v.as_f64().unwrap_or(-1.0)).collect::<Vec<_>>()),
        Some(vec![0.0, 0.5]),
        "second copy must re-ensure at the current seek time"
    );
    let records = realm.ctx().with_store_mut(|s| s.take_gpu_streams());
    assert_eq!(records.len(), 1, "exactly one webgpu stream expected");
    let record = &records[0];
    let ops = write_texture_ops(&record.ops);
    assert_eq!(ops.len(), 2);
    let first = range_bytes(&record.bytes, &record.byte_ranges, ops[0][1]);
    let second = range_bytes(&record.bytes, &record.byte_ranges, ops[1][1]);
    assert_eq!(first, &[10, 0, 0, 255], "frame at t=0");
    assert_eq!(second, &[20, 0, 0, 255], "frame at t=0.5 must be a fresh upload");
    assert_ne!(ops[0][1], ops[1][1], "distinct frames must occupy distinct ranges");
}

#[test]
fn copy_external_image_negative_paths_fail_loud() {
    // 不支持的语义必须显式报错，且错误发生在 emit 之前——流里不得有
    // 任何 WRITE_TEXTURE 命令（不静默降质）。
    let realm = realm_with_js(
        r#"
globalThis.__probe = { done: false, error: null, errors: [] };
try {
    navigator.gpu.requestAdapter().then(function (a) { return a.requestDevice({}); }).then(function (device) {
        function expectThrow(name, fn, needle) {
            try {
                fn();
                globalThis.__probe.errors.push(name + ': NO THROW');
            } catch (e) {
                if (String(e).indexOf(needle) < 0) {
                    globalThis.__probe.errors.push(name + ': wrong error ' + String(e));
                }
            }
        }
        var texRgba = device.createTexture({ size: { width: 4, height: 4 }, format: 'rgba8unorm', usage: 0x40 | 0x2 });
        var texF16 = device.createTexture({ size: { width: 4, height: 4 }, format: 'rgba16float', usage: 0x40 | 0x2 });
        var cc = globalThis.ctx.getContext('wg-cpu4', 'webgpu', {}, 8, 8);
        cc.configure({ device: device, format: 'rgba8unorm', alphaMode: 'opaque', usage: 0x40 | 0x4 });
        var img2 = { width: 2, height: 2, __ocPixels: { width: 2, height: 2, rgba: new Uint8Array(2 * 2 * 4) } };
        expectThrow('colorSpace', function () {
            device.queue.copyExternalImageToTexture({ source: img2 }, { texture: texRgba, colorSpace: 'display-p3' }, { width: 2, height: 2 });
        }, 'colorSpace');
        expectThrow('aspect', function () {
            device.queue.copyExternalImageToTexture({ source: img2 }, { texture: texRgba, aspect: 'depth-only' }, { width: 2, height: 2 });
        }, 'aspect');
        expectThrow('format', function () {
            device.queue.copyExternalImageToTexture({ source: img2 }, { texture: texF16 }, { width: 2, height: 2 });
        }, 'rgba16float');
        expectThrow('layers', function () {
            device.queue.copyExternalImageToTexture({ source: img2 }, { texture: texRgba }, { width: 2, height: 2, depthOrArrayLayers: 2 });
        }, 'depthOrArrayLayers');
        expectThrow('bounds', function () {
            device.queue.copyExternalImageToTexture({ source: img2, origin: { x: 1, y: 1 } }, { texture: texRgba }, { width: 2, height: 2 });
        }, 'outside');
        expectThrow('bareBitmap', function () {
            device.queue.copyExternalImageToTexture({ source: new ImageBitmap() }, { texture: texRgba }, { width: 2, height: 2 });
        }, 'unsupported source');
        globalThis.__probe.done = true;
    });
} catch (e) { globalThis.__probe.error = String(e); }
"#,
    );
    assert_cpu_probe_ok(&realm);
    let errors = realm.ctx().eval_json("globalThis.__probe.errors").expect("errors");
    let msgs: Vec<String> = errors
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default();
    assert!(
        msgs.is_empty(),
        "every unsupported semantic must throw the expected error: {:?}",
        msgs
    );
    let records = realm.ctx().with_store_mut(|s| s.take_gpu_streams());
    assert_eq!(records.len(), 1, "exactly one webgpu stream expected");
    let record = &records[0];
    let ops = write_texture_ops(&record.ops);
    assert!(
        ops.is_empty(),
        "failed copies must not emit any WRITE_TEXTURE command, got {:?}",
        ops
    );
}

/// 真实链路 surface 用例：1x2 PNG（上行红 [255,0,0,255]，下行蓝 [0,80,255,255]）。
const PNG_1X2: [u8; 74] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 2, 8, 6, 0,
    0, 0, 153, 129, 182, 39, 0, 0, 0, 17, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 68, 1,
    255, 255, 3, 0, 18, 232, 4, 77, 14, 254, 224, 202, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96,
    130,
];

/// 回归 3（真实 ImageBitmap/2D surface 面，非手造 __ocPixels）：
/// createImageBitmap(PNG) → engine 解码绑定（__opencatImageDecodeInto，
/// 测试注入 image crate 解码宿主）→ 会话 surface face（__opencatSurface +
/// getImageData → __opencatSurfaceReadInto）→ spec 形状
/// {source: face, origin, flipY} 拷贝。
/// 未测项（如实声明）：HTMLImageElement face 的 decodeImgFace 桥依赖
/// __image_decode_pixels 绑定，engine 录制面未装配该绑定（完整宿主/web
/// facade 才注入），真 img face 端到端留待装配了该绑定的宿主验证；
/// HTMLVideoElement 同理（__video_frame_pixels 由完整宿主注入）。
#[test]
fn copy_external_image_real_surface_cpu() {
    let bytes_js = PNG_1X2.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(",");
    let js = format!(
        r#"
globalThis.__probe = {{ done: false, error: null }};
try {{
    navigator.gpu.requestAdapter().then(function (a) {{ return a.requestDevice({{}}); }}).then(function (device) {{
        var tex = device.createTexture({{ size: {{ width: 4, height: 4 }}, format: 'rgba8unorm', usage: 0x40 | 0x2 }});
        var cc = globalThis.ctx.getContext('wg-ibm', 'webgpu', {{}}, 8, 8);
        cc.configure({{ device: device, format: 'bgra8unorm', alphaMode: 'opaque', usage: 0x40 | 0x4 }});
        var bytes = new Uint8Array([{bytes_js}]);
        createImageBitmap(bytes).then(function (face) {{
            globalThis.__probe.faceWidth = face.width;
            globalThis.__probe.faceHeight = face.height;
            // 全图 + flipY：目标行0 ← 下行蓝，行1 ← 上行红。
            device.queue.copyExternalImageToTexture(
                {{ source: face, flipY: true }},
                {{ texture: tex }},
                {{ width: 1, height: 2 }}
            );
            // 裁切：只取下行（origin.y=1）。
            device.queue.copyExternalImageToTexture(
                {{ source: face, origin: {{ x: 0, y: 1 }} }},
                {{ texture: tex }},
                {{ width: 1, height: 1 }}
            );
            globalThis.__probe.done = true;
        }});
    }});
}} catch (e) {{ globalThis.__probe.error = String(e); }}
"#
    );
    let realm = {
        let mut realm = ScriptRealm::new(V8JsContext::new().expect("v8 context")).expect("realm");
        let _ = ScriptHost::install(&mut realm, "void 0;").expect("install driver");
        // engine 录制面默认无解码宿主（HostBridges.image_decoder None）；
        // 这里注入 image crate 解码器，补齐 createImageBitmap →
        // __opencatImageDecodeInto → 会话 surface 的真实解码链。
        realm.ctx().with_store_mut(|s| {
            s.set_image_decoder(Box::new(|bytes: &[u8]| {
                let img = image::load_from_memory(bytes).map_err(|e| anyhow::anyhow!("png decode: {e}"))?;
                let rgba = img.to_rgba8().into_raw();
                Ok((img.width(), img.height(), rgba))
            }));
        });
        realm.ctx().eval_json(&js).expect("probe js eval");
        for _ in 0..8 {
            if realm
                .ctx()
                .eval_json("globalThis.__probe.done === true")
                .ok()
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                break;
            }
            realm.ctx().run_microtasks();
        }
        realm
    };
    assert_cpu_probe_ok(&realm);
    let face_w = realm.ctx().eval_json("globalThis.__probe.faceWidth").expect("faceWidth");
    let face_h = realm.ctx().eval_json("globalThis.__probe.faceHeight").expect("faceHeight");
    assert_eq!(face_w.as_i64(), Some(1), "decoded PNG width");
    assert_eq!(face_h.as_i64(), Some(2), "decoded PNG height");

    let records = realm.ctx().with_store_mut(|s| s.take_gpu_streams());
    assert_eq!(records.len(), 1, "exactly one webgpu stream expected");
    let record = &records[0];
    let ops = write_texture_ops(&record.ops);
    assert_eq!(ops.len(), 2, "two copies must emit two WRITE_TEXTURE");
    let full = range_bytes(&record.bytes, &record.byte_ranges, ops[0][1]);
    assert_eq!(
        full,
        &[0, 80, 255, 255, 255, 0, 0, 255],
        "flipY: target row0 <- decoded bottom row (blue), row1 <- top row (red)"
    );
    let cropped = range_bytes(&record.bytes, &record.byte_ranges, ops[1][1]);
    assert_eq!(
        cropped,
        &[0, 80, 255, 255],
        "origin(0,1) crop must read the decoded bottom row from the session surface"
    );
}
