(function () {
    'use strict';

    var contexts = {};

    var shapeCache = Object.create(null);
    var shapeCacheSize = 0;
    var SHAPE_CACHE_CAP = 4096;

    var FLAT_ARGS = [2, 2, 4, 6, 0];
    function pathFlat(id, flat, dx, dy) {
        if (typeof __opencatCanvasPathFlat === 'function') __opencatCanvasPathFlat(id, flat, dx, dy);
        else __canvas_path_flat(id, Array.prototype.slice.call(flat), dx, dy);
    }
    function textFlat(shaped) {
        if (shaped.flat) return shaped.flat;
        var byGlyph = {};
        var gs = shaped.glyphs || [];
        for (var i = 0; i < gs.length; i++) byGlyph[gs[i].k] = gs[i].ops;
        var positions = shaped.positions || [];
        var flat = [];
        for (var p = 0; p < positions.length; p++) {
            var ops = byGlyph[positions[p].k];
            if (!ops) continue;
            var px = positions[p].x;
            var py = positions[p].y;
            for (var j = 0; j < ops.length; j++) {
                var op = ops[j];
                var n = FLAT_ARGS[op[0]];
                if (n === undefined) throw new Error('fillText: unknown glyph op ' + op[0]);
                flat.push(op[0]);
                for (var c = 1; c <= n; c += 2) flat.push(px + op[c], py + op[c + 1]);
            }
        }
        return (shaped.flat = new Float64Array(flat));
    }

    function freshState() {
        return {
            fillStyle: '#000000',
            strokeStyle: '#000000',
            lineWidth: 1,
            lineCap: 'butt',
            lineJoin: 'miter',
            miterLimit: 10,
            globalAlpha: 1,
            globalCompositeOperation: 'source-over',
            shadowColor: 'rgba(0, 0, 0, 0)',
            shadowBlur: 0,
            shadowOffsetX: 0,
            shadowOffsetY: 0,
            filter: 'none',
            font: '10px sans-serif',
            textAlign: 'left',
            textBaseline: 'alphabetic',
            lineDashOffset: 0,
        };
    }

    function cssColor(value) {
        if (value === undefined || value === null) return '#000000';
        var v = String(value).trim();
        return v === '' ? '#000000' : v;
    }

    var FONT_KEYWORDS = {
        normal: 1, italic: 1, oblique: 1, 'small-caps': 1, bold: 1, bolder: 1, lighter: 1,
    };
    function parseFont(font) {
        var tokens = String(font).trim().split(/\s+/);
        var weight = 400;
        var size = null;
        var familyStart = -1;
        for (var i = 0; i < tokens.length; i++) {
            var tk = tokens[i];
            if (FONT_KEYWORDS[tk]) {
                if (tk === 'bold') weight = 700;
                continue;
            }
            var numeric = /^([0-9]{1,3})$/.exec(tk);
            if (numeric) { weight = parseInt(numeric[1], 10); continue; }
            var px = /^([0-9.]+)px(\/\S+)?$/.exec(tk);
            if (px) { size = parseFloat(px[1]); familyStart = i + 1; break; }
            throw new Error(
                "context2d.font: unexpected token '" + tk + "' in '" + String(font) + "'"
            );
        }
        if (size === null || familyStart >= tokens.length) {
            throw new Error(
                "context2d.font: expected '<weight> <size>px <family>', got '" + String(font) + "'"
            );
        }
        var stack = tokens.slice(familyStart).join(' ')
            .split(',')
            .map(function (s) { return s.replace(/["']/g, '').trim(); })
            .filter(function (s) { return s !== ''; });
        return {
            weight: weight,
            size: size,
            family: stack[0] || 'sans-serif',
            stack: stack,
        };
    }

    function num(v) {
        var n = Number(v);
        return Number.isFinite(n) ? n : 0;
    }

    function matMul(m, n) {
        return {
            a: m.a * n.a + m.c * n.b,
            b: m.b * n.a + m.d * n.b,
            c: m.a * n.c + m.c * n.d,
            d: m.b * n.c + m.d * n.d,
            e: m.a * n.e + m.c * n.f + m.e,
            f: m.b * n.e + m.d * n.f + m.f,
        };
    }

    function matInverse(m) {
        var det = m.a * m.d - m.b * m.c;
        if (!det) throw new Error('context2d: singular transform matrix');
        return {
            a: m.d / det,
            b: -m.b / det,
            c: -m.c / det,
            d: m.a / det,
            e: (m.c * m.f - m.d * m.e) / det,
            f: (m.b * m.e - m.a * m.f) / det,
        };
    }

    var sweepScratch = { start: 0, sweep: 0 };
    function normalizeSweep(start, end, counterclockwise) {
        var sweep = num(end) - num(start);
        var tau = Math.PI * 2;
        if (counterclockwise) {
            while (sweep > 0) sweep -= tau;
            while (sweep < -tau) sweep += tau;
        } else {
            while (sweep < 0) sweep += tau;
            while (sweep > tau) sweep -= tau;
        }
        sweepScratch.start = num(start);
        sweepScratch.sweep = sweep;
        return sweepScratch;
    }

    var offscreenRasterCache = Object.create(null);
    globalThis.__ocInvalidateOffscreenRaster = function (id) {
        delete offscreenRasterCache[id];
        drawImageRasterCache = Object.create(null);
        if (contexts[id]) contexts[id].__ocForgetSent();
    };
    function rasterizeCanvasStream(canvas, streamId, cacheKey) {
        if (cacheKey) {
            var cached = offscreenRasterCache[cacheKey];
            if (cached) return cached;
        }
        if (typeof __opencatRasterCanvasPNG !== 'function') {
            throw new Error('rasterizeCanvasStream: engine native __opencatRasterCanvasPNG unavailable');
        }
        var w = Math.max(1, Math.ceil(canvas.width > 0 ? canvas.width : 1));
        var h = Math.max(1, Math.ceil(canvas.height > 0 ? canvas.height : 1));
        var out = new Uint8Array(w * h * 4 + w + h + 4096);
        var len = __opencatRasterCanvasPNG(streamId, w, h, out);
        var record = {
            bytes: Array.from(out.subarray(0, len)),
            width: w,
            height: h,
        };
        if (cacheKey) offscreenRasterCache[cacheKey] = record;
        return record;
    }
    function rasterizeOffscreenCanvas(canvas) {
        return rasterizeCanvasStream(canvas, canvas.__ocOffscreenId, canvas.__ocOffscreenId);
    }

    var drawImageRasterCache = Object.create(null);
    function canvasStreamPrefixLen(streamId) {
        if (typeof __opencatCanvasCommandCount !== 'function') return -1;
        return __opencatCanvasCommandCount(streamId);
    }
    function rasterizeTreeCanvasCached(canvas, streamId) {
        var w = Math.max(1, Math.ceil(canvas.width > 0 ? canvas.width : 1));
        var h = Math.max(1, Math.ceil(canvas.height > 0 ? canvas.height : 1));
        var prefix = canvasStreamPrefixLen(streamId);
        if (prefix >= 0) {
            var key = streamId + ':' + prefix + ':' + w + 'x' + h;
            var hit = drawImageRasterCache[key];
            if (hit) return hit;
            var rec = rasterizeCanvasStream(canvas, streamId, null);
            drawImageRasterCache[key] = rec;
            return rec;
        }
        return rasterizeCanvasStream(canvas, streamId, null);
    }

    function putImageDataDirtyRect(img, dX, dY, dW, dH) {
        if (dW < 0) { dX += dW; dW = -dW; }
        if (dH < 0) { dY += dH; dH = -dH; }
        if (dX < 0) { dW += dX; dX = 0; }
        if (dY < 0) { dH += dY; dY = 0; }
        if (dX + dW > img.width) dW = img.width - dX;
        if (dY + dH > img.height) dH = img.height - dY;
        if (!(dW > 0) || !(dH > 0)) return null;
        var src = img.data instanceof Uint8Array
            ? img.data
            : new Uint8Array(img.data.buffer, img.data.byteOffset, img.data.byteLength);
        var out = new Uint8Array(dW * dH * 4);
        for (var row = 0; row < dH; row++) {
            var from = ((dY + row) * img.width + dX) * 4;
            out.set(src.subarray(from, from + dW * 4), row * dW * 4);
        }
        return { dx: dX, dy: dY, width: dW, height: dH, data: out };
    }
    globalThis.__ocPutImageDataDirtyRect = putImageDataDirtyRect;

    function normalizeDrawImageValues(args, nw, nh) {
        var all = [];
        for (var i = 0; i < args.length; i++) {
            var v = Number(args[i]);
            if (!isFinite(v)) return null;
            all.push(v);
        }
        var sx = 0, sy = 0, sw = nw, sh = nh, dx, dy, dw, dh;
        if (all.length === 2) {
            dx = all[0]; dy = all[1]; dw = sw; dh = sh;
        } else if (all.length === 4) {
            dx = all[0]; dy = all[1]; dw = all[2]; dh = all[3];
        } else if (all.length === 8) {
            sx = all[0]; sy = all[1]; sw = all[2]; sh = all[3];
            dx = all[4]; dy = all[5]; dw = all[6]; dh = all[7];
        } else {
            throw new Error('drawImage: expected 3, 5 or 9 arguments, got ' + (args.length + 1));
        }
        if (sw === 0 || sh === 0 || dw === 0 || dh === 0) return null;
        var x0 = Math.min(sx, sx + sw), y0 = Math.min(sy, sy + sh);
        var w0 = Math.abs(sw), h0 = Math.abs(sh);
        var cx0 = Math.max(x0, 0), cy0 = Math.max(y0, 0);
        var cx1 = Math.min(x0 + w0, nw), cy1 = Math.min(y0 + h0, nh);
        if (cx1 <= cx0 || cy1 <= cy0) return null;
        var kx = dw / w0, ky = dh / h0;
        return [
            dx + (cx0 - x0) * kx,
            dy + (cy0 - y0) * ky,
            (cx1 - cx0) * kx,
            (cy1 - cy0) * ky,
            cx0,
            cy0,
            cx1 - cx0,
            cy1 - cy0,
        ];
    }

    function makeContext2d(id) {
        var state = freshState();
        var dash = [];
        var putImageSeq = 0;
        var baseOrigin = null;
        var cur = { x: 0, y: 0, known: false };
        var matrix = { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 };
        var matrixStack = [];
        var stateStack = [];
        var pathBounds = null;
        var sent = {};
        var beginPending = false;
        var ovalPending = null;

        var batchRects = null;
        var batchColors = null;
        var batchN = 0;
        var batchFillLast = '';
        var BATCH_CAP = 4096;

        function batchFlush() {
            if (!batchN) return;
            var n = batchN;
            batchN = 0;
            if (!sent.aa) { sent.aa = true; __canvas_set_anti_alias(id, true); }
            sendAlpha(num(state.globalAlpha));
            lowerComposite(id, state, sent);
            lowerShadow(id, state, sent);
            __ocCanvasFillOvalBatch(
                id,
                batchRects.subarray(0, n * 4),
                batchColors.subarray(0, n * 4),
                n
            );
            sent.fill = batchFillLast;
        }

        function batchDiscard() {
            batchRects = null;
            batchColors = null;
            batchN = 0;
        }

        var batchScratch = [0, 0, 0, 0];
        function batchColor(v) {
            if (v === undefined || v === null) return false;
            var s = String(v).trim();
            var c0 = s.charCodeAt(0);
            var out = batchScratch;
            if (c0 === 35) { // '#'
                var hex = s.length === 4
                    ? s[1] + s[1] + s[2] + s[2] + s[3] + s[3]
                    : (s.length === 7 || s.length === 9 ? s.slice(1, 7) : null);
                if (!hex) return false;
                var h = parseInt(hex, 16);
                if (!(h >= 0)) return false;
                var a = s.length === 9 ? parseInt(s.slice(7, 9), 16) : 255;
                if (!(a >= 0)) return false;
                out[0] = (h >> 16) & 255;
                out[1] = (h >> 8) & 255;
                out[2] = h & 255;
                out[3] = a;
                return true;
            }
            if (c0 === 114 && s.length > 10 && s.charCodeAt(1) === 103
                && s.charCodeAt(2) === 98 && s.charCodeAt(3) === 97
                && s.charCodeAt(4) === 40) { // rgba(
                var p = 5;
                var n = s.length;
                for (var k = 0; k < 4; k++) {
                    while (p < n && (s.charCodeAt(p) === 32 || s.charCodeAt(p) === 9)) p++;
                    var start = p;
                    var seenDot = false;
                    var scaled = k === 3; // alpha 分量是 0..1
                    var fv = 0;
                    var frac = 0;
                    while (p < n) {
                        var ch = s.charCodeAt(p);
                        if (ch === (k < 3 ? 44 : 41)) break; // ',' or ')'
                        if (ch >= 48 && ch <= 57) { fv = fv * 10 + (ch - 48); if (seenDot) { frac += 1; } p++; continue; }
                        if (ch === 46 && !seenDot) { seenDot = true; p++; continue; }
                        return false;
                    }
                    if (p === start || p >= n) return false;
                    var v2 = frac > 0 ? fv / Math.pow(10, frac) : fv;
                    if (!(v2 >= 0)) return false;
                    out[k] = scaled
                        ? (v2 > 1 ? 255 : Math.round(v2 * 255))
                        : (v2 > 255 ? 255 : Math.round(v2));
                    p++;
                }
                if (p !== n) return false;
                return true;
            }
            return false;
        }

        function batchPush(o, fillStr) {
            if (!batchRects) {
                batchRects = new Float32Array(BATCH_CAP * 4);
                batchColors = new Uint8Array(BATCH_CAP * 4);
            }
            if (!batchColor(fillStr)) return false;
            if (batchN >= BATCH_CAP) batchFlush();
            var b4 = batchN * 4;
            batchRects[b4] = o.x;
            batchRects[b4 + 1] = o.y;
            batchRects[b4 + 2] = o.w;
            batchRects[b4 + 3] = o.h;
            batchColors[b4] = batchScratch[0];
            batchColors[b4 + 1] = batchScratch[1];
            batchColors[b4 + 2] = batchScratch[2];
            batchColors[b4 + 3] = batchScratch[3];
            batchN++;
            batchFillLast = fillStr;
            return true;
        }

        function flushPath() {
            batchFlush();
            if (beginPending) {
                beginPending = false;
                __canvas_begin_path(id);
            }
            if (ovalPending) {
                var o = ovalPending;
                ovalPending = null;
                __canvas_path_add_oval(id, o.x, o.y, o.w, o.h);
            }
        }

        function sendAlpha(alpha) {
            batchFlush();
            if (sent.alpha === alpha) return;
            sent.alpha = alpha;
            __canvas_set_global_alpha(id, alpha);
        }

        function sendFill(color) {
            batchFlush();
            if (sent.fill === color) return;
            sent.fill = color;
            __canvas_set_fill_style(id, color);
        }

        function expandPathBounds(x0, y0, x1, y1) {
            if (!(x0 <= x1) || !(y0 <= y1)) return;
            if (!pathBounds) {
                pathBounds = { x0: x0, y0: y0, x1: x1, y1: y1 };
                return;
            }
            if (x0 < pathBounds.x0) pathBounds.x0 = x0;
            if (y0 < pathBounds.y0) pathBounds.y0 = y0;
            if (x1 > pathBounds.x1) pathBounds.x1 = x1;
            if (y1 > pathBounds.y1) pathBounds.y1 = y1;
        }

        function lowerDash() {
            if (dash.length) __canvas_set_line_dash(id, dash, num(state.lineDashOffset));
            else __canvas_clear_line_dash(id);
        }

        function lowerGradientPaint(stroke, paint) {
            if (paint.__ocRadial) {
                __canvas_set_style_radial_gradient(
                    id, stroke, paint.x0, paint.y0, paint.r0, paint.x1, paint.y1, paint.r1,
                    paint.offsets, paint.colors
                );
            } else {
                __canvas_set_style_gradient(
                    id, stroke, paint.x0, paint.y0, paint.x1, paint.y1, paint.offsets, paint.colors
                );
            }
        }

        function applyStroke() {
            batchFlush();
            if (!sent.aa) { sent.aa = true; __canvas_set_anti_alias(id, true); }
            if (state.strokeStyle && state.strokeStyle.__ocGradient) {
                lowerGradientPaint(true, state.strokeStyle);
            } else {
                __canvas_set_stroke_style(id, cssColor(state.strokeStyle));
            }
            __canvas_set_line_width(id, num(state.lineWidth));
            __canvas_set_line_cap(id, state.lineCap);
            __canvas_set_line_join(id, state.lineJoin);
            lowerDash();
            sendAlpha(num(state.globalAlpha));
            lowerComposite(id, state, sent);
            lowerShadow(id, state, sent);
        }

        function applyFill() {
            batchFlush();
            if (!sent.aa) { sent.aa = true; __canvas_set_anti_alias(id, true); }
            if (state.fillStyle && state.fillStyle.__ocGradient) {
                lowerGradientPaint(false, state.fillStyle);
                delete sent.fill;
            } else {
                sendFill(cssColor(state.fillStyle));
            }
            sendAlpha(num(state.globalAlpha));
            lowerComposite(id, state, sent);
            lowerShadow(id, state, sent);
        }

        var ovalScratch = { x: 0, y: 0, w: 0, h: 0 };
        function lowerArc(cx, cy, rx, ry, s) {
            var sweep = s.sweep;
            var full = Math.abs(sweep) >= Math.PI * 2 - 1e-6;
            if (!cur.known && full) {
                ovalScratch.x = cx - rx;
                ovalScratch.y = cy - ry;
                ovalScratch.w = rx * 2;
                ovalScratch.h = ry * 2;
                if (beginPending) {
                    ovalPending = ovalScratch;
                } else {
                    __canvas_path_add_oval(id, ovalScratch.x, ovalScratch.y, ovalScratch.w, ovalScratch.h);
                }
                var end = s.start + s.sweep;
                cur.x = cx + Math.cos(end) * rx; cur.y = cy + Math.sin(end) * ry; cur.known = true;
                return;
            }
            flushPath();
            if (!cur.known) {
                var sx = cx + Math.cos(s.start) * rx;
                var sy = cy + Math.sin(s.start) * ry;
                expandPathBounds(sx, sy, sx, sy);
                cur.x = sx; cur.y = sy; cur.known = true;
                __canvas_move_to(id, sx, sy);
            }
            if (full) {
                var half = sweep > 0 ? Math.PI : -Math.PI;
                __canvas_path_add_arc(id, cx - rx, cy - ry, rx * 2, ry * 2, s.start, half);
                __canvas_path_add_arc(id, cx - rx, cy - ry, rx * 2, ry * 2, s.start + half, half);
            } else {
                __canvas_path_add_arc(id, cx - rx, cy - ry, rx * 2, ry * 2, s.start, sweep);
            }
            var end = s.start + s.sweep;
            cur.x = cx + Math.cos(end) * rx; cur.y = cy + Math.sin(end) * ry; cur.known = true;
        }

        function fillPattern(paint) {
            var b = pathBounds;
            if (!b) return;
            var m = paint.mat;
            var det = m.a * m.d - m.b * m.c;
            if (!det) return;
            var corners = [[b.x0, b.y0], [b.x1, b.y0], [b.x0, b.y1], [b.x1, b.y1]];
            var u0 = Infinity, v0 = Infinity, u1 = -Infinity, v1 = -Infinity;
            for (var k = 0; k < 4; k++) {
                var px = corners[k][0] - m.e;
                var py = corners[k][1] - m.f;
                var u = (m.d * px - m.c * py) / det;
                var v = (m.a * py - m.b * px) / det;
                if (u < u0) u0 = u;
                if (u > u1) u1 = u;
                if (v < v0) v0 = v;
                if (v > v1) v1 = v;
            }
            var w = paint.w, h = paint.h;
            var alpha = num(state.globalAlpha);
            sendAlpha(alpha);
            if (num(state.shadowBlur) > 0
                || num(state.shadowOffsetX) !== 0
                || num(state.shadowOffsetY) !== 0) {
                sendFill('#000');
                lowerShadow(id, state, sent);
                __canvas_begin_shadow_layer(id);
                sendShadow(id, sent, 'rgba(0, 0, 0, 0)', 0, 0, 0);
                __canvas_fill_path(id);
                __canvas_restore(id);
                __canvas_restore(id);
            }
            __canvas_save(id);
            __canvas_clip_path(id, true);
            __canvas_concat(id, [m.a, m.b, 0, m.c, m.d, 0, m.e, m.f, 1]);
            for (var i = Math.floor(u0 / w); i <= Math.floor(u1 / w); i++) {
                for (var j = Math.floor(v0 / h); j <= Math.floor(v1 / h); j++) {
                    __canvas_draw_image_bytes(
                        id, paint.bytes, [i * w, j * h, w, h, 0, 0, w, h], 1, true
                    );
                }
            }
            __canvas_restore(id);
        }

        function setMatrix(next) {
            flushPath();
            var delta = matMul(matInverse(matrix), next);
            __canvas_concat(id, [delta.a, delta.b, 0, delta.c, delta.d, 0, delta.e, delta.f, 1]);
            matrix = next;
        }

        return {
            state: state,

            __ocNodeId: id,

            __flushBatch: batchFlush,

            __ocResetFrameState() {
                var fresh = freshState();
                for (var k in fresh) state[k] = fresh[k];
                dash.length = 0;
                matrix = { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 };
                matrixStack.length = 0;
                stateStack.length = 0;
                this.__ocForgetSent();
                if (baseOrigin && (baseOrigin.x || baseOrigin.y)) {
                    __canvas_translate(id, baseOrigin.x, baseOrigin.y);
                }
            },

            __ocResetBitmap() {
                __canvas_reset(id);
                drawImageRasterCache = Object.create(null);
                cur.x = 0; cur.y = 0; cur.known = false;
                pathBounds = null;
                this.__ocResetFrameState();
            },

            __ocForgetSent() {
                sent = {};
                beginPending = false;
                ovalPending = null;
                batchDiscard();
            },

            __ocSetBaseOrigin(x, y) {
                if (baseOrigin) return;
                var nx = num(x), ny = num(y);
                if (!nx && !ny) return;
                baseOrigin = { x: nx, y: ny };
                flushPath();
                __canvas_translate(id, nx, ny);
            },

            save() {
                flushPath();
                matrixStack.push(matrix);
                var snap = Object.assign(freshState(), state);
                snap.__dash = dash.slice();
                stateStack.push(snap);
                __canvas_save(id);
            },
            restore() {
                flushPath();
                matrix = matrixStack.pop() || matrix;
                var snap = stateStack.pop();
                if (snap) {
                    var savedDash = snap.__dash;
                    delete snap.__dash;
                    for (var k in snap) state[k] = snap[k];
                    dash.length = 0;
                    for (var i = 0; i < savedDash.length; i++) dash.push(savedDash[i]);
                }
                __canvas_restore(id);
            },
            reset() {
                this.__ocResetBitmap();
            },
            translate(x, y) {
                flushPath();
                matrix = matMul(matrix, { a: 1, b: 0, c: 0, d: 1, e: num(x), f: num(y) });
                __canvas_translate(id, num(x), num(y));
            },
            rotate(radians) {
                flushPath();
                var cos = Math.cos(num(radians));
                var sin = Math.sin(num(radians));
                matrix = matMul(matrix, { a: cos, b: sin, c: -sin, d: cos, e: 0, f: 0 });
                __canvas_rotate(id, num(radians) * 180 / Math.PI);
            },
            scale(sx, sy) {
                flushPath();
                matrix = matMul(matrix, { a: num(sx), b: 0, c: 0, d: num(sy), e: 0, f: 0 });
                __canvas_scale(id, num(sx), num(sy));
            },
            setTransform(a, b, c, d, e, f) {
                setMatrix({ a: num(a), b: num(b), c: num(c), d: num(d), e: num(e), f: num(f) });
            },
            resetTransform() {
                setMatrix({ a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 });
            },
            getTransform() {
                return {
                    a: matrix.a, b: matrix.b, c: matrix.c,
                    d: matrix.d, e: matrix.e, f: matrix.f,
                    isIdentity: matrix.a === 1 && matrix.b === 0 && matrix.c === 0
                        && matrix.d === 1 && matrix.e === 0 && matrix.f === 0,
                };
            },

            clearRect(x, y, w, h) {
                if (!(num(w) > 0) || !(num(h) > 0)) return;
                flushPath();
                __canvas_save(id);
                __canvas_clip_rect(id, num(x), num(y), num(w), num(h), false);
                __canvas_clear(id, null);
                __canvas_restore(id);
            },
            fillRect(x, y, w, h) {
                flushPath();
                if (state.fillStyle && state.fillStyle.__ocPattern) {
                    var savedBounds = pathBounds;
                    __canvas_begin_path(id);
                    __canvas_path_add_rect(id, num(x), num(y), num(w), num(h));
                    pathBounds = {
                        x0: num(x), y0: num(y),
                        x1: num(x) + num(w), y1: num(y) + num(h),
                    };
                    fillPattern(state.fillStyle);
                    pathBounds = savedBounds;
                    return;
                }
                if (state.fillStyle && state.fillStyle.__ocGradient) {
                    applyFill();
                    __canvas_begin_path(id);
                    __canvas_path_add_rect(id, num(x), num(y), num(w), num(h));
                    __canvas_fill_path(id);
                    return;
                }
                applyFill();
                __canvas_fill_rect(id, num(x), num(y), num(w), num(h), cssColor(state.fillStyle));
            },
            strokeRect(x, y, w, h) {
                flushPath();
                if (state.strokeStyle && state.strokeStyle.__ocGradient) {
                    applyStroke();
                    __canvas_begin_path(id);
                    __canvas_path_add_rect(id, num(x), num(y), num(w), num(h));
                    __canvas_stroke_path(id);
                    return;
                }
                applyStroke();
                __canvas_stroke_rect(id, num(x), num(y), num(w), num(h), cssColor(state.strokeStyle), num(state.lineWidth));
            },

            drawImage(image, ...args) {
                batchFlush();
                var bytes, nw, nh, values;
                if (image && image.__ocImageArray) {
                    bytes = image.__ocImageArray;
                    nw = num(image.naturalWidth || image.width) || 0;
                    nh = num(image.naturalHeight || image.height) || 0;
                } else if (image && image.__ocOffscreenCanvas) {
                    var rasterized = rasterizeOffscreenCanvas(image);
                    bytes = rasterized.bytes;
                    nw = rasterized.width;
                    nh = rasterized.height;
                } else if (image && image.__payload && image.__payload.type === 'canvas') {
                    var streamId = image.__offscreenId || String(image.__payload.id);
                    var srcW = Math.max(1, Math.ceil(Number(image.width) > 0 ? Number(image.width) : 1));
                    var srcH = Math.max(1, Math.ceil(Number(image.height) > 0 ? Number(image.height) : 1));
                    var normalized = normalizeDrawImageValues(args, srcW, srcH);
                    if (!normalized) return;
                    var elementRasterized = image.__offscreenId
                        ? rasterizeCanvasStream(image, streamId, streamId)
                        : rasterizeTreeCanvasCached(image, streamId);
                    bytes = elementRasterized.bytes;
                    nw = elementRasterized.width;
                    nh = elementRasterized.height;
                    values = normalized;
                    __canvas_draw_image_bytes(id, bytes, values, num(state.globalAlpha), true);
                    return;
                } else {
                    throw new Error('drawImage: only decoded Image or offscreen canvas sources are supported');
                }
                if (args.length === 2) {
                    values = [num(args[0]), num(args[1]), nw, nh];
                } else if (args.length === 4) {
                    values = [num(args[0]), num(args[1]), num(args[2]), num(args[3])];
                } else if (args.length === 8) {
                    values = [
                        num(args[4]), num(args[5]), num(args[6]), num(args[7]),
                        num(args[0]), num(args[1]), num(args[2]), num(args[3]),
                    ];
                } else {
                    throw new Error('drawImage: expected 3, 5 or 9 arguments, got ' + (args.length + 1));
                }
                __canvas_draw_image_bytes(id, bytes, values, num(state.globalAlpha), true);
            },

            beginPath() {
                if (beginPending) {
                    beginPending = false;
                    __canvas_begin_path(id);
                }
                if (ovalPending) {
                    var o0 = ovalPending;
                    ovalPending = null;
                    __canvas_path_add_oval(id, o0.x, o0.y, o0.w, o0.h);
                }
                pathBounds = null;
                cur.x = 0; cur.y = 0; cur.known = false;
                beginPending = true;
            },
            setLineDash(segments) {
                dash = Array.isArray(segments) ? segments.map(num) : [];
                lowerDash();
            },
            getLineDash() { return dash.slice(); },
            createLinearGradient(x0, y0, x1, y1) {
                var offsets = [];
                var colors = [];
                return {
                    __ocGradient: true,
                    x0: num(x0), y0: num(y0), x1: num(x1), y1: num(y1),
                    offsets: offsets,
                    colors: colors,
                    addColorStop(offset, color) {
                        var off = num(offset);
                        if (!(off >= 0 && off <= 1)) {
                            throw new Error('addColorStop: offset must be in [0, 1], got ' + offset);
                        }
                        offsets.push(off);
                        colors.push(String(color));
                    },
                };
            },
            createRadialGradient(x0, y0, r0, x1, y1, r1) {
                var offsets = [];
                var colors = [];
                return {
                    __ocGradient: true,
                    __ocRadial: true,
                    x0: num(x0), y0: num(y0), r0: num(r0),
                    x1: num(x1), y1: num(y1), r1: num(r1),
                    offsets: offsets,
                    colors: colors,
                    addColorStop(offset, color) {
                        var off = num(offset);
                        if (!(off >= 0 && off <= 1)) {
                            throw new Error('addColorStop: offset must be in [0, 1], got ' + offset);
                        }
                        offsets.push(off);
                        colors.push(String(color));
                    },
                };
            },
            createPattern(source, repetition) {
                var bytes, w, h;
                if (source && source.__ocImageArray) {
                    bytes = source.__ocImageArray;
                    w = num(source.naturalWidth || source.width) || 0;
                    h = num(source.naturalHeight || source.height) || 0;
                } else if (source && source.__ocOffscreenCanvas) {
                    var rasterized = rasterizeOffscreenCanvas(source);
                    bytes = rasterized.bytes;
                    w = rasterized.width;
                    h = rasterized.height;
                } else if (source && source.__payload && source.__payload.type === 'canvas') {
                    var pStreamId = source.__offscreenId || String(source.__payload.id);
                    var pW = Math.ceil(Number(source.width) || 0);
                    var pH = Math.ceil(Number(source.height) || 0);
                    if (!(pW > 0) || !(pH > 0)) {
                        throw new Error(
                            "InvalidStateError: createPattern canvas source has a zero dimension"
                        );
                    }
                    if (!source.__ctx2d) {
                        throw new Error(
                            "InvalidStateError: createPattern canvas source has no data"
                        );
                    }
                    var pRasterized = rasterizeCanvasStream(source, pStreamId, source.__offscreenId || null);
                    bytes = pRasterized.bytes;
                    w = pRasterized.width;
                    h = pRasterized.height;
                } else {
                    throw new Error('createPattern: only decoded Image or offscreen canvas sources are supported');
                }
                if (!(w > 0 && h > 0)) throw new Error('createPattern: empty source image');
                var tile = String(repetition === undefined || repetition === '' ? 'repeat' : repetition);
                if (tile !== 'repeat') {
                    throw new Error(
                        "createPattern: only repetition 'repeat' is supported, got '" + tile + "'"
                    );
                }
                return {
                    __ocPattern: true,
                    bytes: bytes,
                    w: w,
                    h: h,
                    mat: { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 },
                    setTransform(m) {
                        if (!m) return;
                        this.mat = {
                            a: num(m.a), b: num(m.b), c: num(m.c),
                            d: num(m.d), e: num(m.e), f: num(m.f),
                        };
                    },
                };
            },
            closePath() { flushPath(); __canvas_close_path(id); },
            moveTo(x, y) {
                flushPath();
                expandPathBounds(num(x), num(y), num(x), num(y));
                cur.x = num(x); cur.y = num(y); cur.known = true;
                __canvas_move_to(id, num(x), num(y));
            },
            lineTo(x, y) {
                flushPath();
                expandPathBounds(num(x), num(y), num(x), num(y));
                cur.x = num(x); cur.y = num(y); cur.known = true;
                __canvas_line_to(id, num(x), num(y));
            },
            arcTo(x1, y1, x2, y2, radius) {
                var r = num(radius);
                var ax = num(x1), ay = num(y1), bx = num(x2), by = num(y2);
                if (!(r > 0) || !cur.known
                    || (cur.x === ax && cur.y === ay) || (ax === bx && ay === by)) {
                    this.lineTo(ax, ay);
                    return;
                }
                var d1x = cur.x - ax, d1y = cur.y - ay;
                var d2x = bx - ax, d2y = by - ay;
                var l1 = Math.hypot(d1x, d1y), l2 = Math.hypot(d2x, d2y);
                if (!(l1 > 0) || !(l2 > 0)) {
                    this.lineTo(ax, ay);
                    return;
                }
                d1x /= l1; d1y /= l1; d2x /= l2; d2y /= l2;
                var cross = d1x * d2y - d1y * d2x;
                var angle = Math.acos(Math.max(-1, Math.min(1, d1x * d2x + d1y * d2y)));
                if (!(Math.abs(cross) > 1e-9) || !(angle > 1e-9)) {
                    this.lineTo(ax, ay);
                    return;
                }
                var tanHalf = Math.tan(angle / 2);
                var dist = r / tanHalf;
                var t1x = ax + d1x * dist, t1y = ay + d1y * dist;
                var t2x = ax + d2x * dist, t2y = ay + d2y * dist;
                var bisx = d1x + d2x, bisy = d1y + d2y;
                var bl = Math.hypot(bisx, bisy);
                if (!(bl > 0)) {
                    this.lineTo(ax, ay);
                    return;
                }
                var h = r / Math.sin(angle / 2);
                var cx0 = ax + (bisx / bl) * h, cy0 = ay + (bisy / bl) * h;
                this.lineTo(t1x, t1y);
                this.arc(
                    cx0, cy0, r,
                    Math.atan2(t1y - cy0, t1x - cx0),
                    Math.atan2(t2y - cy0, t2x - cx0),
                    cross > 0
                );
                cur.x = t2x; cur.y = t2y; cur.known = true;
            },
            rect(x, y, w, h) {
                flushPath();
                expandPathBounds(num(x), num(y), num(x) + num(w), num(y) + num(h));
                cur.x = num(x); cur.y = num(y); cur.known = true;
                __canvas_path_add_rect(id, num(x), num(y), num(w), num(h));
            },
            quadraticCurveTo(cpx, cpy, x, y) {
                flushPath();
                expandPathBounds(
                    Math.min(num(cpx), num(x)), Math.min(num(cpy), num(y)),
                    Math.max(num(cpx), num(x)), Math.max(num(cpy), num(y))
                );
                __canvas_quad_to(id, num(cpx), num(cpy), num(x), num(y));
            },
            bezierCurveTo(c1x, c1y, c2x, c2y, x, y) {
                flushPath();
                expandPathBounds(
                    Math.min(num(c1x), num(c2x), num(x)), Math.min(num(c1y), num(c2y), num(y)),
                    Math.max(num(c1x), num(c2x), num(x)), Math.max(num(c1y), num(c2y), num(y))
                );
                __canvas_cubic_to(id, num(c1x), num(c1y), num(c2x), num(c2y), num(x), num(y));
            },
            arc(x, y, radius, startAngle, endAngle, counterclockwise) {
                expandPathBounds(
                    num(x) - num(radius), num(y) - num(radius),
                    num(x) + num(radius), num(y) + num(radius)
                );
                var s = normalizeSweep(startAngle, endAngle, !!counterclockwise);
                lowerArc(num(x), num(y), num(radius), num(radius), s);
            },
            ellipse(x, y, radiusX, radiusY, xRotation, startAngle, endAngle, counterclockwise) {
                if (num(xRotation) !== 0) {
                    throw new Error('ellipse: rotated ellipses are not supported');
                }
                expandPathBounds(
                    num(x) - num(radiusX), num(y) - num(radiusY),
                    num(x) + num(radiusX), num(y) + num(radiusY)
                );
                var s = normalizeSweep(startAngle, endAngle, !!counterclockwise);
                lowerArc(num(x), num(y), num(radiusX), num(radiusY), s);
            },
            clip() {
                flushPath();
                __canvas_clip_path(id, true);
            },
            fill(path) {
                if (ovalPending && !(path && path._ops)
                    && !(state.fillStyle && state.fillStyle.__ocPattern)) {
                    var o = ovalPending;
                    beginPending = false;
                    ovalPending = null;
                    var fillStr = cssColor(state.fillStyle);
                    if (batchPush(o, fillStr)) {
                        return;
                    }
                    batchFlush();
                    applyFill();
                    __canvas_fill_oval_rect(id, o.x, o.y, o.w, o.h);
                    return;
                }
                flushPath();
                if (path && path._ops && typeof __ocReplayPathOps === 'function') {
                    __ocReplayPathOps(id, path);
                }
                if (state.fillStyle && state.fillStyle.__ocPattern) {
                    fillPattern(state.fillStyle);
                    return;
                }
                applyFill();
                __canvas_fill_path(id);
            },
            stroke(path) {
                flushPath();
                if (path && path._ops && typeof __ocReplayPathOps === 'function') {
                    __ocReplayPathOps(id, path);
                }
                applyStroke();
                __canvas_stroke_path(id);
            },

            setLineDash(segments) {
                dash = [];
                if (Array.isArray(segments)) {
                    for (var i = 0; i < segments.length; i++) {
                        var v = num(segments[i]);
                        if (v < 0) throw new Error('setLineDash: negative dash interval');
                        dash.push(v);
                    }
                }
                lowerDash();
            },
            getLineDash() {
                return dash.slice();
            },

            fillCircle(cx, cy, r) {
                flushPath();
                applyFill();
                __canvas_fill_circle(id, num(cx), num(cy), num(r));
            },

            shapeGlyphs(text, font) {
                var stackStr = font.stack && font.stack.length ? font.stack.join(',') : String(font.family);
                var key = text + '\u0000' + font.size + '\u0000' + stackStr + '\u0000' + font.weight;
                var hit = shapeCache[key];
                if (hit) return hit;
                if (shapeCacheSize >= SHAPE_CACHE_CAP) {
                    shapeCache = Object.create(null);
                    shapeCacheSize = 0;
                }
                shapeCacheSize++;
                return (shapeCache[key] = this.shapeGlyphsUncached(text, font, stackStr));
            },
            shapeGlyphsUncached(text, font, stackStr) {
                var shaped = __canvas_glyph_paths(text, font.size, stackStr || String(font.family), font.weight);
                return shaped;
            },
            bakeTextPath(text, x, y) {
                var t = String(text);
                if (t === '') return false;
                flushPath();
                var align = state.textAlign;
                if (align === 'start') align = 'left';
                else if (align === 'end') align = 'right';
                if (align !== 'left' && align !== 'center' && align !== 'right') {
                    throw new Error(
                        "context2d.textAlign: only 'left'/'center'/'right'/'start'/'end' are supported, got '"
                        + state.textAlign + "'"
                    );
                }
                var f = parseFont(state.font);
                var shaped = this.shapeGlyphs(t, f);
                var bx = num(x);
                if (align === 'center') bx -= (Number(shaped.width) || 0) / 2;
                else if (align === 'right') bx -= Number(shaped.width) || 0;
                var by = num(y);
                var ascent = Number(shaped.ascent) || 0;
                var descent = Number(shaped.descent) || 0;
                var bAscent = shaped.baselineAscent === undefined ? ascent : Number(shaped.baselineAscent) || 0;
                var bDescent = shaped.baselineDescent === undefined ? descent : Number(shaped.baselineDescent) || 0;
                switch (state.textBaseline) {
                    case 'alphabetic': break;
                    case 'middle': by += (bAscent - bDescent) / 2; break;
                    case 'top': by += bAscent; break;
                    case 'bottom': case 'ideographic': by -= bDescent; break;
                    case 'hanging': by += ascent * 0.8; break;
                    default:
                        throw new Error(
                            "context2d.textBaseline: unsupported baseline '" + state.textBaseline + "'"
                        );
                }
                if (matrix.b === 0 && matrix.d !== 0) {
                    by = (Math.round(matrix.d * by + matrix.f) - matrix.f) / matrix.d;
                }
                __canvas_begin_path(id);
                pathFlat(id, textFlat(shaped), bx, by);
                return true;
            },
            fillText(text, x, y) {
                if (!this.bakeTextPath(text, x, y)) return;
                applyFill();
                __canvas_fill_path(id);
            },
            strokeText(text, x, y) {
                if (!this.bakeTextPath(text, x, y)) return;
                applyStroke();
                __canvas_stroke_path(id);
            },
            measureText(text) {
                var f = parseFont(state.font);
                var shaped = this.shapeGlyphs(String(text), f);
                var byGlyph = {};
                var gs = shaped.glyphs || [];
                for (var i = 0; i < gs.length; i++) byGlyph[gs[i].k] = gs[i].ops;
                var positions = shaped.positions || [];
                var minX = 0, maxX = 0, minY = 0, maxY = 0, ink = false;
                for (var p = 0; p < positions.length; p++) {
                    var ops = byGlyph[positions[p].k];
                    if (!ops) continue;
                    var ox = Number(positions[p].x) || 0;
                    var oy = Number(positions[p].y) || 0;
                    for (var j = 0; j < ops.length; j++) {
                        var op = ops[j];
                        for (var c = 1; c + 1 < op.length; c += 2) {
                            var gx = ox + Number(op[c]);
                            var gy = oy + Number(op[c + 1]);
                            if (!ink) {
                                minX = maxX = gx; minY = maxY = gy; ink = true;
                            } else {
                                if (gx < minX) minX = gx;
                                if (gx > maxX) maxX = gx;
                                if (gy < minY) minY = gy;
                                if (gy > maxY) maxY = gy;
                            }
                        }
                    }
                }
                return {
                    width: Number(shaped.width) || 0,
                    actualBoundingBoxLeft: ink ? -minX : 0,
                    actualBoundingBoxRight: ink ? maxX : 0,
                    actualBoundingBoxAscent: ink ? -minY : 0,
                    actualBoundingBoxDescent: ink ? maxY : 0,
                    fontBoundingBoxAscent: Number(shaped.baselineAscent) || Number(shaped.ascent) || 0,
                    fontBoundingBoxDescent: Number(shaped.baselineDescent) || Number(shaped.descent) || 0,
                };
            },
            getImageData(sx, sy, sw, sh) {
                var canvas = (typeof __ocOffscreenById === 'function' ? __ocOffscreenById(id) : null)
                    || (typeof __ocHtmlCanvasById === 'function' ? __ocHtmlCanvasById(id) : null)
                    || (typeof __ocHtmlOffscreenById === 'function' ? __ocHtmlOffscreenById(id) : null)
                    || (typeof __ocShadowCanvasById === 'function' ? __ocShadowCanvasById(id) : null)
                    || (typeof __ocRecordingSurfaceById === 'function' ? __ocRecordingSurfaceById(id) : null);
                if (!canvas) throw new Error('getImageData: no readable canvas for ' + id);
                var cw = Math.max(1, Math.ceil(canvas.width > 0 ? canvas.width : 1));
                var ch = Math.max(1, Math.ceil(canvas.height > 0 ? canvas.height : 1));
                if (typeof __opencatRasterCanvas !== 'function') {
                    throw new Error('getImageData: engine native __opencatRasterCanvas unavailable');
                }
                var full = new Uint8Array(cw * ch * 4);
                __opencatRasterCanvas(id, cw, ch, full);
                var x0 = Math.max(0, Math.min(cw, sx | 0));
                var y0 = Math.max(0, Math.min(ch, sy | 0));
                var x1 = Math.max(0, Math.min(cw, (sx + (sw | 0)) | 0));
                var y1 = Math.max(0, Math.min(ch, (sy + (sh | 0)) | 0));
                var w = Math.max(1, x1 - x0);
                var h = Math.max(1, y1 - y0);
                var out = new Uint8ClampedArray(w * h * 4);
                for (var row = 0; row < h; row++) {
                    var srcRow = ((y0 + row) * cw + x0) * 4;
                    out.set(full.subarray(srcRow, srcRow + w * 4), row * w * 4);
                }
                return { width: w, height: h, data: out };
            },
            putImageData(img, dx, dy, dirtyX, dirtyY, dirtyWidth, dirtyHeight) {
                if (!id.indexOf || id.indexOf('__oc_offscreen_') !== 0) {
                    throw new Error('putImageData: only offscreen canvases support pixel writes');
                }
                if (typeof __opencatPutImageData !== 'function') {
                    throw new Error('putImageData: engine native __opencatPutImageData unavailable');
                }
                var dxx = dx | 0, dyy = dy | 0, u8, w, h;
                if (dirtyWidth === undefined && dirtyHeight === undefined
                    && dirtyX === undefined && dirtyY === undefined) {
                    u8 = img.data instanceof Uint8Array
                        ? img.data
                        : new Uint8Array(img.data.buffer, img.data.byteOffset, img.data.byteLength);
                    w = img.width;
                    h = img.height;
                } else {
                    var clipped = putImageDataDirtyRect(
                        img,
                        dirtyX | 0, dirtyY | 0,
                        dirtyWidth === undefined ? img.width : dirtyWidth | 0,
                        dirtyHeight === undefined ? img.height : dirtyHeight | 0
                    );
                    if (!clipped) return;
                    dxx += clipped.dx;
                    dyy += clipped.dy;
                    u8 = clipped.data;
                    w = clipped.width;
                    h = clipped.height;
                }
                putImageSeq += 1;
                __opencatPutImageData(id, id + ':' + putImageSeq, u8, dxx, dyy, w, h);
            },
        };
    }

    function paintObject(v, api) {
        if (v !== null && typeof v === 'object' && !v.__ocGradient && !v.__ocPattern) {
            return false;
        }
        return true;
    }

    var COMPOSITE_MODES = {
        'clear': 0,
        'copy': 1,
        'source-over': 3,
        'destination-over': 4,
        'source-in': 5,
        'destination-in': 6,
        'source-out': 7,
        'destination-out': 8,
        'source-atop': 9,
        'destination-atop': 10,
        'xor': 11,
        'lighter': 12,
        'multiply': 24,
        'screen': 14,
        'overlay': 15,
        'darken': 16,
        'lighten': 17,
        'color-dodge': 18,
        'color-burn': 19,
        'hard-light': 20,
        'soft-light': 21,
        'difference': 22,
        'exclusion': 23,
        'hue': 25,
        'saturation': 26,
        'color': 27,
        'luminosity': 28,
    };

    function compositeMode(state) {
        var m = COMPOSITE_MODES[state.globalCompositeOperation];
        return m === undefined ? 3 : m;
    }

    function checkComposite(v) {
        if (COMPOSITE_MODES[String(v)] === undefined) {
            throw new Error(
                "context2d.globalCompositeOperation: unsupported value '" + String(v) + "'"
            );
        }
    }

    function lowerShadow(id, state, sent) {
        sendShadow(
            id,
            sent,
            cssColor(state.shadowColor),
            num(state.shadowBlur),
            num(state.shadowOffsetX),
            num(state.shadowOffsetY)
        );
    }

    function sendShadow(id, sent, color, blur, dx, dy) {
        if (sent.shadowColor === color && sent.shadowBlur === blur
            && sent.shadowDx === dx && sent.shadowDy === dy) return;
        sent.shadowColor = color;
        sent.shadowBlur = blur;
        sent.shadowDx = dx;
        sent.shadowDy = dy;
        __canvas_set_shadow(id, color, blur, dx, dy);
    }

    function lowerComposite(id, state, sent) {
        var blend = compositeMode(state);
        if (sent.blend !== blend) {
            __canvas_set_blend_mode(id, blend);
            sent.blend = blend;
        }
        var sigma = filterSigma(state);
        if (sent.filter !== sigma) {
            __canvas_set_ctx_filter(id, sigma);
            sent.filter = sigma;
        }
    }

    var FILTER_BLUR_RE = /^blur\(\s*([0-9]+(?:\.[0-9]+)?)px\s*\)$/;
    function parseCtxFilter(v) {
        var m = FILTER_BLUR_RE.exec(String(v).trim());
        return m ? parseFloat(m[1]) : null;
    }

    function filterSigma(state) {
        if (state.filter === 'none') return 0;
        var s = parseCtxFilter(state.filter);
        return s === null ? 0 : s;
    }

    function checkFilter(v) {
    }

    var STATE_PROPS = [
        'fillStyle', 'strokeStyle', 'lineWidth', 'lineCap', 'lineJoin', 'miterLimit',
        'globalAlpha', 'globalCompositeOperation', 'shadowColor', 'shadowBlur',
        'shadowOffsetX', 'shadowOffsetY', 'filter', 'font', 'textAlign', 'textBaseline',
        'lineDashOffset',
    ];

    var WRITERS = {
        fillStyle: function (state, v) { if (paintObject(v, 'fillStyle')) state.fillStyle = v; },
        strokeStyle: function (state, v) { if (paintObject(v, 'strokeStyle')) state.strokeStyle = v; },
        globalCompositeOperation: function (state, v) { checkComposite(v); state.globalCompositeOperation = v; },
        shadowColor: function (state, v) { state.shadowColor = v; },
        shadowBlur: function (state, v) { state.shadowBlur = num(v); },
        shadowOffsetX: function (state, v) { state.shadowOffsetX = num(v); },
        shadowOffsetY: function (state, v) { state.shadowOffsetY = num(v); },
        filter: function (state, v) { checkFilter(v); state.filter = v; },
        miterLimit: function (state, v) {
            if (num(v) !== 4 && num(v) !== 10) {
                throw new Error('context2d.miterLimit: only 4 (stream) or 10 (CSS default) is supported, got ' + num(v));
            }
            state.miterLimit = num(v);
        },
    };

    ctx.getContext = function (nodeId, type) {
        var t = String(type);
        if (t === 'webgl' || t === 'webgl2') {
            throw new Error(
                "getContext('" + t + "') is not supported; build 3D with three (import * as THREE from 'three') — WebGLRenderer + scene + camera"
            );
        }
        if (t !== '2d') {
            throw new Error("getContext: only '2d' is supported, got '" + t + "'");
        }
        var key = String(nodeId);
        if (!contexts[key]) {
            var raw = makeContext2d(key);
            var descriptors = {};
            for (var i = 0; i < STATE_PROPS.length; i++) {
                (function (prop) {
                    var write = WRITERS[prop];
                    descriptors[prop] = {
                        get() { return raw.state[prop]; },
                        set(v) {
                            if (write) write(raw.state, v);
                            else raw.state[prop] = v;
                        },
                    };
                })(STATE_PROPS[i]);
            }
            contexts[key] = Object.defineProperties(raw, descriptors);
        }
        return contexts[key];
    };

    globalThis.__ocResetContext2d = function () {
        for (var key in contexts) contexts[key].__ocResetFrameState();
    };
    globalThis.__ocContext2dNewFrame = function () {
        for (var key in contexts) contexts[key].__ocForgetSent();
        drawImageRasterCache = Object.create(null);
    };
    globalThis.__ocFlushCanvasBatches = function () {
        for (var key in contexts) contexts[key].__flushBatch();
    };
    globalThis.__ocMakeContext2d = function (id) {
        return ctx.getContext(id, '2d');
    };
    globalThis.__ocMakeOffscreenContext2d = function (id) {
        var face = globalThis.__ocMakeContext2d(id);
        if (face && face.canvas === undefined) {
            Object.defineProperty(face, 'canvas', {
                get: function () { return globalThis.__ocOffscreenById(id); },
                configurable: true,
            });
        }
        return face;
    };
})();
