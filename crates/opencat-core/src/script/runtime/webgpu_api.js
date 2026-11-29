// WebGPU recording face: `navigator.gpu` + `canvas.getContext('webgpu')`
// return deterministic RECORDERS, not live GPU objects.
//
// Same contract as webgl_api.js (WebGL2), one layer up: @antv/g-device-api's
// Device_WebGPU drives the real navigator.gpu surface — requestAdapter →
// requestDevice → canvas.getContext('webgpu') → configure → per-frame
// beginRenderPass/set*/draw → queue.submit. We stub exactly that surface; the
// engine executor (WgpuStreamExecutor) replays it one-to-one onto the wgpu
// crate. GLSL→WGSL compilation (glsl_wgsl_compiler_bg.wasm, wasm-bindgen)
// runs INSIDE g-device-api upstream of createShaderModule, so the stream
// carries final WGSL — same source the Edge/Dawn reference leg compiles.
//
// Descriptors (GPUBufferDescriptor & friends) intern as JSON (serde_json on
// the executor). Resource references inside a descriptor are wrapped as
// {"h": <id>} by wrapHandles; the derived bind-group layout reference is
// {"ph": <pipeline id>, "pi": <group index>} (WebGPU derives layouts from the
// shader — wgpu mirrors this with layout: None + get_bind_group_layout).
//
// Red line holds: no pixels flow back into core. mapAsync resolves zeros
// (with a stderr warning) — the ref-vs-engine PNG diff is the pixel oracle.

