(function () {
    'use strict';
    if (globalThis.__ocShared) return;

    var vocab = globalThis.__ocVocab;
    if (!vocab) throw new Error('protocol-vocab.generated.js must load before shared_api.js');

    var attr = vocab.attr;

    var protocolField = Object.freeze({
        START: 'data_start',
        DURATION: 'data_duration',
    });

    function serializeVideo(el, payload, out) {
        var attrs = el && el.__attrs ? el.__attrs : {};
        var mediaStart = attrs[attr.MEDIA_START] !== undefined
            ? parseFloat(attrs[attr.MEDIA_START])
            : payload[attr.MEDIA_START];
        if (typeof mediaStart === 'number' && !isNaN(mediaStart)) out[attr.MEDIA_START] = mediaStart;
        if (payload[attr.COLOR_MATRIX] !== undefined && payload[attr.COLOR_MATRIX] !== null) {
            out[attr.COLOR_MATRIX] = payload[attr.COLOR_MATRIX];
        }
        if (payload[attr.HIDE_AFTER_END] !== undefined && payload[attr.HIDE_AFTER_END] !== null) {
            out[attr.HIDE_AFTER_END] = payload[attr.HIDE_AFTER_END];
        }
        var volume = attrs[attr.VOLUME] !== undefined
            ? parseFloat(attrs[attr.VOLUME])
            : payload[attr.VOLUME];
        if (typeof volume === 'number' && !isNaN(volume)) out[attr.VOLUME] = volume;
    }

    function installTimelinesRegistry(windowObject) {
        if (!windowObject || typeof windowObject !== 'object') return;
        windowObject.__timelines = windowObject.__timelines || {};
    }

    function createEventTarget(host) {
        var listeners = {};
        return {
            addEventListener: function (type, fn) {
                if (typeof fn !== 'function') return;
                (listeners[String(type)] = listeners[String(type)] || []).push(fn);
            },
            removeEventListener: function (type, fn) {
                var a = listeners[String(type)];
                if (a) {
                    var i = a.indexOf(fn);
                    if (i >= 0) a.splice(i, 1);
                }
            },
            dispatchEvent: function (ev) {
                var a = ev && listeners[ev.type];
                if (a) {
                    a.slice().forEach(function (fn) {
                        try {
                            fn.call(host, ev);
                        } catch (e) {
                            try {
                                (globalThis.__ocLogs = globalThis.__ocLogs || []).push(
                                    'event handler ' + ev.type + ' threw: ' + (e && e.stack || e)
                                );
                            } catch (e2) { /* 日志通道也不可用时放弃 */ }
                        }
                    });
                }
                return true;
            },
        };
    }

    function plainStyle() {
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

    function siblingAfter(node) {
        var p = node.parentNode;
        if (!p) return null;
        var i = p.childNodes.indexOf(node);
        return i >= 0 && i + 1 < p.childNodes.length ? p.childNodes[i + 1] : null;
    }

    function siblingBefore(node) {
        var p = node.parentNode;
        if (!p) return null;
        var i = p.childNodes.indexOf(node);
        return i > 0 ? p.childNodes[i - 1] : null;
    }

    function makeEncoder(table, label) {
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
        Encoder.prototype.u16 = function (v) {
            this.dv.setUint16(this.pos, v, true);
            this.pos += 2;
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
        Encoder.prototype.u64 = function (v) {
            this.dv.setUint32(this.pos, v >>> 0, true);
            this.dv.setUint32(this.pos + 4, Math.floor(v / 4294967296) >>> 0, true);
            this.pos += 8;
            return this;
        };
        Encoder.prototype.f32 = function (v) {
            this.dv.setFloat32(this.pos, v, true);
            this.pos += 4;
            return this;
        };
        Encoder.prototype.done = function (opcode) {
            var len = table[opcode];
            if (len !== undefined && len >= 0 && this.pos - 1 !== len) {
                throw new Error(
                    label + ' stream: opcode ' + opcode + ' payload drift (table ' + len + ', wrote ' + (this.pos - 1) + ')'
                );
            }
            this.bytes[0] = opcode;
            return this.bytes.subarray(0, this.pos);
        };
        return Encoder;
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

    function typedBytes(data) {
        if (data && data.buffer instanceof ArrayBuffer) {
            return new Uint8Array(data.buffer, data.byteOffset || 0, data.byteLength);
        }
        if (data instanceof ArrayBuffer) return new Uint8Array(data);
        return null;
    }

    function internBytes(targetId, bytes) {
        if (typeof __opencatGLIntern === 'function') {
            if (!(bytes instanceof Uint8Array)) {
                throw new Error('intern: non-U8 ' + (bytes && bytes.constructor ? bytes.constructor.name : typeof bytes));
            }
            return __opencatGLIntern(targetId, bytes);
        }
        return __gl_stream_intern(targetId, Array.prototype.slice.call(bytes));
    }

    function pngDataUrl(bytes, len) {
        var binary = '';
        var chunk = bytes.subarray(0, len);
        for (var i = 0; i < chunk.length; i += 0x8000) {
            binary += String.fromCharCode.apply(null, chunk.subarray(i, i + 0x8000));
        }
        return 'data:image/png;base64,' + btoa(binary);
    }

    globalThis.__ocShared = {
        attr: attr,
        protocolField: protocolField,
        createEventTarget: createEventTarget,
        plainStyle: plainStyle,
        siblingAfter: siblingAfter,
        siblingBefore: siblingBefore,
        makeEncoder: makeEncoder,
        utf8: utf8,
        typedBytes: typedBytes,
        internBytes: internBytes,
        pngDataUrl: pngDataUrl,
        isProtocolAttr: function (name) {
            return name === attr.START || name === attr.DURATION;
        },
        readSeedProtocol: function (payload) {
            if (!payload) return payload;
            if (payload[protocolField.START] === undefined && payload[attr.START] !== undefined) {
                var start = parseFloat(payload[attr.START]);
                if (isFinite(start)) payload[protocolField.START] = start;
            }
            if (payload[protocolField.DURATION] === undefined && payload[attr.DURATION] !== undefined) {
                var duration = parseFloat(payload[attr.DURATION]);
                if (isFinite(duration)) payload[protocolField.DURATION] = duration;
            }
            return payload;
        },
        readElementAttr: function (name, value) {
            if (name === attr.START) return { [protocolField.START]: parseFloat(value) };
            if (name === attr.DURATION) return { [protocolField.DURATION]: parseFloat(value) };
            return null;
        },
        getElementAttr: function (payload, name) {
            if (name === attr.START) {
                return payload[protocolField.START] === undefined
                    ? null
                    : String(payload[protocolField.START]);
            }
            if (name === attr.DURATION) {
                return payload[protocolField.DURATION] === undefined
                    ? null
                    : String(payload[protocolField.DURATION]);
            }
            return undefined;
        },
        writeSerializeAttrs: function (payload, out) {
            if (payload[protocolField.START] !== undefined && payload[protocolField.START] !== null) {
                out[attr.START] = payload[protocolField.START];
            }
            if (payload[protocolField.DURATION] !== undefined && payload[protocolField.DURATION] !== null) {
                out[attr.DURATION] = payload[protocolField.DURATION];
            }
        },
        serializeVideo: serializeVideo,
        installTimelinesRegistry: installTimelinesRegistry,
    };
})();
