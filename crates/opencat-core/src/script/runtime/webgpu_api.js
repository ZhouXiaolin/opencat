
(function () {
    'use strict';

    var ctx = globalThis.ctx;

    var NATIVE_WEBGPU =
        !!globalThis.__ocNativeWebGPU &&
        typeof globalThis.__ocRealOffscreenCanvas === 'function';

    if (NATIVE_WEBGPU) {
        installNativeWebGPU();
        return;
    }

    function installNativeWebGPU() {
        var nativeCanvases = {};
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
            var facade = {
                canvas: { id: key },
                configure: function (config) {
                    if (!config || !config.device) throw new Error('canvas configure: device required');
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

    if (typeof globalThis.ImageBitmap === 'undefined') {
        globalThis.ImageBitmap = function ImageBitmap() {};
    }
    if (typeof globalThis.HTMLCanvasElement === 'undefined') {
        globalThis.HTMLCanvasElement = function HTMLCanvasElement() {};
    }
    if (typeof globalThis.HTMLVideoElement === 'undefined') {
        globalThis.HTMLVideoElement = function HTMLVideoElement() {};
    }
    if (typeof globalThis.VideoFrame === 'undefined') {
        globalThis.VideoFrame = function VideoFrame() {};
    }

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


    var ALPHA_MODE = { opaque: 0, premultiplied: 1 };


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
    Encoder.prototype.u64 = function (v) {
        this.dv.setUint32(this.pos, v >>> 0, true);
        this.dv.setUint32(this.pos + 4, Math.floor(v / 4294967296) >>> 0, true);
        this.pos += 8;
        return this;
    };
    Encoder.prototype.done = function (opcode) {
        var len = W_PAYLOAD_LEN[opcode];
        if (len !== undefined && len >= 0 && this.pos - 1 !== len) {
            throw new Error(
                'wgpu stream: opcode ' + opcode + ' payload drift (table ' + len + ', wrote ' + (this.pos - 1) + ')'
            );
        }
        this.bytes[0] = opcode;
        return this.bytes.subarray(0, this.pos);
    };

    function ensureOpenFor(targetId) {
        var ctx = registeredCanvasCtx[targetId];
        if (ctx && typeof ctx.__ocEnsureOpen === 'function') ctx.__ocEnsureOpen();
    }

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

    function typedBytes(data) {
        if (data && data.buffer instanceof ArrayBuffer) {
            return new Uint8Array(data.buffer, data.byteOffset || 0, data.byteLength);
        }
        if (data instanceof ArrayBuffer) return new Uint8Array(data);
        return null;
    }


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

    var SUPPORTED_FEATURES = ['indirect-first-instance', 'rg11b10ufloat-renderable'];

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
        device.__ocPending = [];
        device.__ocPendingInterns = [];
        device.__ocPendingInternIndex = Object.create(null);
        device.__ocFlushPending = function (canvasId) {
            if (pendingDevice === device) pendingDevice = null;
            if (!device.__ocPending.length && !device.__ocPendingInterns.length) return;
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

                var image = source.source;
                if (!image) throw new Error(who + ': source.source required');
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

        function attachPassPipelineBind(pass, t, pid) {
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
        }

        function makeComputePassEncoder(pid) {
            var pass = makeStub(GPUComputePassEncoder, 'computePass', pid);
            var t = function () { return target(); };
            attachPassPipelineBind(pass, t, pid);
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
            attachPassPipelineBind(pass, t, pid);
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


    function makeCanvasContext(canvasId, width, height, originX, originY) {
        void originX; void originY; // 合成位置已进占位 Image op 流头（gl_stream_begin 同源）
        var self = new GPUCanvasContext();
        var device = null;
        var configured = false;
        var swapTexture = null;
        var swapView = null;

        function ensureOpen() {
            __gl_stream_begin(canvasId, width, height, 1, 0, 0, 0);
        }
        self.__ocEnsureOpen = ensureOpen;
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
        var configuredFormat = null;
        self.configure = function (config) {
            if (!config || !config.device) throw new Error('canvas configure: device required');
            device = config.device;
            var fmt = String(config.format || 'bgra8unorm');
            configuredFormat = fmt;
            var alphaMode = ALPHA_MODE[config.alphaMode || 'opaque'];
            if (alphaMode === undefined) throw new Error('canvas configure: bad alphaMode ' + config.alphaMode);
            if (device.__ocTargets.indexOf(canvasId) < 0) device.__ocTargets.push(canvasId);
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
                    emit(canvasId, W.TEXTURE_VIEW_CREATE, new Encoder(12).u32(swapView.__gpuId).u32(tid).u32(internDesc(canvasId, viewDescriptor || {})).done(W.TEXTURE_VIEW_CREATE));
                    return swapView;
                };
                swapTexture.destroy = function () {};
            }
            emit(canvasId, W.CANVAS_GET_CURRENT_TEXTURE, new Encoder(12).u32(swapTexture.__gpuId).u32(width >>> 0).u32(height >>> 0).done(W.CANVAS_GET_CURRENT_TEXTURE));
            return swapTexture;
        };
        self.getConfiguration = function () {
            return null;
        };
        return self;
    }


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


    function getGPUCanvasContext(nodeId, sizeW, sizeH, originX, originY) {
        var key = String(nodeId);
        var existing = registeredCanvasCtx[key];
        if (existing) {
            if (typeof existing.__ocResize === 'function') {
                existing.__ocResize(Number(sizeW) > 0 ? Math.floor(Number(sizeW)) : 0, Number(sizeH) > 0 ? Math.floor(Number(sizeH)) : 0);
            }
            return existing;
        }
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