(function () {
    'use strict';

    var ctx = globalThis.ctx;

    // ── native web mode（web 腿"原始代码直跑"，与 webgl_api NATIVE_WEBGL
    // 同构）─────────────────────────────────────────────────────────
    // 宿主（test-oracle.html）设 `__ocNativeWebGPU = true` 且 realm 捕获了
    // 真 OffscreenCanvas 时：不装任何录制面——页面 window 的 navigator.gpu
    // 本来就是真的（js_sys::eval 落页面全局），requestAdapter/requestDevice/
    // pipeline 全部真 Dawn；只有 canvas.getContext('webgpu') 需要路由到真
    // OffscreenCanvas 的真上下文，帧末把呈现结果同步回读进生成图通道
    // （drawImage→getImageData，全同步——VideoFrame.copyTo/mapAsync 都是
    // Promise，realm 帧末钩子之后不再排微任务）。
    var NATIVE_WEBGPU =
        !!globalThis.__ocNativeWebGPU &&
        typeof globalThis.__ocRealOffscreenCanvas === 'function';

    if (NATIVE_WEBGPU) {
        installNativeWebGPU();
        return;
    }

    function installNativeWebGPU() {
        // key → { offscreen, x, y, mirror, mctx }
        var nativeCanvases = {};
        // 观察者 stub：shaders lib initialize 会 new ResizeObserver /
        // IntersectionObserver 并 observe 影子 canvas（realm 对象非真
        // Element，真构造器直接 TypeError）。引擎 realm 里这两个构造器
        // 不存在 → lib 的 typeof 守卫跳过。web 原生面对齐该语义：no-op。
        // 确定性渲染协议下（禁 rAF、时间只经 deltaSeconds），观察者驱动的
        // 重渲染本就应禁。
        ['ResizeObserver', 'IntersectionObserver'].forEach(function (name) {
            var Real = globalThis[name];
            if (typeof Real !== 'function') return;
            function Stub() { this._cbs = []; }
            Stub.prototype.observe = function () {};
            Stub.prototype.unobserve = function () {};
            Stub.prototype.disconnect = function () {};
            globalThis[name] = Stub;
        });

        function resolveSize(sizeW, sizeH, key) {
            var width = Number(sizeW) > 0 ? Math.floor(Number(sizeW)) : 0;
            var height = Number(sizeH) > 0 ? Math.floor(Number(sizeH)) : 0;
            if (!width || !height) {
                var box = (typeof __read_box === 'function' && __read_box(key)) || {};
                if (!width) width = Math.round(Number(box.width) || 0);
                if (!height) height = Math.round(Number(box.height) || 0);
            }
            return [Math.max(1, width), Math.max(1, height)];
        }

        function getNativeGpuContext(nodeId, sizeW, sizeH, originX, originY) {
            var key = String(nodeId);
            var existing = nativeCanvases[key];
            if (existing) return existing.facade;
            var wh = resolveSize(sizeW, sizeH, key);
            var offscreen = new globalThis.__ocRealOffscreenCanvas(wh[0], wh[1]);
            var real = offscreen.getContext('webgpu');
            if (!real) {
                throw new Error("getContext('webgpu') returned null from the native OffscreenCanvas");
            }
            // 薄 facade：设备/流水线全真，只转发交换链语义。getCurrentTexture
            // 返回真 GPUTexture（真 view 进真 render pass）。
            var facade = {
                canvas: { id: key },
                configure: function (config) {
                    if (!config || !config.device) throw new Error('canvas configure: device required');
                    // 回读需要 COPY_SRC(0x1)：TypeGPU 的 configureContext 不传
                    // usage（规范默认 RENDER_ATTACHMENT=0x10）——undefined 也补
                    // 位。与 ref.html 的 configure hook 同款。
                    var usage = (config.usage === undefined ? 0x10 : config.usage) | 0x1;
                    entry.device = config.device;
                    if (usage !== config.usage) {
                        var patched = {};
                        for (var f in config) patched[f] = config[f];
                        patched.usage = usage;
                        real.configure(patched);
                        return;
                    }
                    real.configure(config);
                },
                unconfigure: function () {
                    real.unconfigure();
                },
                getCurrentTexture: function () {
                    stats.getCurrent += 1;
                    var t = real.getCurrentTexture();
                    entry.tex = t;
                    return t;
                },
                getConfiguration: function () {
                    return real.getConfiguration ? real.getConfiguration() : null;
                },
            };
            var stats = { getCurrent: 0 };
            var entry = {
                offscreen: offscreen,
                x: Number(originX) || 0,
                y: Number(originY) || 0,
                facade: facade,
                mirror: null,
                mctx: null,
                stats: stats,
                device: null,
                tex: null,
                copiedAt: null, // 已发起直读时的 getCurrent 计数（变化检测）
                readback: null, // 同步发起、泵间 resolve 的拷贝句柄
                result: null,   // { rgba, w, h } copyTextureToBuffer 原始字节
            };
            nativeCanvases[key] = entry;
            mountWarmupProbes();
            return facade;
        }

        // 探针惰性挂载：只在首个 native WebGPU canvas 注册时挂到
        // globalThis。非 WebGPU 语料（无 getContext('webgpu')）保持无探针
        // ——oracle harness 的 warmupNativeAsync 用「探针存在」判定是否需要
        // 为 WebGPU 异步首绘双跑帧；无条件挂载会让 GL 流语料也被双跑，第二次
        // build_frame_ir 的 GL 段被 author script done 守卫削掉资源创建
        // op，持久 GL executor 在 TEX_IMAGE_2D 处 miss 绑定而炸（vfx 撞上）。
        function mountWarmupProbes() {
            if (globalThis.__ocNativeWebGpuDrain) return;
            globalThis.__ocNativeWebGpuDrain = function () {
                var pending = 0;
                for (var k in nativeCanvases) {
                    if (nativeCanvases[k].stats.getCurrent === 0) pending += 1;
                }
                return pending;
            };
            globalThis.__ocNativeWebGpuReadbackPending = function () {
                var pending = 0;
                for (var k in nativeCanvases) {
                    if (nativeCanvases[k].readback && !nativeCanvases[k].result) pending += 1;
                }
                return pending;
            };
        }

        var baseGetContext = ctx.getContext;
        ctx.getContext = function (nodeId, type, attrs, sizeW, sizeH, originX, originY) {
            if (String(type) === 'webgpu') {
                return getNativeGpuContext(nodeId, sizeW, sizeH, originX, originY);
            }
            return baseGetContext(nodeId, type, attrs, sizeW, sizeH, originX, originY);
        };

        // ── 2D 像素面真化（Text 等 canvas 光栅→copyExternalImageToTexture 消费方）──
        // realm 离屏 canvas 的录制面 2D 是命令流（无像素），真 Dawn 的
        // copyExternalImageToTexture 也不收 realm 对象。每 canvas 备一个真
        // OffscreenCanvas：getContext('2d') 返回真上下文（真 Chrome 光栅语义，
        // 与 ref 腿同源）；宽高经 dom_api 访问器同步（__ocNativeCanvas 桥）；
        // __ocRealBacking 供 queue 解包。
        var native2dBackings = {};
        globalThis.__ocNative2dContext = function (node, offscreenId) {
            var key = String(offscreenId || node.id || 'anon');
            var entry = native2dBackings[key];
            if (!entry) {
                var w = Number(node.width) > 0 ? Math.floor(Number(node.width)) : 1;
                var h = Number(node.height) > 0 ? Math.floor(Number(node.height)) : 1;
                var offscreen = new globalThis.__ocRealOffscreenCanvas(w, h);
                entry = native2dBackings[key] = { offscreen: offscreen };
                node.__ocNativeCanvas = offscreen;   // dom_api 宽高访问器同步桥
                node.__ocRealBacking = offscreen;    // queue 解包标记
            }
            return entry.offscreen.getContext('2d');
        };

        // requestAdapter→requestDevice→queue 薄包装：copyExternalImageToTexture
        // 的 source 是 realm canvas 对象时解包到真 backing（其余实参原样透传）。
        if (!navigator.gpu.__ocUnwrapPatched) {
            navigator.gpu.__ocUnwrapPatched = true;
            var baseRequestAdapter = navigator.gpu.requestAdapter.bind(navigator.gpu);
            navigator.gpu.requestAdapter = function (options) {
                return baseRequestAdapter(options).then(function (adapter) {
                    if (!adapter || adapter.__ocDevicePatched) return adapter;
                    adapter.__ocDevicePatched = true;
                    var baseRequestDevice = adapter.requestDevice.bind(adapter);
                    adapter.requestDevice = function (descriptor) {
                        return baseRequestDevice(descriptor).then(function (device) {
                            var queue = device.queue;
                            if (!queue.__ocCopyPatched) {
                                queue.__ocCopyPatched = true;
                                var baseCopy = queue.copyExternalImageToTexture.bind(queue);
                                queue.copyExternalImageToTexture = function (source, destination, copySize) {
                                    var src = source && source.source;
                                    if (src && src.__ocRealBacking) {
                                        var unwrapped = {};
                                        for (var f in source) unwrapped[f] = source[f];
                                        unwrapped.source = src.__ocRealBacking;
                                        source = unwrapped;
                                    }
                                    return baseCopy(source, destination, copySize);
                                };
                            }
                            return device;
                        });
                    };
                    return adapter;
                });
            };
        }

        // 帧末回读（realm 在微任务/rAF 排空后调用）。两条路：
        // 主路 = copyTextureToBuffer 直读交换链纹理原始字节（与 ref.html
        // 的 readback 逐环节同构：BGRA→RGBA byteswap → putImageData 直灌
        // → 白纸 drawImage → getImageData——呈现语义由真 canvas 环节自己
        // 决定，不手算模型）。mapAsync 是宏任务：同步发起后由 warmup 泵
        // 的宏任务边界 resolve（then 自跑），就绪后各帧直接取字节。
        // 发起时机 = 首个帧末（此刻 submit 已全部完成、present 未发生
        // —— OffscreenCanvas 无 rAF 推动即无帧边界，纹理仍有效）。
        // 末路 = drawImage 同步快照（readback 未就绪的帧；全 α=255 语料
        // 对快照的 unpremultiply 不敏感，α<255 案由下方补偿公式近似）。
        var frameSeq = 0;
        var prevFrameEnd = globalThis.__ocNativeCanvasFrameEnd;
        globalThis.__ocNativeCanvasFrameEnd = function () {
            if (prevFrameEnd) prevFrameEnd();
            if (typeof __opencatRecordNativeCanvas !== 'function') {
                console.error('[oc-wgpu-native] no __opencatRecordNativeCanvas binding');
                return;
            }
            for (var key in nativeCanvases) {
                var e = nativeCanvases[key];
                var w = e.offscreen.width;
                var h = e.offscreen.height;

                // ── 主路：直读交换链纹理 ──────────────────────────────
                // 本帧有新绘制（getCurrent 推进，renderFrame 又跑过）：
                // 旧 readback/result 作废，对当前帧纹理重新发起直读。发起
                // 帧本身不产出记录——宿主泵宏任务（mapAsync resolve）后
                // 重绘同帧（done 幂等守卫跳过渲染）消费当帧字节。
                if (e.device && e.tex && e.stats.getCurrent !== e.copiedAt) {
                    e.result = null;
                    e.readback = null;
                    e.copiedAt = e.stats.getCurrent;
                    var bpr = w * 4;
                    var bprAligned = Math.ceil(bpr / 256) * 256;
                    var buf;
                    try {
                        buf = e.device.createBuffer({ size: bprAligned * h, usage: 0x1 | 0x8 }); // MAP_READ|COPY_DST
                        var enc = e.device.createCommandEncoder();
                        enc.copyTextureToBuffer(
                            { texture: e.tex },
                            { buffer: buf, bytesPerRow: bprAligned, rowsPerImage: h },
                            { width: w, height: h, depthOrArrayLayers: 1 }
                        );
                        e.device.queue.submit([enc.finish()]);
                    } catch (err) {
                        console.error('[oc-wgpu-native] copyTextureToBuffer failed key=' + key + ': ' + err);
                        buf = null;
                    }
                    if (buf) {
                        var myReadback = { done: false };
                        e.readback = myReadback;
                        buf.mapAsync(0x1).then(function () {
                            if (e.readback !== myReadback) return; // 已被新帧作废
                            var src = new Uint8Array(buf.getMappedRange());
                            var rgba = new Uint8Array(bpr * h);
                            for (var row = 0; row < h; row++) {
                                var line = row * bprAligned;
                                var dst = row * bpr;
                                for (var p = 0; p < bpr; p += 4) {
                                    rgba[dst + p] = src[line + p + 2];     // BGRA→RGBA
                                    rgba[dst + p + 1] = src[line + p + 1];
                                    rgba[dst + p + 2] = src[line + p];
                                    rgba[dst + p + 3] = src[line + p + 3];
                                }
                            }
                            buf.unmap();
                            buf.destroy();
                            myReadback.done = true;
                            e.result = { rgba: rgba, w: w, h: h };
                        }).catch(function (err) {
                            console.error('[oc-wgpu-native] mapAsync failed key=' + key + ': ' + err);
                        });
                        continue; // 本帧无字节：宿主泵后重绘同帧消费
                    }
                }
                if (e.result && e.result.w === w && e.result.h === h) {
                    // ref.html 同构末段：putImageData 直灌原始字节（premul
                    // 字节按 straight 语义解释，Chrome 内部自行转换）→
                    // 白纸 drawImage（α<255 混白）→ getImageData。全部走
                    // 真 OffscreenCanvas（realm 的 document.createElement
                    // 产影子元素 + 录制面 2d 桩，语义不通）。
                    var t = new globalThis.__ocRealOffscreenCanvas(w, h);
                    t.getContext('2d').putImageData(
                        new ImageData(new Uint8ClampedArray(e.result.rgba), w, h), 0, 0);
                    var paper = new globalThis.__ocRealOffscreenCanvas(w, h);
                    var pctx = paper.getContext('2d');
                    pctx.fillStyle = '#fff';
                    pctx.fillRect(0, 0, w, h);
                    pctx.drawImage(t, 0, 0);
                    var data = pctx.getImageData(0, 0, w, h);
                    var rgba = new Uint8Array(data.data.buffer, data.data.byteOffset, data.data.byteLength);
                    var idkey = 'gpunative:' + key + ':' + w + 'x' + h + ':' + ++frameSeq;
                    __opencatRecordNativeCanvas(key, idkey, rgba, e.x, e.y, w, h);
                    continue;
                }

                // ── 末路：drawImage 同步快照（readback 未就绪） ────────
                if (!e.mirror || e.mirror.width !== w || e.mirror.height !== h) {
                    e.mirror = new globalThis.__ocRealOffscreenCanvas(w, h);
                    e.mctx = e.mirror.getContext('2d', { willReadFrequently: true });
                }
                try {
                    e.mctx.drawImage(e.offscreen, 0, 0);
                } catch (err) {
                    console.error('[oc-wgpu-native] drawImage failed key=' + key + ': ' + err);
                    continue; // 呈现未落（异步竞态）：该帧记缺，fail-loud 由上层判定
                }
                var data = e.mctx.getImageData(0, 0, w, h);
                // 快照额外做一次 unpremultiply（s = B·255/α）——对 ref 腿
                // 「premul 字节直灌 + 混白」契约（out = B·α/255 + 255-α）做
                // 补偿：out = s·α²/255² + 255-α，α 写 255。α=255 像素无操作
                // （热路径零开销）；残留误差 ±1-2 级量化。主路就绪后此路
                // 只服务全 α=255 语料（公式不触发）。
                var px = data.data;
                for (var i = 0; i < px.length; i += 4) {
                    var a = px[i + 3];
                    if (a !== 255) {
                        var k = (a * a) / 65025;
                        px[i] = px[i] * k + 255 - a;
                        px[i + 1] = px[i + 1] * k + 255 - a;
                        px[i + 2] = px[i + 2] * k + 255 - a;
                        px[i + 3] = 255;
                    }
                }
                var rgba = new Uint8Array(data.data.buffer, data.data.byteOffset, data.data.byteLength);
                var idkey = 'gpunative:' + key + ':' + w + 'x' + h + ':' + ++frameSeq;
                __opencatRecordNativeCanvas(key, idkey, rgba, e.x, e.y, w, h);
            }
        };
    }

    // ── platform globals for g-device-api instanceof probes ─────────
    // Texture_WebGPU.setImageData 判型第一行就是 `data instanceof
    // ImageBitmap`——realm 缺构造器时是 ReferenceError 而不是 false，
    // SDF 图集的字节上传（writeTexture else 分支）根本走不到。类型面
    // stub 只让 instanceof 正常返回 false，不改任何行为。
    if (typeof globalThis.ImageBitmap === 'undefined') {
        globalThis.ImageBitmap = function ImageBitmap() {};
    }
    if (typeof globalThis.HTMLCanvasElement === 'undefined') {
        globalThis.HTMLCanvasElement = function HTMLCanvasElement() {};
    }
    if (typeof globalThis.HTMLVideoElement === 'undefined') {
        globalThis.HTMLVideoElement = function HTMLVideoElement() {};
    }
    // three.js `Source.getSize` probes `data instanceof VideoFrame` without a
    // typeof guard (HTMLVideoElement and ImageBitmap get one, VideoFrame does
    // not) — a missing constructor is a ReferenceError, not a false. Same
    // type-face stub contract as above: instanceof returns false, no behavior.
    if (typeof globalThis.VideoFrame === 'undefined') {
        globalThis.VideoFrame = function VideoFrame() {};
    }

    // ── wasm platform shim ─────────────────────────────────────────
    // The engine boots V8 with a 0-worker platform
    // (v8::new_default_platform(0, false)): asynchronous
    // WebAssembly.instantiate never settles because background compilation
    // has no thread to run on. Sync compile + immediate resolve is
    // semantically equivalent and deterministic — the wasm-bindgen glue
    // (glsl_wgsl_compiler.js) only awaits the promise.
    if (typeof WebAssembly !== 'undefined' && !WebAssembly.__ocSyncShim) {
        var syncInstantiate = function (bufSource, imports) {
            var mod =
                bufSource instanceof WebAssembly.Module
                    ? bufSource
                    : new WebAssembly.Module(bufSource);
            var instance = new WebAssembly.Instance(mod, imports || {});
            return Promise.resolve({ module: mod, instance: instance });
        };
        syncInstantiate.prototype = WebAssembly.instantiate; // keep identity probe honest
        WebAssembly.instantiate = syncInstantiate;
        WebAssembly.instantiateStreaming = function (respPromise, imports) {
            return Promise.resolve(respPromise)
                .then(function (r) { return r.arrayBuffer(); })
                .then(function (buf) { return WebAssembly.instantiate(buf, imports); });
        };
        WebAssembly.__ocSyncShim = true;
    }

    // ── opcodes — authority: ir/gpu_stream.rs wgpu_opcode ──────────
    // W 常量与 W_PAYLOAD_LEN 由 manifest 前段 wgpu-opcodes.generated.js
    // 提供（生成物，与 engine/web 消费端同一张表）；本文件不再手写字面量。

    var ALPHA_MODE = { opaque: 0, premultiplied: 1 };

    // ── command encoding (same wire format as webgl_api.js) ────────

    function Encoder(len) {
        this.bytes = new Uint8Array(len + 1);
        this.dv = new DataView(this.bytes.buffer);
        this.pos = 1; // byte 0 is the opcode, set by done()
    }
    Encoder.prototype.u8 = function (v) {
        this.dv.setUint8(this.pos, v);
        this.pos += 1;
        return this;
    };
    Encoder.prototype.u32 = function (v) {
        this.dv.setUint32(this.pos, v >>> 0, true);
        this.pos += 4;
        return this;
    };
    Encoder.prototype.i32 = function (v) {
        this.dv.setInt32(this.pos, v, true);
        this.pos += 4;
        return this;
    };
    Encoder.prototype.f32 = function (v) {
        this.dv.setFloat32(this.pos, v, true);
        this.pos += 4;
        return this;
    };
    // GPUBufferAddress: little-endian lo+hi pair (offsets < 4 GiB in practice).
    Encoder.prototype.u64 = function (v) {
        this.dv.setUint32(this.pos, v >>> 0, true);
        this.dv.setUint32(this.pos + 4, Math.floor(v / 4294967296) >>> 0, true);
        this.pos += 8;
        return this;
    };
    Encoder.prototype.done = function (opcode) {
        // 步进断言：定长 op 写完的字节数必须与表一致（-1 = 变长，自行消费）。
        // 写错当场 throw，不等渲染端按表步进时错位整条流。
        var len = W_PAYLOAD_LEN[opcode];
        if (len !== undefined && len >= 0 && this.pos - 1 !== len) {
            throw new Error(
                'wgpu stream: opcode ' + opcode + ' payload drift (table ' + len + ', wrote ' + (this.pos - 1) + ')'
            );
        }
        this.bytes[0] = opcode;
        return this.bytes.subarray(0, this.pos);
    };

    // g-device-api 的 Device 构造在 configure 之前就创建 fallback 纹理
    // （desc intern）——此时帧流还没开（流头在 configure/getCurrentTexture
    // 才建立）。emit/intern 先确保流按画布头开（gl_stream_begin 同 target
    // 同帧幂等，重复调用只刷新头）。
    function ensureOpenFor(targetId) {
        var ctx = registeredCanvasCtx[targetId];
        if (ctx && typeof ctx.__ocEnsureOpen === 'function') ctx.__ocEnsureOpen();
    }

    // ── pre-configure device commands (pending buffer) ─────────────
    // WebGPU's device outlives any canvas: Dawn accepts device commands
    // before the first getContext('webgpu')/configure. three.js r168+
    // WebGPUBackend evaluates `context` lazily, so its first render target
    // textures are created BEFORE configure — the recording face must park
    // those commands and flush them to the canvas stream head, in order,
    // when that device's canvas configures. Not three-specific: any page
    // that drives the device before configure records identically.
    var pendingDevice = null;

    function emit(targetId, opcode, payload) {
        if (targetId === null) {
            payload[0] = opcode;
            pendingDevice.__ocPending.push(Array.prototype.slice.call(payload));
            return;
        }
        ensureOpenFor(targetId);
        payload[0] = opcode;
        __gl_stream_emit(targetId, Array.prototype.slice.call(payload));
    }

    function intern(targetId, bytes) {
        if (targetId === null) {
            if (!(bytes instanceof Uint8Array)) {
                throw new Error('intern: non-U8 ' + (bytes && bytes.constructor ? bytes.constructor.name : typeof bytes));
            }
            // Park the bytes with content dedup, mirroring the core stream's
            // content-addressed intern (store.rs intern_bytes): identical
            // blobs share one parked slot and one pseudo range id. Dedup is
            // EXACT byte equality: the sampled key below only buckets
            // candidates, and every bucket hit is verified byte-for-byte —
            // a sampled-key collision (same length, same ends, different
            // middle) parks as its own slot, never silently aliasing a
            // previous blob's range id. The flush then interns them, in
            // order, into the stream's EMPTY pool — the core's
            // first-occurrence index equals the parked pseudo id. Any drift
            // (non-empty target pool) fails the flush assertion instead of
            // silently mis-wiring a command payload.
            var key = pendingInternKey(bytes);
            var bucket = pendingDevice.__ocPendingInternIndex[key];
            if (bucket !== undefined) {
                for (var i = 0; i < bucket.length; i++) {
                    if (bytesEqual(pendingDevice.__ocPendingInterns[bucket[i]], bytes)) {
                        return bucket[i];
                    }
                }
            }
            var id = pendingDevice.__ocPendingInterns.length;
            pendingDevice.__ocPendingInterns.push(Array.prototype.slice.call(bytes));
            if (bucket === undefined) {
                bucket = [];
                pendingDevice.__ocPendingInternIndex[key] = bucket;
            }
            bucket.push(id);
            return id;
        }
        ensureOpenFor(targetId);
        if (typeof __opencatGLIntern === 'function') {
            if (!(bytes instanceof Uint8Array)) {
                throw new Error('intern: non-U8 ' + (bytes && bytes.constructor ? bytes.constructor.name : typeof bytes));
            }
            return __opencatGLIntern(targetId, bytes);
        }
        return __gl_stream_intern(targetId, Array.prototype.slice.call(bytes));
    }

    // Bucket key for parked intern blobs: length plus both ends. It is NOT an
    // identity — a bucket hit is only a candidate; intern() verifies exact
    // byte equality before returning a parked id (see bytesEqual). Two
    // distinct blobs with the same sampled key (e.g. two 256-byte zero
    // buffers differing at byte 128) must park as separate slots: aliasing
    // them would mis-wire the second command's range id to the first blob's
    // data, silently, before any flush could notice.
    function pendingInternKey(bytes) {
        var len = bytes.length;
        var head = len < 48 ? len : 48;
        var parts = [len];
        for (var i = 0; i < head; i++) parts.push(bytes[i]);
        var tailStart = len > 96 ? len - 48 : head;
        for (var j = tailStart; j < len; j++) parts.push(bytes[j]);
        return parts.join(',');
    }

    function bytesEqual(a, b) {
        if (a.length !== b.length) return false;
        for (var i = 0; i < a.length; i++) {
            if (a[i] !== b[i]) return false;
        }
        return true;
    }

    // WebGPU 的 GPUOrigin2D/GPUOrigin3D/GPUExtent3D 允许 dict 或定长序列
    // 两种形态；统一成 dict（序列缺省字段按 spec 缺省值补）。
    function dictOrSeq(v) {
        if (Array.isArray(v)) return { x: v[0], y: v[1], z: v[2] };
        return v;
    }

    function utf8(str) {
        var out = [];
        for (var i = 0; i < str.length; i++) {
            var cp = str.codePointAt(i);
            if (cp > 0xffff) i++;
            if (cp < 0x80) {
                out.push(cp);
            } else if (cp < 0x800) {
                out.push(0xc0 | (cp >> 6), 0x80 | (cp & 0x3f));
            } else if (cp < 0x10000) {
                out.push(0xe0 | (cp >> 12), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));
            } else {
                out.push(
                    0xf0 | (cp >> 18),
                    0x80 | ((cp >> 12) & 0x3f),
                    0x80 | ((cp >> 6) & 0x3f),
                    0x80 | (cp & 0x3f)
                );
            }
        }
        return new Uint8Array(out);
    }

    function internString(targetId, str) {
        return intern(targetId, utf8(str));
    }

    function internDesc(targetId, desc) {
        return internString(targetId, JSON.stringify(wrapHandles(desc)));
    }

    // typed arrays / ArrayBuffers pass through as raw bytes.
    function typedBytes(data) {
        if (data && data.buffer instanceof ArrayBuffer) {
            return new Uint8Array(data.buffer, data.byteOffset || 0, data.byteLength);
        }
        if (data instanceof ArrayBuffer) return new Uint8Array(data);
        return null;
    }

    // ── resource stubs & handle wrapping ───────────────────────────

    function makeStub(ctor, kind, id) {
        var s = new ctor();
        s.__gpuKind = kind;
        s.__gpuId = id;
        return s;
    }

    function stubId(v, api) {
        if (v === null || v === undefined) return 0xffffffff;
        if (typeof v === 'object' && typeof v.__gpuId === 'number') return v.__gpuId;
        throw new Error(api + ': not a GPU resource handle');
    }

    // Recursively replace stubs with {"h": id}; derived-layout markers with
    // {"ph": pipeline, "pi": index}.
    function wrapHandles(v) {
        if (Array.isArray(v)) {
            var arr = new Array(v.length);
            for (var i = 0; i < v.length; i++) arr[i] = wrapHandles(v[i]);
            return arr;
        }
        if (v && typeof v === 'object') {
            if (typeof v.__gpuId === 'number') return { h: v.__gpuId };
            if (typeof v.__ocPipeline === 'number') return { ph: v.__ocPipeline, pi: v.__ocLayoutIndex };
            var out = {};
            for (var k in v) out[k] = wrapHandles(v[k]);
            return out;
        }
        return v;
    }

    // ── global constructors (instanceof probes in libraries) ───────
    function GPUAdapter() {}
    function GPUDevice() {}
    function GPUCanvasContext() {}
    function GPUBuffer() {}
    function GPUTexture() {}
    function GPUTextureView() {}
    function GPUSampler() {}
    function GPUBindGroupLayout() {}
    function GPUBindGroup() {}
    function GPUPipelineLayout() {}
    function GPUShaderModule() {}
    function GPURenderPipeline() {}
    function GPUComputePipeline() {}
    function GPUCommandEncoder() {}
    function GPURenderPassEncoder() {}
    function GPUComputePassEncoder() {}
    function GPUCommandBuffer() {}
    function GPUQuerySet() {}
    function GPURenderBundleEncoder() {}
    function GPURenderBundle() {}
    globalThis.GPUAdapter = GPUAdapter;
    globalThis.GPUDevice = GPUDevice;
    globalThis.GPUCanvasContext = GPUCanvasContext;
    globalThis.GPUBuffer = GPUBuffer;
    globalThis.GPUTexture = GPUTexture;
    globalThis.GPUTextureView = GPUTextureView;
    globalThis.GPUSampler = GPUSampler;
    globalThis.GPUBindGroupLayout = GPUBindGroupLayout;
    globalThis.GPUBindGroup = GPUBindGroup;
    globalThis.GPUPipelineLayout = GPUPipelineLayout;
    globalThis.GPUShaderModule = GPUShaderModule;
    globalThis.GPURenderPipeline = GPURenderPipeline;
    globalThis.GPUComputePipeline = GPUComputePipeline;
    globalThis.GPUCommandEncoder = GPUCommandEncoder;
    globalThis.GPURenderPassEncoder = GPURenderPassEncoder;
    globalThis.GPUComputePassEncoder = GPUComputePassEncoder;
    globalThis.GPUCommandBuffer = GPUCommandBuffer;
    globalThis.GPUQuerySet = GPUQuerySet;
    globalThis.GPURenderBundleEncoder = GPURenderBundleEncoder;
    globalThis.GPURenderBundle = GPURenderBundle;

    // ── spec constant namespaces ───────────────────────────────────
    globalThis.GPUTextureUsage = {
        COPY_SRC: 0x01,
        COPY_DST: 0x02,
        TEXTURE_BINDING: 0x04,
        STORAGE_BINDING: 0x08,
        RENDER_ATTACHMENT: 0x10,
    };
    globalThis.GPUBufferUsage = {
        MAP_READ: 0x0001,
        MAP_WRITE: 0x0002,
        COPY_SRC: 0x0004,
        COPY_DST: 0x0008,
        INDEX: 0x0010,
        VERTEX: 0x0020,
        UNIFORM: 0x0040,
        STORAGE: 0x0080,
        INDIRECT: 0x0100,
        QUERY_RESOLVE: 0x0200,
    };
    globalThis.GPUShaderStage = { VERTEX: 0x1, FRAGMENT: 0x2, COMPUTE: 0x4 };
    globalThis.GPUMapMode = { READ: 0x1, WRITE: 0x2 };
    globalThis.GPUColorWriteFlags = { RED: 1, GREEN: 2, BLUE: 4, ALPHA: 8 };

    // Spec-default limits (WebGPU §GPUSupportedLimits).
    var DEFAULT_LIMITS = {
        maxTextureDimension1D: 8192,
        maxTextureDimension2D: 8192,
        maxTextureDimension3D: 2048,
        maxTextureArrayLayers: 256,
        maxBindGroups: 4,
        maxBindGroupsPlusVertexBuffers: 24,
        maxBindingsPerBindGroup: 1000,
        maxDynamicUniformBuffersPerPipelineLayout: 8,
        maxDynamicStorageBuffersPerPipelineLayout: 4,
        maxSampledTexturesPerShaderStage: 16,
        maxSamplersPerShaderStage: 16,
        maxStorageBuffersPerShaderStage: 10,
        maxStorageTexturesPerShaderStage: 8,
        maxUniformBuffersPerShaderStage: 12,
        maxUniformBufferBindingSize: 65536,
        maxStorageBufferBindingSize: 1073741824,
        minUniformBufferOffsetAlignment: 256,
        minStorageBufferOffsetAlignment: 256,
        maxVertexBuffers: 8,
        maxBufferSize: 268435456,
        maxVertexAttributes: 16,
        maxVertexBufferArrayStride: 2048,
        maxInterStageShaderVariables: 16,
        maxColorAttachments: 8,
        maxColorAttachmentBytesPerSample: 32,
        maxComputeWorkgroupSizeX: 64,
        maxComputeWorkgroupSizeY: 64,
        maxComputeWorkgroupSizeZ: 64,
        maxComputeInvocationsPerWorkgroup: 64,
        maxComputePerDimensionDispatchSize: 65535,
    };

    function makeSet(items) {
        var s = new Set(items || []);
        return s;
    }

    // recording 面声明的可选特性 = 执行侧 request_device 实际申请的集
    // （wgpu_executor：INDIRECT_FIRST_INSTANCE 无条件 + RG11B10UFLOAT_
    // RENDERABLE adapter 支持才申请）。页面 hasFeature 探测以此为准。
    var SUPPORTED_FEATURES = ['indirect-first-instance', 'rg11b10ufloat-renderable'];

    // ── canvas contexts (one webgpu canvas per renderer, corpus-wide) ──
    // Device commands route to the canvas that configured the device; the
    // g-device-api constructor creates fallback textures BEFORE configure,
    // so pre-configure commands fall back to the single registered canvas.
    var registeredCanvasCtx = {}; // canvas id → GPUCanvasContext stub
    var registeredCount = 0;

    function resolveDeviceTarget(device) {
        var ids = device.__ocTargets;
        if (ids.length === 1) return ids[0];
        if (ids.length > 1) {
            throw new Error('webgpu recording: device configured by ' + ids.length + ' canvases — one device per canvas in the corpus face');
        }
        if (registeredCount === 1) {
            for (var k in registeredCanvasCtx) return k;
        }
        // No canvas at all yet (three.js creates render-target textures before
        // getContext/configure): route the command into this device's pending
        // buffer. `null` target = park; `configure` flushes in call order.
        // A drained pending buffer (fresh device in a replayed frame) is
        // replaceable — only a device still holding parked state conflicts.
        if (pendingDevice !== null && pendingDevice !== device) {
            if (pendingDevice.__ocPending.length || pendingDevice.__ocPendingInterns.length) {
                throw new Error('webgpu recording: device commands with no canvas while another device is pending — one pending device at a time');
            }
        }
        pendingDevice = device;
        return null;
    }

    function makeIndexFormat(v) {
        if (v === 'uint16') return 0;
        if (v === 'uint32') return 1;
        throw new Error('webgpu recording: unsupported indexFormat ' + v);
    }

    // ── recording device ───────────────────────────────────────────
    // One per adapter.requestDevice(). `__ocTargets` is filled by canvas
    // configure; `__ocMapped` holds ArrayBuffers for mappedAtCreation.
    function makeRecordingDevice() {
        var device = makeStub(GPUDevice, 'device', 0);
        var handles = 0;
        var mapped = {}; // handle → ArrayBuffer (mappedAtCreation window)

        function alloc(kind) {
            var id = __gl_alloc_handle();
            handles++;
            return id;
        }

        function target() {
            return resolveDeviceTarget(device);
        }

        function emitTo(api, opcode, enc) {
            emit(target(), opcode, enc.done(opcode));
            void api;
        }

        function destroyStub(kind) {
            return function () {
                var id = this.__gpuId;
                if (typeof id === 'number' && id !== 0xffffffff) {
                    emitTo(kind, W.RESOURCE_DESTROY, new Encoder(4).u32(id));
                }
            };
        }

        device.__ocTargets = [];
        device.__ocMapped = mapped;
        // Pre-configure device commands (see emit/intern pending routing):
        // `__ocPending` holds encoded [opcode][payload] commands, in call
        // order; `__ocPendingInterns` holds interned byte blobs whose pseudo
        // range ids are their array indices. `configure` flushes both to the
        // canvas stream head before CANVAS_CONFIGURE, so the recorded stream
        // matches the page's Dawn call sequence one-to-one.
        device.__ocPending = [];
        device.__ocPendingInterns = [];
        device.__ocPendingInternIndex = Object.create(null);
        device.__ocFlushPending = function (canvasId) {
            if (pendingDevice === device) pendingDevice = null;
            if (!device.__ocPending.length && !device.__ocPendingInterns.length) return;
            // The target stream's intern pool must be empty here: pending only
            // parks while NO canvas is registered (registeredCount === 0), so
            // the flush target's stream cannot carry prior interns. Interning
            // into that empty pool, in park order, with parked blobs already
            // deduped by EXACT byte equality, makes the core's
            // first-occurrence index equal each parked pseudo id. A mismatch
            // means that invariant broke (non-empty target pool) — fail loud
            // instead of mis-wiring command payloads.
            for (var i = 0; i < device.__ocPendingInterns.length; i++) {
                var real = intern(canvasId, new Uint8Array(device.__ocPendingInterns[i]));
                if (real !== i) {
                    throw new Error('webgpu recording: pending intern id drift (real ' + real + ' != parked ' + i + ') — target stream pool not empty or dedup diverged');
                }
            }
            device.__ocPendingInterns = [];
            device.__ocPendingInternIndex = Object.create(null);
            for (var j = 0; j < device.__ocPending.length; j++) {
                var cmd = device.__ocPending[j];
                emit(canvasId, cmd[0], new Uint8Array(cmd));
            }
            device.__ocPending = [];
        };

        // spec surface g-device-api reads
        device.limits = DEFAULT_LIMITS;
        device.features = makeSet(SUPPORTED_FEATURES);
        device.lost = new Promise(function () {}); // never resolves (no loss in recording)
        device.__ocListeners = {};
        device.addEventListener = function (type, listener) {
            var list = this.__ocListeners[type] || (this.__ocListeners[type] = []);
            if (list.indexOf(listener) < 0) list.push(listener);
        };
        device.removeEventListener = function (type, listener) {
            var list = this.__ocListeners[type];
            if (list) {
                var i = list.indexOf(listener);
                if (i >= 0) list.splice(i, 1);
            }
        };
        device.onuncapturederror = null;
        device.ongpucontextlost = null;
        device.ongpucontextrestored = null;
        device.pushErrorScope = function () {};
        device.popErrorScope = function () {
            return Promise.resolve(null);
        };
        device.destroy = function () {};
        device.isLost = false;
        device.adapterInfo = { vendor: '', architecture: '', device: '', description: '' };
        device.internalError = null;

        device.queue = {
            __gpuKind: 'queue',
            __gpuId: 0,
            writeBuffer: function (buffer, bufferOffset, data, dataOffset, size) {
                var tid = target();
                var bytes = typedBytes(data);
                if (!bytes) {
                    throw new Error('queue.writeBuffer: unsupported data ' + (data && data.constructor ? data.constructor.name : typeof data));
                }
                var el = data.BYTES_PER_ELEMENT || 1;
                var lo = (dataOffset || 0) * el;
                var len = size !== undefined ? size * el : bytes.byteLength - lo;
                if (len < 0) len = 0;
                var view = new Uint8Array(bytes.buffer, bytes.byteOffset + lo, len);
                var range = intern(tid, view);
                emit(tid, W.QUEUE_WRITE_BUFFER, new Encoder(16).u32(stubId(buffer, 'writeBuffer')).u64(bufferOffset || 0).u32(range).done(W.QUEUE_WRITE_BUFFER));
            },
            writeTexture: function (destination, data, dataLayout, size) {
                var tid = target();
                var bytes = typedBytes(data);
                if (!bytes) {
                    throw new Error('queue.writeTexture: unsupported data ' + (data && data.constructor ? data.constructor.name : typeof data));
                }
                var dataRange = intern(tid, bytes);
                var destRange = internDesc(tid, destination);
                var layoutRange = internDesc(tid, dataLayout || {});
                var sizeRange = internDesc(tid, size);
                emit(tid, W.QUEUE_WRITE_TEXTURE, new Encoder(16).u32(destRange).u32(dataRange).u32(sizeRange).u32(layoutRange).done(W.QUEUE_WRITE_TEXTURE));
            },
            copyExternalImageToTexture: function (source, destination, copySize) {
                var tid = target();
                var who = 'queue.copyExternalImageToTexture';
                if (!source) throw new Error(who + ': source required');
                if (!destination || !destination.texture) throw new Error(who + ': destination.texture required');
                // 只实现录制面可精确表示的语义；其余显式报错，不静默降质。
                if (destination.colorSpace !== undefined && destination.colorSpace !== 'srgb') {
                    throw new Error(who + ': unsupported destination colorSpace ' + destination.colorSpace);
                }
                if (destination.aspect !== undefined && destination.aspect !== 'all') {
                    throw new Error(who + ': unsupported destination aspect ' + destination.aspect);
                }
                var fmt = destination.texture.format;
                if (fmt === undefined || fmt === null) {
                    throw new Error(who + ': destination texture has no recorded format');
                }
                fmt = String(fmt);
                var swapRB = fmt === 'bgra8unorm' || fmt === 'bgra8unorm-srgb';
                if (!swapRB && fmt !== 'rgba8unorm' && fmt !== 'rgba8unorm-srgb') {
                    throw new Error(who + ': unsupported destination format ' + fmt);
                }

                // GPUImageCopyExternalImage：{source: <image>, origin, flipY}。
                var image = source.source;
                if (!image) throw new Error(who + ': source.source required');
                // 源像素，按形状判定（视频 face / 解码位图 face / 2D
                // surface），与 webgl_api.js texImage2D 的同款桥，无 ID 或
                // 路径特判。VideoTexture 跨帧供帧按当前 seek 时刻走
                // __ocVideoEnsureFrame（webgl 的惰性解码先例）。
                if (image.__ocVideoFace === true && typeof image.__ocVideoEnsureFrame === 'function') {
                    image.__ocVideoEnsureFrame(typeof __ocSeekT !== 'undefined' ? __ocSeekT : 0);
                }
                var src = null, sw = 0, sh = 0;
                var px = image.__ocPixels;
                if (px && px.rgba) {
                    sw = px.width;
                    sh = px.height;
                    src = px.rgba;
                } else if (image.__opencatSurface === true || typeof image.getContext === 'function') {
                    var s2d = image.__opencatSurface === true ? image : image.getContext('2d');
                    var cw0 = image.width || (s2d && s2d.width);
                    var ch0 = image.height || (s2d && s2d.height);
                    if (!s2d || typeof s2d.getImageData !== 'function' || !cw0 || !ch0) {
                        throw new Error(who + ': canvas source has no readable 2D pixels');
                    }
                    var full = s2d.getImageData(0, 0, cw0, ch0);
                    sw = full.width;
                    sh = full.height;
                    src = new Uint8Array(full.data.buffer, full.data.byteOffset, full.data.byteLength);
                } else {
                    throw new Error(who + ': unsupported source (no pixels in the recording realm)');
                }

                // GPUOrigin2D/GPUExtent3D 都允许 dict 或 [x,y(,z)] 序列形态。
                var srcOrigin = dictOrSeq(source.origin);
                var dstOrigin = dictOrSeq(destination.origin);
                var extent = copySize;
                if (Array.isArray(extent)) extent = { width: extent[0], height: extent[1], depthOrArrayLayers: extent[2] };
                var ox = (srcOrigin && srcOrigin.x) | 0;
                var oy = (srcOrigin && srcOrigin.y) | 0;
                var cw = extent && extent.width !== undefined ? extent.width | 0 : sw - ox;
                var ch = extent && extent.height !== undefined ? extent.height | 0 : sh - oy;
                var layers = extent && extent.depthOrArrayLayers !== undefined ? extent.depthOrArrayLayers | 0 : 1;
                if (cw <= 0 || ch <= 0) throw new Error(who + ': bad copySize ' + cw + 'x' + ch);
                if (layers !== 1) {
                    throw new Error(who + ': external image sources are 2D — depthOrArrayLayers must be 1, got ' + layers);
                }
                if (ox < 0 || oy < 0 || ox + cw > sw || oy + ch > sh) {
                    throw new Error(who + ': source rect [' + ox + ',' + oy + ' ' + cw + 'x' + ch + '] outside ' + sw + 'x' + sh);
                }
                var flipY = source.flipY === true;
                var premul = destination.premultipliedAlpha === true;

                // 源行序 → 目标行序（flipY：目标第 j 行取源第 ch-1-j 行，
                // origin 保持源坐标）；RGBA→BGRA 按 swizzle；unpremultiplied
                // → premultiplied 按需。全图直传且无变换时零拷贝引用源。
                var bytes;
                if (ox === 0 && oy === 0 && cw === sw && ch === sh && !flipY && !premul && !swapRB) {
                    bytes = src;
                } else {
                    bytes = new Uint8Array(cw * ch * 4);
                    for (var row = 0; row < ch; row++) {
                        var sy = oy + (flipY ? ch - 1 - row : row);
                        var rowBase = (sy * sw + ox) * 4;
                        var dstBase = row * cw * 4;
                        for (var x = 0; x < cw; x++) {
                            var si = rowBase + x * 4;
                            var di = dstBase + x * 4;
                            var r = src[si], g = src[si + 1], b = src[si + 2], a = src[si + 3];
                            if (premul && a !== 255) {
                                r = Math.round((r * a) / 255);
                                g = Math.round((g * a) / 255);
                                b = Math.round((b * a) / 255);
                            }
                            if (swapRB) {
                                bytes[di] = b;
                                bytes[di + 1] = g;
                                bytes[di + 2] = r;
                            } else {
                                bytes[di] = r;
                                bytes[di + 1] = g;
                                bytes[di + 2] = b;
                            }
                            bytes[di + 3] = a;
                        }
                    }
                }

                var dataRange = intern(tid, bytes);
                var destRange = internDesc(tid, {
                    texture: destination.texture,
                    mipLevel: destination.mipLevel | 0,
                    origin: {
                        x: (dstOrigin && dstOrigin.x) | 0,
                        y: (dstOrigin && dstOrigin.y) | 0,
                        z: (dstOrigin && (dstOrigin.z !== undefined ? dstOrigin.z : 0)) | 0,
                    },
                });
                var layoutRange = internDesc(tid, { bytesPerRow: cw * 4, rowsPerImage: ch });
                var sizeRange = internDesc(tid, { width: cw, height: ch, depthOrArrayLayers: 1 });
                emit(tid, W.QUEUE_WRITE_TEXTURE, new Encoder(16).u32(destRange).u32(dataRange).u32(sizeRange).u32(layoutRange).done(W.QUEUE_WRITE_TEXTURE));
            },
            submit: function (commandBuffers) {
                var tid = target();
                var n = commandBuffers.length;
                var enc = new Encoder(4 + 4 * n).u32(n);
                for (var i = 0; i < n; i++) enc.u32(stubId(commandBuffers[i], 'queue.submit'));
                emit(tid, W.QUEUE_SUBMIT, enc.done(W.QUEUE_SUBMIT));
            },
            onSubmittedWorkDone: function () {
                return Promise.resolve(undefined);
            },
            get label() { return 'queue'; },
            set label(v) { void v; },
        };

        device.createBuffer = function (descriptor) {
            var tid = target();
            var id = alloc('buffer');
            // mappedAtCreation is recording-internal: the executor sees a
            // plain buffer + an explicit QUEUE_WRITE_BUFFER at unmap().
            emit(tid, W.BUFFER_CREATE, new Encoder(8).u32(id).u32(internDesc(tid, {
                size: descriptor.size,
                usage: descriptor.usage,
                mappedAtCreation: false,
            })).done(W.BUFFER_CREATE));
            var stub = makeStub(GPUBuffer, 'buffer', id);
            stub.size = descriptor.size;
            stub.usage = descriptor.usage;
            stub.mapState = 'unmapped';
            if (descriptor.mappedAtCreation) {
                mapped[id] = new ArrayBuffer(descriptor.size);
                stub.mapState = 'mapped';
            }
            stub.getMappedRange = function () {
                var buf = mapped[id];
                if (!buf) throw new Error('GPUBuffer.getMappedRange: not mapped');
                return buf;
            };
            stub.mapAsync = function (mode) {
                // Red line: no pixel data flows back into core. Readback
                // buffers resolve zeros; the PNG diff is the pixel oracle.
                if (typeof console !== 'undefined' && console.error) {
                    console.error('[webgpu recording] mapAsync resolves zeros (handle ' + id + ')');
                }
                return Promise.resolve().then(function () {
                    stub.mapState = 'mapped';
                    if (!mapped[id]) mapped[id] = new ArrayBuffer(stub.size || 0);
                    return stub;
                });
            };
            stub.unmap = function () {
                var buf = mapped[id];
                if (buf) {
                    var tid2 = target();
                    var range = intern(tid2, new Uint8Array(buf));
                    emit(tid2, W.QUEUE_WRITE_BUFFER, new Encoder(16).u32(id).u64(0).u32(range).done(W.QUEUE_WRITE_BUFFER));
                    delete mapped[id];
                }
                stub.mapState = 'unmapped';
            };
            stub.destroy = destroyStub('buffer.destroy');
            stub.onunmap = null;
            return stub;
        };

        device.createTexture = function (descriptor) {
            var tid = target();
            var id = alloc('texture');
            emit(tid, W.TEXTURE_CREATE, new Encoder(8).u32(id).u32(internDesc(tid, descriptor)).done(W.TEXTURE_CREATE));
            var stub = makeStub(GPUTexture, 'texture', id);
            // GPUExtent3D both forms: [w, h, d] array or {width, height, depthOrArrayLayers}
            var esz = descriptor.size;
            stub.width = Array.isArray(esz) ? esz[0] : (esz ? esz.width : descriptor.width);
            stub.height = Array.isArray(esz) ? esz[1] : (esz ? esz.height : descriptor.height);
            stub.depthOrArrayLayers = Array.isArray(esz) ? (esz[2] || 1) : (esz ? (esz.depthOrArrayLayers || 1) : 1);
            stub.mipLevelCount = descriptor.mipLevelCount || 1;
            stub.sampleCount = descriptor.sampleCount || 1;
            stub.dimension = descriptor.dimension || '2d';
            stub.format = descriptor.format;
            stub.usage = descriptor.usage;
            stub.createView = function (viewDescriptor) {
                var vid = alloc('textureView');
                emit(target(), W.TEXTURE_VIEW_CREATE, new Encoder(12).u32(vid).u32(id).u32(internDesc(target(), viewDescriptor || {})).done(W.TEXTURE_VIEW_CREATE));
                var vs = makeStub(GPUTextureView, 'textureView', vid);
                vs.destroy = function () {};
                vs.__ocTexture = id;
                return vs;
            };
            stub.destroy = destroyStub('texture.destroy');
            return stub;
        };

        device.createSampler = function (descriptor) {
            var tid = target();
            var id = alloc('sampler');
            emit(tid, W.SAMPLER_CREATE, new Encoder(8).u32(id).u32(internDesc(tid, descriptor || {})).done(W.SAMPLER_CREATE));
            var stub = makeStub(GPUSampler, 'sampler', id);
            stub.destroy = function () {};
            return stub;
        };

        device.importExternalTexture = function () {
            throw new Error('webgpu recording: importExternalTexture unsupported');
        };
        device.createQuerySet = function (descriptor) {
            var tid = target();
            var id = alloc('querySet');
            emit(tid, W.QUERY_SET_CREATE, new Encoder(8).u32(id).u32(internDesc(tid, descriptor)).done(W.QUERY_SET_CREATE));
            var stub = makeStub(GPUQuerySet, 'querySet', id);
            stub.destroy = destroyStub('querySet.destroy');
            return stub;
        };

        device.createShaderModule = function (descriptor) {
            var tid = target();
            var id = alloc('shaderModule');
            var code = descriptor.code;
            if (typeof code !== 'string') {
                throw new Error('createShaderModule: non-string code ' + (code && code.constructor ? code.constructor.name : typeof code));
            }
            var range = intern(tid, utf8(code));
            emit(tid, W.SHADER_MODULE_CREATE, new Encoder(8).u32(id).u32(range).done(W.SHADER_MODULE_CREATE));
            var stub = makeStub(GPUShaderModule, 'shaderModule', id);
            stub.getCompilationInfo = function () {
                return Promise.resolve({ messages: [] });
            };
            stub.compilationInfo = stub.getCompilationInfo;
            stub.destroy = function () {};
            return stub;
        };

        device.createBindGroupLayout = function (descriptor) {
            var tid = target();
            var id = alloc('bindGroupLayout');
            emit(tid, W.BIND_GROUP_LAYOUT_CREATE, new Encoder(8).u32(id).u32(internDesc(tid, descriptor)).done(W.BIND_GROUP_LAYOUT_CREATE));
            return makeStub(GPUBindGroupLayout, 'bindGroupLayout', id);
        };

        device.createPipelineLayout = function (descriptor) {
            var tid = target();
            var id = alloc('pipelineLayout');
            emit(tid, W.PIPELINE_LAYOUT_CREATE, new Encoder(8).u32(id).u32(internDesc(tid, descriptor)).done(W.PIPELINE_LAYOUT_CREATE));
            return makeStub(GPUPipelineLayout, 'pipelineLayout', id);
        };

        function makePipeline(ctor, kind, opcode, descriptor) {
            var tid = target();
            var id = alloc(kind);
            emit(tid, opcode, new Encoder(8).u32(id).u32(internDesc(tid, descriptor)).done(opcode));
            var stub = makeStub(ctor, kind, id);
            // Derived layout (g-device-api createBindings): layout comes from
            // the pipeline (shader auto-derive), wrapped as {"ph","pi"}.
            //
            // 同一 (pipeline, index) 必须返回同一对象——Dawn 就是这么做的
            // （BGL 建 pipeline 时缓存，getBindGroupLayout 只取缓存）。这层
            // 同一性直接决定 G2 的行为：g-device-api 按 BGL 对象身份缓存
            // bind group，每次返回新对象会让缓存永不命中，于是它每帧重建
            // bind group（派生源=当时 pipeline，恰好合法），Dawn 下则命中
            // 旧 bind group 并跨 pipeline 复用（非法）。不能忠实复刻这点，
            // 引擎就会比 Dawn 多画出一帧内容，失败不对称。
            var derivedLayouts = [];
            stub.getBindGroupLayout = function (index) {
                var i = index | 0;
                return derivedLayouts[i] || (derivedLayouts[i] = {
                    __gpuKind: 'derivedLayout',
                    __ocPipeline: id,
                    __ocLayoutIndex: i,
                });
            };
            return stub;
        }

        device.createRenderPipeline = function (descriptor) {
            return makePipeline(GPURenderPipeline, 'renderPipeline', W.RENDER_PIPELINE_CREATE, descriptor);
        };
        device.createComputePipeline = function (descriptor) {
            return makePipeline(GPUComputePipeline, 'computePipeline', W.COMPUTE_PIPELINE_CREATE, descriptor);
        };
        device.createRenderPipelineAsync = function (descriptor) {
            return Promise.resolve(device.createRenderPipeline(descriptor));
        };
        device.createComputePipelineAsync = function (descriptor) {
            return Promise.resolve(device.createComputePipeline(descriptor));
        };

        device.createBindGroup = function (descriptor) {
            var tid = target();
            var id = alloc('bindGroup');
            emit(tid, W.BIND_GROUP_CREATE, new Encoder(8).u32(id).u32(internDesc(tid, descriptor)).done(W.BIND_GROUP_CREATE));
            return makeStub(GPUBindGroup, 'bindGroup', id);
        };

        device.createRenderBundleEncoder = function (descriptor) {
            return makeRenderBundleEncoder(descriptor);
        };

        device.createCommandEncoder = function (descriptor) {
            void descriptor;
            var id = alloc('commandEncoder');
            var enc = makeStub(GPUCommandEncoder, 'commandEncoder', id);

            enc.beginRenderPass = function (desc) {
                var tid2 = target();
                var pid = alloc('renderPass');
                if (desc.timestampWrites) throw new Error('render pass timestampWrites unsupported');
                emit(tid2, W.ENC_BEGIN_RENDER_PASS, new Encoder(12).u32(id).u32(pid).u32(internDesc(tid2, desc)).done(W.ENC_BEGIN_RENDER_PASS));
                return makeRenderPassEncoder(pid);
            };
            enc.beginComputePass = function (desc) {
                var tid2 = target();
                var pid = alloc('computePass');
                if (desc && desc.timestampWrites) throw new Error('compute pass timestampWrites unsupported');
                emit(tid2, W.ENC_BEGIN_COMPUTE_PASS, new Encoder(12).u32(id).u32(pid).u32(internDesc(tid2, desc || {})).done(W.ENC_BEGIN_COMPUTE_PASS));
                return makeComputePassEncoder(pid);
            };
            enc.copyBufferToBuffer = function (src, srcOffset, dst, dstOffset, size) {
                emitTo('copyBufferToBuffer', W.ENC_COPY_BUFFER_TO_BUFFER, new Encoder(36)
                    .u32(id).u32(stubId(src, 'copyBufferToBuffer')).u64(srcOffset || 0)
                    .u32(stubId(dst, 'copyBufferToBuffer')).u64(dstOffset || 0).u64(size));
            };
            enc.copyTextureToTexture = function (src, dst, size) {
                var tid2 = target();
                var r = internString(tid2, JSON.stringify({ source: wrapHandles(src), destination: wrapHandles(dst), size: size }));
                emit(tid2, W.ENC_COPY_TEXTURE_TO_TEXTURE, new Encoder(8).u32(id).u32(r).done(W.ENC_COPY_TEXTURE_TO_TEXTURE));
            };
            enc.copyTextureToBuffer = function (src, dst, size) {
                var tid2 = target();
                var r = internString(tid2, JSON.stringify({ source: wrapHandles(src), destination: wrapHandles(dst), size: size }));
                emit(tid2, W.ENC_COPY_TEXTURE_TO_BUFFER, new Encoder(8).u32(id).u32(r).done(W.ENC_COPY_TEXTURE_TO_BUFFER));
            };
            enc.copyBufferToTexture = function (src, dst, size) {
                var tid2 = target();
                var r = internString(tid2, JSON.stringify({ source: wrapHandles(src), destination: wrapHandles(dst), size: size }));
                emit(tid2, W.ENC_COPY_BUFFER_TO_TEXTURE, new Encoder(8).u32(id).u32(r).done(W.ENC_COPY_BUFFER_TO_TEXTURE));
            };
            enc.finish = function (descriptor) {
                void descriptor;
                var tid2 = target();
                var bid = alloc('commandBuffer');
                emit(tid2, W.ENC_FINISH, new Encoder(8).u32(id).u32(bid).done(W.ENC_FINISH));
                var buf = makeStub(GPUCommandBuffer, 'commandBuffer', bid);
                buf.destroy = function () {};
                return buf;
            };
            enc.pushDebugGroup = function () {};
            enc.popDebugGroup = function () {};
            enc.insertDebugMarker = function () {};
            enc.writeTimestamp = function () {
                throw new Error('webgpu recording: writeTimestamp unsupported');
            };
            enc.resolveQuerySet = function () {
                throw new Error('webgpu recording: resolveQuerySet unsupported');
            };
            return enc;
        };

        function makeComputePassEncoder(pid) {
            var pass = makeStub(GPUComputePassEncoder, 'computePass', pid);
            var t = function () { return target(); };
            // setPipeline/setBindGroup 与 render pass 共 opcode（pass 句柄
            // 全局唯一，执行端按段类别分派到 ComputePipeline/BindGroup）。
            pass.setPipeline = function (pipeline) {
                emit(t(), W.PASS_SET_PIPELINE, new Encoder(8).u32(pid).u32(stubId(pipeline, 'setPipeline')).done(W.PASS_SET_PIPELINE));
            };
            pass.setBindGroup = function (index, bindGroup, dynamicOffsets) {
                var offs = dynamicOffsets && dynamicOffsets.length ? Array.prototype.map.call(dynamicOffsets, function (v) { return v >>> 0; }) : null;
                if (offs) {
                    var bytes = new Encoder(16 + 4 * offs.length).u32(pid).u32(index | 0).u32(stubId(bindGroup, 'setBindGroup')).u32(offs.length);
                    for (var i = 0; i < offs.length; i++) bytes.u32(offs[i]);
                    emit(t(), W.PASS_SET_BIND_GROUP_DYNAMIC, bytes.done(W.PASS_SET_BIND_GROUP_DYNAMIC));
                    return;
                }
                emit(t(), W.PASS_SET_BIND_GROUP, new Encoder(12).u32(pid).u32(index | 0).u32(stubId(bindGroup, 'setBindGroup')).done(W.PASS_SET_BIND_GROUP));
            };
            pass.dispatchWorkgroups = function (x, y, z) {
                emit(t(), W.PASS_DISPATCH_WORKGROUPS, new Encoder(16).u32(pid)
                    .u32(x | 0).u32(y === undefined ? 1 : y | 0).u32(z === undefined ? 1 : z | 0).done(W.PASS_DISPATCH_WORKGROUPS));
            };
            pass.dispatchWorkgroupsIndirect = function (buffer, offset) {
                emit(t(), W.PASS_DISPATCH_WORKGROUPS_INDIRECT, new Encoder(16).u32(pid).u32(stubId(buffer, 'dispatchWorkgroupsIndirect')).u64(offset || 0).done(W.PASS_DISPATCH_WORKGROUPS_INDIRECT));
            };
            pass.end = function () {
                emit(t(), W.PASS_END, new Encoder(4).u32(pid).done(W.PASS_END));
            };
            pass.pushDebugGroup = function () {};
            pass.popDebugGroup = function () {};
            pass.insertDebugMarker = function () {};
            return pass;
        }

        // 渲染 bundle 录制面：命令先缓冲成 {op, build(pid)}，executeBundles 时
        // 在目标 pass 上按序发出（详见 render pass 的 executeBundles）。
        function makeRenderBundleEncoder(desc) {
            void desc; // colorFormats/depthStencilFormat/sampleCount 只用于 Dawn 校验
            var cmds = [];
            var enc = makeStub(GPURenderBundleEncoder, 'renderBundleEncoder', alloc('renderBundleEncoder'));
            var push = function (op, build) { cmds.push({ op: op, build: build }); };
            enc.setPipeline = function (pipeline) {
                var h = stubId(pipeline, 'setPipeline');
                push(W.PASS_SET_PIPELINE, function (pid) { return new Encoder(8).u32(pid).u32(h).done(W.PASS_SET_PIPELINE); });
            };
            enc.setBindGroup = function (index, bindGroup, dynamicOffsets) {
                var offs = dynamicOffsets && dynamicOffsets.length ? Array.prototype.map.call(dynamicOffsets, function (v) { return v >>> 0; }) : null;
                var h = stubId(bindGroup, 'setBindGroup');
                if (offs) {
                    push(W.PASS_SET_BIND_GROUP_DYNAMIC, function (pid) {
                        var bytes = new Encoder(16 + 4 * offs.length).u32(pid).u32(index | 0).u32(h).u32(offs.length);
                        for (var i = 0; i < offs.length; i++) bytes.u32(offs[i]);
                        return bytes.done(W.PASS_SET_BIND_GROUP_DYNAMIC);
                    });
                    return;
                }
                push(W.PASS_SET_BIND_GROUP, function (pid) { return new Encoder(12).u32(pid).u32(index | 0).u32(h).done(W.PASS_SET_BIND_GROUP); });
            };
            enc.setVertexBuffer = function (slot, buffer, offset) {
                var h = stubId(buffer, 'setVertexBuffer');
                push(W.PASS_SET_VERTEX_BUFFER, function (pid) { return new Encoder(20).u32(pid).u32(slot | 0).u32(h).u64(offset || 0).done(W.PASS_SET_VERTEX_BUFFER); });
            };
            enc.setIndexBuffer = function (buffer, indexFormat, offset) {
                var h = stubId(buffer, 'setIndexBuffer');
                var f = makeIndexFormat(indexFormat);
                push(W.PASS_SET_INDEX_BUFFER, function (pid) { return new Encoder(17).u32(pid).u32(h).u8(f).u64(offset || 0).done(W.PASS_SET_INDEX_BUFFER); });
            };
            enc.setViewport = function (x, y, w, h, minDepth, maxDepth) {
                push(W.PASS_SET_VIEWPORT, function (pid) { return new Encoder(28).u32(pid)
                    .f32(x).f32(y).f32(w).f32(h).f32(minDepth).f32(maxDepth).done(W.PASS_SET_VIEWPORT); });
            };
            enc.setScissorRect = function (x, y, w, h) {
                push(W.PASS_SET_SCISSOR_RECT, function (pid) { return new Encoder(20).u32(pid).u32(x | 0).u32(y | 0).u32(w | 0).u32(h | 0).done(W.PASS_SET_SCISSOR_RECT); });
            };
            enc.setBlendConstant = function (color) {
                var c = Array.isArray(color) ? color : [color.r, color.g, color.b, color.a];
                push(W.PASS_SET_BLEND_CONSTANT, function (pid) { return new Encoder(20).u32(pid)
                    .f32(Number(c[0]) || 0).f32(Number(c[1]) || 0).f32(Number(c[2]) || 0).f32(Number(c[3]) || 0).done(W.PASS_SET_BLEND_CONSTANT); });
            };
            enc.setStencilReference = function (reference) {
                push(W.PASS_SET_STENCIL_REFERENCE, function (pid) { return new Encoder(8).u32(pid).u32(reference >>> 0).done(W.PASS_SET_STENCIL_REFERENCE); });
            };
            enc.draw = function (vertexCount, instanceCount, firstVertex, firstInstance) {
                push(W.PASS_DRAW, function (pid) { return new Encoder(20).u32(pid)
                    .u32(vertexCount | 0).u32(instanceCount === undefined ? 1 : instanceCount | 0)
                    .u32(firstVertex || 0).u32(firstInstance || 0).done(W.PASS_DRAW); });
            };
            enc.drawIndexed = function (indexCount, instanceCount, firstIndex, baseVertex, firstInstance) {
                push(W.PASS_DRAW_INDEXED, function (pid) { return new Encoder(24).u32(pid)
                    .u32(indexCount | 0).u32(instanceCount === undefined ? 1 : instanceCount | 0)
                    .u32(firstIndex || 0).i32(baseVertex || 0).u32(firstInstance || 0).done(W.PASS_DRAW_INDEXED); });
            };
            enc.drawIndirect = function (indirectBuffer, indirectOffset) {
                var h = stubId(indirectBuffer, 'drawIndirect');
                push(W.PASS_DRAW_INDIRECT, function (pid) { return new Encoder(16).u32(pid).u32(h).u64(indirectOffset || 0).done(W.PASS_DRAW_INDIRECT); });
            };
            enc.drawIndexedIndirect = function (indirectBuffer, indirectOffset) {
                var h = stubId(indirectBuffer, 'drawIndexedIndirect');
                push(W.PASS_DRAW_INDEXED_INDIRECT, function (pid) { return new Encoder(16).u32(pid).u32(h).u64(indirectOffset || 0).done(W.PASS_DRAW_INDEXED_INDIRECT); });
            };
            enc.pushDebugGroup = function () {};
            enc.popDebugGroup = function () {};
            enc.insertDebugMarker = function () {};
            enc.finish = function (descriptor) {
                void descriptor;
                var bundle = makeStub(GPURenderBundle, 'renderBundle', alloc('renderBundle'));
                bundle.__ocCmds = cmds.slice();
                return bundle;
            };
            return enc;
        }

        function makeRenderPassEncoder(pid) {
            var pass = makeStub(GPURenderPassEncoder, 'renderPass', pid);
            var t = function () { return target(); };
            var p4 = new Encoder(8); // reusable? no — fresh encoders below
            void p4;

            pass.setPipeline = function (pipeline) {
                emit(t(), W.PASS_SET_PIPELINE, new Encoder(8).u32(pid).u32(stubId(pipeline, 'setPipeline')).done(W.PASS_SET_PIPELINE));
            };
            pass.setBindGroup = function (index, bindGroup, dynamicOffsets) {
                var offs = dynamicOffsets && dynamicOffsets.length ? Array.prototype.map.call(dynamicOffsets, function (v) { return v >>> 0; }) : null;
                if (offs) {
                    var bytes = new Encoder(16 + 4 * offs.length).u32(pid).u32(index | 0).u32(stubId(bindGroup, 'setBindGroup')).u32(offs.length);
                    for (var i = 0; i < offs.length; i++) bytes.u32(offs[i]);
                    emit(t(), W.PASS_SET_BIND_GROUP_DYNAMIC, bytes.done(W.PASS_SET_BIND_GROUP_DYNAMIC));
                    return;
                }
                emit(t(), W.PASS_SET_BIND_GROUP, new Encoder(12).u32(pid).u32(index | 0).u32(stubId(bindGroup, 'setBindGroup')).done(W.PASS_SET_BIND_GROUP));
            };
            pass.setVertexBuffer = function (slot, buffer, offset) {
                emit(t(), W.PASS_SET_VERTEX_BUFFER, new Encoder(20).u32(pid).u32(slot | 0).u32(stubId(buffer, 'setVertexBuffer')).u64(offset || 0).done(W.PASS_SET_VERTEX_BUFFER));
            };
            pass.setIndexBuffer = function (buffer, indexFormat, offset) {
                emit(t(), W.PASS_SET_INDEX_BUFFER, new Encoder(17).u32(pid).u32(stubId(buffer, 'setIndexBuffer')).u8(makeIndexFormat(indexFormat)).u64(offset || 0).done(W.PASS_SET_INDEX_BUFFER));
            };
            pass.setViewport = function (x, y, w, h, minDepth, maxDepth) {
                emit(t(), W.PASS_SET_VIEWPORT, new Encoder(28).u32(pid)
                    .f32(x).f32(y).f32(w).f32(h).f32(minDepth).f32(maxDepth).done(W.PASS_SET_VIEWPORT));
            };
            pass.setScissorRect = function (x, y, w, h) {
                emit(t(), W.PASS_SET_SCISSOR_RECT, new Encoder(20).u32(pid).u32(x | 0).u32(y | 0).u32(w | 0).u32(h | 0).done(W.PASS_SET_SCISSOR_RECT));
            };
            pass.setBlendConstant = function (color) {
                var c = Array.isArray(color) ? color : [color.r, color.g, color.b, color.a];
                emit(t(), W.PASS_SET_BLEND_CONSTANT, new Encoder(20).u32(pid)
                    .f32(Number(c[0]) || 0).f32(Number(c[1]) || 0).f32(Number(c[2]) || 0).f32(Number(c[3]) || 0).done(W.PASS_SET_BLEND_CONSTANT));
            };
            pass.setStencilReference = function (reference) {
                emit(t(), W.PASS_SET_STENCIL_REFERENCE, new Encoder(8).u32(pid).u32(reference >>> 0).done(W.PASS_SET_STENCIL_REFERENCE));
            };
            pass.draw = function (vertexCount, instanceCount, firstVertex, firstInstance) {
                emit(t(), W.PASS_DRAW, new Encoder(20).u32(pid)
                    .u32(vertexCount | 0).u32(instanceCount === undefined ? 1 : instanceCount | 0)
                    .u32(firstVertex || 0).u32(firstInstance || 0).done(W.PASS_DRAW));
            };
            pass.drawIndexed = function (indexCount, instanceCount, firstIndex, baseVertex, firstInstance) {
                emit(t(), W.PASS_DRAW_INDEXED, new Encoder(24).u32(pid)
                    .u32(indexCount | 0).u32(instanceCount === undefined ? 1 : instanceCount | 0)
                    .u32(firstIndex || 0).i32(baseVertex || 0).u32(firstInstance || 0).done(W.PASS_DRAW_INDEXED));
            };
            pass.drawIndirect = function (indirectBuffer, indirectOffset) {
                emit(t(), W.PASS_DRAW_INDIRECT, new Encoder(16).u32(pid).u32(stubId(indirectBuffer, 'drawIndirect')).u64(indirectOffset || 0).done(W.PASS_DRAW_INDIRECT));
            };
            pass.drawIndexedIndirect = function (indirectBuffer, indirectOffset) {
                emit(t(), W.PASS_DRAW_INDEXED_INDIRECT, new Encoder(16).u32(pid).u32(stubId(indirectBuffer, 'drawIndexedIndirect')).u64(indirectOffset || 0).done(W.PASS_DRAW_INDEXED_INDIRECT));
            };
            pass.end = function () {
                emit(t(), W.PASS_END, new Encoder(4).u32(pid).done(W.PASS_END));
            };
            // Render bundle：录制期把命令缓冲在 bundle 里，executeBundles 时按
            // 当前 pass 句柄顺序内联发出。WebGPU 里 bundle 只是预录的 draw 状态
            // 序列（不跨 pass、无副作用），内联到执行点语义等价；这样 IR 不需要
            // 新 opcode，engine 与 web 两条执行路径同时生效。three 的 mipmap
            // 生成器（PMREM 输出纹理）就走这条路径。
            pass.executeBundles = function (bundles) {
                for (var i = 0; i < bundles.length; i++) {
                    var cmds = bundles[i] && bundles[i].__ocCmds;
                    if (!cmds) throw new Error('executeBundles: not a recorded render bundle');
                    for (var j = 0; j < cmds.length; j++) {
                        emit(t(), cmds[j].op, cmds[j].build(pid));
                    }
                }
            };
            pass.setVertexBuffer_done = null;
            pass.beginOcclusionQuery = function () {
                throw new Error('webgpu recording: occlusion queries unsupported');
            };
            pass.endOcclusionQuery = pass.beginOcclusionQuery;
            pass.pushDebugGroup = function () {};
            pass.popDebugGroup = function () {};
            pass.insertDebugMarker = function () {};
            return pass;
        }

        device.__ocAlloc = alloc;
        return device;
    }

    // ── canvas context ─────────────────────────────────────────────

    function makeCanvasContext(canvasId, width, height, originX, originY) {
        void originX; void originY; // 合成位置已进占位 Image op 流头（gl_stream_begin 同源）
        var self = new GPUCanvasContext();
        var device = null;
        var configured = false;
        // Stable swapchain identity: same texture & view handles every frame
        // (executor keeps the mapping; view re-created per frame because
        // reset_for_frame clears the stream but not JS objects).
        var swapTexture = null;
        var swapView = null;

        function ensureOpen() {
            // 帧流重开：reset_for_frame 清流后，getCurrentTexture/configure
            // 命中的第一笔命令把流按缓存头重开（store 自动重开也兜底）。
            __gl_stream_begin(canvasId, width, height, 1, 0, 0, 0);
        }
        // emit/intern 层的 ensureOpenFor 用（configure 前的 fallback 资源
        // 创建命令也要求流已开，见 ensureOpenFor 注释）。
        self.__ocEnsureOpen = ensureOpen;
        // Live resize (getContext re-entry with a new drawingBuffer size):
        // the frame stream re-opens per getCurrentTexture via ensureOpen with
        // these values, so an update lands on the next frame's stream header.
        self.__ocResize = function (w, h) {
            if (w > 0 && h > 0 && (w !== width || h !== height)) {
                width = w;
                height = h;
                if (swapTexture) {
                    swapTexture.width = width;
                    swapTexture.height = height;
                }
            }
        };

        self.canvas = { id: canvasId };
        // configure 记录的 swapchain 格式（getCurrentTexture 建 swapTexture
        // 时挂上；copyExternalImageToTexture 等格式敏感入口读取）。
        var configuredFormat = null;
        self.configure = function (config) {
            if (!config || !config.device) throw new Error('canvas configure: device required');
            device = config.device;
            var fmt = String(config.format || 'bgra8unorm');
            configuredFormat = fmt;
            var alphaMode = ALPHA_MODE[config.alphaMode || 'opaque'];
            if (alphaMode === undefined) throw new Error('canvas configure: bad alphaMode ' + config.alphaMode);
            if (device.__ocTargets.indexOf(canvasId) < 0) device.__ocTargets.push(canvasId);
            // Flush device commands recorded before any canvas existed, in
            // call order, ahead of CANVAS_CONFIGURE (three.js WebGPURenderer
            // creates its first render-target textures before configure).
            if (typeof device.__ocFlushPending === 'function') device.__ocFlushPending(canvasId);
            ensureOpen();
            var range = internString(canvasId, fmt);
            emit(canvasId, W.CANVAS_CONFIGURE, new Encoder(9).u32(range).u8(alphaMode).u32(config.usage >>> 0).done(W.CANVAS_CONFIGURE));
            configured = true;
        };
        self.unconfigure = function () {
            configured = false;
        };
        self.getCurrentTexture = function () {
            if (!configured) throw new Error('getCurrentTexture: canvas not configured');
            ensureOpen();
                if (!swapTexture) {
                    var tid = __gl_alloc_handle();
                    swapTexture = makeStub(GPUTexture, 'texture', tid);
                    swapTexture.width = width;
                    swapTexture.height = height;
                    swapTexture.format = configuredFormat;
                swapTexture.__ocSwapchain = true;
                swapTexture.createView = function (viewDescriptor) {
                    if (!swapView) {
                        var vid = __gl_alloc_handle();
                        swapView = makeStub(GPUTextureView, 'textureView', vid);
                        swapView.__ocTexture = tid;
                    }
                    // 每帧重发：帧流自足（view 创建命令随帧重建，句柄稳定，
                    // 执行端按句柄覆盖映射）。
                    emit(canvasId, W.TEXTURE_VIEW_CREATE, new Encoder(12).u32(swapView.__gpuId).u32(tid).u32(internDesc(canvasId, viewDescriptor || {})).done(W.TEXTURE_VIEW_CREATE));
                    return swapView;
                };
                swapTexture.destroy = function () {};
            }
            // 尺寸随行：浏览器语义里 current texture 的尺寸是 canvas.width
            // 此刻的值——canvas 尺寸写入（three 的 renderer.setSize 任意时刻
            // 可调）经 __ocResize 更新闭包后，同帧后续 getCurrentTexture 的
            // 取面尺寸随之变化；流头只在帧首定型，执行端按这里的随行尺寸
            // 重建输出纹理（旧流 4 字节无尺寸，按流头走）。
            emit(canvasId, W.CANVAS_GET_CURRENT_TEXTURE, new Encoder(12).u32(swapTexture.__gpuId).u32(width >>> 0).u32(height >>> 0).done(W.CANVAS_GET_CURRENT_TEXTURE));
            return swapTexture;
        };
        self.getConfiguration = function () {
            return null;
        };
        return self;
    }

    // ── navigator.gpu ──────────────────────────────────────────────
    // g-device-api probes `globalThis.navigator.gpu === undefined` first; a
    // recording adapter resolves immediately (deterministic by construction).

    function installNavigatorGPU() {
        if (typeof navigator === 'undefined') return;
        if (navigator.gpu) return; // existing surface wins (never in this realm)
        var adapter = makeStub(GPUAdapter, 'adapter', 0);
        adapter.features = makeSet(SUPPORTED_FEATURES);
        adapter.limits = DEFAULT_LIMITS;
        adapter.info = { vendor: 'opencat', architecture: 'recording', device: 'recording', description: 'OpenCat WebGPU recorder' };
        adapter.isFallbackAdapter = false;
        adapter.requestAdapterInfo = function () {
            return Promise.resolve(adapter.info);
        };
        adapter.requestDevice = function (descriptor) {
            var req = descriptor && descriptor.requiredFeatures ? descriptor.requiredFeatures : [];
            for (var i = 0; i < req.length; i++) {
                if (!adapter.features.has(req[i])) {
                    return Promise.reject(new Error('webgpu recording: requiredFeature not supported by adapter: ' + req[i]));
                }
            }
            // spec 协商：requiredLimits 每项须 ≤ adapter.limits，超出 reject
            // （不静默钳）；device.limits 返回协商结果。未知键按 Chrome 语义忽略。
            var reqLimits = descriptor && descriptor.requiredLimits ? descriptor.requiredLimits : null;
            var limits = {};
            for (var key in DEFAULT_LIMITS) {
                var want = reqLimits ? reqLimits[key] : undefined;
                if (want === undefined || want === null) {
                    limits[key] = DEFAULT_LIMITS[key];
                } else if (typeof want !== 'number' || (want % 1) !== 0 || want < 1) {
                    return Promise.reject(new TypeError('webgpu recording: invalid requiredLimits.' + key + ': ' + want));
                } else if (want > DEFAULT_LIMITS[key]) {
                    return Promise.reject(new RangeError('webgpu recording: requiredLimits.' + key + ' (' + want + ') exceeds adapter limit (' + DEFAULT_LIMITS[key] + ')'));
                } else {
                    limits[key] = want;
                }
            }
            var device = makeRecordingDevice();
            device.limits = limits;
            return Promise.resolve(device);
        };

        var gpu = {
            __gpuKind: 'gpu',
            requestAdapter: function () {
                return Promise.resolve(adapter);
            },
            getPreferredCanvasFormat: function () {
                // Windows/Dawn reference leg reports bgra8unorm; wgpu surface
                // on the engine side follows the stream's configured format.
                return 'bgra8unorm';
            },
            wgslLanguageFeatures: makeSet(['wgsl']),
        };
        try {
            Object.defineProperty(navigator, 'gpu', { value: gpu, configurable: true });
        } catch (e) {
            navigator.gpu = gpu;
        }
    }

    // ── sizing & getContext routing (mirrors webgl_api.js) ─────────

    function getGPUCanvasContext(nodeId, sizeW, sizeH, originX, originY) {
        var key = String(nodeId);
        var existing = registeredCanvasCtx[key];
        if (existing) {
            // Live resize: HTML canvas.width/height writes reset the surface,
            // and pages may probe getContext('webgpu') before sizing it (three
            // renders first, sizes via renderer.setSize at any point). The
            // frame stream re-opens per getCurrentTexture with the newest
            // size; the executor rebuilds its output texture from the stream
            // header each frame, so the update takes effect next frame.
            if (typeof existing.__ocResize === 'function') {
                existing.__ocResize(Number(sizeW) > 0 ? Math.floor(Number(sizeW)) : 0, Number(sizeH) > 0 ? Math.floor(Number(sizeH)) : 0);
            }
            return existing;
        }
        // drawingBuffer 尺寸 = canvas 的 width/height 内容属性（HTML 语义，
        // 与布局盒无关）；取不到再落布局盒，最后 1×1 兜底。
        var width = Number(sizeW) > 0 ? Math.floor(Number(sizeW)) : 0;
        var height = Number(sizeH) > 0 ? Math.floor(Number(sizeH)) : 0;
        if (!width || !height) {
            var box = (typeof __read_box === 'function' && __read_box(key)) || {};
            if (!width) width = Math.round(Number(box.width) || 0);
            if (!height) height = Math.round(Number(box.height) || 0);
        }
        var cc = makeCanvasContext(key, Math.max(1, width), Math.max(1, height), originX, originY);
        registeredCanvasCtx[key] = cc;
        registeredCount++;
        return cc;
    }

    var baseGetContext = ctx.getContext;
    ctx.getContext = function (nodeId, type, attrs, sizeW, sizeH, originX, originY) {
        var t = String(type);
        if (t === 'webgpu') {
            return getGPUCanvasContext(nodeId, sizeW, sizeH, originX, originY);
        }
        return baseGetContext(nodeId, type, attrs, sizeW, sizeH, originX, originY);
    };

    installNavigatorGPU();
})();
