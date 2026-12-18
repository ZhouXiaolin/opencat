(function () {
    if (typeof globalThis.TextEncoder === 'undefined') {
        globalThis.TextEncoder = function TextEncoder() {};
        globalThis.TextEncoder.prototype.encode = function (input) {
            var out = [];
            var text = String(input == null ? '' : input);
            for (var i = 0; i < text.length; i++) {
                var code = text.charCodeAt(i);
                if (code < 0x80) out.push(code);
                else if (code < 0x800) out.push(0xc0 | (code >> 6), 0x80 | (code & 0x3f));
                else out.push(0xe0 | (code >> 12), 0x80 | ((code >> 6) & 0x3f), 0x80 | (code & 0x3f));
            }
            return new Uint8Array(out);
        };
    }
    if (typeof globalThis.TextDecoder === 'undefined') {
        globalThis.TextDecoder = function TextDecoder() {};
        globalThis.TextDecoder.prototype.decode = function (bytes) {
            if (!bytes) return '';
            var view = bytes;
            if (view instanceof ArrayBuffer) view = new Uint8Array(view);
            else if (ArrayBuffer.isView(view) && !(view instanceof Uint8Array)) {
                view = new Uint8Array(view.buffer, view.byteOffset, view.byteLength);
            }
            var out = '';
            for (var i = 0; i < view.length;) {
                var b = view[i++];
                if (b < 0x80) out += String.fromCharCode(b);
                else if (b < 0xe0) out += String.fromCharCode(((b & 0x1f) << 6) | (view[i++] & 0x3f));
                else out += String.fromCharCode(((b & 0x0f) << 12) | ((view[i++] & 0x3f) << 6) | (view[i++] & 0x3f));
            }
            return out;
        };
    }
    if (typeof globalThis.Blob === 'undefined') {
        globalThis.Blob = function Blob(parts) {
            this.parts = parts || [];
            this.size = this.parts.reduce(function (sum, part) {
                return sum + (part && part.length ? part.length : 0);
            }, 0);
            this.type = '';
        };
    }
    var clockMs = 0;
    globalThis.__ocSetClock = function (secs) {
        clockMs = Math.max(0, Number(secs) || 0) * 1000;
    };
    globalThis.__ocClockMs = function () { return clockMs; };
    globalThis.performance = {
        now: function () { return clockMs; },
        mark: function () {},
        measure: function () {},
        getEntriesByName: function () { return []; },
        getEntriesByType: function () { return []; },
        clearMarks: function () {},
        clearMeasures: function () {},
    };
    var NativeDate = Date;
    globalThis.Date = function () {
        if (!(this instanceof globalThis.Date)) return new NativeDate(clockMs).toString();
        if (arguments.length === 0) return new NativeDate(clockMs);
        if (arguments.length === 1 && typeof arguments[0] === 'string') {
            return new NativeDate(globalThis.Date.parse(arguments[0]));
        }
        return new (Function.prototype.bind.apply(NativeDate, [null].concat(Array.prototype.slice.call(arguments))))();
    };
    globalThis.Date.prototype = NativeDate.prototype;
    globalThis.Date.now = function () { return clockMs; };
    globalThis.Date.UTC = function (y, mo, da, hh, mi, ss, ms) {
        y = Math.floor(+y || 0);
        mo = Math.floor(+mo || 0);
        y += Math.floor(mo / 12);
        mo = ((mo % 12) + 12) % 12;
        var day = Math.floor(+da || 1);
        var hhv = Math.floor(+hh || 0);
        var miv = Math.floor(+mi || 0);
        var ssv = Math.floor(+ss || 0);
        var msv = Math.floor(+ms || 0);
        var m1 = mo + 1; // Hinnant's days-from-civil counts months from 1
        if (m1 <= 2) y -= 1; // Jan/Feb belong to the previous era-year
        var era = Math.floor((y >= 0 ? y : y - 399) / 400);
        var yoe = y - era * 400;
        var doy = Math.floor((153 * (m1 + (m1 > 2 ? -3 : 9)) + 2) / 5) + day - 1;
        var doe = yoe * 365 + Math.floor(yoe / 4) - Math.floor(yoe / 100) + doy;
        var days = era * 146097 + doe - 719468;
        return days * 86400000 + hhv * 3600000 + miv * 60000 + ssv * 1000 + msv;
    };
    globalThis.Date.parse = function (str) {
        var s = String(str).trim();
        var m = /^(\d{4})(?:-(\d{2})(?:-(\d{2}))?)?(?:[Tt ](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d+))?)?)?([Zz]|[+-]\d{2}:?\d{2})?$/.exec(s);
        if (!m) {
            return typeof NativeDate.parse === 'function' ? NativeDate.parse(s) : NaN;
        }
        var ms = globalThis.Date.UTC(
            +m[1],
            (+(m[2] || 1)) - 1,
            +(m[3] || 1),
            +(m[4] || 0),
            +(m[5] || 0),
            +(m[6] || 0),
            +(((m[7] || '') + '000').slice(0, 3))
        );
        if (isNaN(ms)) return NaN;
        if (m[8] && m[8] !== 'Z' && m[8] !== 'z') {
            var sign = m[8].charAt(0) === '-' ? 1 : -1;
            var oh = +m[8].slice(1, 3), om = +m[8].slice(-2);
            ms += sign * (oh * 60 + om) * 60000;
        } else if (m[4] !== undefined && !m[8]) {
            var probe = new NativeDate(ms);
            if (typeof probe.getTimezoneOffset === 'function') {
                ms -= probe.getTimezoneOffset() * 60000;
            }
        }
        return ms;
    };
    if (typeof globalThis.self !== 'object' || globalThis.self === null) globalThis.self = globalThis;
    if (typeof globalThis.global !== 'object' || globalThis.global === null) globalThis.global = globalThis;
    if (typeof globalThis.__ocRafQueue !== 'object' || globalThis.__ocRafQueue === null) {
        globalThis.__ocRafQueue = [];
    }
    if (typeof globalThis.__ocRafNextId !== 'number') {
        globalThis.__ocRafNextId = 1;
    }
    globalThis.requestAnimationFrame = function (callback) {
        globalThis.__ocRafQueue.push(callback);
        return globalThis.__ocRafNextId++;
    };
    globalThis.cancelAnimationFrame = function () {};
    globalThis.__ocFlushRaf = function () {
        var batch = globalThis.__ocRafQueue;
        globalThis.__ocRafQueue = [];
        for (var i = 0; i < batch.length; i++) {
            try {
                batch[i](globalThis.__ocClockMs());
            } catch (e) {
                if (typeof __ocStderr === 'function') __ocStderr('raf callback threw: ' + (e && e.stack || e));
            }
        }
    };
    if (typeof globalThis.navigator !== 'object' || globalThis.navigator === null) {
        globalThis.navigator = {};
    }
    if (typeof globalThis.navigator.msPointerEnabled !== 'boolean') {
        globalThis.navigator.msPointerEnabled = false;
    globalThis.console = globalThis.console || {
        log: function () { var k = globalThis.__ocLogSink; if (k) { k('log ' + Array.prototype.join.call(arguments, ' ')); } else { (globalThis.__ocLogs = globalThis.__ocLogs || []).push('console.log ' + Array.prototype.join.call(arguments, ' ')); } },
        warn: function () { var k = globalThis.__ocLogSink; if (k) { k('warn ' + Array.prototype.join.call(arguments, ' ')); } else { (globalThis.__ocLogs = globalThis.__ocLogs || []).push('console.warn ' + Array.prototype.join.call(arguments, ' ')); } },
        error: function () { var m = Array.prototype.join.call(arguments, ' '); var k = globalThis.__ocLogSink; if (k) { k('error ' + m); } if (typeof __ocStderr === 'function') { __ocStderr(m); } (globalThis.__ocLogs = globalThis.__ocLogs || []).push('console.error ' + m); },
    };
    globalThis.__ocInstallLogSink = function (fn) { globalThis.__ocLogSink = fn; };
    }
    if (typeof globalThis.navigator.userAgent !== 'string') {
        globalThis.navigator.userAgent = 'opencat';
    }
    if (typeof globalThis.structuredClone !== 'function') {
        globalThis.structuredClone = function (value, options) {
            var seen = new Map();
            var taCtors = [
                [Int8Array, 'getInt8'], [Uint8Array, 'getUint8'], [Uint8ClampedArray, 'getUint8'],
                [Int16Array, 'getInt16'], [Uint16Array, 'getUint16'],
                [Int32Array, 'getInt32'], [Uint32Array, 'getUint32'],
                [Float32Array, 'getFloat32'], [Float64Array, 'getFloat64'],
                [BigInt64Array, 'getBigInt64'], [BigUint64Array, 'getBigUint64'],
            ];
            function clone(v) {
                if (v === null || typeof v !== 'object') {
                    if (typeof v === 'function' || typeof v === 'symbol') {
                        throw new globalThis.DOMException
                            ? new globalThis.DOMException('value could not be cloned', 'DataCloneError')
                            : new Error('structuredClone: value could not be cloned');
                    }
                    return v;
                }
                if (seen.has(v)) return seen.get(v);
                if (v instanceof Date) { var d = new Date(v.getTime()); seen.set(v, d); return d; }
                if (v instanceof RegExp) { var r = new RegExp(v.source, v.flags); r.lastIndex = v.lastIndex; seen.set(v, r); return r; }
                if (v instanceof ArrayBuffer) { var ab = v.slice(0); seen.set(v, ab); return ab; }
                for (var ti = 0; ti < taCtors.length; ti++) {
                    if (v instanceof taCtors[ti][0]) {
                        var cp = new taCtors[ti][0](v.length);
                        cp.set(v);
                        seen.set(v, cp);
                        return cp;
                    }
                }
                if (typeof Map !== 'undefined' && v instanceof Map) {
                    var m = new Map();
                    seen.set(v, m);
                    v.forEach(function (mv, k) { m.set(clone(k), clone(mv)); });
                    return m;
                }
                if (typeof Set !== 'undefined' && v instanceof Set) {
                    var st = new Set();
                    seen.set(v, st);
                    v.forEach(function (sv) { st.add(clone(sv)); });
                    return st;
                }
                if (Array.isArray(v)) {
                    var arr = new Array(v.length);
                    seen.set(v, arr);
                    for (var i = 0; i < v.length; i++) {
                        if (i in v) arr[i] = clone(v[i]);
                    }
                    return arr;
                }
                var o = {};
                seen.set(v, o);
                for (var k2 in v) {
                    if (Object.prototype.hasOwnProperty.call(v, k2)) o[k2] = clone(v[k2]);
                }
                return o;
            }
            return clone(value);
        };
    }
    if (typeof globalThis.URL !== 'function' || globalThis.URL === null) {
        globalThis.URL = function URL(url, base) {
            var s = String(url == null ? '' : url);
            var m = /^[a-zA-Z][a-zA-Z0-9+.-]*:/.exec(s);
            if (m) {
                this.protocol = m[0];
                this.href = s;
            } else {
                var b = '';
                if (base !== undefined && base !== null) b = String(base);
                else if (globalThis.location && globalThis.location.href) b = String(globalThis.location.href);
                var dir = b;
                var q = dir.search(/[?#]/);
                if (q >= 0) dir = dir.slice(0, q);
                dir = dir.slice(0, dir.lastIndexOf('/') + 1);
                var href = dir + s;
                var parts = href.split('/');
                var out = [];
                for (var i = 0; i < parts.length; i++) {
                    if (parts[i] === '.') continue;
                    if (parts[i] === '..' && out.length && out[out.length - 1] !== '..') { out.pop(); continue; }
                    out.push(parts[i]);
                }
                href = out.join('/');
                m = /^[a-zA-Z][a-zA-Z0-9+.-]*:/.exec(href);
                this.protocol = m ? m[0] : '';
                this.href = href;
            }
            this.pathname = this.href.slice(this.protocol.length);
        };
        globalThis.URL.prototype.toString = function () { return this.href; };
        globalThis.URL.createObjectURL = function () { return 'blob:opencat'; };
        globalThis.URL.revokeObjectURL = function () {};
    }
    if (typeof globalThis.location !== 'object' || globalThis.location === null) {
        globalThis.location = {
            href: '', protocol: '', host: '', hostname: '', port: '',
            pathname: '', search: '', hash: '', origin: '',
            reload: function () {}, replace: function () {}, assign: function () {},
            toString: function () { return this.href; },
        };
    }
    if (typeof globalThis.CustomEvent !== 'function') {
        globalThis.CustomEvent = function CustomEvent(type, params) {
            this.type = String(type);
            this.detail = params && params.detail !== undefined ? params.detail : null;
        };
    }
    if (typeof globalThis.Event !== 'function') {
        globalThis.Event = function Event(type) {
            this.type = String(type);
        };
    }
    if (typeof globalThis.URLSearchParams !== 'function') {
        globalThis.URLSearchParams = function URLSearchParams(init) {
            this._p = [];
            var str = '';
            if (typeof init === 'string') {
                str = init;
            } else if (init && typeof init === 'object') {
                if (typeof init.forEach === 'function') {
                    init.forEach(function (v, k) { this.append(k, v); }, this);
                } else {
                    for (var kk in init) {
                        if (Object.prototype.hasOwnProperty.call(init, kk)) this.append(kk, init[kk]);
                    }
                }
            } else if (init !== undefined && init !== null) {
                str = String(init);
            }
            if (str) {
                var parts = str.charAt(0) === '?' ? str.slice(1).split('&') : str.split('&');
                for (var i = 0; i < parts.length; i++) {
                    if (!parts[i]) continue;
                    var eq = parts[i].indexOf('=');
                    var name = eq < 0 ? parts[i] : parts[i].slice(0, eq);
                    var value = eq < 0 ? '' : parts[i].slice(eq + 1);
                    var swap = function (s) {
                        try { return decodeURIComponent(String(s).replace(/\+/g, ' ')); } catch (e) { return String(s); }
                    };
                    this._p.push([swap(name), swap(value)]);
                }
            }
        };
        globalThis.URLSearchParams.prototype.append = function (name, value) {
            this._p.push([String(name), String(value)]);
        };
        globalThis.URLSearchParams.prototype.get = function (name) {
            for (var i = 0; i < this._p.length; i++) {
                if (this._p[i][0] === String(name)) return this._p[i][1];
            }
            return null;
        };
        globalThis.URLSearchParams.prototype.getAll = function (name) {
            var out = [];
            for (var i = 0; i < this._p.length; i++) {
                if (this._p[i][0] === String(name)) out.push(this._p[i][1]);
            }
            return out;
        };
        globalThis.URLSearchParams.prototype.has = function (name) {
            return this.get(name) !== null;
        };
        globalThis.URLSearchParams.prototype.set = function (name, value) {
            var hit = false;
            for (var i = 0; i < this._p.length; i++) {
                if (this._p[i][0] === String(name)) {
                    if (!hit) { this._p[i][1] = String(value); hit = true; }
                    else this._p.splice(i--, 1);
                }
            }
            if (!hit) this._p.push([String(name), String(value)]);
        };
        globalThis.URLSearchParams.prototype.delete = function (name) {
            for (var i = this._p.length - 1; i >= 0; i--) {
                if (this._p[i][0] === String(name)) this._p.splice(i, 1);
            }
        };
        globalThis.URLSearchParams.prototype.forEach = function (fn, thisArg) {
            for (var i = 0; i < this._p.length; i++) fn.call(thisArg, this._p[i][1], this._p[i][0], this);
        };
        globalThis.URLSearchParams.prototype.entries = function () {
            var p = this._p.slice();
            var i = 0;
            return { next: function () { return i < p.length ? { done: false, value: p[i++].slice() } : { done: true, value: undefined }; } };
        };
        globalThis.URLSearchParams.prototype.keys = function () {
            var p = this._p.slice();
            var i = 0;
            return { next: function () { return i < p.length ? { done: false, value: p[i++][0] } : { done: true, value: undefined }; } };
        };
        globalThis.URLSearchParams.prototype.values = function () {
            var p = this._p.slice();
            var i = 0;
            return { next: function () { return i < p.length ? { done: false, value: p[i++][1] } : { done: true, value: undefined }; } };
        };
        globalThis.URLSearchParams.prototype.toString = function () {
            var esc = function (s) { return encodeURIComponent(String(s)).replace(/%20/g, '+'); };
            var out = [];
            for (var i = 0; i < this._p.length; i++) out.push(esc(this._p[i][0]) + '=' + esc(this._p[i][1]));
            return out.join('&');
        };
    }
})();
