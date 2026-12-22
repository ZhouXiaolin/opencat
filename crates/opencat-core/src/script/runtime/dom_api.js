(function () {
    'use strict';

    var shimWindow = {
            get innerWidth() {
                var g = globalThis.ctx && globalThis.ctx.global;
                return g && Number.isFinite(Number(g.width)) ? Number(g.width) : 0;
            },
            get innerHeight() {
                var g = globalThis.ctx && globalThis.ctx.global;
                return g && Number.isFinite(Number(g.height)) ? Number(g.height) : 0;
            },
            devicePixelRatio: 1,
            addEventListener: function () {},
            removeEventListener: function () {},
            dispatchEvent: function () { return true; },
            querySelector: function (sel) {
                var list = svgQueryAll(node, sel);
                return list.length ? list[0] : null;
            },
            querySelectorAll: function (sel) { return svgQueryAll(node, sel); },
            matches: function (sel) { return svgMatches(node, sel); },
            location: (typeof globalThis.location === 'object' && globalThis.location) || null,
    };
    shimWindow.self = shimWindow;
    var windowEvents = globalThis.__ocShared.createEventTarget(shimWindow);
    shimWindow.addEventListener = windowEvents.addEventListener;
    shimWindow.removeEventListener = windowEvents.removeEventListener;
    shimWindow.dispatchEvent = windowEvents.dispatchEvent;
    if (typeof globalThis.window === 'undefined' || !globalThis.window) {
        globalThis.window = shimWindow;
        globalThis.addEventListener = shimWindow.addEventListener;
        globalThis.removeEventListener = shimWindow.removeEventListener;
        globalThis.dispatchEvent = shimWindow.dispatchEvent;
    }
    ['innerWidth', 'innerHeight', 'devicePixelRatio'].forEach(function (key) {
        if (key in shimWindow && typeof globalThis[key] === 'undefined') {
            Object.defineProperty(globalThis, key, {
                get: function () { return shimWindow[key]; },
                configurable: true,
            });
        }
    });

    function unknownId(api, id) {
        throw new Error(api + ": unknown id '" + String(id) + "'");
    }

    function nodeFor(id, api) {
        var registry = (globalThis.ctx && globalThis.ctx.__targetRegistry) || {};
        if (registry.visual && registry.visual[id]) return globalThis.ctx.getNode(id);
        if (registry.nonVisual && registry.nonVisual[id]) {
            throw new Error(api + ": non-visual id '" + id + "' cannot be targeted");
        }
        return unknownId(api, id);
    }

    function selectorToId(api, selector) {
        var m = /^#\S+$/.exec(String(selector).trim());
        if (!m) {
            throw new Error(api + ": only '#id' selectors are supported, got '" + String(selector) + "'");
        }
        return selector.trim().slice(1);
    }

    function elementFor(id, api) {
        nodeFor(id, api);
        return globalThis.ctx.__domTarget(id, { allowUnknown: true });
    }

    function rootStyle() {
        var values = Object.create(null);
        return new Proxy(values, {
            get(target, prop) {
                if (typeof prop !== 'string') return target[prop];
                if (prop === 'cssText') return values.cssText || '';
                if (prop === 'setProperty') {
                    return function (name, value) { values[name] = String(value); };
                }
                if (prop === 'getPropertyValue') {
                    return function (name) {
                        var v = values[name];
                        return v === undefined ? '' : String(v);
                    };
                }
                if (prop === 'removeProperty') return function () { return ''; };
                var v = values[prop];
                return v === undefined ? '' : v;
            },
            set(target, prop, value) {
                if (typeof prop !== 'string') return false;
                values[prop] = value;
                return true;
            },
            has(_t, prop) { return globalThis.__ocStyleHas(prop); },
        });
    }

    function rootElement() {
        var root = {
            nodeType: 9,
            nodeName: '#document',
            parentNode: null,
            style: rootStyle(),
            createElement(tag) { return globalThis.__ocTree.createElement(tag); },
            createElementNS(ns, tag) {
                if (String(ns) === SVG_NS) return svgElement(tag, SVG_NS);
                return globalThis.__ocTree.createElement(tag);
            },
            createTextNode(text) { return globalThis.__ocTree.createTextNode(String(text)); },
            appendChild(child) { return child; },
            removeChild(child) { return child; },
        };
        root.body = root;
        root.documentElement = root;
        return root;
    }

    var shadowById = Object.create(null);

    function numberOr(value, fallback) {
        var n = Number(value);
        return Number.isFinite(n) ? n : fallback;
    }

    function shadowClassList() {
        return {
            add: function () {},
            remove: function () {},
            toggle: function () {},
            item: function () { return null; },
            contains: function () { return false; },
        };
    }

    function shadowContext2d(canvas) {
        function parseShadowFont(font) {
            var sizeM = /([0-9.]+)\s*px/.exec(font);
            var size = sizeM ? parseFloat(sizeM[1]) : 10;
            var weightM = /(^|\s)(bold|\d{2,3})(\s|$)/.exec(font);
            var weight = weightM ? (weightM[2] === 'bold' ? 700 : parseInt(weightM[2], 10)) : 400;
            var famM = /px(?:\s*\/\s*[0-9.]+)?\s+([^;]+)/.exec(font);
            var family = famM ? famM[1].split(',')[0].replace(/["']/g, '').trim() : 'sans-serif';
            return { family: family, weight: weight, size: size };
        }
        var offscreenSeq = (globalThis.__ocShadowCanvasSeq || 0) + 1;
        globalThis.__ocShadowCanvasSeq = offscreenSeq;
        var streamId = '__oc_offscreen_shadow_' + offscreenSeq;
        var recorded = (typeof globalThis.__ocMakeContext2d === 'function')
            ? globalThis.__ocMakeContext2d(streamId)
            : null;
        var canvasSize = {
            width: Math.max(1, (canvas && canvas.width) | 0),
            height: Math.max(1, (canvas && canvas.height) | 0),
        };
        var shadowSizes = globalThis.__ocShadowCanvasSizes || (globalThis.__ocShadowCanvasSizes = Object.create(null));
        shadowSizes[streamId] = canvasSize;
        globalThis.__ocShadowCanvasById = function (id) {
            return shadowSizes[String(id)] || null;
        };
        var dash = [];
        function shadowMeasure(text) {
            var f = parseShadowFont(String(this.font || '10px sans-serif'));
            if (typeof __canvas_glyph_paths === 'function') {
                var shaped = __canvas_glyph_paths(String(text), f.size, f.family, f.weight) || {};
                var byGlyph = {};
                var gs = shaped.glyphs || [];
                for (var i = 0; i < gs.length; i++) byGlyph[gs[i].k] = gs[i].ops;
                var minY = 0, maxY = 0, minX = 0, maxX = 0;
                for (var p = 0; p < (shaped.positions || []).length; p++) {
                    var pos = shaped.positions[p];
                    var ops = byGlyph[pos.k];
                    if (!ops) continue;
                    for (var j = 0; j < ops.length; j++) {
                        var op = ops[j];
                        for (var c = 1; c + 1 < op.length; c += 2) {
                            minX = Math.min(minX, pos.x + Number(op[c]));
                            maxX = Math.max(maxX, pos.x + Number(op[c]));
                            minY = Math.min(minY, pos.y + Number(op[c + 1]));
                            maxY = Math.max(maxY, pos.y + Number(op[c + 1]));
                        }
                    }
                }
                return {
                    width: Number(shaped.width) || 0,
                    ink_left: -minX, ink_right: maxX,
                    ink_ascent: -minY, ink_descent: maxY,
                    font_ascent: Number(shaped.baselineAscent) || Number(shaped.ascent) || 0,
                    font_descent: Number(shaped.baselineDescent) || Number(shaped.descent) || 0,
                };
            }
            return { width: String(text).length * 8, ink_ascent: 0, ink_descent: 0 };
        }
        return {
            canvas: canvas,
            measureText: function (text) {
                var m = shadowMeasure.call(this, text);
                return {
                    width: m.width,
                    actualBoundingBoxLeft: m.ink_left,
                    actualBoundingBoxRight: m.ink_right,
                    actualBoundingBoxAscent: m.ink_ascent,
                    actualBoundingBoxDescent: m.ink_descent,
                    fontBoundingBoxAscent: m.font_ascent,
                    fontBoundingBoxDescent: m.font_descent
                };
            },
            fillText: function (text, x, y) {
                if (!recorded) return;
                recorded.font = this.font;
                recorded.fillStyle = this.fillStyle;
                recorded.textBaseline = this.textBaseline;
                recorded.textAlign = this.textAlign;
                recorded.fillText(String(text), x, y);
            },
            strokeText: function (text, x, y) {
                if (!recorded) return;
                recorded.font = this.font;
                recorded.strokeStyle = this.strokeStyle;
                recorded.textBaseline = this.textBaseline;
                recorded.textAlign = this.textAlign;
                recorded.strokeText(String(text), x, y);
            },
            clearRect: function (x, y, w, h) {
                if (!recorded) return;
                recorded.clearRect(x, y, w, h);
            },
            fillRect: function (x, y, w, h) {
                if (!recorded) return;
                recorded.fillStyle = this.fillStyle;
                recorded.fillRect(x, y, w, h);
            },
            getImageData: function (x, y, w, h) {
                canvasSize.width = Math.max(1, (canvas && canvas.width) | 0);
                canvasSize.height = Math.max(1, (canvas && canvas.height) | 0);
                if (recorded) return recorded.getImageData(x, y, w, h);
                return { width: w, height: h, data: new Uint8ClampedArray(Math.max(0, w | 0) * Math.max(0, h | 0) * 4) };
            },
            strokeRect: function () {},
            beginPath: function () {},
            closePath: function () {},
            moveTo: function () {},
            lineTo: function () {},
            save: function () {},
            restore: function () {},
            translate: function () {},
            scale: function () {},
            rotate: function () {},
            drawImage: function () {},
            putImageData: function () {},
            createImageData: function (w, h) {
                return { width: w, height: h, data: new Uint8ClampedArray(w * h * 4) };
            },
            setTransform: function () {},
            createLinearGradient: function () { return { addColorStop: function () {} }; },
            createRadialGradient: function () { return { addColorStop: function () {} }; },
            createPattern: function () { return null; },
            arc: function () {},
            rect: function () {},
            fill: function () {},
            stroke: function () {},
            clip: function () {},
            isPointInPath: function () { return false; },
            setLineDash: function (segments) { dash = Array.isArray(segments) ? segments.slice() : []; },
            getLineDash: function () { return dash.slice(); },
        };
    }

    function attachShadowParent(child, parent) {
        try {
            child.parentNode = parent;
            child.parentElement = parent;
        } catch (e) {
            Object.defineProperty(child, 'parentNode', {
                value: parent, writable: true, configurable: true,
            });
            Object.defineProperty(child, 'parentElement', {
                value: parent, writable: true, configurable: true,
            });
        }
    }

    function attachChildNodeApi(node) {
        node.before = function (nodes) {
            var parent = node.parentNode;
            if (!parent) return;
            var args = arguments;
            for (var k = 0; k < args.length; k++) parent.insertBefore(args[k], node);
        };
        node.after = function (nodes) {
            var parent = node.parentNode;
            if (!parent) return;
            var ref = node.nextSibling || null;
            var args = arguments;
            for (var k = 0; k < args.length; k++) parent.insertBefore(args[k], ref);
        };
        node.replaceWith = function (nodes) {
            var parent = node.parentNode;
            if (!parent) return;
            var args = arguments;
            for (var k = 0; k < args.length; k++) parent.insertBefore(args[k], node);
            parent.removeChild(node);
        };
        node.remove = function () {
            if (node.parentNode) node.parentNode.removeChild(node);
        };
    }

    function parseHtmlFragment(html) {
        var root = shadowElement('div');
        var stack = [root];
        var re = /<\s*(\/?)\s*([a-zA-Z][\w:-]*)((?:\s+[^<>]*?)?)(\/?)\s*>|([^<]+)/g;
        var m;
        while ((m = re.exec(String(html == null ? '' : html)))) {
            var top = stack[stack.length - 1];
            if (m[5] !== undefined) {
                var text = globalThis.__ocTree.createTextNode(m[5]);
                attachShadowParent(text, top);
                top.childNodes.push(text);
                continue;
            }
            if (m[1]) {
                if (stack.length > 1) stack.pop();
                continue;
            }
            var el = shadowElement(m[2]);
            var are = /([\w:-]+)(?:\s*=\s*"([^"]*)")?/g;
            var am;
            while ((am = are.exec(m[3] || ''))) {
                if (am[2] !== undefined) el.attributes[am[1]] = am[2];
            }
            attachShadowParent(el, top);
            top.childNodes.push(el);
            if (!m[4]) stack.push(el);
        }
        return root.childNodes;
    }

    function uaFlowHeight(el) {
        if (!el || !el.tagName) return 0;
        var pos = el.style && el.style.position;
        if (pos === 'absolute' || pos === 'fixed') return 0;
        var tag = el.tagName;
        if (tag === 'BUTTON') {
            return 21;
        }
        if (tag === 'CANVAS') return (Number(el.height) || 0);
        var kids = el.childNodes || [];
        var h = 0;
        for (var i = 0; i < kids.length; i++) h += uaFlowHeight(kids[i]);
        return h;
    }
    function flowOrigin(node) {
        var x = 0, y = 0, cur = node;
        while (cur && cur.parentNode) {
            var kids = cur.parentNode.childNodes || [];
            for (var i = 0; i < kids.length && kids[i] !== cur; i++) {
                y += uaFlowHeight(kids[i]);
            }
            cur = cur.parentNode;
        }
        return { x: x, y: y };
    }

    function shadowElement(tagName, opts) {
        var tag = String(tagName || 'div').toUpperCase();
        var node = {
            nodeType: 1,
            nodeName: tag,
            tagName: tag,
            style: rootStyle(),
            attributes: {},
            childNodes: [],
            parentNode: null,
            parentElement: null,
            classList: shadowClassList(),
            appendChild(child) {
                if (!child) return child;
                attachShadowParent(child, node);
                node.childNodes.push(child);
                return child;
            },
            insertBefore(child, reference) {
                if (!child) return child;
                attachShadowParent(child, node);
                var i = reference ? node.childNodes.indexOf(reference) : -1;
                if (i < 0) node.childNodes.push(child);
                else node.childNodes.splice(i, 0, child);
                return child;
            },
            removeChild(child) {
                var i = node.childNodes.indexOf(child);
                if (i >= 0) {
                    node.childNodes.splice(i, 1);
                    attachShadowParent(child, null);
                }
                return child;
            },
            contains: function () { return false; },
            setAttribute: function (name, value) {
                node.attributes[name] = String(value);
            },
            getAttribute: function (name) {
                return Object.prototype.hasOwnProperty.call(node.attributes, name)
                    ? node.attributes[name]
                    : null;
            },
            removeAttribute: function (name) { delete node.attributes[name]; },
            hasAttribute: function (name) {
                return Object.prototype.hasOwnProperty.call(node.attributes, name);
            },
            toggleAttribute: function (name, force) {
                var has = Object.prototype.hasOwnProperty.call(node.attributes, name);
                var want = force === undefined ? !has : !!force;
                if (want) node.attributes[name] = '';
                else delete node.attributes[name];
                return want;
            },
            addEventListener: function () {},
            removeEventListener: function () {},
            dispatchEvent: function () { return true; },
            querySelector: function (sel) {
                var list = svgQueryAll(node, sel);
                return list.length ? list[0] : null;
            },
            querySelectorAll: function (sel) { return svgQueryAll(node, sel); },
            matches: function (sel) { return svgMatches(node, sel); },
            focus: function () {},
            blur: function () {},
            getBoundingClientRect: function () {
                return { x: 0, y: 0, left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 };
            },
        };
        Object.defineProperty(node, 'children', { get: function () { return node.childNodes.filter(function (c) { return c && c.nodeType === 1; }); } });
        Object.defineProperty(node, 'className', {
            get: function () { return node.attributes['class'] || ''; },
            set: function (value) { node.attributes['class'] = String(value); },
        });
        Object.defineProperty(node, 'innerHTML', {
            get: function () { return ''; },
            set: function (value) {
                node.childNodes = [];
                var kids = parseHtmlFragment(value);
                for (var i = 0; i < kids.length; i++) node.appendChild(kids[i]);
            },
        });
        node.getElementsByClassName = function (name) {
            var want = String(name);
            var out = [];
            (function walk(current) {
                for (var i = 0; i < current.childNodes.length; i++) {
                    var kid = current.childNodes[i];
                    var cls = (kid.attributes && kid.attributes['class']) || '';
                    if (cls.split(/\s+/).indexOf(want) >= 0) out.push(kid);
                    if (kid.childNodes) walk(kid);
                }
            })(node);
            return out;
        };
        Object.defineProperty(node, 'firstChild', {
            get: function () { return node.childNodes[0] || null; },
        });
        Object.defineProperty(node, 'lastChild', {
            get: function () {
                return node.childNodes.length
                    ? node.childNodes[node.childNodes.length - 1]
                    : null;
            },
        });
        Object.defineProperty(node, 'nextSibling', { get: function () { return null; } });
        Object.defineProperty(node, 'previousSibling', { get: function () { return null; } });
        Object.defineProperty(node, 'clientWidth', {
            get: function () { return numberOr(parseInt(node.style.width, 10), (opts && opts.width) || 0); },
        });
        Object.defineProperty(node, 'clientHeight', {
            get: function () { return numberOr(parseInt(node.style.height, 10), (opts && opts.height) || 0); },
        });
        if (tag === 'CANVAS') {
            var canvasWidth = (opts && opts.width) || 300;
            var canvasHeight = (opts && opts.height) || 150;
            Object.defineProperty(node, 'width', {
                configurable: true,
                get: function () { return canvasWidth; },
                set: function (v) {
                    canvasWidth = Number(v) || 0;
                    if (node.__ocNativeCanvas) node.__ocNativeCanvas.width = canvasWidth;
                },
            });
            Object.defineProperty(node, 'height', {
                configurable: true,
                get: function () { return canvasHeight; },
                set: function (v) {
                    canvasHeight = Number(v) || 0;
                    if (node.__ocNativeCanvas) node.__ocNativeCanvas.height = canvasHeight;
                },
            });
            node.getContext = function (kind, attrs) {
                var t = String(kind);
                if (node.__ocOffscreenCanvas) {
                    if (t === '2d') {
                        if (typeof globalThis.__ocNative2dContext === 'function') {
                            return globalThis.__ocNative2dContext(node, node.__ocOffscreenId);
                        }
                        return globalThis.__ocMakeOffscreenContext2d(node.__ocOffscreenId);
                    }
                    throw new Error("canvas.getContext: only '2d' is supported on an offscreen canvas, got '" + kind + "'");
                }
                var visual = (globalThis.ctx.__targetRegistry || {}).visual || {};
                if (node.id && visual[String(node.id)] && (t === '2d' || t === 'webgl2' || t === 'webgl' || t === 'webgpu')) {
                    var origin = flowOrigin(node);
                    if (t === '2d') {
                        var c2d = globalThis.ctx.getContext(node.id, t, attrs, node.width, node.height);
                        if ((origin.x || origin.y) && typeof c2d.__ocSetBaseOrigin === 'function') {
                            c2d.__ocSetBaseOrigin(origin.x, origin.y);
                        }
                        return c2d;
                    }
                    var gl = globalThis.ctx.getContext(node.id, t, attrs, node.width, node.height, origin.x, origin.y);
                    if (gl && gl.__ocNativeOffscreen) {
                        node.__ocNativeCanvas = gl.__ocNativeOffscreen;
                        gl.__ocNativeOffscreen.width = canvasWidth;
                        gl.__ocNativeOffscreen.height = canvasHeight;
                    }
                    return gl;
                }
                if (t === '2d') return shadowContext2d(node);
                throw new Error("canvas.getContext: only '2d'/'webgl2' is supported on a shadow canvas, got '" + kind + "'");
            };
            if (node.__ocOffscreenCanvas) attachOffscreenConsumers(node);
        }
        attachChildNodeApi(node);
        return node;
    }

    var SVG_NS = 'http://www.w3.org/2000/svg';

    var offscreenCanvasSeq = 0;
    var offscreenById = Object.create(null);
    function markOffscreenCanvas(canvas) {
        offscreenCanvasSeq += 1;
        canvas.__ocOffscreenCanvas = true;
        canvas.__ocOffscreenId = '__oc_offscreen_' + offscreenCanvasSeq;
        offscreenById[canvas.__ocOffscreenId] = canvas;
        attachOffscreenConsumers(canvas);
        var backingW = 300;
        var backingH = 150;
        var toBacking = function (value) {
            var n = Number(value);
            return isFinite(n) && n > 0 ? Math.floor(n) : 0;
        };
        var resetBacking = function () {
            if (typeof __opencatOffscreenReset === 'function') {
                __opencatOffscreenReset(canvas.__ocOffscreenId);
            }
            if (typeof globalThis.__ocInvalidateOffscreenRaster === 'function') {
                globalThis.__ocInvalidateOffscreenRaster(canvas.__ocOffscreenId);
            }
        };
        Object.defineProperty(canvas, 'width', {
            configurable: true,
            get: function () { return backingW; },
            set: function (value) {
                backingW = toBacking(value);
                resetBacking();
                if (canvas.__ocNativeCanvas) canvas.__ocNativeCanvas.width = backingW;
            },
        });
        Object.defineProperty(canvas, 'height', {
            configurable: true,
            get: function () { return backingH; },
            set: function (value) {
                backingH = toBacking(value);
                resetBacking();
                if (canvas.__ocNativeCanvas) canvas.__ocNativeCanvas.height = backingH;
            },
        });
        return canvas;
    }
    globalThis.__ocOffscreenById = function (id) { return offscreenById[id] || null; };

    function attachOffscreenConsumers(node) {
        node.toDataURL = function () {
            if (typeof __opencatRasterCanvasPNG !== 'function') {
                throw new Error('canvas.toDataURL: engine native __opencatRasterCanvasPNG unavailable');
            }
            var w = Math.max(1, Math.ceil(node.width > 0 ? node.width : 1));
            var h = Math.max(1, Math.ceil(node.height > 0 ? node.height : 1));
            var out = new Uint8Array(w * h * 4 + w + h + 4096);
            var len = __opencatRasterCanvasPNG(node.__ocOffscreenId, w, h, out);
            var binary = '';
            var chunk = out.subarray(0, len);
            for (var i = 0; i < chunk.length; i += 0x8000) {
                binary += String.fromCharCode.apply(null, chunk.subarray(i, i + 0x8000));
            }
            return 'data:image/png;base64,' + btoa(binary);
        };
        node.getImageData = function (x, y, w, h) {
            if (typeof __opencatRasterCanvas !== 'function') {
                throw new Error('canvas.getImageData: engine native __opencatRasterCanvas unavailable');
            }
            var cw = Math.max(1, Math.ceil(node.width > 0 ? node.width : 1));
            var ch = Math.max(1, Math.ceil(node.height > 0 ? node.height : 1));
            var x0 = Math.max(0, Math.floor(x || 0));
            var y0 = Math.max(0, Math.floor(y || 0));
            var w0 = Math.max(0, Math.min(Math.floor(w || 0), cw - x0));
            var h0 = Math.max(0, Math.min(Math.floor(h || 0), ch - y0));
            var full = new Uint8Array(cw * ch * 4);
            __opencatRasterCanvas(node.__ocOffscreenId, cw, ch, full);
            var data = new Uint8ClampedArray(w0 * h0 * 4);
            for (var row = 0; row < h0; row++) {
                var src = ((y0 + row) * cw + x0) * 4;
                data.set(full.subarray(src, src + w0 * 4), row * w0 * 4);
            }
            return { width: w0, height: h0, data: data };
        };
        node.putImageData = function (img, dx, dy) {
            if (typeof __opencatPutImageData !== 'function') {
                throw new Error('canvas.putImageData: engine native __opencatPutImageData unavailable');
            }
            var u8 = img.data instanceof Uint8Array ? img.data : new Uint8Array(img.data.buffer, img.data.byteOffset, img.data.byteLength);
            node.__ocPutSeq = (node.__ocPutSeq || 0) + 1;
            var frame = (typeof ctx !== 'undefined' && ctx && ctx.current)
                ? Number(ctx.current.frame) || 0
                : 0;
            __opencatPutImageData(
                node.__ocOffscreenId,
                node.__ocOffscreenId + ':' + frame + ':' + node.__ocPutSeq,
                u8, Math.floor(dx || 0), Math.floor(dy || 0), img.width, img.height
            );
        };
    }

    function svgTextNode(text) {
        var node = {
            nodeType: 3,
            nodeName: '#text',
            data: String(text),
            parentNode: null,
            removeChild: function (child) { return child; },
        };
        Object.defineProperty(node, 'textContent', {
            get: function () { return node.data; },
            set: function (value) { node.data = String(value); },
        });
        Object.defineProperty(node, 'nodeValue', {
            get: function () { return node.data; },
            set: function (value) { node.data = String(value); },
        });
        return node;
    }

    function svgFragment() {
        var frag = {
            nodeType: 11,
            nodeName: '#document-fragment',
            childNodes: [],
            parentNode: null,
            appendChild: function (child) { return adoptChild(frag, child, null); },
            insertBefore: function (child, reference) { return adoptChild(frag, child, reference); },
            removeChild: function (child) { return detachChild(frag, child); },
        };
        Object.defineProperty(frag, 'textContent', {
            get: function () {
                var out = '';
                for (var i = 0; i < frag.childNodes.length; i++) out += frag.childNodes[i].textContent;
                return out;
            },
        });
        return frag;
    }

    function adoptChild(parent, child, reference) {
        if (!child) return child;
        if (child.nodeType === 11) {
            var kids = child.childNodes.slice();
            child.childNodes.length = 0;
            for (var i = 0; i < kids.length; i++) adoptChild(parent, kids[i], reference);
            return child;
        }
        if (child.parentNode && child.parentNode !== parent
            && typeof child.parentNode.removeChild === 'function') {
            child.parentNode.removeChild(child);
        }
        child.parentNode = parent;
        child.parentElement = parent.nodeType === 1 ? parent : null;
        if (reference) {
            var at = parent.childNodes.indexOf(reference);
            if (at >= 0) { parent.childNodes.splice(at, 0, child); return child; }
        }
        parent.childNodes.push(child);
        return child;
    }

    function detachChild(parent, child) {
        var i = parent.childNodes.indexOf(child);
        if (i >= 0) {
            parent.childNodes.splice(i, 1);
            child.parentNode = null;
            child.parentElement = null;
        }
        return child;
    }

    function svgElement(tagName, ns) {
        var tag = String(tagName || 'svg');
        var node = {
            nodeType: 1,
            nodeName: tag,
            tagName: tag,
            localName: tag,
            namespaceURI: ns || SVG_NS,
            style: rootStyle(),
            attributes: {},
            childNodes: [],
            parentNode: null,
            parentElement: null,
            classList: shadowClassList(),
            ownerSVGElement: null,
            appendChild: function (child) { return adoptChild(node, child, null); },
            insertBefore: function (child, reference) { return adoptChild(node, child, reference); },
            removeChild: function (child) { return detachChild(node, child); },
            replaceChild: function (next, old) {
                var i = node.childNodes.indexOf(old);
                if (i >= 0) node.childNodes[i] = next;
                next.parentNode = node;
                next.parentElement = node;
                old.parentNode = null;
                old.parentElement = null;
                return old;
            },
            setAttribute: function (name, value) {
                node.attributes[name] = String(value);
            },
            getAttribute: function (name) {
                return Object.prototype.hasOwnProperty.call(node.attributes, name)
                    ? node.attributes[name]
                    : null;
            },
            removeAttribute: function (name) { delete node.attributes[name]; },
            hasAttribute: function (name) {
                return Object.prototype.hasOwnProperty.call(node.attributes, name);
            },
            toggleAttribute: function (name, force) {
                var has = Object.prototype.hasOwnProperty.call(node.attributes, name);
                var want = force === undefined ? !has : !!force;
                if (want) node.attributes[name] = '';
                else delete node.attributes[name];
                return want;
            },
            addEventListener: function () {},
            removeEventListener: function () {},
            dispatchEvent: function () { return true; },
            querySelector: function (sel) {
                var list = svgQueryAll(node, sel);
                return list.length ? list[0] : null;
            },
            querySelectorAll: function (sel) { return svgQueryAll(node, sel); },
            matches: function (sel) { return svgMatches(node, sel); },
            getBoundingClientRect: function () {
                return { x: 0, y: 0, left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 };
            },
            getBBox: function () { return { x: 0, y: 0, width: 0, height: 0 }; },
        };
        Object.defineProperty(node, 'children', {
            get: function () {
                return node.childNodes.filter(function (c) { return c && c.nodeType === 1; });
            },
        });
        Object.defineProperty(node, 'textContent', {
            get: function () {
                var out = '';
                for (var i = 0; i < node.childNodes.length; i++) out += node.childNodes[i].textContent;
                return out;
            },
            set: function (value) {
                node.childNodes = [];
                if (String(value) !== '') node.appendChild(svgTextNode(value));
            },
        });
        Object.defineProperty(node, 'innerHTML', {
            get: function () {
                var out = '';
                for (var i = 0; i < node.childNodes.length; i++) out += serializeSvgNode(node.childNodes[i]);
                return out;
            },
            set: function (value) {
                node.childNodes = [];
                svgParseInto(node, value);
            },
        });
        Object.defineProperty(node, 'ownerDocument', {
            get: function () { return globalThis.__ocDocument || globalThis.document; },
        });
        Object.defineProperty(node, 'id', {
            get: function () { return node.attributes.id || ''; },
            set: function (value) { node.attributes.id = String(value); },
        });
        Object.defineProperty(node, 'className', {
            get: function () { return { baseVal: node.attributes.class || '' }; },
            set: function (value) { node.attributes.class = String(value); },
        });
        Object.defineProperty(node, 'firstChild', {
            get: function () { return node.childNodes[0] || null; },
        });
        Object.defineProperty(node, 'lastChild', {
            get: function () { return node.childNodes[node.childNodes.length - 1] || null; },
        });
        Object.defineProperty(node, 'nextSibling', {
            get: function () {
                var p = node.parentNode;
                if (!p) return null;
                var i = p.childNodes.indexOf(node);
                return i >= 0 && i + 1 < p.childNodes.length ? p.childNodes[i + 1] : null;
            },
        });
        Object.defineProperty(node, 'previousSibling', {
            get: function () {
                var p = node.parentNode;
                if (!p) return null;
                var i = p.childNodes.indexOf(node);
                return i > 0 ? p.childNodes[i - 1] : null;
            },
        });
        node.cloneNode = function (deep) {
            var copy = svgElement(tag, node.namespaceURI);
            for (var name in node.attributes) {
                if (Object.prototype.hasOwnProperty.call(node.attributes, name)) {
                    copy.attributes[name] = node.attributes[name];
                }
            }
            if (deep) {
                for (var i = 0; i < node.childNodes.length; i++) {
                    var child = node.childNodes[i];
                    copy.appendChild(child.cloneNode ? child.cloneNode(true) : svgTextNode(child.data));
                }
            }
            return copy;
        };
        attachChildNodeApi(node);
        return node;
    }

    function svgMatches(node, sel) {
        if (!node || node.nodeType !== 1) return false;
        var s = String(sel == null ? '' : sel).trim();
        if (!s) return false;
        var hash = s.indexOf('#');
        var tagPart = hash < 0 ? s : s.slice(0, hash);
        var idPart = hash < 0 ? '' : s.slice(hash + 1);
        if (tagPart && tagPart !== '*' && String(node.tagName) !== tagPart) return false;
        if (idPart && String(node.attributes.id || '') !== idPart) return false;
        var attr = /^\[([A-Za-z0-9_:-]+)(?:=["']?([^"'\]]*)["']?)?\]$/.exec(s);
        if (attr) {
            var name = attr[1];
            if (!Object.prototype.hasOwnProperty.call(node.attributes, name)) return false;
            if (attr[2] !== undefined && String(node.attributes[name]) !== attr[2]) return false;
        }
        return true;
    }

    function svgQueryAll(root, sel) {
        var out = [];
        var stack = [];
        for (var i = root.childNodes.length - 1; i >= 0; i--) stack.push(root.childNodes[i]);
        while (stack.length) {
            var node = stack.pop();
            if (!node || node.nodeType !== 1) continue;
            if (svgMatches(node, sel)) out.push(node);
            for (var j = node.childNodes.length - 1; j >= 0; j--) stack.push(node.childNodes[j]);
        }
        return out;
    }

    function svgDecodeEntities(text) {
        return String(text)
            .replace(/&#(\d+);/g, function (_, code) { return String.fromCharCode(parseInt(code, 10)); })
            .replace(/&#x([0-9a-fA-F]+);/g, function (_, code) { return String.fromCharCode(parseInt(code, 16)); })
            .replace(/&lt;/g, '<')
            .replace(/&gt;/g, '>')
            .replace(/&quot;/g, '"')
            .replace(/&apos;/g, "'")
            .replace(/&amp;/g, '&');
    }

    function svgParseInto(node, markup) {
        var html = String(markup == null ? '' : markup);
        var stack = [node];
        var i = 0;
        var appendText = function (parent, text) {
            var decoded = svgDecodeEntities(text);
            if (decoded !== '') parent.appendChild(svgTextNode(decoded));
        };
        while (i < html.length) {
            var lt = html.indexOf('<', i);
            if (lt < 0) { appendText(stack[stack.length - 1], html.slice(i)); break; }
            if (lt > i) appendText(stack[stack.length - 1], html.slice(i, lt));
            var gt = html.indexOf('>', lt);
            if (gt < 0) break;
            var raw = html.slice(lt + 1, gt).trim();
            i = gt + 1;
            if (!raw) continue;
            if (raw.charAt(0) === '/') { if (stack.length > 1) stack.pop(); continue; }
            var selfClose = raw.charAt(raw.length - 1) === '/';
            if (selfClose) raw = raw.slice(0, -1);
            var sp = raw.search(/\s/);
            var tag = (sp < 0 ? raw : raw.slice(0, sp)).trim();
            var element = svgElement(tag, SVG_NS);
            if (sp >= 0) {
                var re = /([A-Za-z0-9_:-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g;
                var attrsPart = raw.slice(sp);
                var m;
                while ((m = re.exec(attrsPart))) {
                    element.attributes[m[1]] = svgDecodeEntities(m[2] !== undefined ? m[2] : m[3]);
                }
            }
            stack[stack.length - 1].appendChild(element);
            if (!selfClose) stack.push(element);
        }
    }

    function escapeSvgText(value) {
        return String(value)
            .replace(/&/g, '&amp;')
            .replace(/</g, '&lt;')
            .replace(/>/g, '&gt;');
    }

    function escapeSvgAttr(value) {
        return escapeSvgText(value).replace(/"/g, '&quot;');
    }

    function svgStyleText(style) {
        if (!style) return '';
        var out = '';
        for (var name in style) {
            var value = style[name];
            if (value === undefined || value === null || value === '') continue;
            out += (out ? ';' : '') + name + ':' + value;
        }
        return out;
    }

    function serializeSvgNode(node) {
        if (!node) return '';
        if (node.nodeType === 3) return escapeSvgText(node.textContent);
        if (node.nodeType !== 1) return '';
        var tag = node.tagName;
        var attrs = '';
        if (tag === 'svg') attrs += ' xmlns="' + SVG_NS + '"';
        var values = node.attributes || {};
        for (var name in values) {
            if (!Object.prototype.hasOwnProperty.call(values, name)) continue;
            attrs += ' ' + name + '="' + escapeSvgAttr(values[name]) + '"';
        }
        var inlineStyle = svgStyleText(node.style);
        if (inlineStyle) attrs += ' style="' + escapeSvgAttr(inlineStyle) + '"';
        var inner = '';
        for (var i = 0; i < node.childNodes.length; i++) inner += serializeSvgNode(node.childNodes[i]);
        return inner
            ? '<' + tag + attrs + '>' + inner + '</' + tag + '>'
            : '<' + tag + attrs + '/>';
    }

    function ensureCanvasHost(nodeId) {
        var id = String(nodeId);
        var container = shadowById[id];
        if (!container) {
            container = shadowElement('div', {});
            container.id = id;
            container.__ocHostId = id;
            container.style.position = 'relative';
            var baseAppend = container.appendChild;
            container.appendChild = function (child) {
                if (child && child.tagName === 'CANVAS' && !child.id) {
                    child.id = id;
                    child.__ocOffscreenCanvas = false;
                    child.__ocOffscreenId = null;
                }
                return baseAppend.call(this, child);
            };
            shadowById[id] = container;
        }
        if (container.childNodes.length) container.childNodes.length = 0;
        return container;
    }

    globalThis.__ocMarkSvgSubtree = function (container) {
        var hostId = container && container.__ocHostId;
        if (!hostId) return;
        var nodes = globalThis.__ocSvgSubtrees;
        if (!nodes) nodes = globalThis.__ocSvgSubtrees = [];
        if (nodes.indexOf(hostId) < 0) nodes.push(hostId);
    };

    globalThis.__ocSvgSubtreeMarkup = function (nodeId) {
        var container = shadowById[String(nodeId)];
        if (!container) return null;
        for (var i = container.childNodes.length - 1; i >= 0; i--) {
            var child = container.childNodes[i];
            if (child && child.nodeType === 1 && String(child.tagName) === 'svg') {
                return serializeSvgNode(child);
            }
        }
        return null;
    };


    function elementIdFor(node) {
        if (!node) return null;
        if (typeof node === 'string') return node.charAt(0) === '#' ? node.slice(1) : node;
        var registry = (globalThis.ctx && globalThis.ctx.__targetRegistry) || {};
        if (registry.visual && registry.visual[node.id]) return node.id;
        return null;
    }

    var COMPUTED_DEFAULTS = {
        display: 'block',
        textAlign: 'left',
        whiteSpace: 'normal',
        position: 'static',
        opacity: '1',
        fill: 'rgb(0, 0, 0)',
        fillRule: 'nonzero',
        stroke: 'none',
        visibility: 'visible',
        overflow: 'visible',
        transformOrigin: '50% 50%',
    };

    function withComputedDefaults(style) {
        return new Proxy(style, {
            get(target, prop) {
                if (typeof prop !== 'string') return target[prop];
                var v = target[prop];
                if (v !== null && v !== undefined && v !== '') return v;
                if (Object.prototype.hasOwnProperty.call(COMPUTED_DEFAULTS, prop)) {
                    return COMPUTED_DEFAULTS[prop];
                }
                return v;
            },
        });
    }

    function getComputedStyle(node) {
        var id = elementIdFor(node);
        if (id) return withComputedDefaults(globalThis.ctx.getNode(id).style);
        if (node && node.style) return withComputedDefaults(node.style);
        return withComputedDefaults({});
    }

    var ROOT = rootElement();

    var document = {
        getElementById(id) {
            var shadow = shadowById[String(id)];
            if (shadow) return shadow;
            return nodeFor(String(id), 'document.getElementById');
        },
        querySelector(selector) {
            var id = selectorToId('document.querySelector', selector);
            var shadow = shadowById[id];
            if (shadow) return shadow;
            var registry = (globalThis.ctx && globalThis.ctx.__targetRegistry) || {};
            if (registry.visual && registry.visual[id]) {
                if (registry.canvas && registry.canvas[id]) {
                    return ensureCanvasHost(id);
                }
                return elementFor(id, 'document.querySelector');
            }
            return ensureCanvasHost(id);
        },
        querySelectorAll(selector) {
            var shadow = shadowById[selectorToId('document.querySelectorAll', selector)];
            if (shadow) return [shadow];
            return [elementFor(selectorToId('document.querySelectorAll', selector), 'document.querySelectorAll')];
        },
        createElement(tag) {
            if (String(tag).toLowerCase() === 'canvas') {
                var canvas = shadowElement('canvas', {});
                markOffscreenCanvas(canvas);
                return canvas;
            }
            if (String(tag).toLowerCase() === 'template') {
                var tpl = globalThis.__ocTree.createElement(tag);
                Object.defineProperty(tpl, 'content', { get: function () { return tpl; } });
                return tpl;
            }
            return globalThis.__ocTree.createElement(tag);
        },
        createElementNS(ns, tag) {
            if (String(ns) === SVG_NS) return svgElement(tag, SVG_NS);
            if (String(tag).toLowerCase() === 'canvas') {
                var canvas = shadowElement('canvas', {});
                markOffscreenCanvas(canvas);
                return canvas;
            }
            return globalThis.__ocTree.createElement(tag);
        },
        createTextNode(text) {
            return globalThis.__ocTree.createTextNode(String(text));
        },
        createDocumentFragment() {
            return svgFragment();
        },
        addEventListener: function () {},
        removeEventListener: function () {},
        dispatchEvent: function () { return true; },
        fonts: {
            addEventListener: function () {},
            removeEventListener: function () {},
            ready: Promise.resolve(),
            check: function () { return true; },
            load: function () { return Promise.resolve([]); },
        },
        body: ROOT,
        documentElement: ROOT,
    };

    globalThis.__ocDocument = document;
    globalThis.__ocWindow = shimWindow;
    if (typeof globalThis.document === 'undefined' || !globalThis.document) {
        globalThis.document = document;
    }

    shimWindow.getComputedStyle = getComputedStyle;
    globalThis.getComputedStyle = getComputedStyle;
    shimWindow.document = document;
    shimWindow.navigator = shimWindow.navigator || { userAgent: 'opencat' };
    if (globalThis.window === shimWindow) {
        globalThis.window = shimWindow;
    }

    if (typeof globalThis.devicePixelRatio === 'undefined') {
        globalThis.devicePixelRatio = 1;
    }

    if (typeof globalThis.setTimeout !== 'function') {
        globalThis.setTimeout = function (fn) {
            return globalThis.requestAnimationFrame(function () { fn(); });
        };
        globalThis.clearTimeout = function () {};
    }
    if (typeof globalThis.setInterval !== 'function') {
        var __ocIntervalSeq = 0;
        var __ocIntervalCancel = new Map();
        globalThis.setInterval = function (fn) {
            var id = ++__ocIntervalSeq;
            var cancelled = false;
            __ocIntervalCancel.set(id, function () { cancelled = true; });
            function tick() {
                if (cancelled)
                    return;
                try {
                    fn();
                } catch (e) {
                }
                if (!cancelled)
                    globalThis.requestAnimationFrame(tick);
            }
            globalThis.requestAnimationFrame(tick);
            return id;
        };
        globalThis.clearInterval = function (id) {
            var cancel = __ocIntervalCancel.get(id);
            if (cancel) {
                cancel();
                __ocIntervalCancel.delete(id);
            }
        };
    }
    if (typeof globalThis.requestAnimationFrame !== 'function') {
        globalThis.requestAnimationFrame = function () {
            throw new Error('requestAnimationFrame is not available in a deterministic renderer; drive frames from the HTML document driver');
        };
        globalThis.cancelAnimationFrame = function () {};
    }
})();
