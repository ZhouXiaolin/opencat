(function () {
    'use strict';
    if (globalThis.__ocHyperframes) return;

    var shared = globalThis.__ocShared;
    if (!shared) throw new Error('shared_api.js must load before hyperframes_api.js');
    var vocab = globalThis.__ocVocab;
    if (!vocab) throw new Error('protocol-vocab.generated.js must load before hyperframes_api.js');

    var SEEK_EVENT = vocab.events.SEEK;

    function dispatchSeek(timeSecs) {
        try {
            var pending = [];
            globalThis.__ocSeekPending = pending;
            globalThis.dispatchEvent(new CustomEvent(SEEK_EVENT, {
                detail: {
                    time: timeSecs,
                    waitUntil: function (promise) { pending.push(promise); },
                },
            }));
        } catch (error) {
            (globalThis.__ocLogs = globalThis.__ocLogs || []).push(
                SEEK_EVENT + ' handler threw: ' + (error && (error.stack || error))
            );
        }
    }

    function serializeTransition(el, payload, out) {
        var attrs = el && el.__attrs ? el.__attrs : {};
        var hf = attr;
        var pick = function (key, payloadKey) {
            var raw = attrs[key] !== undefined ? attrs[key] : payload[payloadKey];
            return raw === undefined || raw === null ? '' : String(raw);
        };
        var optNum = function (key, payloadKey) {
            var raw = pick(key, payloadKey);
            if (raw === '') return undefined;
            var n = parseFloat(raw);
            return isFinite(n) ? n : undefined;
        };
        var optStr = function (key, payloadKey) {
            var raw = pick(key, payloadKey);
            return raw === '' ? undefined : raw;
        };
        out.from = pick(hf.FROM, 'from');
        out.to = pick(hf.TO, 'to');
        out.effect = pick(hf.EFFECT, 'effect') || 'cut';
        if (out.duration === undefined) {
            var d = optNum(hf.DURATION, 'duration');
            if (d !== undefined) out.duration = d;
        }
        var v;
        if ((v = optStr(hf.DIRECTION, 'direction')) !== undefined) out.direction = v;
        if ((v = optStr(hf.TIMING, 'timing')) !== undefined) out.timing = v;
        if ((v = optNum(hf.DAMPING, 'damping')) !== undefined) out.damping = v;
        if ((v = optNum(hf.STIFFNESS, 'stiffness')) !== undefined) out.stiffness = v;
        if ((v = optNum(hf.MASS, 'mass')) !== undefined) out.mass = v;
        if ((v = optNum(hf.SEED, 'seed')) !== undefined) out.seed = v;
        if ((v = optNum(hf.HUE_SHIFT, 'hueShift')) !== undefined) out.hueShift = v;
        if ((v = optNum(hf.MASK_SCALE, 'maskScale')) !== undefined) out.maskScale = v;
    }

    var attr = Object.freeze(Object.assign({}, shared.attr, vocab.hfAttr));

    globalThis.__ocHyperframes = Object.assign({}, shared, {
        attr: attr,
        dispatchSeek: dispatchSeek,
        serializeTransition: serializeTransition,
    });
})();
