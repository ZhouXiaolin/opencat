(function() {
    var SPACE_RE = /\s+/;

    function applyMutation(id, prop, ...args) {
        __write_style_value(id, prop, args.length > 1 ? args : args[0]);
    }

    function assertVisualTarget(id, apiName) {
        var key = String(id);
        var registry = ctx.__targetRegistry || {};
        if (registry.visual && registry.visual[key]) return key;
        if (registry.nonVisual && registry.nonVisual[key]) {
            throw new Error(apiName + ": non-visual id '" + key + "' cannot be targeted");
        }
        throw new Error(apiName + ": unknown id '" + key + "'");
    }

    function styleKey(name) {
        name = String(name);
        if (name.indexOf('--') === 0) return name;
        if (name.indexOf('-') < 0) return name;
        return name.replace(/-([a-z])/g, function (_, c) { return c.toUpperCase(); });
    }

    function styleHas(prop) {
        if (typeof prop !== 'string') return true;
        var base = prop.toLowerCase().replace(/^(?:webkit|moz|ms|o)(?=[a-z])/, '');
        return base !== 'innertext' && base !== 'textcontent';
    }
    globalThis.__ocStyleHas = styleHas;

    function makeStyleProxy(id) {
        return new Proxy({}, {
            get(_target, prop) {
                if (typeof prop !== 'string') return undefined;
                if (prop === 'setProperty') {
                    return function (name, value) { __write_style_value(id, styleKey(name), value); };
                }
                if (prop === 'getPropertyValue') {
                    return function (name) {
                        var v = __read_style_value(id, styleKey(name));
                        return v === null || v === undefined ? '' : String(v);
                    };
                }
                if (prop === 'removeProperty') return function () { return ''; };
                if (prop === 'cssText') {
                    return function () { return ''; };
                }
                var v = __read_style_value(id, styleKey(prop));
                return v === null || v === undefined ? '' : v;
            },
            set(_target, prop, value) {
                if (typeof prop !== 'string') return false;
                if (prop === 'cssText') {
                    String(value).split(';').forEach(function (decl) {
                        var i = decl.indexOf(':');
                        if (i < 0) return;
                        var name = decl.slice(0, i).trim();
                        if (!name) return;
                        __write_style_value(id, styleKey(name), decl.slice(i + 1).trim());
                    });
                    return true;
                }
                if (prop === 'innerText' || prop === 'textContent') {
                    var textKids = __dom_children(id) || [];
                    if (textKids.length) {
                        __dom_set_text(id, String(value));
                    } else {
                        writeText(id, value);
                    }
                    return true;
                }
                __write_style_value(id, styleKey(prop), value);
                return true;
            },
            has(_t, prop) { return styleHas(prop); },
        });
    }

    function box(id) {
        var laid = (typeof __read_layout_box === 'function' && __read_layout_box(id)) || null;
        var left, top, width, height;
        if (laid && (Number(laid.width) > 0 || Number(laid.height) > 0)) {
            left = Number(laid.left) || 0;
            top = Number(laid.top) || 0;
            width = Number(laid.width) || 0;
            height = Number(laid.height) || 0;
        } else {
            var raw = __read_box(id) || {};
            left = Number(raw.left) || 0;
            top = Number(raw.top) || 0;
            width = Number(raw.width) || 0;
            height = Number(raw.height) || 0;
            if (width === 0 || height === 0) {
                var ink = (__text_element_boxes(id, []) || [])[0];
                if (ink) {
                    left = Number(ink.left) || 0;
                    top = Number(ink.top) || 0;
                    width = Number(ink.width) || 0;
                    height = Number(ink.height) || 0;
                }
            }
        }
        return {
            left: left, top: top, width: width, height: height,
            right: left + width, bottom: top + height,
            x: left, y: top,
        };
    }

    function wrapperBox(id) {
        var range = __dom_text_range(id);
        if (!range) return box(id);
        var laid = (typeof __read_layout_box === 'function' && __read_layout_box(id)) || null;
        if (laid && (Number(laid.width) > 0 || Number(laid.height) > 0)) {
            var l = Number(laid.left) || 0;
            var t = Number(laid.top) || 0;
            var w = Number(laid.width) || 0;
            var h = Number(laid.height) || 0;
            return {
                left: l, top: t, width: w, height: h,
                right: l + w, bottom: t + h,
                x: l, y: t,
            };
        }
        var b = (__text_element_boxes(String(range[2]), [[range[0], range[1]]]) || [])[0];
        if (!b) return box(id);
        var left = Number(b.left) || 0;
        var top = Number(b.top) || 0;
        var width = Number(b.width) || 0;
        var height = Number(b.height) || 0;
        return {
            left: left, top: top, width: width, height: height,
            right: left + width, bottom: top + height,
            x: left, y: top,
        };
    }

    function elementBox(id) {
        return __dom_is_dynamic(id) ? wrapperBox(id) : box(id);
    }

    function facts(id) {
        var registry = ctx.__targetRegistry || {};
        return (registry.facts && registry.facts[id]) || null;
    }

    function tagFor(id) {
        var f = facts(id);
        return f && f.tag ? f.tag : 'div';
    }

    function pathDataFor(id) {
        var d = __read_style_value(id, 'd');
        if (d !== null && d !== undefined && d !== '') return String(d);
        var f = facts(id);
        return f && f.d ? String(f.d) : '';
    }

    function scriptAttribute(id, name) {
        var v = __dom_get_attribute(id, name);
        return v === null || v === undefined ? null : String(v);
    }

    function readAttribute(id, name) {
        name = String(name);
        if (name === 'd' || name === 'morphSVG') {
            var d = pathDataFor(id);
            return d === '' ? null : d;
        }
        if (name === 'id') return id;
        if (name === 'class' || name === 'className') return readClassName(id);
        var written = scriptAttribute(id, name);
        if (written !== null) return written;
        if (name === 'width') return box(id).width;
        if (name === 'height') return box(id).height;
        if (name === 'x' || name === 'left') return box(id).left;
        if (name === 'y' || name === 'top') return box(id).top;
        var v = __read_style_value(id, styleKey(name));
        return v === null || v === undefined ? '' : String(v);
    }

    function writeAttribute(id, name, value) {
        name = String(name);
        var text = String(value);
        if (name === 'class' || name === 'className') {
            writeClassName(id, text);
            __dom_set_attribute(id, 'class', text);
            return;
        }
        __dom_set_attribute(id, name, text);
        __write_style_value(id, name === 'd' ? 'd' : styleKey(name), text);
    }

    function childNodesOf(id) {
        var pairs = __dom_children(id) || [];
        var out = [];
        for (var i = 0; i < pairs.length; i++) {
            out.push(globalThis.__ocTree.handleFor(String(pairs[i][0])));
        }
        return out;
    }

    function readClassName(id) {
        var v = __dom_class_name(id);
        if (v !== null && v !== undefined && v !== '') return String(v);
        var seeded = __read_style_value(id, 'className');
        return seeded === null || seeded === undefined ? '' : String(seeded);
    }

    function writeClassName(id, value) {
        __dom_set_class_name(id, String(value));
    }

    var HTML_ESCAPES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' };

    function escapeHtml(text) {
        return String(text).replace(/[&<>"]/g, function (c) { return HTML_ESCAPES[c]; });
    }

    function unescapeHtml(text) {
        return String(text)
            .replace(/&lt;/g, '<')
            .replace(/&gt;/g, '>')
            .replace(/&quot;/g, '"')
            .replace(/&#39;/g, "'")
            .replace(/&nbsp;/g, '\u00a0')
            .replace(/&amp;/g, '&');
    }

    function writeText(id, value) {
        __write_style_value(id, 'text', String(value));
    }

    function readText(id) {
        var v = __read_style_value(id, 'text');
        if (v !== null && v !== undefined) return String(v);
        var initial = __dom_text(id);
        return initial === null || initial === undefined ? '' : String(initial);
    }

    function elementMembers(id, own, getNode) {
        var style = makeStyleProxy(id);
        var canvasSize = null;
        function canvasBox() {
            if (!canvasSize) {
                var b = box(id);
                canvasSize = { w: b.width | 0, h: b.height | 0 };
            }
            return canvasSize;
        }
        var members = {
            nodeType: 1,
            get tagName() { return tagFor(id).toUpperCase(); },
            get nodeName() { return tagFor(id).toUpperCase(); },
            get id() { return id; },
            get style() { return style; },
            get className() { return readClassName(id); },
            set className(value) { writeClassName(id, value); },

            getAttribute: function (name) { return readAttribute(id, name); },
            getAttributeNS: function (_ns, name) { return readAttribute(id, name); },
            setAttribute: function (name, value) { writeAttribute(id, name, value); },
            setAttributeNS: function (_ns, name, value) { writeAttribute(id, name, value); },
            removeAttribute: function (name) { writeAttribute(id, name, ''); },
            removeAttributeNS: function (_ns, name) { writeAttribute(id, name, ''); },
            hasAttribute: function (name) { return readAttribute(id, name) !== null; },
            toggleAttribute: function (name, force) {
                var has = readAttribute(id, name) !== null;
                var want = force === undefined ? !has : !!force;
                writeAttribute(id, name, want ? '' : '');
                return want;
            },

            getBBox: function () {
                var d = pathDataFor(id);
                if (!d) return { x: 0, y: 0, width: 0, height: 0 };
                var b = __path_bbox(d);
                return { x: b[0], y: b[1], width: b[2], height: b[3] };
            },
            getTotalLength: function () {
                var d = pathDataFor(id);
                return d ? __path_total_length(d) : 0;
            },
            getComputedStyle: function () { return style; },
            getBoundingClientRect: function () { return elementBox(id); },
            getScreenCTM: function () {
                return { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 };
            },
            getContext: function (type, attrs) { return ctx.getContext(id, type, attrs); },

            addEventListener: function () {},
            removeEventListener: function () {},

            get width() { return canvasBox().w; },
            set width(v) { canvasBox().w = Math.max(0, Math.floor(Number(v) || 0)); },
            get height() { return canvasBox().h; },
            set height(v) { canvasBox().h = Math.max(0, Math.floor(Number(v) || 0)); },

            get textContent() { return readText(id); },
            set textContent(value) {
                var kids = __dom_children(id) || [];
                if (kids.length) {
                    __dom_set_text(id, String(value));
                } else {
                    writeText(id, value);
                }
            },
            get innerHTML() { return escapeHtml(__dom_text(id) || ''); },
            set innerHTML(value) {
                var kids = __dom_children(id) || [];
                if (kids.length) {
                    __dom_set_text(id, unescapeHtml(String(value)));
                } else {
                    writeText(id, unescapeHtml(String(value)));
                }
            },
            get nodeValue() { return readText(id); },
            set nodeValue(value) { writeText(id, value); },

            get parentNode() {
                var parent = __dom_parent(id);
                if (parent === null || parent === undefined) return null;
                return globalThis.__ocTree.handleFor(String(parent));
            },
            get parentElement() { return this.parentNode; },
            get children() { return childNodesOf(id); },
            get childNodes() { return childNodesOf(id); },
            get firstChild() { var kids = childNodesOf(id); return kids.length ? kids[0] : null; },
            get firstElementChild() { return this.firstChild; },
            get lastChild() { var kids = childNodesOf(id); return kids.length ? kids[kids.length - 1] : null; },
            get previousSibling() {
                var s = __dom_siblings(id) || [];
                return s[0] === null || s[0] === undefined ? null : globalThis.__ocTree.handleFor(String(s[0]));
            },
            get nextSibling() {
                var s = __dom_siblings(id) || [];
                return s[1] === null || s[1] === undefined ? null : globalThis.__ocTree.handleFor(String(s[1]));
            },

            get offsetWidth() { return Math.round(box(id).width); },
            get offsetHeight() { return Math.round(box(id).height); },
            get offsetLeft() { return Math.round(box(id).left); },
            get offsetTop() { return Math.round(box(id).top); },

            get offsetParent() {
                var parent = this.parentNode;
                var d = globalThis.__ocDocument || globalThis.document;
                return parent || (d && d.body) || null;
            },

            get classList() {
                function read() { return readClassName(id); }
                function write(list) { writeClassName(id, list.filter(Boolean).join(' ')); }
                return {
                    contains: function (name) {
                        return (' ' + read() + ' ').indexOf(' ' + String(name) + ' ') >= 0;
                    },
                    add: function (name) {
                        var list = read().split(SPACE_RE).filter(Boolean);
                        if (list.indexOf(String(name)) < 0) list.push(String(name));
                        write(list);
                    },
                    remove: function (name) {
                        write(read().split(SPACE_RE).filter(function (c) { return c && c !== String(name); }));
                    },
                    toggle: function (name) {
                        var list = read().split(SPACE_RE).filter(Boolean);
                        var i = list.indexOf(String(name));
                        if (i < 0) list.push(String(name)); else list.splice(i, 1);
                        write(list);
                    },
                };
            },

            appendChild: function (child) {
                __dom_append_child(id, globalThis.__ocTree.nodeId(child));
                return child;
            },
            insertBefore: function (child, reference) {
                var refId = reference === null || reference === undefined
                    ? null : globalThis.__ocTree.nodeId(reference);
                __dom_insert_before(id, globalThis.__ocTree.nodeId(child), refId || null);
                return child;
            },
            removeChild: function (child) {
                __dom_remove_child(id, globalThis.__ocTree.nodeId(child));
                return child;
            },
            replaceChild: function (newChild, oldChild) {
                __dom_replace_child(id, globalThis.__ocTree.nodeId(newChild), globalThis.__ocTree.nodeId(oldChild));
                return oldChild;
            },
            replaceWith: function () {
                var args = Array.prototype.slice.call(arguments).map(globalThis.__ocTree.nodeId);
                __dom_replace_with(id, args);
            },
            remove: function () { __dom_remove(id); },
            normalize: function () { __dom_normalize(id); },
            after: function () {
                var parent = __dom_parent(id);
                if (parent === null || parent === undefined) return;
                var siblings = __dom_siblings(id) || [];
                var next = siblings[1];
                var args = Array.prototype.slice.call(arguments);
                for (var i = 0; i < args.length; i++) {
                    __dom_insert_before(String(parent), globalThis.__ocTree.nodeId(args[i]),
                        next === null || next === undefined ? null : String(next));
                }
            },
            before: function () {
                var parent = __dom_parent(id);
                if (parent === null || parent === undefined) return;
                var args = Array.prototype.slice.call(arguments);
                for (var i = 0; i < args.length; i++) {
                    __dom_insert_before(String(parent), globalThis.__ocTree.nodeId(args[i]), id);
                }
            },
        };
        Object.defineProperty(members, '__ocNodeId', { value: id, enumerable: false });
        return members;
    }

    function elementFaceHandler(own) {
        return {
            get(t, prop) {
                if (typeof prop !== 'string') return t[prop];
                if (prop in t) return t[prop];
                return own[prop];
            },
            set(t, prop, value) {
                if (typeof prop === 'string' && prop in t) {
                    t[prop] = value;
                    return true;
                }
                own[prop] = value;
                return true;
            },
            has(t, prop) {
                return typeof prop === 'string' && (prop in t || prop in own);
            },
        };
    }

    const targetCache = {};
    ctx.__domTarget = function(id, opts) {
        var key = String(id);
        var registry = ctx.__targetRegistry || {};
        if (!(registry.visual && registry.visual[key])) {
            if (registry.nonVisual && registry.nonVisual[key]) {
                throw new Error("__domTarget: non-visual id '" + key + "' cannot be targeted");
            }
            if (!opts || !opts.allowUnknown) {
                throw new Error("__domTarget: unknown id '" + key + "'");
            }
        }
        id = key;
        if (!targetCache[id]) {
            var own = Object.create(null);
            var members = elementMembers(id, own, ctx.__domTarget);
            targetCache[id] = new Proxy(members, elementFaceHandler(own));
        }
        return targetCache[id];
    };

    ctx.__ocElementFace = function (id) {
        var key = String(id);
        if (!targetCache[key]) {
            var own = Object.create(null);
            var members = elementMembers(key, own, ctx.__domTarget);
            targetCache[key] = new Proxy(members, elementFaceHandler(own));
        }
        return targetCache[key];
    };

    const nodeCache = {};
    ctx.getNode = function(id) {
        id = assertVisualTarget(id, 'ctx.getNode');
        if (!nodeCache[id]) {
            var own = Object.create(null);
            var members = elementMembers(id, own, ctx.getNode);
            var api = null;
            api = new Proxy(members, {
                get(t, prop) {
                    if (typeof prop !== 'string' || prop === 'then') return undefined;
                    if (prop === 'width' || prop === 'height') {
                        if (tagFor(id) !== 'canvas') {
                            return (...args) => {
                                applyMutation(id, prop, ...args);
                                return api;
                            };
                        }
                    }
                    if (prop in t) return t[prop];
                    if (prop in own) return own[prop];
                    return (...args) => {
                        applyMutation(id, prop, ...args);
                        return api;
                    };
                },
                set(t, prop, value) {
                    if (prop === 'style') {
                        throw new Error('node.style is read-only as a whole; assign individual properties: node.style.width = 100');
                    }
                    if (typeof prop === 'string' && prop in t) {
                        t[prop] = value;
                        return true;
                    }
                    own[prop] = value;
                    return true;
                },
            });
            nodeCache[id] = api;
        }
        return nodeCache[id];
    };
})();
