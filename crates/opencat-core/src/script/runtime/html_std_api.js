(function () {
    'use strict';
    if (globalThis.__ocHtmlStd) return;
    globalThis.__ocHtmlChannel = true;

    if (!globalThis.__ocHyperframes) {
        throw new Error('hyperframes_api.js must load before html_std_api.js');
    }
    var extension = globalThis.__ocHyperframes;
    globalThis.__ocHtmlStd = {
        extension: extension,
        nodes: nodes,
        setSeed: function (value) { seed = value; },
        getSeed: function () { return seed; },
        setRootFace: function (value) { rootFace = value; },
        getRootFace: function () { return rootFace; },
        hasStore: function () { return hasStore; },
        isSeekStarted: function () { return seekStarted; },
        beginSeek: function () { seekStarted = true; },
        nextSynthId: function () { return synthSeq++; },
        offscreenById: htmlOffscreenById,
    };

    var nodes = Object.create(null); // id → element face
    var htmlOffscreenById = Object.create(null);
    var rootFace = null;
    var synthSeq = 0;
    var seed = null;
    var hasStore = typeof __write_style_value === 'function';
    var seekStarted = false;
    if (hasStore && typeof __persist_frame_state === 'function') {
        __persist_frame_state();
    }

    var VENDOR_KEY_ALIAS = { webkitClipPath: 'clipPath' };
    function styleKey(name) {
        var k = globalThis.__ocStyleKey(name);
        return VENDOR_KEY_ALIAS[k] || k;
    }

    var FLAT_COLOR = /^#([0-9a-fA-F]{3,8})$|^rgba?\(|^hsla?\(|^[a-zA-Z]+$/;
    function writeStyle(id, key, value) {
        if (!hasStore || !id) return;
        var k = styleKey(key);
        var v = value;
        if (!seekStarted && k === 'opacity' && globalThis.__ocOpSnap && globalThis.__ocOpSnap[id] !== undefined) {
            (globalThis.__ocOpStale || (globalThis.__ocOpStale = {}))[id] = true;
        }
        if (k === 'border') {
            var str = String(v);
            var w = /(\d+(?:\.\d+)?)px/.exec(str);
            var c = str.replace(/\d+(?:\.\d+)?px/g, '').replace(/solid|dashed|dotted|none/g, '').trim();
            if (w) __write_style_value(id, 'borderWidth', w[1]);
            if (c && FLAT_COLOR.test(c)) __write_style_value(id, 'borderColor', c);
            return;
        }
        __write_style_value(id, k, v);
    }

    function readStyle(id, key) {
        if (!hasStore || !id) return '';
        var v = __read_style_value(id, styleKey(key));
        return v === null || v === undefined ? '' : v;
    }

    function makeStyleProxy(el) {
        function id() { return el.__payload.id; }
        function custom(name) { return String(name).indexOf('--') === 0; }
        function bakeCustom(name, value) {
            if (seekStarted) return;
            if (value === undefined) delete el.__customBase[name];
            else el.__customBase[name] = value;
        }
        return new Proxy({}, {
            get(_t, prop) {
                if (typeof prop !== 'string') return undefined;
                if (prop === 'setProperty') {
                    return function (name, value) {
                        if (custom(name)) {
                            el.__styleBag[String(name)] = String(value);
                            bakeCustom(String(name), String(value));
                        }
                        svgStyleWrite(el, name, value);
                        writeStyle(id(), name, value);
                    };
                }
                if (prop === 'getPropertyValue') {
                    return function (name) {
                        if (custom(name) && el.__styleBag[String(name)] !== undefined) {
                            return el.__styleBag[String(name)];
                        }
                        return String(readStyle(id(), name));
                    };
                }
                if (prop === 'removeProperty') {
                    return function (name) {
                        var n = String(name);
                        delete el.__styleBag[n];
                        if (custom(n)) bakeCustom(n, undefined);
                        else if (id()) writeStyle(id(), n, '');
                        return '';
                    };
                }
                if (prop === 'cssText') {
                    return function () {
                        var inline = el.__payload.style || '';
                        var dyn = Object.keys(el.__styleBag).map(function (k) {
                            return k + ': ' + el.__styleBag[k];
                        });
                        return dyn.length ? inline + '; ' + dyn.join('; ') : inline;
                    };
                }
                var v = readStyle(id(), prop);
                if (v === '' && el.__styleBag[prop] !== undefined) v = el.__styleBag[prop];
                if (v === '' && el.__svgNode) v = svgComputedValue(el, prop);
                return typeof v === 'number' ? String(v) : v;
            },
            set(_t, prop, value) {
                if (typeof prop !== 'string') return false;
                if (prop === 'cssText') {
                    el.__payload.style = String(value);
                    el.__styleBag = Object.create(null);
                    el.__customBase = Object.create(null);
                    String(value).split(';').forEach(function (decl) {
                        var i = decl.indexOf(':');
                        if (i < 0) return;
                        var name = decl.slice(0, i).trim();
                        if (!name) return;
                        if (custom(name)) {
                            el.__styleBag[name] = decl.slice(i + 1).trim();
                            bakeCustom(name, decl.slice(i + 1).trim());
                        }
                        writeStyle(id(), name, decl.slice(i + 1).trim());
                    });
                    return true;
                }
                if (prop === 'innerText' || prop === 'textContent') {
                    el.textContent = value;
                    return true;
                }
                el.__styleBag[prop] = value;
                svgStyleWrite(el, prop, value);
                writeStyle(id(), prop, value);
                return true;
            },
            has(_t, prop) { return globalThis.__ocStyleHas(prop); },
        });
    }

    function splitTopCommas(s) {
        var parts = [];
        var depth = 0;
        var start = 0;
        for (var i = 0; i < s.length; i++) {
            var ch = s[i];
            if (ch === '(' || ch === '[') depth++;
            else if (ch === ')' || ch === ']') depth--;
            else if (ch === ',' && depth === 0) {
                parts.push(s.slice(start, i));
                start = i + 1;
            }
        }
        parts.push(s.slice(start));
        return parts;
    }
    function parseSelector(sel) {
        var s = String(sel == null ? '' : sel).trim();
        if (!s) return null;
        var seqs = splitTopCommas(s).map(function (part) { return part.trim(); }).filter(Boolean);
        var out = [];
        for (var g = 0; g < seqs.length; g++) {
            var seq = parseCompoundSeq(seqs[g]);
            if (!seq) return null;
            out.push(seq);
        }
        return out.length ? out : null;
    }

    function parseCompoundSeq(input) {
        var s = input;
        var i = 0;
        var seq = [];
        var pendingComb = null;
        function readCompound() {
            var parts = [];
            var m = /^[a-zA-Z][\w-]*/.exec(s.slice(i));
            if (m) { parts.push({ kind: 'tag', name: m[0].toLowerCase() }); i += m[0].length; }
            for (;;) {
                var ch = s[i];
                if (ch === '*') {
                    parts.push({ kind: 'tag', name: '*' });
                    i += 1;
                } else if (ch === '#') {
                    m = /^([\w-]+)/.exec(s.slice(i + 1));
                    if (!m) return null;
                    parts.push({ kind: 'id', name: m[1] }); i += 1 + m[0].length;
                } else if (ch === '.') {
                    m = /^([\w-]+)/.exec(s.slice(i + 1));
                    if (!m) return null;
                    parts.push({ kind: 'class', name: m[1] }); i += 1 + m[0].length;
                } else if (ch === '[') {
                    var close = s.indexOf(']', i);
                    if (close < 0) return null;
                    var am = /^([\w:.-]+)\s*(?:([~|^$*]?=)\s*([\s\S]*?))?$/
                        .exec(s.slice(i + 1, close).trim());
                    if (!am) return null;
                    var raw = am[3] === undefined ? '' : am[3];
                    var ci = false;
                    var fm = /\s+([iIsS])$/.exec(raw);
                    if (fm) { ci = fm[1].toLowerCase() === 'i'; raw = raw.slice(0, fm.index); }
                    var attrVal = raw.trim().replace(/^["']|["']$/g, '');
                    parts.push(am[2]
                        ? { kind: 'attr', name: am[1].toLowerCase(), op: am[2], value: attrVal, ci: ci }
                        : { kind: 'attr', name: am[1].toLowerCase(), op: null, value: null });
                    i = close + 1;
                } else if (ch === ':') {
                    if (s[i + 1] === ':') return null;
                    var pm = /^[a-zA-Z-]+/.exec(s.slice(i + 1));
                    if (!pm) return null;
                    i += 1 + pm[0].length;
                    var parg = null;
                    if (s[i] === '(') {
                        var pclose = s.indexOf(')', i);
                        if (pclose < 0) return null;
                        parg = s.slice(i + 1, pclose).trim();
                        i = pclose + 1;
                    }
                    parts.push({ kind: 'pseudo', name: pm[0].toLowerCase(), arg: parg });
                } else break;
            }
            return parts.length ? parts : null;
        }
        for (;;) {
            while (i < s.length && /\s/.test(s[i])) i++;
            if (i >= s.length) break;
            var parts = readCompound();
            if (!parts) return null;
            var comb = pendingComb || ' ';
            pendingComb = null;
            seq.push({ parts: parts, comb: comb });
            var j = i;
            while (j < s.length && /\s/.test(s[j])) j++;
            if (j >= s.length) break;
            if (s[j] === '>') { pendingComb = '>'; i = j + 1; }
            else if (s[j] === '+') { pendingComb = '+'; i = j + 1; }
            else if (s[j] === '~') { pendingComb = '~'; i = j + 1; }
            else if (j > i) { pendingComb = ' '; i = j; }
            else return null;
        }
        return seq.length ? seq : null;
    }

    function elTag(el) {
        var p = el.__payload || {};
        var t = String(p.uaTag || p.type || 'div').toLowerCase();
        if (el.__svgNode) return t;
        if (p.uaTag) return t;
        if (t === 'text') return 'span';
        if (t === 'image') return 'img';
        if (t === 'div' && el.__payload.uaTag) return String(el.__payload.uaTag).toLowerCase();
        return t;
    }

    function elClasses(el) {
        var cls = el.__payload.className || '';
        return cls ? cls.split(/\s+/) : [];
    }

    function childTagOf(el) {
        if (!el || el.nodeType !== 1) return '';
        if (el.__payload) return elTag(el);
        return String(el.tagName || el.nodeName || '').toLowerCase();
    }

    function collectSelectOptions(select) {
        var out = [];
        var walk = function (el) {
            var kids = el.__kids || [];
            for (var i = 0; i < kids.length; i++) {
                var k = kids[i];
                if (k.nodeType !== 1) continue;
                var t = childTagOf(k);
                if (t === 'option') out.push(k);
                else if (t === 'optgroup') walk(k);
            }
        };
        walk(select);
        return out;
    }

    if (typeof globalThis.Option !== 'function') {
        globalThis.Option = function (text, value) {
            var attr = '';
            if (value !== null && value !== undefined) {
                attr = ' value="' + String(value).replace(/&/g, '&amp;').replace(/"/g, '&quot;') + '"';
            }
            var body = '';
            if (text !== null && text !== undefined) {
                body = String(text).replace(/&/g, '&amp;').replace(/</g, '&lt;');
            }
            var nodes2 = parseFragment('<option' + attr + '>' + body + '</option>');
            for (var fi = 0; fi < nodes2.length; fi++) {
                if (nodes2[fi].nodeType === 1) return materializeFragmentNode(nodes2[fi], null);
            }
            return materializeFragmentNode(nodes2[0], null);
        };
    }

    function attrMatches(actual, op, value, ci) {
        var a = ci ? String(actual).toLowerCase() : String(actual);
        var b = ci ? String(value).toLowerCase() : String(value);
        if (op === '=') return a === b;
        if (op === '~=') return a.split(/\s+/).indexOf(b) >= 0;
        if (op === '|=') return a === b || a.indexOf(b + '-') === 0;
        if (op === '^=') return a.indexOf(b) === 0;
        if (op === '$=') return b.length <= a.length && a.slice(a.length - b.length) === b;
        if (op === '*=') return a.indexOf(b) >= 0;
        return false;
    }

    function parseNth(arg) {
        var s = String(arg == null ? '' : arg).trim().toLowerCase();
        if (s === 'odd') return { a: 2, b: 1 };
        if (s === 'even') return { a: 2, b: 0 };
        if (!s) return null;
        var m = /^([+-]?\d*)n([+-]\s*\d+)?$/.exec(s.replace(/\s+/g, ''));
        if (m) {
            var a = m[1] === '' || m[1] === '+' ? 1 : m[1] === '-' ? -1 : parseInt(m[1], 10);
            var b = m[2] ? parseInt(m[2].replace(/\s+/g, ''), 10) : 0;
            return { a: a, b: b };
        }
        if (/^[+-]?\d+$/.test(s)) return { a: 0, b: parseInt(s, 10) };
        return null;
    }
    function elementIndex(el) {
        var sibs = elementSiblings(el);
        return sibs.indexOf(el);
    }
    function nthHits(pos, f) {
        if (f.a === 0) return pos === f.b;
        var d = pos - f.b;
        return d % f.a === 0 && d / f.a >= 0;
    }
    function pseudoMatches(el, name, arg) {
        var at = elementIndex(el);
        var sibs = elementSiblings(el);
        if (name === 'first-child') return at === 0;
        if (name === 'last-child') return at === sibs.length - 1;
        if (name === 'only-child') return sibs.length === 1;
        if (name === 'nth-child') {
            var f = parseNth(arg);
            return !!f && nthHits(at + 1, f);
        }
        if (name === 'nth-last-child') {
            var fl = parseNth(arg);
            return !!fl && nthHits(sibs.length - at, fl);
        }
        if (name === 'first-of-type') {
            var tag0 = elTag(el);
            for (var i0 = 0; i0 < sibs.length; i0++) if (elTag(sibs[i0]) === tag0) return sibs[i0] === el;
            return false;
        }
        if (name === 'last-of-type') {
            var tag1 = elTag(el);
            for (var i1 = sibs.length - 1; i1 >= 0; i1--) if (elTag(sibs[i1]) === tag1) return sibs[i1] === el;
            return false;
        }
        if (name === 'only-of-type') {
            var tag2 = elTag(el);
            var c = 0;
            for (var i2 = 0; i2 < sibs.length; i2++) if (elTag(sibs[i2]) === tag2) c++;
            return c === 1;
        }
        if (name === 'nth-of-type') {
            var tag3 = elTag(el);
            var pos1 = 0;
            for (var i3 = 0; i3 <= at; i3++) if (elTag(sibs[i3]) === tag3) pos1++;
            var f1 = parseNth(arg);
            return !!f1 && nthHits(pos1, f1);
        }
        if (name === 'nth-last-of-type') {
            var tag4 = elTag(el);
            var pos2 = 0;
            for (var i4 = sibs.length - 1; i4 >= at; i4--) if (elTag(sibs[i4]) === tag4) pos2++;
            var f2 = parseNth(arg);
            return !!f2 && nthHits(pos2, f2);
        }
        if (name === 'empty') {
            var kids = ocKids(el);
            for (var ie = 0; ie < kids.length; ie++) {
                if (kids[ie].nodeType === 1 || kids[ie].nodeType === 3) return false;
            }
            var own = String(el.__payload.text || '');
            return !own;
        }
        if (name === 'root') return el === rootFace;
        if (name === 'scope') return el === (scopeFace || rootFace);
        if (name === 'not') {
            var inner = parseSelector(arg);
            if (!inner) return false;
            for (var i5 = 0; i5 < inner.length; i5++) {
                if (seqMatches(el, inner[i5])) return false;
            }
            return true;
        }
        if (name === 'is' || name === 'where') {
            var inner2 = parseSelector(arg);
            if (!inner2) return false;
            for (var i6 = 0; i6 < inner2.length; i6++) {
                if (seqMatches(el, inner2[i6])) return true;
            }
            return false;
        }
        if (name === 'has') {
            var lead = ' ';
            var argBody = String(arg == null ? '' : arg).trim();
            var lm = /^[>+~]\s*/.exec(argBody);
            if (lm) { lead = lm[0].charAt(0); argBody = argBody.slice(lm[0].length); }
            var inner3 = parseSelector(argBody);
            if (!inner3) return false;
            var prevScope3 = scopeFace;
            scopeFace = el;
            try {
                for (var i7 = 0; i7 < inner3.length; i7++) {
                    var rel = absolutizeRelative(el, inner3[i7], lead);
                    var body = walkAll(el, []);
                    if (lead === '+' || lead === '~') {
                        var sibs7 = elementSiblings(el);
                        var at7 = sibs7.indexOf(el);
                        if (at7 >= 0) body = body.concat(sibs7.slice(at7 + 1));
                    }
                    for (var i8 = 0; i8 < body.length; i8++) {
                        if (hasSeqFrom(rel, rel.length - 1, body[i8])) return true;
                    }
                }
            } finally {
                scopeFace = prevScope3;
            }
            return false;
        }
        return false;
    }
    var scopeFace = null;
    function absolutizeRelative(anchor, seq, leadComb) {
        var out = seq.slice();
        out[0] = { parts: out[0].parts, comb: leadComb };
        out.unshift({ parts: [{ kind: 'pseudo', name: 'scope', arg: null }], comb: ' ' });
        return out;
    }
    function hasSeqFrom(seq, idx, at) {
        if (!compoundMatches(at, seq[idx].parts)) return false;
        if (idx === 0) return true;
        var comb = seq[idx].comb;
        if (comb === '>') {
            var par = at.parentNode;
            return !!(par && par.nodeType === 1 && hasSeqFrom(seq, idx - 1, par));
        }
        if (comb === ' ') {
            var cur = at.parentNode;
            while (cur && cur.nodeType === 1) {
                if (hasSeqFrom(seq, idx - 1, cur)) return true;
                cur = cur.parentNode;
            }
            return false;
        }
        if (comb === '+' || comb === '~') {
            var sibs = elementSiblings(at);
            var at2 = sibs.indexOf(at);
            for (var k = at2 - 1; k >= 0; k--) {
                if (hasSeqFrom(seq, idx - 1, sibs[k])) return true;
                if (comb === '+') break;
            }
            return false;
        }
        return false;
    }

    function compoundMatches(el, parts) {
        for (var i = 0; i < parts.length; i++) {
            var p = parts[i];
            if (p.kind === 'tag') {
                if (p.name !== '*' && elTag(el) !== p.name) {
                    if (!((p.name === 'html' || p.name === 'body') && el === rootFace)) return false;
                }
            } else if (p.kind === 'id') {
                if (el.id !== p.name) return false;
            } else if (p.kind === 'class') {
                if (elClasses(el).indexOf(p.name) < 0) return false;
            } else if (p.kind === 'attr') {
                var v = el.getAttribute(p.name);
                if (p.op === null || p.op === undefined) { if (v === null) return false; }
                else if (v === null || !attrMatches(v, p.op, p.value, p.ci)) return false;
            } else if (p.kind === 'pseudo') {
                if (!pseudoMatches(el, p.name, p.arg)) return false;
            }
        }
        return true;
    }

    function seqMatches(el, seq) {
        var idx = seq.length - 1;
        if (!compoundMatches(el, seq[idx].parts)) return false;
        var cur = el;
        while (idx > 0) {
            idx--;
            var comb = seq[idx + 1].comb;
            if (comb === '>') {
                cur = cur.parentNode;
                if (!cur || cur.nodeType !== 1 || !compoundMatches(cur, seq[idx].parts)) return false;
            } else if (comb === ' ') {
                var found = false;
                cur = cur.parentNode;
                while (cur && cur.nodeType === 1) {
                    if (compoundMatches(cur, seq[idx].parts)) { found = true; break; }
                    cur = cur.parentNode;
                }
                if (!found) return false;
            } else if (comb === '+' || comb === '~') {
                var sibs = elementSiblings(cur);
                var at = sibs.indexOf(cur);
                var hit = false;
                for (var k = at - 1; k >= 0; k--) {
                    if (compoundMatches(sibs[k], seq[idx].parts)) { hit = true; break; }
                    if (comb === '+') break;
                }
                if (!hit) return false;
                cur = sibs[k];
            } else return false;
        }
        return true;
    }

    function matchesSelector(el, parsed) {
        for (var i = 0; i < parsed.length; i++) {
            if (seqMatches(el, parsed[i])) return true;
        }
        return false;
    }
    function matchesSelectorScoped(el, parsed, scope) {
        var prev = scopeFace;
        scopeFace = scope || el;
        try {
            return matchesSelector(el, parsed);
        } finally {
            scopeFace = prev;
        }
    }

    function ocKids(el) {
        if (!el) return [];
        if (el.__svgKids !== undefined) return el.__svgKids;
        return el.__kids || [];
    }

    function walkAll(el, out) {
        var kids = el.__kids || [];
        for (var i = 0; i < kids.length; i++) {
            if (kids[i].nodeType !== 1) continue; // 文本节点不进选择器树
            out.push(kids[i]);
            walkAll(kids[i], out);
        }
        var sk = el.__svgKids;
        if (sk) {
            for (i = 0; i < sk.length; i++) {
                if (sk[i].nodeType !== 1) continue;
                out.push(sk[i]);
                walkAll(sk[i], out);
            }
        }
        return out;
    }

    function elementSiblings(el) {
        var parent = el.parentNode;
        if (!parent) return [];
        return ocKids(parent).filter(function (k) { return k.nodeType === 1; });
    }

    function queryAll(roots, sel) {
        var parsed = parseSelector(sel);
        if (!parsed) return [];
        var scope = roots.length === 1 && roots[0] && roots[0].nodeType === 1 ? roots[0] : null;
        var all = [];
        for (var i = 0; i < roots.length; i++) walkAll(roots[i], all);
        return all.filter(function (el) { return matchesSelectorScoped(el, parsed, scope); });
    }

    var ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: '\u00a0' };

    function decodeEntities(text) {
        return String(text).replace(/&(#x?[0-9a-fA-F]+|[a-zA-Z]+);/g, function (_, body) {
            if (body[0] === '#') {
                var code = body[1] === 'x' || body[1] === 'X'
                    ? parseInt(body.slice(2), 16) : parseInt(body.slice(1), 10);
                return isNaN(code) ? _ : String.fromCharCode(code);
            }
            return ENTITIES[body] !== undefined ? ENTITIES[body] : _;
        });
    }

    var VOID_TAGS = { br: 1, img: 1, hr: 1, input: 1, meta: 1, link: 1 };

    var FRAG_TAG_MAP = {
        img: 'image', image: 'image', video: 'video', audio: 'audio',
        canvas: 'canvas', svg: 'svg',
        timeline: 'timeline', tl: 'timeline', transition: 'transition',
        p: 'p', span: 'span', text: 'span',
        h1: 'p', h2: 'p', h3: 'p', h4: 'p', h5: 'p', h6: 'p',
        i: 'div', b: 'div', strong: 'div', em: 'div', u: 'div', small: 'div',
        label: 'div', section: 'div', header: 'div', footer: 'div', nav: 'div',
        main: 'div', article: 'div', aside: 'div', hr: 'div', br: 'div',
        ul: 'div', ol: 'div', li: 'div', dl: 'div', dt: 'div', dd: 'div',
        a: 'div', button: 'div', input: 'div', form: 'div', table: 'div',
    };
    function normalizeEngineTag(tag) {
        return FRAG_TAG_MAP[tag] || 'div';
    }

    function xmlEscape(s) {
        return String(s)
            .replace(/&/g, '&amp;')
            .replace(/</g, '&lt;')
            .replace(/>/g, '&gt;')
            .replace(/"/g, '&quot;');
    }

    function xmlSerialize(node) {
        var s = '<' + node.tag;
        for (var k in node.attrs) s += ' ' + k + '="' + xmlEscape(node.attrs[k] || '') + '"';
        if (!node.kids.length) return s + '/>';
        s += '>';
        node.kids.forEach(function (kid) {
            if (kid.text !== undefined) s += xmlEscape(kid.text);
            else s += xmlSerialize(kid);
        });
        return s + '</' + node.tag + '>';
    }

    function parseInlineXml(text) {
        var root = { tag: '#root', attrs: {}, kids: [] };
        var stack = [root];
        var s = String(text == null ? '' : text);
        var i = 0;
        while (i < s.length) {
            var lt = s.indexOf('<', i);
            if (lt < 0) lt = s.length;
            if (lt > i) {
                var txt = decodeEntities(s.slice(i, lt));
                if (txt.trim()) {
                    var top = stack[stack.length - 1];
                    top.kids.push({ tag: '#text', attrs: {}, kids: [], text: txt });
                }
            }
            if (lt >= s.length) break;
            i = lt;
            if (s.slice(i, i + 2) === '</') {
                var close = s.indexOf('>', i);
                if (close < 0) break;
                if (stack.length > 1) stack.pop();
                i = close + 1;
            } else {
                var close2 = s.indexOf('>', i);
                if (close2 < 0) break;
                var selfClose = s[close2 - 1] === '/';
                var inner = s.slice(i + 1, selfClose ? close2 - 1 : close2);
                var m = /^([^\s/>]+)[\s\S]*$/.exec(inner);
                if (!m) { i = close2 + 1; continue; }
                var attrs = {};
                var are = /([^\s=/>]+)\s*=\s*"([^"]*)"/g, am;
                while ((am = are.exec(inner))) attrs[am[1]] = decodeEntities(am[2]);
                var bareRest = inner.slice(m[1].length).replace(/([^\s=/>]+)\s*=\s*"[^"]*"/g, '');
                var bare = bareRest.split(/\s+/);
                for (var b = 0; b < bare.length; b++) {
                    if (bare[b] && !(bare[b] in attrs)) attrs[bare[b]] = '';
                }
                var node = { tag: m[1], attrs: attrs, kids: [] };
                stack[stack.length - 1].kids.push(node);
                if (!selfClose) stack.push(node);
                i = close2 + 1;
            }
        }
        return root;
    }

    function buildSvgQueryFace(node, parent) {
        var tag = String(node.tag).toLowerCase();
        var payload = {
            type: tag,
            uaTag: tag,
            id: node.attrs.id || nextSynthId(tag),
            className: node.attrs['class'] || '',
            style: node.attrs['style'] || '',
            __svgTag: String(node.tag),
        };
        var face = createElementFace(payload);
        face.__svgNode = node;
        face.__svgRoot = parent.__svgRoot || parent;
        if (node.attrs.id) nodes[payload.id] = face;
        for (var k in node.attrs) {
            if (k === 'class' || k === 'style' || k === 'id') continue;
            face.__attrs[k] = node.attrs[k];
        }
        face.parentNode = parent;
        face.__svgKids = [];
        for (var i = 0; i < node.kids.length; i++) {
            if (node.kids[i].tag === '#text') continue;
            face.__svgKids.push(buildSvgQueryFace(node.kids[i], face));
        }
        return face;
    }

    function attachSvgQueryFaces(el, inline) {
        if (!el.__svgViewBoxFace) {
            el.__svgViewBoxFace = true;
            Object.defineProperty(el, 'viewBox', {
                get: function () {
                    var raw = el.getAttribute('viewBox');
                    if (raw === null || raw === undefined) return null;
                    var parts = String(raw).trim().split(/[\s,]+/);
                    var b = {
                        x: Number(parts[0]) || 0,
                        y: Number(parts[1]) || 0,
                        width: Number(parts[2]) || 0,
                        height: Number(parts[3]) || 0,
                    };
                    return { baseVal: b, animVal: { x: b.x, y: b.y, width: b.width, height: b.height } };
                },
            });
        }
        if (!inline || typeof inline !== 'string' || el.__svgKids) return;
        var tree = parseInlineXml(inline);
        el.__svgXml = tree;
        el.__svgKids = [];
        var kids = tree.kids;
        if (kids.length === 1 && String(kids[0].tag).toLowerCase() === 'svg') {
            kids = kids[0].kids;
        }
        for (var i = 0; i < kids.length; i++) {
            if (kids[i].tag === '#text') continue;
            el.__svgKids.push(buildSvgQueryFace(kids[i], el));
        }
    }

    function createSvgElementFace(tag) {
        var tagStr = String(tag == null ? '' : tag) || 'svg';
        var lower = tagStr.toLowerCase();
        if (lower === 'svg') {
            var svgNode = { tag: 'svg', attrs: {}, kids: [] };
            var payload = {
                type: 'svg',
                uaTag: 'svg',
                id: nextSynthId('svg'),
                className: '',
                style: '',
                __svgTag: 'svg',
            };
            var el = createElementFace(payload);
            el.__svgXml = { tag: '#root', attrs: {}, kids: [svgNode] };
            el.__svgNode = svgNode;
            el.__svgRoot = el;
            el.__svgDirty = true;
            el.__svgKids = [];
            nodes[payload.id] = el;
            attachSvgQueryFaces(el, '');
            return el;
        }
        var xmlNode = { tag: tagStr, attrs: {}, kids: [] };
        var subPayload = {
            type: lower,
            uaTag: tagStr,
            id: nextSynthId(lower),
            className: '',
            style: '',
            __svgTag: tagStr,
        };
        var face = createElementFace(subPayload);
        face.__svgNode = xmlNode;
        face.__svgRoot = null;
        face.__svgKids = [];
        return face;
    }

    function svgWriteAttr(face, name, value) {
        if (!face.__svgNode) return;
        var attrs = face.__svgNode.attrs;
        var lower = name.toLowerCase();
        var key = name;
        for (var k in attrs) {
            if (k.toLowerCase() === lower) { key = k; break; }
        }
        if (value === null) delete attrs[key];
        else attrs[key] = value;
        var root = face.__svgRoot;
        if (!root || !root.__svgXml) return;
        root.__svgDirty = true;
        if (typeof __svg_set_markup === 'function' && root.__payload && root.__payload.id) {
            __svg_set_markup(root.__payload.id, svgInlineFromXml(root.__svgXml));
        }
    }

    function svgInlineFromXml(tree) {
        var s = '';
        tree.kids.forEach(function (kid) {
            s += kid.text !== undefined ? xmlEscape(kid.text) : xmlSerialize(kid);
        });
        return s;
    }

    function syncSvgRoot(root) {
        if (!root || !root.__svgXml) return;
        root.__svgDirty = true;
        if (typeof __svg_set_markup === 'function' && root.__payload && root.__payload.id) {
            __svg_set_markup(root.__payload.id, svgInlineFromXml(root.__svgXml));
        }
    }

    function svgRetargetRoot(face, root) {
        if (!face) return;
        face.__svgRoot = root;
        var kids = face.__svgKids;
        if (kids) {
            for (var i = 0; i < kids.length; i++) svgRetargetRoot(kids[i], root);
        }
    }

    function svgXmlContainer(parent) {
        if (!parent) return null;
        if (parent.__svgNode && parent.__svgNode.kids) return parent.__svgNode.kids;
        var xml = parent.__svgXml;
        if (!xml || !xml.kids) return null;
        for (var i = 0; i < xml.kids.length; i++) {
            if (String(xml.kids[i].tag).toLowerCase() === 'svg' && xml.kids[i].kids) return xml.kids[i].kids;
        }
        return null;
    }

    function svgDetachFace(face) {
        var node = face.__svgNode;
        var parent = face.parentNode;
        if (node && parent) {
            var xmlKids = svgXmlContainer(parent);
            if (xmlKids) {
                var idx = xmlKids.indexOf(node);
                if (idx >= 0) xmlKids.splice(idx, 1);
            }
        }
        if (parent && parent.__svgKids) {
            var j = parent.__svgKids.indexOf(face);
            if (j >= 0) parent.__svgKids.splice(j, 1);
        }
    }

    function svgInsertChild(parent, child, index) {
        if (!child) return child;
        var kids = parent.__svgKids || (parent.__svgKids = []);
        var ci = kids.indexOf(child);
        svgDetachFace(child);
        var at = (index === undefined || index < 0 || index > kids.length) ? kids.length : index;
        if (ci >= 0 && ci < at) at -= 1;
        if (child.__svgNode) {
            var xmlKids = svgXmlContainer(parent);
            var refXml = null;
            for (var ri = at; ri < kids.length; ri++) {
                if (kids[ri] !== child && kids[ri] && kids[ri].__svgNode) { refXml = kids[ri].__svgNode; break; }
            }
            if (xmlKids) {
                var xmlAt = refXml ? xmlKids.indexOf(refXml) : -1;
                xmlKids.splice(xmlAt < 0 ? xmlKids.length : xmlAt, 0, child.__svgNode);
            }
            kids.splice(at, 0, child);
            child.parentNode = parent;
            var root = parent.__svgRoot || parent;
            svgRetargetRoot(child, root);
            syncSvgRoot(root);
            var ocMutIns = globalThis.__ocMutEnqueueChildList;
            if (ocMutIns) ocMutIns(parent, [child], []);
            return child;
        }
        kids.splice(at, 0, child);
        child.parentNode = parent;
        var ocMutIns2 = globalThis.__ocMutEnqueueChildList;
        if (ocMutIns2) ocMutIns2(parent, [child], []);
        return child;
    }

    function svgRemoveChild(parent, child) {
        if (!child) return child;
        var root = parent.__svgRoot || parent;
        if (child.__svgNode) {
            svgDetachFace(child);
            child.parentNode = null;
            svgRetargetRoot(child, null);
            syncSvgRoot(root);
        } else if (parent.__svgKids) {
            var i = parent.__svgKids.indexOf(child);
            if (i >= 0) {
                parent.__svgKids.splice(i, 1);
                child.parentNode = null;
                syncSvgRoot(root);
            }
        }
        var ocMutRem = globalThis.__ocMutEnqueueChildList;
        if (ocMutRem) ocMutRem(parent, [], [child]);
        return child;
    }

    function svgStyleDash(prop) {
        return String(prop).replace(/[A-Z]/g, function (c) { return '-' + c.toLowerCase(); });
    }
    function svgStyleWrite(el, name, value) {
        if (!el || !el.__svgNode || !el.__svgNode.attrs) return;
        var dash = svgStyleDash(name).toLowerCase();
        var decls = [];
        var seen = false;
        (el.__svgNode.attrs['style'] || '').split(';').forEach(function (d) {
            var i = d.indexOf(':');
            if (i <= 0) return;
            var k = d.slice(0, i).trim();
            if (!k || k.toLowerCase() === dash) {
                if (k.toLowerCase() === dash && !seen) {
                    seen = true;
                    if (value !== null && value !== '') decls.push(k + ': ' + value);
                }
                return;
            }
            decls.push(k + ':' + d.slice(i + 1).trim());
        });
        if (!seen && value !== null && value !== '') decls.push(svgStyleDash(name) + ': ' + value);
        svgWriteAttr(el, 'style', decls.join('; '));
    }
    function svgStyleRead(el, prop) {
        if (!el || !el.__svgNode || !el.__svgNode.attrs) return '';
        var dash = svgStyleDash(prop).toLowerCase();
        var style = el.__svgNode.attrs['style'] || '';
        var parts = style.split(';');
        for (var i = parts.length - 1; i >= 0; i--) {
            var at = parts[i].indexOf(':');
            if (at <= 0) continue;
            if (parts[i].slice(0, at).trim().toLowerCase() === dash) {
                return parts[i].slice(at + 1).trim();
            }
        }
        return '';
    }

    function svgAttrTransformMatrix(el) {
        var t = el && el.__svgNode ? el.__svgNode.attrs['transform'] : undefined;
        if (t === undefined || t === null || String(t).trim() === '') return 'none';
        var m = [1, 0, 0, 1, 0, 0];
        function mul(a, b) {
            return [
                a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1],
                a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3],
                a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5],
            ];
        }
        var re = /([a-zA-Z]+)\s*\(([^)]*)\)/g, mm;
        while ((mm = re.exec(String(t)))) {
            var name = mm[1].toLowerCase();
            var args = mm[2].split(/[\s,]+/).filter(function (s) { return s !== ''; })
                .map(function (s) { return parseFloat(s); });
            var n = null;
            if (name === 'translate') n = [1, 0, 0, 1, args[0] || 0, args[1] || 0];
            else if (name === 'scale') {
                var sx = args.length ? args[0] : 1, sy = args.length > 1 ? args[1] : sx;
                n = [sx, 0, 0, sy, 0, 0];
            } else if (name === 'rotate') {
                var a = (args[0] || 0) * Math.PI / 180, c = Math.cos(a), s = Math.sin(a);
                n = [c, s, -s, c, 0, 0];
                if (args.length > 2) {
                    n = mul(mul([1, 0, 0, 1, args[1] || 0, args[2] || 0], n),
                        [1, 0, 0, 1, -(args[1] || 0), -(args[2] || 0)]);
                }
            } else if (name === 'matrix') {
                n = [args[0] || 0, args[1] || 0, args[2] || 0, args[3] || 0, args[4] || 0, args[5] || 0];
            } else if (name === 'skewx') n = [1, 0, Math.tan((args[0] || 0) * Math.PI / 180), 1, 0, 0];
            else if (name === 'skewy') n = [1, Math.tan((args[0] || 0) * Math.PI / 180), 0, 1, 0, 0];
            if (n) m = mul(m, n);
        }
        return 'matrix(' + m.join(', ') + ')';
    }

    function svgComputedValue(el, name) {
        if (!el || !el.__svgNode) return '';
        var sv = svgStyleRead(el, name);
        if (sv !== '') return sv;
        if (name === 'transform') return svgAttrTransformMatrix(el);
        var attrs = el.__svgNode.attrs || {};
        var dash = String(name).replace(/[A-Z]/g, function (c) {
            return '-' + c.toLowerCase();
        }).toLowerCase();
        var av = attrs[dash];
        if (av === undefined) av = attrs[name];
        return av === undefined || av === null ? '' : String(av);
    }

    function parseFragment(html) {
        var out = []; // [{tag, attrs, text}]
        var s = String(html == null ? '' : html);
        var i = 0;
        var stack = []; // 未闭合标签栈；text 收进当前栈顶（或根）
        function emit(node) {
            if (stack.length) stack[stack.length - 1].kids.push(node);
            else out.push(node);
        }
        while (i < s.length) {
            var lt = s.indexOf('<', i);
            if (lt < 0) {
                var rest = s.slice(i);
                if (rest) emit({ text: decodeEntities(rest) });
                break;
            }
            if (lt > i) emit({ text: decodeEntities(s.slice(i, lt)) });
            if (s.slice(lt, lt + 4) === '<!--') {
                var end = s.indexOf('-->', lt);
                i = end < 0 ? s.length : end + 3;
                continue;
            }
            var close = /^<\/\s*([a-zA-Z][\w-]*)\s*>/.exec(s.slice(lt));
            if (close) {
                var name = close[1].toLowerCase();
                for (var d = stack.length - 1; d >= 0; d--) {
                    if (stack[d].tagLower === name) { stack.length = d; break; }
                }
                i = lt + close[0].length;
                continue;
            }
            var inSvg = stack.some(function (n) { return n.tagLower === 'svg'; });
            var open = /^<\s*([a-zA-Z][\w-]*)((?:[\s]+(?:(?![\s>]|\/\s*>)[\s\S])+(?:\s*=\s*(?:"[^"]*"|'[^']*'|(?:(?![\s>]|\/\s*>)[\s\S])+))?)*)\s*(\/?)\s*>/.exec(s.slice(lt));
            if (!open) {
                emit({ text: '<' });
                i = lt + 1;
                continue;
            }
            var tagLower = open[1].toLowerCase();
            var keepCase = inSvg || tagLower === 'svg';
            var node = { tag: inSvg ? open[1] : tagLower, tagLower: tagLower, attrs: {}, kids: [] };
            var attrRe = /([\w-]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g;
            var am;
            while ((am = attrRe.exec(open[2]))) {
                var v = am[2] !== undefined ? am[2] : am[3] !== undefined ? am[3] : am[4] !== undefined ? am[4] : '';
                node.attrs[keepCase ? am[1] : am[1].toLowerCase()] = decodeEntities(v);
            }
            emit(node);
            if (!open[3] && !VOID_TAGS[tagLower]) stack.push(node);
            i = lt + open[0].length;
        }
        return out;
    }

    function serializeNode(el) {
        var p = el.__payload;
        var out = { type: p.type, id: p.id };
        if (p.className) out.className = p.className;
        var inline = p.style || '';
        var customs = Object.keys(el.__customBase);
        if (customs.length) {
            inline = (inline ? inline.replace(/;?\s*$/, '; ') : '') + customs.map(function (k) {
                return k + ': ' + el.__customBase[k];
            }).join('; ');
        }
        if (inline) out.style = inline;
        if (p.uaTag) out.uaTag = p.uaTag;
        var attrPairs = [];
        for (var an in el.__attrs) attrPairs.push([an, el.__attrs[an]]);
        if (attrPairs.length) out.attrs = attrPairs;
        if (el.__svgDirty) out.inline = svgInlineFromXml(el.__svgXml);
        else if (p.inline) out.inline = p.inline;
        else if (p.__svgInline) out.inline = p.__svgInline;
        if (p.width !== undefined && p.width !== null) out.width = p.width;
        if (p.height !== undefined && p.height !== null) out.height = p.height;
        if (p.intrinsicWidth !== undefined && p.intrinsicWidth !== null) out.intrinsicWidth = p.intrinsicWidth;
        if (p.intrinsicHeight !== undefined && p.intrinsicHeight !== null) out.intrinsicHeight = p.intrinsicHeight;
        if (p.preserveAspectRatio) out.preserveAspectRatio = p.preserveAspectRatio;
        if (extension) {
            extension.writeSerializeAttrs(p, out);
        }
        if (p.src) {
            if (/^https?:\/\//i.test(p.src)) out.url = p.src;
            else out.path = p.src;
        } else {
            if (p.path) out.path = p.path;
            if (p.url) out.url = p.url;
        }
        if (p.duration !== undefined && p.duration !== null) out.duration = p.duration;
        if (p.type === 'video' || p.type === 'audio') extension.serializeVideo(el, p, out);
        if (p.type === 'transition') extension.serializeTransition(el, p, out);

        var sc = serializeChildren(el);
        if (sc.kids.length) {
            out.children = sc.kids;
            if (sc.hasElement && p.type !== 'div') out.type = 'div';
        } else if (!sc.hasElement && p.type !== 'div') {
            if (sc.allText || p.type === 'p' || p.type === 'span' || p.type === 'text') {
                out.text = sc.allText;
            }
        }
        return out;
    }

    function serializeChildren(el) {
        var p = el.__payload;
        var hasElement = false;
        var textKids = '';
        el.__kids.forEach(function (k) {
            if (k.nodeType === 1) {
                if (k.__svgNode && !k.__svgXml) return;
                hasElement = true;
            }
            else if (k.nodeType === 3) textKids += k.data;
        });

        var allText = ((p.text || '') + textKids)
            .replace(/^[ \t\n\r\f]*\n[ \t\n\r\f]*/, '')
            .replace(/[ \t\n\r\f]*\n[ \t\n\r\f]*$/, '');

        var kids = [];
        if (!hasElement) {
            if (p.type === 'div' && (allText || el.__textDynamic)) {
                kids.push({ type: 'p', id: p.id + ':t', text: allText });
            }
            return { kids: kids, allText: allText, hasElement: false };
        }

        var run = p.text || '';
        var runIndex = 0;
        var flush = function () {
            var text = run
                .replace(/^[ \t\n\r\f]*\n[ \t\n\r\f]*/, '')
                .replace(/[ \t\n\r\f]*\n[ \t\n\r\f]*$/, '');
            if (text) {
                kids.push({ type: 'p', id: p.id + (runIndex === 0 ? ':t' : ':t' + runIndex), text: text });
            }
            runIndex += 1;
            run = '';
        };
        el.__kids.forEach(function (k) {
            if (k.nodeType === 3) { run += k.data; return; }
            if (k.__svgNode && !k.__svgXml) return;
            flush();
            kids.push(serializeNode(k));
        });
        flush();
        return { kids: kids, allText: allText, hasElement: true };
    }

    function HtmlTextNodeFace(type, name, data) {
        this.nodeType = type;
        this.nodeName = name;
        this.data = String(data);
        this.parentNode = null;
    }
    HtmlTextNodeFace.prototype.toString = function () { return this.data; };
    Object.defineProperty(HtmlTextNodeFace.prototype, 'nodeValue', {
        configurable: true,
        get: function () { return this.data; },
        set: function (v) {
            var ocMutChar = globalThis.__ocMutEnqueueCharData;
            var ocOld = ocMutChar ? this.data : undefined;
            this.data = String(v == null ? '' : v);
            var host = this.parentNode;
            if (host && host.nodeType === 1) recordTreeChange(host);
            if (ocMutChar) ocMutChar(this, ocOld);
        },
    });
    Object.defineProperty(HtmlTextNodeFace.prototype, 'textContent', {
        configurable: true,
        get: function () { return this.data; },
        set: function (v) { this.nodeValue = v; },
    });
    Object.defineProperty(HtmlTextNodeFace.prototype, 'ownerDocument', {
        configurable: true,
        get: function () { return typeof documentFace === 'object' && documentFace ? documentFace : null; },
    });
    function HtmlText(data) {
        HtmlTextNodeFace.call(this, 3, '#text', data);
    }
    HtmlText.prototype = Object.create(HtmlTextNodeFace.prototype);
    HtmlText.prototype.constructor = HtmlText;
    function CommentFace(data) {
        HtmlTextNodeFace.call(this, 8, '#comment', data);
    }
    CommentFace.prototype = Object.create(HtmlTextNodeFace.prototype);
    CommentFace.prototype.constructor = CommentFace;

    function FragmentFace() {
        this.nodeType = 11;
        this.nodeName = '#document-fragment';
        this.__kids = [];
        this.parentNode = null;
    }
    FragmentFace.prototype.appendChild = function (child) {
        if (!child) return child;
        if (child.parentNode) child.parentNode.removeChild(child);
        child.parentNode = this;
        this.__kids.push(child);
        return child;
    };

    var extSeq = 0;
    function nextSynthId(hint) {
        var base = String(hint || 'el').replace(/[^\w-]/g, '') || 'el';
        if (globalThis.__ocExtPhase) {
            return 'ext:' + base + ':' + (extSeq++);
        }
        var id;
        do { id = base + ':' + (synthSeq++); } while (nodes[id]);
        return id;
    }

    function createElementFace(payload) {
        return new HtmlElement(payload);
    }

    function attachCanvasExportFace(el) {
        el.toDataURL = function () {
            if (typeof __opencatRasterCanvasPNG !== 'function') {
                throw new Error('canvas.toDataURL: engine native __opencatRasterCanvasPNG unavailable');
            }
            var sid = this.__offscreenId || (isAttached(this)
                ? String(this.__payload.id)
                : '__oc_offscreen_html_' + String(this.__payload.id).replace(/[^A-Za-z0-9_:-]/g, '_'));
            var w = Math.max(1, Math.ceil(Number(this.__payload.width) > 0 ? Number(this.__payload.width) : 1));
            var h = Math.max(1, Math.ceil(Number(this.__payload.height) > 0 ? Number(this.__payload.height) : 1));
            var out = new Uint8Array(w * h * 4 + w + h + 4096);
            var len = __opencatRasterCanvasPNG(sid, w, h, out);
            return globalThis.__ocShared.pngDataUrl(out, len);
        };
    }

    function attachMediaFace(el) {
        el.paused = true;
        el.currentTime = 0;
        el.play = function () { this.paused = false; return Promise.resolve(); };
        el.pause = function () { this.paused = true; };
        el.load = function () {};
        if (el.__payload && el.__payload.type === 'video') {
            el.readyState = 2;
            el.__ocVideoFace = true;
            el.__ocVideoEnsureFrame = function (timeSecs) {
                var src = this.__payload.src || this.__payload.path || '';
                if (!src || typeof __video_frame_pixels !== 'function') return;
                if (this.__ocVideoFrameT === timeSecs && this.__ocPixels) return;
                var frame = __video_frame_pixels(src, timeSecs);
                if (!frame || !frame.rgba) return;
                this.__ocPixels = {
                    width: frame.width,
                    height: frame.height,
                    rgba: new Uint8Array(frame.rgba),
                };
                this.__ocVideoFrameT = timeSecs;
                this.width = frame.width;
                this.height = frame.height;
                this.videoWidth = frame.width;
                this.videoHeight = frame.height;
            };
            var vfcSeq = 0;
            var vfcActive = null;
            el.requestVideoFrameCallback = function (cb) {
                vfcSeq += 1;
                var id = vfcSeq;
                if (typeof globalThis.requestAnimationFrame !== 'function') return id;
                var tick = function () {
                    if (!vfcActive || vfcActive.id !== id) return;
                    var t = Number(globalThis.__ocSeekT) || 0;
                    cb(id, {
                        mediaTime: t,
                        presentationTime: t * 1e6,
                        expectedDisplayTime: t * 1e6,
                        width: el.videoWidth || 0,
                        height: el.videoHeight || 0,
                        presentedFrames: 1,
                        processingDuration: 0,
                    });
                    if (vfcActive && vfcActive.id === id) globalThis.requestAnimationFrame(tick);
                };
                vfcActive = { id: id };
                globalThis.requestAnimationFrame(tick);
                return id;
            };
            el.cancelVideoFrameCallback = function () { vfcActive = null; };
            el.videoWidth = Number(el.__payload.intrinsicWidth) || 0;
            el.videoHeight = Number(el.__payload.intrinsicHeight) || 0;
        }
    }

    function HtmlElement(payload) {
        this.nodeType = 1;
        this.__payload = payload;
        this.__styleBag = Object.create(null);
        this.__customBase = Object.create(null);
        this.__kids = []; // element/text faces；种子 children 在物化期填
        this.parentNode = null;
        this.__attrs = Object.create(null); // data-* 等动态属性袋
        this.__evs = Object.create(null); // addEventListener 事件表（img 加载等）
        if (payload && payload.attrs) {
            for (var ai = 0; ai < payload.attrs.length; ai++) {
                var an = String(payload.attrs[ai][0]).toLowerCase();
                if (an === 'class' || an === 'style' || an === 'id' || an === 'src') continue;
                this.__attrs[an] = String(payload.attrs[ai][1]);
            }
        }
        this.style = makeStyleProxy(this);
        this.classList = attachClassList(this);
        if (payload && (payload.type === 'video' || payload.type === 'audio')) attachMediaFace(this);
        if (payload && payload.type === 'canvas') attachCanvasExportFace(this);

        var self = this;
        var tagL = childTagOf(this);
        Object.defineProperty(this, 'id', {
            get: function () { return self.__payload.id; },
            set: function (v) {
                var old = self.__payload.id;
                if (old && nodes[old] === self) delete nodes[old];
                self.__payload.id = String(v);
                nodes[self.__payload.id] = self;
            },
            enumerable: true,
        });
        Object.defineProperty(this, 'className', {
            get: function () { return self.__payload.className || ''; },
            set: function (v) { self.__payload.className = String(v || ''); reportClassChange(self); },
            enumerable: true,
        });
    Object.defineProperty(this, 'tagName', {
        get: function () {
            if (self.__payload.__svgTag) return self.__payload.__svgTag;
            return elTag(self).toUpperCase();
        },
    });
    this.nodeName = this.tagName;
    Object.defineProperty(this, 'hidden', {
        get: function () { return self.hasAttribute('hidden'); },
        set: function (v) {
            if (v) self.setAttribute('hidden', '');
            else self.removeAttribute('hidden');
            reportClassChange(self);
        },
        enumerable: true,
    });
    if (tagL === 'option') {
        Object.defineProperty(this, 'value', {
            get: function () { var v = self.getAttribute('value'); return v === null || v === undefined ? self.textContent : String(v); },
            set: function (v) { self.setAttribute('value', String(v)); },
            enumerable: true,
        });
        Object.defineProperty(this, 'selected', {
            get: function () { return self.__ocSelected === true || self.hasAttribute('selected'); },
            set: function (v) { self.__ocSelected = !!v; },
            enumerable: true,
        });
        Object.defineProperty(this, 'index', {
            get: function () {
                var p = self.parentNode;
                if (!p || childTagOf(p) !== 'select') return -1;
                var opts = collectSelectOptions(p);
                return opts.indexOf(self);
            },
            enumerable: true,
        });
    }
    if (tagL === 'select') {
        Object.defineProperty(this, 'options', {
            get: function () { return collectSelectOptions(self); },
            enumerable: true,
        });
        Object.defineProperty(this, 'value', {
            get: function () {
                var opts = collectSelectOptions(self);
                for (var oi = 0; oi < opts.length; oi++) {
                    if (opts[oi].selected) return String(opts[oi].value);
                }
                return opts.length ? String(opts[0].value) : '';
            },
            set: function (v) {
                var opts = collectSelectOptions(self), want = String(v);
                for (var oi = 0; oi < opts.length; oi++) opts[oi].selected = String(opts[oi].value) === want;
            },
            enumerable: true,
        });
        Object.defineProperty(this, 'selectedIndex', {
            get: function () {
                var opts = collectSelectOptions(self);
                for (var oi = 0; oi < opts.length; oi++) {
                    if (opts[oi].selected) return oi;
                }
                return -1;
            },
            set: function (v) {
                var opts = collectSelectOptions(self), i = Number(v);
                for (var oi = 0; oi < opts.length; oi++) opts[oi].selected = oi === i;
            },
            enumerable: true,
        });
    }
    if (tagL === 'details' || tagL === 'dialog') {
        Object.defineProperty(this, 'open', {
            get: function () { return self.hasAttribute('open'); },
            set: function (v) {
                if (v) self.setAttribute('open', '');
                else self.removeAttribute('open');
            },
            enumerable: true,
        });
    }
    if (tagL === 'input' || tagL === 'textarea') {
        Object.defineProperty(this, 'value', {
            get: function () {
                var v = self.__payload.value;
                if (v !== undefined) return String(v);
                var a = self.getAttribute('value');
                if (a !== null) return String(a);
                return tagL === 'textarea' ? self.textContent : '';
            },
            set: function (v) { self.__payload.value = String(v == null ? '' : v); },
            enumerable: true,
        });
        Object.defineProperty(this, 'valueAsNumber', {
            get: function () {
                var t = String(self.value).trim();
                var n = Number(t);
                return t === '' || isNaN(n) ? NaN : n;
            },
            set: function (v) {
                var n = Number(v);
                if (!isFinite(n)) throw new TypeError('valueAsNumber: not finite');
                self.value = String(n);
            },
            enumerable: true,
        });
        Object.defineProperty(this, 'checked', {
            get: function () {
                if (self.__payload.checked !== undefined) return self.__payload.checked === true;
                var t = String(self.getAttribute('type') || '').toLowerCase();
                if (t !== 'checkbox' && t !== 'radio') return false;
                return self.hasAttribute('checked');
            },
            set: function (v) { self.__payload.checked = !!v; },
            enumerable: true,
        });
    }
    if (tagL === 'input' || tagL === 'textarea' || tagL === 'button') {
        var boolFormProps = [['disabled', 'disabled'], ['readOnly', 'readonly'], ['required', 'required']];
        for (var bp = 0; bp < boolFormProps.length; bp++) {
            (function (prop, attr) {
                var only = prop === 'readOnly' ? 'input' : null;
                if (only && tagL !== only) return;
                if (prop === 'readOnly' || prop === 'required') {
                    if (tagL === 'button') return;
                }
                Object.defineProperty(self, prop, {
                    get: function () { return self.hasAttribute(attr) || self.__payload['__oc_' + prop] === true; },
                    set: function (v) {
                        self.__payload['__oc_' + prop] = !!v;
                        if (v) self.setAttribute(attr, '');
                        else self.removeAttribute(attr);
                    },
                    enumerable: true,
                });
            })(boolFormProps[bp][0], boolFormProps[bp][1]);
        }
        Object.defineProperty(this, 'placeholder', {
            get: function () {
                if (tagL === 'button') return undefined;
                var a = self.getAttribute('placeholder');
                return a === null ? '' : String(a);
            },
            set: function (v) { self.setAttribute('placeholder', String(v == null ? '' : v)); },
            enumerable: true,
        });
    }
    if (tagL === 'button') {
        Object.defineProperty(this, 'type', {
            get: function () { var a = self.getAttribute('type'); return a === null ? 'submit' : String(a); },
            set: function (v) { self.setAttribute('type', String(v)); },
            enumerable: true,
        });
        Object.defineProperty(this, 'value', {
            get: function () { var a = self.getAttribute('value'); return a === null ? '' : String(a); },
            set: function (v) { self.setAttribute('value', String(v == null ? '' : v)); },
            enumerable: true,
        });
        this.click = function () {
            var ev = { type: 'click', target: self, currentTarget: self, bubbles: true, cancelable: true, detail: 0 };
            var hs = self.__evs && self.__evs['click'];
            if (hs) {
                for (var hi = 0; hi < hs.length; hi++) {
                    try { hs[hi].call(self, ev); } catch (e) { if (typeof __ocLogs !== 'undefined') __ocLogs.push('click handler threw: ' + (e && e.message || e)); }
                }
            }
            var form = self.closest ? self.closest('form') : null;
            if (form && form.__evs && form.__evs['submit']) {
                var sev = { type: 'submit', target: form, currentTarget: form, bubbles: true, cancelable: true, preventDefault: function () { this.defaultPrevented = true; } };
                var shs = form.__evs['submit'];
                for (var si = 0; si < shs.length; si++) {
                    try { shs[si].call(form, sev); } catch (e) { if (typeof __ocLogs !== 'undefined') __ocLogs.push('submit handler threw: ' + (e && e.message || e)); }
                }
            }
        };
    }
    if (tagL === 'form') {
        this.submit = function () {};
        this.reset = function () {};
        Object.defineProperty(this, 'action', {
            get: function () { var a = self.getAttribute('action'); return a === null ? '' : String(a); },
            set: function (v) { self.setAttribute('action', String(v)); },
            enumerable: true,
        });
    }
        Object.defineProperty(this, 'innerHTML', {
            get: function () { return serializeHtml(self); },
            set: function (v) {
                var ocMutKids = globalThis.__ocMutEnqueueChildList;
                var ocOldKids = ocMutKids ? self.__kids.slice() : null;
                self.__kids = [];
                self.__payload.text = '';
                self.__textDynamic = false;
                var frag = parseFragment(v);
                frag.forEach(function (n) { self.__kids.push(materializeFragmentNode(n, self)); });
                var hasElement = false;
                for (var i = 0; i < self.__kids.length; i++) {
                    if (self.__kids[i].nodeType === 1) { hasElement = true; break; }
                }
                if (hasElement) {
                    var sent = recordTreeChange(self);
                    if (sent && hasStore && self.__payload.id && self.__payload.type === 'div') {
                        var slot = self.__payload.id + ':t';
                        var firstKid = (serializeNode(self).children || [])[0];
                        var runText = firstKid && firstKid.id === slot ? (firstKid.text || '') : '';
                        __write_style_value(slot, 'text', runText);
                    }
                    if (ocMutKids && ocOldKids) ocMutKids(self, self.__kids.slice(), ocOldKids);
                    return;
                }
                var text = '';
                for (var j = 0; j < self.__kids.length; j++) text += self.__kids[j].data;
                self.textContent = text;
            },
            enumerable: true,
        });
        Object.defineProperty(this, 'textContent', {
            get: function () {
                var t = self.__payload.text || '';
                self.__kids.forEach(function (k) {
                    if (k.nodeType === 3) t += k.data;
                    else if (k.nodeType === 1) t += k.textContent;
                });
                return t;
            },
            set: function (v) {
                var ocMutKids = globalThis.__ocMutEnqueueChildList;
                var ocOldKids = ocMutKids ? self.__kids.slice() : null;
                self.__kids = [];
                var text = String(v == null ? '' : v);
                self.__payload.text = text;
                self.__textDynamic = true;
                if (globalThis.__ocTraceJs && typeof __ocStderr === 'function') {
                    __ocStderr('[tc-set] id=' + self.__payload.id + ' type=' + self.__payload.type + ' hasStore=' + hasStore + ' len=' + text.length);
                }
                if (hasStore && self.__payload.id) {
                    var target = self.__payload.type === 'div'
                        ? self.__payload.id + ':t'
                        : self.__payload.id;
                    __write_style_value(target, 'text', text);
                    if (typeof __register_measured_text === 'function') {
                        var measuredId = self.__payload.id;
                        var measuredTextId = self.__payload.type === 'div'
                            ? measuredId + ':t'
                            : measuredId;
                        __register_measured_text(measuredId, measuredTextId, text);
                    }
                }
                if (ocMutKids && (ocOldKids.length || text)) ocMutKids(self, [], ocOldKids);
            },
            enumerable: true,
        });
        Object.defineProperty(this, 'innerText', {
            get: function () { return self.textContent; },
            set: function (v) { self.textContent = v; },
            enumerable: true,
        });
        Object.defineProperty(this, 'children', {
            get: function () { return ocKids(self).filter(function (k) { return k.nodeType === 1; }); },
        });
        Object.defineProperty(this, 'childNodes', {
            get: function () { return ocKids(self).slice(); },
        });
        Object.defineProperty(this, 'firstChild', {
            get: function () { var ks = ocKids(self); return ks.length ? ks[0] : null; },
        });
        Object.defineProperty(this, 'outerHTML', {
            get: function () {
                var tag = elTag(self);
                var s = openTagOf(self);
                if (tag === 'br' || tag === 'img' || tag === 'hr' || tag === 'input') return s + '>';
                s += '>';
                s += serializeHtml(self);
                return s + '</' + tag + '>';
            },
        });
        Object.defineProperty(this, 'lastChild', {
            get: function () { var ks = ocKids(self); return ks.length ? ks[ks.length - 1] : null; },
        });
        Object.defineProperty(this, 'nextSibling', {
            get: function () {
                var p = self.parentNode;
                if (!p) return null;
                var ks = ocKids(p);
                var i = ks.indexOf(self);
                return i >= 0 && i + 1 < ks.length ? ks[i + 1] : null;
            },
        });
        Object.defineProperty(this, 'previousSibling', {
            get: function () {
                var p = self.parentNode;
                if (!p) return null;
                var ks = ocKids(p);
                var i = ks.indexOf(self);
                return i > 0 ? ks[i - 1] : null;
            },
        });
        Object.defineProperty(this, 'nextElementSibling', {
            get: function () {
                var p = self.parentNode;
                if (!p) return null;
                var ks = ocKids(p);
                for (var i = ks.indexOf(self) + 1; i > 0 && i < ks.length; i++) {
                    if (ks[i].nodeType === 1) return ks[i];
                }
                return null;
            },
        });
        Object.defineProperty(this, 'previousElementSibling', {
            get: function () {
                var p = self.parentNode;
                if (!p) return null;
                var ks = ocKids(p);
                for (var i = ks.indexOf(self) - 1; i >= 0; i--) {
                    if (ks[i].nodeType === 1) return ks[i];
                }
                return null;
            },
        });
        Object.defineProperty(this, 'firstElementChild', {
            get: function () {
                var ks = ocKids(self);
                for (var i = 0; i < ks.length; i++) {
                    if (ks[i].nodeType === 1) return ks[i];
                }
                return null;
            },
        });
        Object.defineProperty(this, 'lastElementChild', {
            get: function () {
                var ks = ocKids(self);
                for (var i = ks.length - 1; i >= 0; i--) {
                    if (ks[i].nodeType === 1) return ks[i];
                }
                return null;
            },
        });
    }

    function detach(child) {
        if (child.parentNode) {
            var sibs = ocKids(child.parentNode);
            var i = sibs.indexOf(child);
            if (i >= 0) sibs.splice(i, 1);
        }
    }

    var extractDone = false;
    function mountedToRoot(el) {
        var cur = el;
        while (cur) {
            if (cur === rootFace) return true;
            cur = cur.parentNode;
        }
        return false;
    }
    function subtreeHasCompositionSrc(el) {
        var attrs = el.__attrs;
        if (attrs && extension &&
            attrs[extension.attr.COMPOSITION_SRC] !== undefined) return true;
        var kids = el.__kids;
        for (var i = 0; kids && i < kids.length; i++) {
            if (kids[i].nodeType === 1 && subtreeHasCompositionSrc(kids[i])) return true;
        }
        return false;
    }
    function recordTreeChange(host) {
        if ((!extractDone && !globalThis.__ocHtmlExtractDone) || !host
            || !host.__payload || !host.__payload.id) return false;
        if (!mountedToRoot(host)) return false;
        if (subtreeHasCompositionSrc(host)) return false;
        if (typeof __html_set_children !== 'function') return false;
        var chain = [];
        var cur = host;
        while (cur && cur.nodeType === 1 && cur.__payload) {
            var attrs = [];
            for (var an in cur.__attrs) attrs.push([an, cur.__attrs[an]]);
            chain.push({
                tag: cur.__payload.uaTag || cur.__payload.type || 'div',
                id: cur.__payload.id,
                class: cur.__payload.className || '',
                attrs: attrs,
            });
            cur = cur.parentNode;
        }
        var kids = serializeChildren(host).kids;
        try {
            __html_set_children(host.__payload.id, chain, kids);
        } catch (e) {
            if (typeof __ocLogs !== 'undefined') {
                __ocLogs.push('set_children threw: ' + (e && e.message || e));
            }
            return false;
        }
        return true;
    }

    HtmlElement.prototype.appendChild = function (child) {
        if (!child) return child;
        if (child instanceof FragmentFace) {
            var kids = child.__kids.slice();
            kids.forEach(function (k) { this.appendChild(k); }, this);
            child.__kids = [];
            return child;
        }
        if (this.__svgKids) return svgInsertChild(this, child, -1);
        detach(child);
        child.parentNode = this;
        this.__kids.push(child);
        recordTreeChange(this);
        var ocMutKids = globalThis.__ocMutEnqueueChildList;
        if (ocMutKids) ocMutKids(this, [child], []);
        return child;
    };
    HtmlElement.prototype.insertBefore = function (child, ref) {
        if (!child) return child;
        if (!ref) return this.appendChild(child);
        if (child instanceof FragmentFace) {
            var kids = child.__kids.slice();
            var self = this;
            kids.forEach(function (k) { self.insertBefore(k, ref); });
            return child;
        }
        if (this.__svgKids) {
            var si = this.__svgKids.indexOf(ref);
            return svgInsertChild(this, child, si < 0 ? -1 : si);
        }
        detach(child);
        var i = this.__kids.indexOf(ref);
        if (i < 0) { child.parentNode = this; this.__kids.push(child); }
        else { child.parentNode = this; this.__kids.splice(i, 0, child); }
        recordTreeChange(this);
        var ocMutIns = globalThis.__ocMutEnqueueChildList;
        if (ocMutIns) ocMutIns(this, [child], []);
        return child;
    };
    HtmlElement.prototype.removeChild = function (child) {
        if (this.__svgKids) return svgRemoveChild(this, child);
        var i = this.__kids.indexOf(child);
        if (i >= 0) {
            this.__kids.splice(i, 1);
            child.parentNode = null;
            recordTreeChange(this);
            var ocMutRem = globalThis.__ocMutEnqueueChildList;
            if (ocMutRem) ocMutRem(this, [], [child]);
        }
        return child;
    };
    HtmlElement.prototype.replaceChild = function (nu, old) {
        if (this.__svgKids) {
            var arr = this.__svgKids;
            var ri = arr.indexOf(old);
            if (ri < 0) return this.appendChild(nu);
            this.removeChild(old);
            return this.insertBefore(nu, arr[ri] || null);
        }
        var i = this.__kids.indexOf(old);
        if (i < 0) return this.appendChild(nu);
        this.removeChild(old);
        this.insertBefore(nu, this.__kids[i] || null);
        return old;
    };
    HtmlElement.prototype.contains = function (other) {
        var cur = other;
        while (cur) { if (cur === this) return true; cur = cur.parentNode; }
        return false;
    };
    Object.defineProperty(HtmlElement.prototype, 'ownerDocument', {
        configurable: true,
        get: function () { return typeof documentFace === 'object' && documentFace ? documentFace : null; },
    });
    Object.defineProperty(HtmlElement.prototype, 'isConnected', {
        configurable: true,
        get: function () {
            var cur = this;
            while (cur && cur.parentNode) cur = cur.parentNode;
            return cur === rootFace;
        },
    });
    HtmlElement.prototype.remove = function () {
        if (this.parentNode) this.parentNode.removeChild(this);
    };
    HtmlElement.prototype.replaceChildren = function () {
        while (this.__kids.length) this.removeChild(this.__kids[this.__kids.length - 1]);
        for (var i = 0; i < arguments.length; i++) this.appendChild(arguments[i]);
    };
    HtmlElement.prototype.closest = function (sel) {
        var parsed = parseSelector(sel);
        if (!parsed) return null;
        var cur = this;
        while (cur) {
            if (cur.nodeType === 1 && matchesSelector(cur, parsed)) return cur;
            cur = cur.parentNode;
        }
        return null;
    };
    HtmlElement.prototype.getRootNode = function () {
        var cur = this;
        while (cur && cur.parentNode) cur = cur.parentNode;
        return cur;
    };
    HtmlElement.prototype.cloneNode = function () {
        var payload = {};
        for (var k in this.__payload) {
            if (Object.prototype.hasOwnProperty.call(this.__payload, k)) payload[k] = this.__payload[k];
        }
        var pid = this.__payload.id;
        var authoredId = pid && !(/:\d+$/.test(pid) || /hf-\d+$/.test(pid));
        payload.id = authoredId ? pid : nextSynthId(pid);
        var copy = createElementFace(payload);
        var self = this;
        this.__kids.forEach(function (k) {
            if (k.nodeType === 3) copy.appendChild(new HtmlText(k.data));
            else if (k.nodeType === 1) copy.appendChild(k.cloneNode(true));
        });
        return copy;
    };
    HtmlElement.prototype.setAttribute = function (name, value) {
        var n = String(name).toLowerCase();
        var v = String(value);
        var ocMutAttr = globalThis.__ocMutEnqueueAttr;
        var ocOld = ocMutAttr ? this.getAttribute(name) : undefined;
        if (this.__svgNode) svgWriteAttr(this, String(name), v);
        if (n === 'class') { this.__payload.className = v; reportClassChange(this); }
        else if (n === 'style') this.style.cssText = v;
        else if (n === 'id') this.id = v;
        else if (n === 'src') this.__payload.src = v;
        else if (extension && extension.isProtocolAttr(n)) {
            var proto = extension.readElementAttr(n, v);
            if (proto) Object.assign(this.__payload, proto);
            else this.__attrs[n] = v;
        }
        else this.__attrs[n] = v;
        if (ocMutAttr) ocMutAttr(this, n, ocOld === null || ocOld === undefined ? null : ocOld);
    };
    HtmlElement.prototype.setAttributeNS = function (ns, name, value) {
        this.setAttribute(name, value);
    };
    HtmlElement.prototype.getAttributeNS = function (ns, name) {
        return this.getAttribute(name);
    };
    HtmlElement.prototype.getAttribute = function (name) {
        var n = String(name).toLowerCase();
        if (this.__svgNode) {
            var sattrs = this.__svgNode.attrs || {};
            for (var sk in sattrs) {
                if (sk.toLowerCase() === n) return sattrs[sk];
            }
        }
        if (n === 'class') return this.__payload.className || null;
        if (n === 'style') return this.__payload.style || null;
        if (n === 'id') return this.__payload.id;
        if (n === 'src') return this.__payload.src || null;
        if (extension) {
            var protoValue = extension.getElementAttr(this.__payload, n);
            if (protoValue !== undefined) return protoValue;
        }
        return Object.prototype.hasOwnProperty.call(this.__attrs, n) ? this.__attrs[n] : null;
    };
    HtmlElement.prototype.hasAttribute = function (name) {
        return this.getAttribute(name) !== null;
    };
    HtmlElement.prototype.removeAttribute = function (name) {
        var n = String(name).toLowerCase();
        var ocMutAttr = globalThis.__ocMutEnqueueAttr;
        var ocOld = ocMutAttr ? this.getAttribute(name) : undefined;
        if (this.__svgNode) svgWriteAttr(this, String(name), null);
        if (n === 'class') { this.__payload.className = ''; reportClassChange(this); }
        else if (n === 'style') this.__payload.style = '';
        else if (n === 'src') delete this.__payload.src;
        else delete this.__attrs[n];
        if (ocMutAttr && ocOld !== null && ocOld !== undefined) ocMutAttr(this, n, ocOld);
    };
    HtmlElement.prototype.toggleAttribute = function (name, force) {
        var has = this.hasAttribute(name);
        var want = force === undefined ? !has : !!force;
        if (want) this.setAttribute(name, '');
        else this.removeAttribute(name);
        return want;
    };
    HtmlElement.prototype.addEventListener = function (type, fn) {
        if (typeof fn !== 'function') return;
        (this.__evs[String(type)] = this.__evs[String(type)] || []).push(fn);
    };
    HtmlElement.prototype.removeEventListener = function (type, fn) {
        var a = this.__evs[String(type)];
        if (a) {
            var i = a.indexOf(fn);
            if (i >= 0) a.splice(i, 1);
        }
    };
    HtmlElement.prototype.dispatchEvent = function (ev) {
        var a = ev && this.__evs[ev.type];
        if (a) {
            a.slice().forEach(function (fn) {
                try { fn.call(this, ev); } catch (e) { /* 单监听失败不拖垮 */ }
            }, this);
        }
        return true;
    };
    HtmlElement.prototype.focus = function () {};
    HtmlElement.prototype.blur = function () {};

    HtmlElement.prototype.insertAdjacentHTML = function (position, html) {
        var pos = String(position == null ? 'beforeend' : position).toLowerCase();
        var self = this;
        if (self.__svgKids !== undefined || self.__svgNode) {
            var sTree = parseInlineXml(html);
            var sKids = sTree.kids || [];
            var sNodes = [];
            for (var si2 = 0; si2 < sKids.length; si2++) {
                if (sKids[si2].tag === '#text') continue;
                sNodes.push(buildSvgQueryFace(sKids[si2], self));
            }
            if (pos === 'beforeend') {
                sNodes.forEach(function (n) { self.appendChild(n); });
            } else if (pos === 'afterbegin') {
                var sfirst = ocKids(self)[0] || null;
                sNodes.forEach(function (n) { self.insertBefore(n, sfirst); });
            } else {
                var sp = self.parentNode;
                if (!sp) return;
                if (pos === 'beforebegin') {
                    sNodes.forEach(function (n) { sp.insertBefore(n, self); });
                } else {
                    var sang = self.nextSibling;
                    sNodes.forEach(function (n) { sp.insertBefore(n, sang); });
                }
            }
            return;
        }
        var frag = parseFragment(html);
        var make = function (node) { return materializeFragmentNode(node, null); };
        if (pos === 'beforeend') {
            frag.forEach(function (n) { self.appendChild(make(n)); });
        } else if (pos === 'afterbegin') {
            var first = ocKids(self)[0] || null;
            frag.forEach(function (n) { self.insertBefore(make(n), first); });
        } else if (pos === 'beforebegin' || pos === 'afterend') {
            var p = self.parentNode;
            if (!p) return;
            if (pos === 'beforebegin') {
                frag.forEach(function (n) { p.insertBefore(make(n), self); });
            } else {
                var anchor = self.nextSibling;
                frag.forEach(function (n) { p.insertBefore(make(n), anchor); });
            }
        }
    };
    HtmlElement.prototype.insertAdjacentElement = function (position, el) {
        if (!el || el.nodeType !== 1) throw new TypeError('insertAdjacentElement: not an element');
        var pos = String(position == null ? 'beforeend' : position).toLowerCase();
        if (pos === 'beforeend') {
            this.appendChild(el);
        } else if (pos === 'afterbegin') {
            this.insertBefore(el, ocKids(this)[0] || null);
        } else if (pos === 'beforebegin') {
            if (this.parentNode) this.parentNode.insertBefore(el, this);
            else return null;
        } else if (pos === 'afterend') {
            if (this.parentNode) this.parentNode.insertBefore(el, this.nextSibling);
            else return null;
        } else {
            throw new SyntaxError('insertAdjacentElement: invalid position ' + position);
        }
        return el;
    };

    function datasetKey(name) {
        return 'data-' + String(name).replace(/[A-Z]/g, function (c) { return '-' + c.toLowerCase(); });
    }
    Object.defineProperty(HtmlElement.prototype, 'dataset', {
        get: function () {
            var self = this;
            return new Proxy(Object.create(null), {
                get: function (_t, prop) {
                    if (typeof prop !== 'string') return undefined;
                    var k = datasetKey(prop);
                    return Object.prototype.hasOwnProperty.call(self.__attrs, k) ? self.__attrs[k] : undefined;
                },
                set: function (_t, prop, value) {
                    if (typeof prop !== 'string') return false;
                    self.setAttribute(datasetKey(prop), value);
                    return true;
                },
                deleteProperty: function (_t, prop) {
                    if (typeof prop !== 'string') return false;
                    self.removeAttribute(datasetKey(prop));
                    return true;
                },
                has: function (_t, prop) {
                    return typeof prop === 'string'
                        && Object.prototype.hasOwnProperty.call(self.__attrs, datasetKey(prop));
                },
            });
        },
        enumerable: true,
    });

    HtmlElement.prototype.append = function () {
        for (var i = 0; i < arguments.length; i++) {
            var v = arguments[i];
            this.appendChild(typeof v === 'string' ? new HtmlText(v) : v);
        }
    };
    HtmlElement.prototype.prepend = function () {
        for (var i = arguments.length - 1; i >= 0; i--) {
            var v = arguments[i];
            this.insertBefore(typeof v === 'string' ? new HtmlText(v) : v, this.__kids[0] || null);
        }
    };
    HtmlElement.prototype.before = function () {
        var p = this.parentNode;
        if (!p) return;
        for (var i = 0; i < arguments.length; i++) {
            var v = arguments[i];
            p.insertBefore(typeof v === 'string' ? new HtmlText(v) : v, this);
        }
    };
    HtmlElement.prototype.after = function () {
        var p = this.parentNode;
        if (!p) return;
        var anchor = this.nextSibling;
        for (var i = arguments.length - 1; i >= 0; i--) {
            var v = arguments[i];
            p.insertBefore(typeof v === 'string' ? new HtmlText(v) : v, anchor);
        }
    };

    HtmlElement.prototype.getTotalLength = function () {
        if (String(this.__payload.type || '').toLowerCase() !== 'path') return 0;
        var d = this.getAttribute('d');
        return d && typeof __path_total_length === 'function' ? __path_total_length(d) : 0;
    };
    HtmlElement.prototype.getBBox = function () {
        if (String(this.__payload.type || '').toLowerCase() === 'path') {
            var d = this.getAttribute('d');
            if (d && typeof __path_bbox === 'function') {
                var b = __path_bbox(d);
                return { x: b[0], y: b[1], width: b[2], height: b[3] };
            }
        }
        return { x: 0, y: 0, width: 0, height: 0 };
    };

    function reportClassChange(el) {
        var p = el && el.parentNode;
        if (p && p.nodeType === 1) { recordTreeChange(p); }
        else if (el) { recordTreeChange(el); }
    }

    function attachClassList(el) {
        var face = {
            add: function () {
                var cls = elClasses(el);
                for (var i = 0; i < arguments.length; i++) {
                    var c = String(arguments[i]);
                    if (c && cls.indexOf(c) < 0) cls.push(c);
                }
                el.__payload.className = cls.join(' ');
                reportClassChange(el);
            },
            remove: function () {
                var cls = elClasses(el);
                for (var i = 0; i < arguments.length; i++) {
                    var at = cls.indexOf(String(arguments[i]));
                    if (at >= 0) cls.splice(at, 1);
                }
                el.__payload.className = cls.join(' ');
                reportClassChange(el);
            },
            toggle: function (c, force) {
                var cls = elClasses(el);
                var at = cls.indexOf(String(c));
                var want = force === undefined ? at < 0 : !!force;
                if (want && at < 0) { cls.push(String(c)); }
                else if (!want && at >= 0) cls.splice(at, 1);
                el.__payload.className = cls.join(' ');
                reportClassChange(el);
                return want;
            },
            replace: function (oldC, newC) {
                var cls = elClasses(el);
                var at = cls.indexOf(String(oldC));
                var nc = String(newC);
                if (nc && nc.indexOf(' ') >= 0) throw new SyntaxError('classList.replace: token contains whitespace');
                if (at < 0) return false;
                cls[at] = nc;
                el.__payload.className = cls.join(' ');
                reportClassChange(el);
                return true;
            },
            contains: function (c) { return elClasses(el).indexOf(String(c)) >= 0; },
        };
        Object.defineProperty(face, 'value', { get: function () { return el.__payload.className || ''; } });
        return face;
    }

    function ocBox4(raw) {
        return {
            left: Number(raw.left) || 0,
            top: Number(raw.top) || 0,
            width: Number(raw.width) || 0,
            height: Number(raw.height) || 0,
        };
    }

    function boxOf(el) {
        var id = el.__payload.id;
        var declaredText = el.__payload.text || '';
        var box = null;
        if (typeof __read_layout_box === 'function') {
            var laid = __read_layout_box(id);
            if (laid && (Number(laid.width) > 0 || Number(laid.height) > 0)) {
                box = ocBox4(laid);
            }
        }
        if (!box) {
            var raw = (typeof __read_box === 'function' && __read_box(id)) || {};
            box = ocBox4(raw);
        }
        if (box.width === 0 && typeof __text_element_boxes === 'function') {
            var ownInk = (__text_element_boxes(id, []) || [])[0];
            if (ownInk && Number(ownInk.width) > 0) {
                box.width = Number(ownInk.width);
                box.height = Math.max(box.height, Number(ownInk.height) || 0);
            }
        }
        if (box.width === 0 && typeof __measure_text_px === 'function'
            && declaredText) {
            box.width = Number(__measure_text_px(id, declaredText)) || 0;
        }
        var slot = id + ':t';
        if ((box.width === 0 || box.height === 0) && typeof __read_layout_box === 'function') {
            var slotLaid = __read_layout_box(slot);
            if (slotLaid) Object.assign(box, ocBox4(slotLaid));
        }
        if ((box.width === 0 || box.height === 0) && typeof __text_element_boxes === 'function') {
            var slotInk = (__text_element_boxes(slot, []) || [])[0];
            if (slotInk) Object.assign(box, ocBox4(slotInk));
        }
        return box;
    }

    function decodeImgFace(self, url) {
        var len = __opencatAssetStat(url);
        if (len <= 0) return false;
        var bytes = new Uint8Array(len);
        __opencatAssetReadInto(url, bytes);
        var plain = Array.from(bytes);
        if (typeof __image_decode_pixels !== 'function') return false;
        var decoded = __image_decode_pixels(plain);
        if (!decoded || !decoded.rgba) return false;
        var rgba = new Uint8Array(decoded.rgba);
        self.__ocPixels = { width: decoded.width, height: decoded.height, rgba: rgba };
        self.naturalWidth = self.width = decoded.width;
        self.naturalHeight = self.height = decoded.height;
        return true;
    }
    Object.defineProperty(HtmlElement.prototype, 'src', {
        get: function () { return this.__payload.src || ''; },
        set: function (v) {
            this.setAttribute('src', v);
            var self = this;
            if (String(this.__payload.uaTag || '') !== 'img') return;
            Promise.resolve().then(function () {
                var url = self.__payload.src || '';
                var ok = typeof __opencatAssetStat === 'function' && __opencatAssetStat(url) >= 0;
                if (ok && typeof __opencatAssetReadInto === 'function') {
                    ok = decodeImgFace(self, url);
                }
                self.complete = true;
                self.dispatchEvent({ type: ok ? 'load' : 'error', target: self });
            });
        },
    });

    function tfParseNum(v, def) {
        var n = parseFloat(v);
        return isFinite(n) ? n : def;
    }
    function tfMul(M, N) {
        return [
            M[0] * N[0] + M[2] * N[1],
            M[1] * N[0] + M[3] * N[1],
            M[0] * N[2] + M[2] * N[3],
            M[1] * N[2] + M[3] * N[3],
            M[0] * N[4] + M[2] * N[5] + M[4],
            M[1] * N[4] + M[3] * N[5] + M[5],
        ];
    }
    function tfMatrixFrom(str) {
        var m = [1, 0, 0, 1, 0, 0];
        if (!str) return m;
        var re = /(matrix|translateX|translateY|translate|scaleX|scaleY|scale|rotate|skewX|skewY)\(([^)]*)\)/g;
        var match;
        while ((match = re.exec(str)) !== null) {
            var name = match[1];
            var args = match[2]
                .split(/[\s,]+/)
                .filter(function (t) { return t.length; })
                .map(function (t) { return t.replace(/px$/, ''); });
            var fn = null;
            if (name === 'matrix') {
                fn = [
                    tfParseNum(args[0], 1), tfParseNum(args[1], 0),
                    tfParseNum(args[2], 0), tfParseNum(args[3], 1),
                    tfParseNum(args[4], 0), tfParseNum(args[5], 0),
                ];
            } else if (name === 'translate') {
                fn = [1, 0, 0, 1, tfParseNum(args[0], 0), tfParseNum(args[1], 0)];
            } else if (name === 'translateX') {
                fn = [1, 0, 0, 1, tfParseNum(args[0], 0), 0];
            } else if (name === 'translateY') {
                fn = [1, 0, 0, 1, 0, tfParseNum(args[0], 0)];
            } else if (name === 'scale') {
                var s = tfParseNum(args[0], 1);
                fn = [s, 0, 0, args[1] === undefined ? s : tfParseNum(args[1], s), 0, 0];
            } else if (name === 'scaleX') {
                fn = [tfParseNum(args[0], 1), 0, 0, 1, 0, 0];
            } else if (name === 'scaleY') {
                fn = [1, 0, 0, tfParseNum(args[0], 1), 0, 0];
            } else if (name === 'rotate') {
                var a = (tfParseNum(args[0], 0) * Math.PI) / 180;
                fn = [Math.cos(a), Math.sin(a), -Math.sin(a), Math.cos(a), 0, 0];
            } else if (name === 'skewX') {
                fn = [1, 0, Math.tan((tfParseNum(args[0], 0) * Math.PI) / 180), 1, 0, 0];
            } else if (name === 'skewY') {
                fn = [1, Math.tan((tfParseNum(args[0], 0) * Math.PI) / 180), 0, 1, 0, 0];
            }
            if (fn) m = tfMul(m, fn);
        }
        return m;
    }
    function tfOrigin(str, w, h) {
        var ox = w * 0.5;
        var oy = h * 0.5;
        if (str) {
            var parts = String(str).trim().split(/\s+/);
            if (parts.length) {
                if (parts[0].indexOf('%') >= 0) ox = (w * tfParseNum(parts[0], 50)) / 100;
                else ox = tfParseNum(parts[0], ox);
                if (parts.length > 1) {
                    if (parts[1].indexOf('%') >= 0) oy = (h * tfParseNum(parts[1], 50)) / 100;
                    else oy = tfParseNum(parts[1], oy);
                }
            }
        }
        return [ox, oy];
    }
    function visualBoxOf(el) {
        var chain = [];
        for (var cur = el; cur && cur.nodeType === 1; cur = cur.parentNode) chain.push(cur);
        chain.reverse();
        var acc = [1, 0, 0, 1, 0, 0];
        var prev = null;
        var selfBox = null;
        for (var i = 0; i < chain.length; i++) {
            var node = chain[i];
            var box = boxOf(node);
            if (!box) continue;
            var relX = prev ? box.left - prev.left : box.left;
            var relY = prev ? box.top - prev.top : box.top;
            var tf = 'none';
            var origin = '';
            try {
                var cs = computedStyleFor(node);
                tf = String(cs.transform || 'none');
                origin = String(cs.transformOrigin || '');
            } catch (e) {}
            var F = tf === 'none' || !tf ? [1, 0, 0, 1, 0, 0] : tfMatrixFrom(tf);
            var o = tfOrigin(origin, box.width, box.height);
            var S = tfMul([1, 0, 0, 1, o[0], o[1]], tfMul(F, [1, 0, 0, 1, -o[0], -o[1]]));
            acc = tfMul(tfMul(acc, [1, 0, 0, 1, relX, relY]), S);
            prev = box;
            if (node === el) selfBox = box;
        }
        if (!selfBox) return boxOf(el);
        var xs = [0, selfBox.width, 0, selfBox.width];
        var ys = [0, 0, selfBox.height, selfBox.height];
        var minX = Infinity;
        var minY = Infinity;
        var maxX = -Infinity;
        var maxY = -Infinity;
        for (var k = 0; k < 4; k++) {
            var pxx = acc[0] * xs[k] + acc[2] * ys[k] + acc[4];
            var pyy = acc[1] * xs[k] + acc[3] * ys[k] + acc[5];
            if (pxx < minX) minX = pxx;
            if (pxx > maxX) maxX = pxx;
            if (pyy < minY) minY = pyy;
            if (pyy > maxY) maxY = pyy;
        }
        return { left: minX, top: minY, width: maxX - minX, height: maxY - minY };
    }
    HtmlElement.prototype.getBoundingClientRect = function () {
        var b = visualBoxOf(this);
        return {
            x: b.left, y: b.top, left: b.left, top: b.top,
            right: b.left + b.width, bottom: b.top + b.height,
            width: b.width, height: b.height,
        };
    };
    Object.defineProperty(HtmlElement.prototype, 'offsetWidth', { get: function () { return Math.round(boxOf(this).width); } });
    Object.defineProperty(HtmlElement.prototype, 'offsetHeight', { get: function () { return Math.round(boxOf(this).height); } });
    function offsetOrigin(el) {
        for (var cur = el.parentNode; cur; cur = cur.parentNode) {
            var cid = cur.__payload && cur.__payload.id;
            if (!cid) continue;
            var pos = '';
            if (typeof __read_style_value === 'function') {
                pos = String(__read_style_value(cid, 'position') || '');
            }
            if (!pos && typeof readStyle === 'function') pos = readStyle(cid, 'position');
            if (pos) return boxOf(cur);
        }
        return { left: 0, top: 0 };
    }
    function offsetDim(el, axis) {
        var b = boxOf(el);
        var o = offsetOrigin(el);
        return Math.round(b[axis] - (o[axis] || 0));
    }
    Object.defineProperty(HtmlElement.prototype, 'offsetLeft', { get: function () { return offsetDim(this, 'left'); } });
    Object.defineProperty(HtmlElement.prototype, 'offsetTop', { get: function () { return offsetDim(this, 'top'); } });
    function borderBoxFrame(el) {
        var id = el.__payload && el.__payload.id;
        if (!id || typeof __read_style_value !== 'function') return [0, 0];
        var num = function (v) { return v === null || v === undefined ? null : Number(v) || 0; };
        var top = num(__read_style_value(id, 'borderTopWidth'));
        var bottom = num(__read_style_value(id, 'borderBottomWidth'));
        var left = num(__read_style_value(id, 'borderLeftWidth'));
        var right = num(__read_style_value(id, 'borderRightWidth'));
        var uniform = num(__read_style_value(id, 'borderWidth'));
        if (uniform === null) {
            return [(left || 0) + (right || 0), (top || 0) + (bottom || 0)];
        }
        return [
            (left === null ? uniform : left) + (right === null ? uniform : right),
            (top === null ? uniform : top) + (bottom === null ? uniform : bottom),
        ];
    }
    Object.defineProperty(HtmlElement.prototype, 'clientWidth', {
        get: function () {
            return Math.max(0, boxOf(this).width - borderBoxFrame(this)[0]);
        },
    });
    Object.defineProperty(HtmlElement.prototype, 'parentElement', {
        get: function () {
            var p = this.parentNode;
            return p && p.nodeType === 1 ? p : null;
        },
    });
    Object.defineProperty(HtmlElement.prototype, 'clientHeight', {
        get: function () {
            var b = boxOf(this);
            var h = Math.max(0, b.height - borderBoxFrame(this)[1]);
            if (globalThis.__ocTraceJs && typeof __ocStderr === 'function') {
                __ocStderr('[clientH] id=' + this.__payload.id + ' h=' + h.toFixed(1) + ' top=' + b.top.toFixed(1));
            }
            return h;
        },
    });
    function isDisplayNone(el) {
        try {
            return String(computedStyleFor(el).display || '') === 'none';
        } catch (e) {
            return false;
        }
    }
    function nodeVisualMatrix(el, acc, parentBox) {
        var box = boxOf(el);
        var tf = 'none';
        var origin = '';
        try {
            var cs = computedStyleFor(el);
            tf = String(cs.transform || 'none');
            origin = String(cs.transformOrigin || '');
        } catch (e) {}
        var F = tf === 'none' || !tf ? [1, 0, 0, 1, 0, 0] : tfMatrixFrom(tf);
        var o = tfOrigin(origin, box.width, box.height);
        var S = tfMul([1, 0, 0, 1, o[0], o[1]], tfMul(F, [1, 0, 0, 1, -o[0], -o[1]]));
        return tfMul(tfMul(acc, [1, 0, 0, 1, box.left - parentBox.left, box.top - parentBox.top]), S);
    }
    function contentExtent(el) {
        var box = boxOf(el);
        var extent = { bottom: box.height, right: box.width };
        var stack = [];
        var kids = el.__kids;
        for (var i = 0; kids && i < kids.length; i++) {
            if (kids[i].nodeType !== 1 || isDisplayNone(kids[i])) continue;
            stack.push([kids[i], [1, 0, 0, 1, 0, 0], box]);
        }
        while (stack.length) {
            var entry = stack.pop();
            var node = entry[0];
            var m = nodeVisualMatrix(node, entry[1], entry[2]);
            var nb = boxOf(node);
            for (var k = 0; k < 4; k++) {
                var lx = k & 1 ? nb.width : 0;
                var ly = k & 2 ? nb.height : 0;
                var py = m[1] * lx + m[3] * ly + m[5];
                var px = m[0] * lx + m[2] * ly + m[4];
                if (py > extent.bottom) extent.bottom = py;
                if (px > extent.right) extent.right = px;
            }
            var ck = node.__kids;
            for (var j = 0; ck && j < ck.length; j++) {
                if (ck[j].nodeType !== 1 || isDisplayNone(ck[j])) continue;
                stack.push([ck[j], m, nb]);
            }
        }
        return extent;
    }
    Object.defineProperty(HtmlElement.prototype, 'scrollHeight', {
        get: function () {
            var box = boxOf(this);
            var ext = contentExtent(this);
            if (globalThis.__ocTraceJs && typeof __ocStderr === 'function') {
                __ocStderr('[scrollH] id=' + this.__payload.id + ' h=' + box.height.toFixed(1) + ' top=' + box.top.toFixed(1) + ' extBottom=' + ext.bottom.toFixed(1));
            }
            return Math.max(box.height, ext.bottom);
        },
    });
    Object.defineProperty(HtmlElement.prototype, 'scrollWidth', {
        get: function () {
            var box = boxOf(this);
            return Math.max(box.width, contentExtent(this).right);
        },
    });
    Object.defineProperty(HtmlElement.prototype, 'offsetParent', {
        get: function () {
            for (var cur = this.parentNode; cur; cur = cur.parentNode) {
                if (cur === rootFace) return documentFace.body;
            }
            return null;
        },
    });
    HtmlElement.prototype.querySelector = function (sel) {
        var list = queryAll([this], sel);
        return list.length ? list[0] : null;
    };
    HtmlElement.prototype.querySelectorAll = function (sel) { return queryAll([this], sel); };
    HtmlElement.prototype.getElementsByTagName = function (tag) { return byTagNames([this], tag); };
    HtmlElement.prototype.matches = function (sel) {
        var parsed = parseSelector(sel);
        return !!parsed && matchesSelectorScoped(this, parsed, null);
    };

    function isSyntheticTextRun(el) {
        return el.__payload.type === 'p' && !el.__payload.uaTag;
    }
    function escapeHtmlText(t) {
        return String(t).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    }
    function escapeHtmlAttr(t) {
        return String(t)
            .replace(/&/g, '&amp;')
            .replace(/"/g, '&quot;')
            .replace(/</g, '&lt;')
            .replace(/>/g, '&gt;');
    }
    function openTagOf(el) {
        var s = '<' + elTag(el);
        if (el.__payload.className) s += ' class="' + escapeHtmlAttr(el.__payload.className) + '"';
        if (el.__payload.style) s += ' style="' + escapeHtmlAttr(el.__payload.style) + '"';
        for (var an in el.__attrs) {
            if (an === 'id' || an === 'class' || an === 'style') continue;
            s += ' ' + an + '="' + escapeHtmlAttr(el.__attrs[an]) + '"';
        }
        return s;
    }
    function serializeHtml(el) {
        var s = escapeHtmlText(el.__payload.text || '');
        el.__kids.forEach(function (k) {
            if (k.nodeType === 3) s += k.data.replace(/&/g, '&amp;').replace(/</g, '&lt;');
            else if (k.nodeType === 1) {
                if (k.__payload.__svgInline !== undefined) {
                    s += k.__payload.__svgInline;
                    return;
                }
                if (isSyntheticTextRun(k)) {
                    s += serializeHtml(k);
                    return;
                }
                var tag = elTag(k);
                var voidTag = tag === 'br' || tag === 'img' || tag === 'hr' || tag === 'input';
                s += openTagOf(k);
                if (voidTag) {
                    s += '>';
                    return;
                }
                s += '>';
                s += serializeHtml(k);
                s += '</' + tag + '>';
            }
        });
        return s;
    }

    function materializeFragmentNode(node, parent) {
        if (node.text !== undefined) return new HtmlText(node.text);
        if (node.tag === 'svg') {
            var svgLen = function (name) {
                var m = /^\s*(\d+(?:\.\d+)?)(?:px)?\s*$/.exec(String(node.attrs[name] || ''));
                return m ? parseFloat(m[1]) : undefined;
            };
            var svgPayload = {
                type: 'svg',
                id: node.attrs['id'] || nextSynthId('svg'),
                className: node.attrs['class'] || '',
                style: node.attrs['style'] || '',
                width: svgLen('width'),
                height: svgLen('height'),
                preserveAspectRatio: node.attrs['preserveAspectRatio'],
                __svgInline: xmlSerialize(node),
            };
            delete node.attrs['id'];
            var svgEl = createElementFace(svgPayload);
            svgEl.parentNode = parent;
            if (node.attrs['viewBox'] !== undefined) svgEl.__attrs['viewbox'] = String(node.attrs['viewBox']);
            nodes[svgPayload.id] = svgEl;
            attachSvgQueryFaces(svgEl, svgPayload.__svgInline);
            return svgEl;
        }
        var payload = {
            type: normalizeEngineTag(node.tag),
            uaTag: node.tag,
            id: nextSynthId(node.tag),
            className: node.attrs['class'] || '',
            style: node.attrs['style'] || '',
        };
        delete node.attrs['class'];
        delete node.attrs['style'];
        var bag = Object.create(null);
        for (var a in node.attrs) {
            if (a === 'src') payload.src = node.attrs[a];
            else if (a === 'id') payload.id = node.attrs[a];
            else if (extension && extension.isProtocolAttr(a)) {
                var proto = extension.readElementAttr(a, node.attrs[a]);
                if (proto) Object.assign(payload, proto);
                else bag[a] = node.attrs[a];
            }
            else bag[a] = node.attrs[a];
        }
        var el = createElementFace(payload);
        el.parentNode = parent;
        el.__attrs = bag;
        node.kids.forEach(function (kid) { el.__kids.push(materializeFragmentNode(kid, el)); });
        nodes[payload.id] = el;
        return el;
    }

    var putSeq = 0;
    function isAttached(el) {
        return !!(el && el.parentNode);
    }
    HtmlElement.prototype.getContext = function (kind) {
        var self = this;
        var k = String(kind).toLowerCase();
        function gpuContext(cacheKey, type) {
            if (self[cacheKey]) return self[cacheKey];
            if (typeof ctx === 'undefined' || !ctx || typeof ctx.getContext !== 'function') return null;
            var gw = Math.max(1, Number(self.__payload.width) || 300);
            var gh = Math.max(1, Number(self.__payload.height) || 150);
            self[cacheKey] = ctx.getContext(self.__payload.id, type, {}, gw, gh, 0, 0);
            return self[cacheKey];
        }
        if (k === 'webgl2' || k === 'webgl' || k === 'experimental-webgl') {
            return gpuContext('__glCtx', k === 'webgl2' ? 'webgl2' : 'webgl');
        }
        if (k === 'webgpu') return gpuContext('__wgpuCtx', 'webgpu');
        if (k !== '2d') return null;
        if (self.__ctx2d) return self.__ctx2d;
        if (typeof ctx === 'undefined' || !ctx || typeof ctx.getContext !== 'function') return null;
        var streamId = isAttached(self)
            ? String(self.__payload.id)
            : '__oc_offscreen_html_' + String(self.__payload.id).replace(/[^A-Za-z0-9_:-]/g, '_');
        if (!isAttached(self)) {
            self.__offscreenId = streamId;
            htmlOffscreenById[streamId] = self;
        }
        var ckFace = null;
        function ensureCk() {
            if (ckFace) return ckFace;
            try { ckFace = ctx.getContext(streamId, '2d'); } catch (e) { ckFace = null; }
            if (ckFace && !isAttached(self)) {
                Object.defineProperty(ckFace, 'canvas', {
                    get: function () { return self; },
                    configurable: true,
                });
            }
            self.__ckFace = ckFace;
            return ckFace;
        }
        self.__ctx2d = new Proxy({}, {
            get: function (_t, prop) {
                if (prop === 'canvas') return self;
                if (prop === 'createImageData') {
                    return function (w, h) {
                        var ww = Math.max(1, Math.round(Number(w) || 1));
                        var hh = Math.max(1, Math.round(Number(h) || 1));
                        return { width: ww, height: hh, data: new Uint8ClampedArray(ww * hh * 4) };
                    };
                }
                if (prop === 'putImageData') {
                    return function (img, dx, dy, dirtyX, dirtyY, dirtyWidth, dirtyHeight) {
                        if (!img || !img.data || typeof __opencatPutImageData !== 'function') return;
                        var dxx = Number(dx) || 0;
                        var dyy = Number(dy) || 0;
                        var u8;
                        var w = img.width;
                        var h = img.height;
                        if (dirtyX !== undefined || dirtyY !== undefined
                            || dirtyWidth !== undefined || dirtyHeight !== undefined) {
                            var clipped = typeof globalThis.__ocPutImageDataDirtyRect === 'function'
                                ? globalThis.__ocPutImageDataDirtyRect(
                                    img,
                                    dirtyX | 0, dirtyY | 0,
                                    dirtyWidth === undefined ? img.width : dirtyWidth | 0,
                                    dirtyHeight === undefined ? img.height : dirtyHeight | 0
                                )
                                : null;
                            if (!clipped) return;
                            dxx += clipped.dx;
                            dyy += clipped.dy;
                            u8 = clipped.data;
                            w = clipped.width;
                            h = clipped.height;
                        } else {
                            u8 = img.data instanceof Uint8Array
                                ? img.data
                                : new Uint8Array(img.data.buffer, img.data.byteOffset, img.data.byteLength);
                        }
                        putSeq += 1;
                        var t = Number(globalThis.__ocSeekT);
                        __opencatPutImageData(
                            streamId,
                            'html-put:' + streamId + ':' + t + ':' + putSeq,
                            u8,
                            dxx,
                            dyy,
                            w,
                            h
                        );
                    };
                }
                if (prop === 'getImageData') {
                    var reader = ensureCk();
                    if (!reader) throw new Error('getImageData: 2D recording face unavailable');
                    return reader.getImageData.bind(reader);
                }
                var c = ensureCk();
                if (c && c[prop] !== undefined) {
                    var cv = c[prop];
                    return typeof cv === 'function' ? cv.bind(c) : cv;
                }
                return undefined;
            },
            set: function (_t, prop, value) {
                var c = ensureCk();
                if (c && c[prop] !== undefined) {
                    c[prop] = value;
                    return true;
                }
                return true;
            },
        });
        return self.__ctx2d;
    };
    function resetCanvasBitmap(el) {
        var face = el.__ckFace;
        if (face && typeof face.__ocResetBitmap === 'function') face.__ocResetBitmap();
        htmlOffscreenReset(el);
    }
    function defCanvasDim(key, canvasDefault) {
        Object.defineProperty(HtmlElement.prototype, key, {
            get: function () { return Number(this.__payload[key]) || (this.__payload.type === 'canvas' ? canvasDefault : undefined); },
            set: function (v) {
                this.__payload[key] = Number(v);
                resetCanvasBitmap(this);
                forwardCanvasSurfaceResize(this);
            },
        });
    }
    defCanvasDim('width', 300);
    defCanvasDim('height', 150);
    function forwardCanvasSurfaceResize(el) {
        var ctx = el.__wgpuCtx;
        if (ctx && typeof ctx.__ocResize === 'function') {
            ctx.__ocResize(Number(el.__payload.width) || 0, Number(el.__payload.height) || 0);
        }
    }

    function normalizeSeedPayload(p) {
        return extension
            ? extension.readSeedProtocol(p)
            : p;
    }

    function materializeSeed(payload, parent) {
        normalizeSeedPayload(payload);
        var el = createElementFace(payload);
        el.parentNode = parent;
        nodes[payload.id] = el;
        if (payload.type === 'svg') attachSvgQueryFaces(el, payload.inline || payload.__svgInline);
        if (payload.type === 'p' && !payload.uaTag && payload.text !== undefined) {
            var t = new HtmlText(payload.text);
            t.parentNode = parent;
            return t;
        }
        var kids = payload.children || [];
        for (var i = 0; i < kids.length; i++) {
            var k = kids[i];
            if (k.type === 'p' && !k.uaTag && k.text !== undefined) {
                var tf = new HtmlText(k.text);
                tf.parentNode = el;
                el.__kids.push(tf);
                continue;
            }
            el.__kids.push(materializeSeed(k, el));
        }
        return el;
    }

    if (extension) {
        extension.installTimelinesRegistry(globalThis.window);
    }

    globalThis.__ocHtmlAfterScripts = function () {
        hoistWindowGlobals();
    };

    function hoistWindowGlobals() {
        if (typeof window !== 'object' || !window || window === globalThis) return;
        Object.keys(window).forEach(function (key) {
            if (key in globalThis) return;
            var desc = Object.getOwnPropertyDescriptor(window, key);
            if (desc && 'value' in desc) globalThis[key] = desc.value;
        });
    }

    var __ocLocationIsNav = globalThis.__ocHtmlLocationIsNav === true;
    var __ocHostLocation = (typeof globalThis.location === 'object' && globalThis.location) || null;
    var __ocDocLocation = __ocLocationIsNav
        ? { href: '', pathname: '/', search: '', hash: '', origin: '' }
        : __ocHostLocation;
    globalThis.__ocHtmlSetLocationFace = function (href, pathname) {
        if (__ocLocationIsNav) {
            __ocDocLocation.href = href;
            __ocDocLocation.pathname = pathname;
            return;
        }
        if (__ocHostLocation) {
            __ocHostLocation.href = href;
            __ocHostLocation.pathname = pathname;
        }
    };
    function byTagNames(rootList, tag) {
        var t = String(tag == null ? '' : tag).toLowerCase();
        var out = [];
        for (var i = 0; i < rootList.length; i++) {
            var root = rootList[i];
            if (!root) continue;
            var all = [root].concat(walkAll(root, []));
            for (var j = 0; j < all.length; j++) {
                if (t === '*' || elTag(all[j]) === t) out.push(all[j]);
            }
        }
        return out;
    }
    var documentFace = {
        nodeType: 9,
        documentElement: null, // 物化后指 rootFace
        body: null,
        head: null,
        title: '',
        readyState: 'complete',
        activeElement: null,
        location: __ocDocLocation,
        getElementById: function (id) {
            var el = nodes[String(id)];
            return el === undefined ? null : el;
        },
        docCandidates: function () {
            var all = [rootFace].concat(walkAll(rootFace, []));
            if (this.head && this.head !== rootFace) {
                all.push(this.head);
                all = all.concat(walkAll(this.head, []));
            }
            return all;
        },
        querySelector: function (sel) {
            var parsed = parseSelector(sel);
            if (!parsed) return null;
            var list = this.docCandidates().filter(function (el) { return matchesSelectorScoped(el, parsed, null); });
            return list.length ? list[0] : null;
        },
        querySelectorAll: function (sel) {
            var parsed = parseSelector(sel);
            if (!parsed) return [];
            return this.docCandidates().filter(function (el) { return matchesSelectorScoped(el, parsed, null); });
        },
        getElementsByTagName: function (tag) { return byTagNames([rootFace], tag); },
        createElement: function (tag) {
            var t = String(tag || 'div').toLowerCase();
            var payload = {
                type: normalizeEngineTag(t),
                uaTag: t,
                id: nextSynthId(t),
                className: '',
                style: '',
            };
            var el = createElementFace(payload);
            nodes[payload.id] = el;
            if (t === 'template') {
                Object.defineProperty(el, 'content', { get: function () { return el; } });
            }
            return el;
        },
        createElementNS: function (ns, tag) {
            var nsStr = String(ns == null ? '' : ns);
            if (nsStr.toLowerCase() === 'http://www.w3.org/2000/svg') {
                return createSvgElementFace(tag);
            }
            return this.createElement(tag);
        },
        createTextNode: function (text) { return new HtmlText(text); },
        createComment: function (text) { return new CommentFace(text); },
        createDocumentFragment: function () { return new FragmentFace(); },
        addEventListener: function () {},
        removeEventListener: function () {},
        fonts: {
            ready: Promise.resolve(),
            check: function () { return true; },
            load: function () { return Promise.resolve([]); },
            addEventListener: function () {},
            removeEventListener: function () {},
            has: function () { return true; },
        },
        dispatchEvent: function () { return true; },
        getElementsByClassName: function (cls) {
            var wanted = String(cls || '').split(/\s+/).filter(Boolean);
            if (!wanted.length) return [];
            var all = [rootFace].concat(walkAll(rootFace, []));
            return all.filter(function (el) {
                var have = String((el.__payload && el.__payload.className) || '').split(/\s+/).filter(Boolean);
                return wanted.every(function (w) { return have.indexOf(w) >= 0; });
            });
        },
        currentScript: null,
    };
    if (globalThis.__ocHtmlDocumentFace) {
        documentFace = Object.assign(globalThis.__ocHtmlDocumentFace, documentFace);
    } else {
        globalThis.__ocHtmlDocumentFace = documentFace;
    }

    globalThis.__ocHtmlOffscreenById = function (id) {
        return htmlOffscreenById[String(id)] || null;
    };
    globalThis.__ocHtmlCanvasById = function (id) {
        var el = nodes[String(id)];
        if (!el || !el.__payload) return null;
        return {
            width: Number(el.__payload.width) || 300,
            height: Number(el.__payload.height) || 150,
        };
    };
    function htmlOffscreenReset(el) {
        var id = el.__offscreenId;
        if (!id) return;
        if (typeof __opencatOffscreenReset === 'function') __opencatOffscreenReset(id);
        if (typeof globalThis.__ocInvalidateOffscreenRaster === 'function') {
            globalThis.__ocInvalidateOffscreenRaster(id);
        }
    }
    globalThis.__ocHtmlResetFrame = function (seedJson) {
        if (seedJson) seed = seedJson;
        try {
            var lt = globalThis.lottie || (typeof window !== 'undefined' && window ? window.lottie : null);
            if (lt && typeof lt.getRegisteredAnimations === 'function') {
                var anims = lt.getRegisteredAnimations();
                for (var li = 0; li < anims.length; li++) {
                    var anim = anims[li];
                    if (anim && typeof anim.destroy === 'function') {
                        try { anim.destroy(); } catch (e2) { /* 已失效的动画忽略 */ }
                    }
                }
            }
        } catch (e) { /* lottie 未加载时跳过 */ }
        nodes = Object.create(null);
        rootFace = null;
        synthSeq = 0;
        if (typeof __gl_reset_handles === 'function') __gl_reset_handles();
        if (typeof __ocGlBeginFrameStreams === 'function') __ocGlBeginFrameStreams();
        if (!seed) return;
        rootFace = materializeSeed(seed.tree, null);
        documentFace.documentElement = rootFace;
        documentFace.body = rootFace;
        var headFace = createElementFace({
            type: 'div',
            uaTag: 'head',
            id: 'oc-doc-head',
            className: '',
            style: 'display:none',
        });
        nodes[headFace.__payload.id] = headFace;
        documentFace.head = headFace;
        var headMeta = (seed && seed.head_meta) || [];
        for (var hm = 0; hm < headMeta.length; hm++) {
            var metaFace = createElementFace({
                type: 'div',
                uaTag: 'meta',
                id: nextSynthId('meta'),
                className: '',
                style: '',
            });
            nodes[metaFace.__payload.id] = metaFace;
            var metaPairs = headMeta[hm] || [];
            for (var mp = 0; mp < metaPairs.length; mp++) {
                metaFace.setAttribute(metaPairs[mp][0], String(metaPairs[mp][1]));
            }
            headFace.appendChild(metaFace);
        }
    };

    globalThis.__ocHtmlBeginFrame = function () {
        seekStarted = true;
        putSeq = 0;
        if (typeof __ocGlBeginFrameStreams === 'function') __ocGlBeginFrameStreams();
    };

    globalThis.__ocHtmlExtract = function () {
        extractDone = true;
        globalThis.__ocHtmlExtractDone = true;
        var runtimeCss = '';
        function collectStyle(el, depth) {
            if (!el || depth > 24) return;
            var kids = el.__kids || [];
            for (var i = 0; i < kids.length; i++) {
                var k = kids[i];
                if (k.nodeType !== 1) continue;
                var tag = String((k.__payload && (k.__payload.uaTag || k.__payload.type)) || '').toLowerCase();
                if (tag === 'style') runtimeCss += (k.textContent || '') + '\n';
                collectStyle(k, depth + 1);
            }
        }
        collectStyle(documentFace.head, 0);
        if (documentFace.head !== rootFace) collectStyle(rootFace, 0);
        var baseCss = seed ? seed.css : '';
        return {
            html: true,
            meta: seed ? seed.meta : {},
            css: runtimeCss ? (baseCss ? runtimeCss + baseCss : runtimeCss) : baseCss,
            tree: [serializeNode(rootFace)],
        };
    };

    function computedStyleFor(el) {
        var id = el && el.__payload ? el.__payload.id : null;
        var defaults = {
            transform: 'none',
            opacity: '1',
            visibility: 'visible',
            display: 'block',
            color: 'rgb(0, 0, 0)',
        };
        function customValue(name) {
            for (var cur = el; cur; cur = cur.parentNode) {
                var cid = cur.__payload ? cur.__payload.id : null;
                if (!cid) continue;
                var v = readStyle(cid, name);
                if (v !== '') return String(v);
            }
            return '';
        }
        function svgValue(name) {
            return svgComputedValue(el, name);
        }
        function usedDim(id, name) {
            if (typeof __read_layout_box !== 'function') return '';
            var laid = __read_layout_box(id);
            if (!laid) return '';
            var dim = Number(name === 'width' ? laid.width : laid.height);
            return isFinite(dim) ? dim + 'px' : '';
        }
        function resolveStyleValue(name) {
            if (id) {
                var v = readStyle(id, name);
                if (v !== '') {
                    var s = String(v);
                    if ((name === 'width' || name === 'height') && /^\d+(\.\d+)?$/.test(s)) {
                        return s + 'px';
                    }
                    return s;
                }
            }
            var sv = svgValue(name);
            if (sv !== '') return sv;
            if (id && (name === 'width' || name === 'height')) {
                var laid = usedDim(id, name);
                if (laid !== '') return laid;
            }
            return Object.prototype.hasOwnProperty.call(defaults, name) ? defaults[name] : '';
        }
        return new Proxy({}, {
            get(_t, prop) {
                if (typeof prop !== 'string') return undefined;
                if (prop === 'getPropertyValue') {
                    return function (name) {
                        var n = String(name);
                        if (n.indexOf('--') === 0) return customValue(n);
                        return resolveStyleValue(n);
                    };
                }
                if (prop.indexOf('--') === 0) return customValue(prop);
                if (prop === 'opacity' && id) {
                    var stale = globalThis.__ocOpStale || (globalThis.__ocOpStale = {});
                    if (stale[id]) {
                        delete stale[id];
                        var snap = (globalThis.__ocOpSnap || {})[id];
                        delete (globalThis.__ocOpSnap || {})[id];
                        if (snap !== undefined) return snap;
                    }
                }
                var __ret = resolveStyleValue(prop);
                if (prop === 'opacity' && id && !seekStarted) {
                    (globalThis.__ocOpSnap || (globalThis.__ocOpSnap = {}))[id] = __ret;
                }
                return __ret;
            },
        });
    }
    globalThis.getComputedStyle = computedStyleFor;
    if (ocWinFor()) {
        ocWinFor().getComputedStyle = computedStyleFor;
    }

    function defineMutable(target, name, value) {
        try {
            Object.defineProperty(target, name, {
                configurable: true,
                writable: true,
                value: value,
            });
        } catch (e) {
            if (!Object.prototype.hasOwnProperty.call(target, name)) {
                throw e;
            }
        }
    }
    defineMutable(globalThis, 'document', documentFace);
    globalThis.__ocDocument = documentFace;
    function ocWinFor() {
        return typeof globalThis.__ocWindow === 'object' ? globalThis.__ocWindow : null;
    }
    var ocWin = ocWinFor();
    if (ocWin) {
        defineMutable(ocWin, 'document', documentFace);
    }
    var hostDocument = globalThis.document;
    if (hostDocument && hostDocument !== documentFace) {
        defineMutable(hostDocument, 'currentScript', documentFace.currentScript);
    }
    globalThis.__ocHtmlSetCurrentScript = function (value) {
        documentFace.currentScript = value;
        if (hostDocument && hostDocument !== documentFace) {
            defineMutable(hostDocument, 'currentScript', value);
        }
    };

    if (typeof globalThis.MessageChannel !== 'function') {
        globalThis.MessageChannel = function () {
            var port1 = {
                onmessage: null,
                postMessage: function () {},
            };
            var port2 = {
                onmessage: null,
                postMessage: function (msg) {
                    globalThis.requestAnimationFrame(function () {
                        if (typeof port1.onmessage === 'function') port1.onmessage({ data: msg });
                    });
                },
            };
            this.port1 = port1;
            this.port2 = port2;
        };
    }
    if (typeof globalThis.queueMicrotask !== 'function') {
        globalThis.queueMicrotask = function (fn) { return Promise.resolve().then(fn); };
    }
    if (typeof globalThis.matchMedia !== 'function') {
        globalThis.matchMedia = function (query) {
            var q = String(query);
            var m = /\(\s*(min-width|max-width)\s*:\s*(-?[\d.]+)(px|em|rem)?\s*\)/i.exec(q);
            var matches = false;
            if (m) {
                var vw = Number(globalThis.innerWidth);
                var unit = (m[3] || 'px').toLowerCase();
                var scale = unit === 'em' || unit === 'rem' ? 16 : 1;
                var val = parseFloat(m[2]) * scale;
                if (isFinite(vw) && vw > 0) {
                    matches = m[1].toLowerCase() === 'min-width' ? vw >= val : vw <= val;
                }
            }
            return {
                matches: matches, media: q, onchange: null,
                addEventListener: function () {}, removeEventListener: function () {},
                addListener: function () {}, removeListener: function () {},
                dispatchEvent: function () { return false; },
            };
        };
    }
    if (typeof globalThis.requestIdleCallback !== 'function') {
        globalThis.requestIdleCallback = function (cb) {
            return Promise.resolve().then(function () {
                cb({ didTimeout: false, timeRemaining: function () { return 1; } });
            });
        };
        globalThis.cancelIdleCallback = function () {};
    }
    if (typeof globalThis.BroadcastChannel !== 'function') {
        globalThis.BroadcastChannel = function (name) {
            this.name = String(name);
            this.onmessage = null;
            this.postMessage = function () {};
            this.close = function () {};
            this.addEventListener = function () {};
            this.removeEventListener = function () {};
        };
    }
    function makeStorage() {
        var m = {};
        return {
            getItem: function (k) { return Object.prototype.hasOwnProperty.call(m, String(k)) ? m[String(k)] : null; },
            setItem: function (k, v) { m[String(k)] = String(v); },
            removeItem: function (k) { delete m[String(k)]; },
            clear: function () { m = {}; },
            key: function (i) { var ks = Object.keys(m); return i >= 0 && i < ks.length ? ks[i] : null; },
            get length() { return Object.keys(m).length; },
        };
    }
    if (!globalThis.localStorage) globalThis.localStorage = makeStorage();
    if (!globalThis.sessionStorage) globalThis.sessionStorage = makeStorage();

    if (ocWin) {
        ['requestAnimationFrame', 'cancelAnimationFrame', 'setTimeout', 'clearTimeout',
            'setInterval', 'clearInterval', 'queueMicrotask', 'MessageChannel', 'matchMedia',
            'requestIdleCallback', 'cancelIdleCallback', 'BroadcastChannel',
            'localStorage', 'sessionStorage'].forEach(function (n) {
            if (!ocWin[n]) ocWin[n] = globalThis[n];
        });
        if (!ocWin.self) ocWin.self = ocWin;
        if (!ocWin.reportError) {
            ocWin.reportError = function (e) {
                var m = e && e.stack || String(e);
                (globalThis.__ocLogs = globalThis.__ocLogs || []).push('reportError: ' + m);
                if (typeof __ocStderr === 'function') __ocStderr('[reportError] ' + m);
            };
        }
        if (!ocWin.getSelection) ocWin.getSelection = function () { return null; };
    }
    ['Node', 'Element', 'HTMLElement', 'Text', 'Comment', 'DocumentFragment', 'SVGElement', 'ShadowRoot', 'HTMLIFrameElement'].forEach(function (n) {
        if (typeof globalThis[n] !== 'function') {
            globalThis[n] = new Function('return function ' + n + '() { throw new TypeError("Illegal constructor: ' + n + ' is not supported in this renderer"); }')();
        }
        if (ocWin && !ocWin[n]) ocWin[n] = globalThis[n];
    });

    if (!globalThis.__ocObserversInstalled) {
        globalThis.__ocObserversInstalled = true;
        var ocHub = { mo: [], ro: [], io: [] };
        var ocContains = function (anc, node) {
            var cur = node;
            while (cur) { if (cur === anc) return true; cur = cur.parentNode; }
            return false;
        };
        var ocLayoutBox = function (el) {
            if (!el || !el.__payload || !el.__payload.id) return null;
            var id = el.__payload.id;
            if (typeof __read_layout_box === 'function') {
                var raw = __read_layout_box(id);
                if (raw && Number(raw.width) > 0 && Number(raw.height) > 0) {
                    return ocBox4(raw);
                }
            }
            if (typeof __read_box === 'function') {
                var decl = __read_box(id) || {};
                var w = Number(decl.width) || 0;
                var h = Number(decl.height) || 0;
                if (w > 0 && h > 0) {
                    return {
                        left: Number(decl.left) || 0,
                        top: Number(decl.top) || 0,
                        width: w,
                        height: h,
                    };
                }
            }
            return null;
        };
        var ocRect = function (l, t, w, h) {
            return {
                x: l, y: t, left: l, top: t,
                width: w, height: h, right: l + w, bottom: t + h,
            };
        };        var ocEmit = function (label, fn, entries, face) {
            try { fn(entries, face); } catch (e) {
                if (typeof __ocStderr === 'function') __ocStderr(label + ' callback threw: ' + (e && e.stack || e));
            }
        };
        globalThis.__ocMutEnqueueAttr = function (target, name, oldValue) {
            for (var i = 0; i < ocHub.mo.length; i++) {
                var o = ocHub.mo[i];
                if (!o.connected) continue;
                for (var j = 0; j < o.targets.length; j++) {
                    var t = o.targets[j];
                    if (t.el !== target && !(t.opts.subtree && ocContains(t.el, target))) continue;
                    var hit = t.opts.attributes === true;
                    var f = t.opts.attributeFilter;
                    if (!hit && f && f.length) {
                        for (var fi = 0; fi < f.length; fi++) {
                            if (String(f[fi]).toLowerCase() === name) { hit = true; break; }
                        }
                    }
                    if (!hit) continue;
                    var merged = false;
                    for (var k = 0; k < o.queue.length; k++) {
                        if (o.queue[k].type === 'attributes' && o.queue[k].target === target && o.queue[k].attributeName === name) { merged = true; break; }
                    }
                    if (!merged) {
                        o.queue.push({
                            type: 'attributes', target: target, attributeName: name,
                            oldValue: t.opts.attributeOldValue && oldValue !== undefined ? oldValue : null,
                            addedNodes: [], removedNodes: [],
                        });
                    }
                    break;
                }
            }
        };
        globalThis.__ocMutEnqueueChildList = function (target, added, removed) {
            for (var i = 0; i < ocHub.mo.length; i++) {
                var o = ocHub.mo[i];
                if (!o.connected) continue;
                for (var j = 0; j < o.targets.length; j++) {
                    var t = o.targets[j];
                    if (!t.opts.childList) continue;
                    if (t.el !== target && !(t.opts.subtree && ocContains(t.el, target))) continue;
                    o.queue.push({
                        type: 'childList', target: target, attributeName: null, oldValue: null,
                        addedNodes: added || [], removedNodes: removed || [],
                    });
                }
            }
        };
        globalThis.__ocMutEnqueueCharData = function (node, oldValue) {
            for (var i = 0; i < ocHub.mo.length; i++) {
                var o = ocHub.mo[i];
                if (!o.connected) continue;
                for (var j = 0; j < o.targets.length; j++) {
                    var t = o.targets[j];
                    if (!t.opts.characterData) continue;
                    if (t.el !== node && !(t.opts.subtree && ocContains(t.el, node))) continue;
                    var merged = false;
                    for (var k = 0; k < o.queue.length; k++) {
                        if (o.queue[k].type === 'characterData' && o.queue[k].target === node) { merged = true; break; }
                    }
                    if (!merged) {
                        o.queue.push({
                            type: 'characterData', target: node, attributeName: null,
                            oldValue: t.opts.characterDataOldValue && oldValue !== undefined ? oldValue : null,
                            addedNodes: [], removedNodes: [],
                        });
                    }
                }
            }
        };
        var ocFlushMO = function () {
            for (var i = 0; i < ocHub.mo.length; i++) {
                var o = ocHub.mo[i];
                if (!o.connected || !o.queue.length) continue;
                var recs = o.queue;
                o.queue = [];
                ocEmit('MutationObserver', o.cb, recs, o.self);
            }
        };
        var ocFlushRO = function () {
            for (var i = 0; i < ocHub.ro.length; i++) {
                var o = ocHub.ro[i];
                if (!o.connected || !o.targets.length) continue;
                var entries = [];
                for (var j = 0; j < o.targets.length; j++) {
                    var t = o.targets[j];
                    var b = ocLayoutBox(t.el);
                    if (!b) continue;
                    if (!t.last || t.last.w !== b.width || t.last.h !== b.height) {
                        t.last = { w: b.width, h: b.height };
                        entries.push({
                            target: t.el,
                            contentRect: ocRect(0, 0, b.width, b.height),
                            borderBoxSize: [{ inlineSize: b.width, blockSize: b.height }],
                            contentBoxSize: [{ inlineSize: b.width, blockSize: b.height }],
                            devicePixelContentBoxSize: [{ inlineSize: b.width, blockSize: b.height }],
                        });
                    }
                }
                if (entries.length) ocEmit('ResizeObserver', o.cb, entries, o.self);
            }
        };
        var ocParseMargin = function (s) {
            var parts = String(s === undefined || s === null || s === '' ? '0px' : s).trim().split(/\s+/);
            var nums = [];
            for (var i = 0; i < parts.length && i < 4; i++) {
                var m = /^(-?[\d.]+)px$/.exec(parts[i]);
                nums.push(m ? parseFloat(m[1]) : 0);
            }
            if (!nums.length) nums.push(0);
            while (nums.length < 4) {
                if (nums.length === 1) nums.push(nums[0], nums[0], nums[0]);
                else if (nums.length === 2) nums.push(nums[0], nums[1]);
                else nums.push(nums[2]);
            }
            return { top: nums[0], right: nums[1], bottom: nums[2], left: nums[3], raw: nums.join('px ') + 'px' };
        };
        var ocFlushIO = function () {
            for (var i = 0; i < ocHub.io.length; i++) {
                var o = ocHub.io[i];
                if (!o.connected || !o.targets.length) continue;
                var vw = Number(globalThis.innerWidth) || 0;
                var vh = Number(globalThis.innerHeight) || 0;
                var rl = -o.margin.left;
                var rt = -o.margin.top;
                var rw = vw + o.margin.left + o.margin.right;
                var rh = vh + o.margin.top + o.margin.bottom;
                var entries = [];
                for (var j = 0; j < o.targets.length; j++) {
                    var t = o.targets[j];
                    var b = ocLayoutBox(t.el);
                    if (!b) continue;
                    var ix = Math.max(b.left, rl);
                    var iy = Math.max(b.top, rt);
                    var iw = Math.min(b.left + b.width, rl + rw) - ix;
                    var ih = Math.min(b.top + b.height, rt + rh) - iy;
                    if (iw < 0) iw = 0;
                    if (ih < 0) ih = 0;
                    var area = b.width * b.height;
                    var ratio = area > 0 ? (iw * ih) / area : 0;
                    if (ratio > 1) ratio = 1;
                    var hit = ratio > 0 && ratio >= o.thresholds[0];
                    if (!t.seen || hit !== t.hit) {
                        t.seen = true;
                        t.hit = hit;
                        t.ratio = ratio;
                        entries.push({
                            target: t.el,
                            isIntersecting: hit,
                            intersectionRatio: ratio,
                            boundingClientRect: ocRect(b.left, b.top, b.width, b.height),
                            intersectionRect: ocRect(ix, iy, iw, ih),
                            rootBounds: ocRect(rl, rt, rw, rh),
                            time: globalThis.__ocClockMs ? globalThis.__ocClockMs() : 0,
                        });
                    }
                }
                if (entries.length) ocEmit('IntersectionObserver', o.cb, entries, o.self);
            }
        };
        globalThis.__ocFlushObservers = function () {
            if (!ocHub.mo.length && !ocHub.ro.length && !ocHub.io.length) return;
            ocFlushMO();
            if (ocHub.ro.length || ocHub.io.length) {
                if (typeof __oc_invalidate_layout_probe === 'function') __oc_invalidate_layout_probe();
                ocFlushRO();
                ocFlushIO();
            }
        };
        globalThis.MutationObserver = function (cb) {
            var o = { cb: cb, connected: true, targets: [], queue: [], self: this };
            ocHub.mo.push(o);
            this.observe = function (target, options) {
                if (!target || !target.nodeType) return;
                o.connected = true;
                var opts = {
                    attributes: false, attributeFilter: null, attributeOldValue: false,
                    childList: false, subtree: false, characterData: false, characterDataOldValue: false,
                };
                if (options && typeof options === 'object') {
                    if (options.attributes) opts.attributes = true;
                    if (options.attributeFilter) opts.attributeFilter = options.attributeFilter;
                    if (options.attributeOldValue) opts.attributeOldValue = true;
                    if (options.childList) opts.childList = true;
                    if (options.subtree) opts.subtree = true;
                    if (options.characterData) opts.characterData = true;
                    if (options.characterDataOldValue) opts.characterDataOldValue = true;
                }
                for (var i = 0; i < o.targets.length; i++) {
                    if (o.targets[i].el === target) { o.targets[i].opts = opts; return; }
                }
                o.targets.push({ el: target, opts: opts });
            };
            this.unobserve = function (target) {
                for (var i = 0; i < o.targets.length; i++) {
                    if (o.targets[i].el === target) { o.targets.splice(i, 1); return; }
                }
            };
            this.disconnect = function () { o.connected = false; o.targets = []; o.queue = []; };
            this.takeRecords = function () { var q = o.queue; o.queue = []; return q; };
        };
        globalThis.ResizeObserver = function (cb) {
            var o = { cb: cb, connected: true, targets: [], self: this };
            ocHub.ro.push(o);
            this.observe = function (target) {
                if (!target || !target.nodeType) return;
                o.connected = true;
                for (var i = 0; i < o.targets.length; i++) {
                    if (o.targets[i].el === target) return;
                }
                o.targets.push({ el: target, last: null });
            };
            this.unobserve = function (target) {
                for (var i = 0; i < o.targets.length; i++) {
                    if (o.targets[i].el === target) { o.targets.splice(i, 1); return; }
                }
            };
            this.disconnect = function () { o.connected = false; o.targets = []; };
            this.takeRecords = function () { return []; };
        };
        globalThis.IntersectionObserver = function (cb, options) {
            var o = { cb: cb, connected: true, targets: [], self: this };
            ocHub.io.push(o);
            var opt = options && typeof options === 'object' ? options : {};
            var th = [];
            if (Array.isArray(opt.threshold)) {
                for (var i = 0; i < opt.threshold.length; i++) {
                    var v = Number(opt.threshold[i]);
                    if (isFinite(v)) th.push(Math.min(1, Math.max(0, v)));
                }
            } else if (typeof opt.threshold === 'number' && isFinite(opt.threshold)) {
                th.push(Math.min(1, Math.max(0, opt.threshold)));
            }
            if (!th.length) th.push(0);
            o.thresholds = th;
            o.margin = ocParseMargin(opt.rootMargin);
            this.observe = function (target) {
                if (!target || !target.nodeType) return;
                o.connected = true;
                for (var i = 0; i < o.targets.length; i++) {
                    if (o.targets[i].el === target) { o.targets[i].seen = false; return; }
                }
                o.targets.push({ el: target, seen: false, hit: false, ratio: 0 });
            };
            this.unobserve = function (target) {
                for (var i = 0; i < o.targets.length; i++) {
                    if (o.targets[i].el === target) { o.targets.splice(i, 1); return; }
                }
            };
            this.disconnect = function () { o.connected = false; o.targets = []; };
            this.takeRecords = function () { return []; };
            Object.defineProperty(this, 'root', { get: function () { return opt.root === undefined ? null : opt.root; } });
            Object.defineProperty(this, 'rootMargin', { get: function () { return o.margin.raw; } });
            Object.defineProperty(this, 'thresholds', { get: function () { return th.slice(); } });
        };
    }

    if (!globalThis.__ocVirtTimersInstalled && globalThis.__ocHtmlLocationIsNav !== true) {
        globalThis.__ocVirtTimersInstalled = true;
        var __ocTimerSeq = 0;
        var __ocTimers = [];
        var __ocTimerFloor = 0;
        globalThis.__ocVirtTimerAdvance = function (ms) {
            if (ms > __ocTimerFloor) __ocTimerFloor = ms;
        };
        globalThis.setTimeout = function (fn, ms) {
            var id = ++__ocTimerSeq;
            var delay = Number(ms);
            __ocTimers.push({
                id: id,
                due: Math.max(globalThis.__ocClockMs ? globalThis.__ocClockMs() : 0, __ocTimerFloor)
                    + (delay > 0 ? delay : 1),
                fn: fn,
            });
            return id;
        };
        globalThis.clearTimeout = function (id) {
            for (var i = 0; i < __ocTimers.length; i++) {
                if (__ocTimers[i].id === id) { __ocTimers.splice(i, 1); return; }
            }
        };
        globalThis.__ocRunDueTimers = function () {
            var now = Math.max(globalThis.__ocClockMs ? globalThis.__ocClockMs() : 0, __ocTimerFloor);
            for (var i = 0; i < __ocTimers.length;) {
                if (__ocTimers[i].due <= now) {
                    var t = __ocTimers.splice(i, 1)[0];
                    try { t.fn(); } catch (e) {
                        (globalThis.__ocLogs = globalThis.__ocLogs || []).push('timer threw: ' + (e && e.stack || e));
                    }
                } else i++;
            }
        };
        var __ocRawFlushVirt = globalThis.__ocFlushRaf;
        globalThis.__ocFlushRaf = function () { globalThis.__ocRunDueTimers(); __ocRawFlushVirt(); };
    }
    if (ocWin) {
        ocWin.setTimeout = globalThis.setTimeout;
        ocWin.clearTimeout = globalThis.clearTimeout;
    }
})();
