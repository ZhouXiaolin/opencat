(function() {
    var runtime = globalThis.__opencatAnimation;
    var hasOwn = runtime.hasOwn;

    function normalizeSelector(target) {
        if (typeof target !== 'string') {
            return target;
        }
        return target.charAt(0) === '#' ? target.slice(1) : target;
    }

    function createTarget(raw) {
        if (typeof raw === 'string') {
            return {
                kind: 'node',
                id: raw,
                raw: raw,
                node: ctx.getNode(raw),
            };
        }
        if (raw && typeof raw.set === 'function') {
            return {
                kind: 'object',
                raw: raw,
                set: function(values) {
                    raw.set(values);
                },
            };
        }
        throw new Error('invalid target');
    }

    function getDescriptorDefault(descriptor, target, key, otherValue) {
        if (typeof descriptor.inferFrom === 'function') {
            return descriptor.inferFrom(otherValue, target, key);
        }
        if (target && target.id && typeof globalThis.__read_style_value === 'function') {
            var current = globalThis.__read_style_value(target.id, key);
            if (current != null && current !== '') {
                return current;
            }
        }
        if (hasOwn(descriptor, 'defaultValue')) {
            return typeof descriptor.defaultValue === 'function'
                ? descriptor.defaultValue(target, key, otherValue)
                : descriptor.defaultValue;
        }
        if (typeof otherValue === 'number') {
            return 0;
        }
        return otherValue;
    }

    runtime.core = {
        normalizeSelector: normalizeSelector,
        createTarget: createTarget,
        getDescriptorDefault: getDescriptorDefault,
    };
})();
