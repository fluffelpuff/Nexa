// Minimal, trusted test renderer. The VM never obtains these JS objects.
// This is not a production browser renderer. No network or guest JS.
/** The parent of a root node as the batch encodes it. */
const noParent = Number((1n << 64n) - 1n);

class PrivacyTestRenderer {
    /**
     * Initializes the trusted privacy test renderer.
     * @param {HTMLElement} root - Container for rendered nodes.
     * @remarks Creates an empty node index and initializes four unknown privacy signals.
     */
    constructor(root) {
        this.root = root;
        this.nodes = new Map();
        this.order = [];
        this.provider = null;
        this.state = [0, 0, 0, 0];
    }

    /**
     * Replaces the policy provider and copies the observed privacy state.
     * @param {?Object} provider - Optional trusted protection policy.
     * @param {Iterable<number>} state - Privacy signal values.
     * @returns {void}
     * @remarks Re-renders existing nodes; provider errors may propagate.
     */
    configure(provider, state) {
        this.provider = provider;
        this.state = Array.from(state);
        this.refresh();
    }

    /**
     * Re-applies the current privacy policy in logical node order.
     * @returns {void}
     * @remarks Updates rendered nodes; policy errors may propagate.
     */
    refresh() {
        for (const id of this.order)
            this.render(this.nodes.get(id));
    }

    /**
     * Renders a text leaf using the current host privacy policy.
     * @param {Object} node - Indexed test node with element, label and values.
     * @returns {void}
     * @remarks Updates text, visibility, CSS and protection metadata; provider errors may propagate.
     */
    render(node) {
        const el = node.element;
        let mode = 'restore';
        let magnitude = 0;
        // Expose only presentation controls to the trusted policy, not the underlying DOM elements.
        const handle = Object.freeze({
            node: node.id,
            /**
             * Selects hidden presentation for the current render.
             * @returns {void}
             * @remarks Changes the captured protection mode.
             */
            hide: () => {
                mode = 'hide';
            },
            /**
             * Selects visual blur and bounds its magnitude.
             * @param {number} n - Requested blur radius.
             * @returns {void}
             * @remarks Updates captured mode and magnitude; blur is not strong redaction.
             */
            blur: n => {
                mode = 'blur';
                magnitude = Math.max(1, Math.min(64, Number(n) || 1));
            },
            /**
             * Selects the test pixelation placeholder and bounds the requested magnitude.
             * @param {number} n - Requested pixelation magnitude.
             * @returns {void}
             * @remarks Updates captured mode and magnitude; no real pixelation is performed.
             */
            pixelate: n => {
                mode = 'pixelate';
                magnitude = Math.max(1, Math.min(64, Number(n) || 1));
            },
            /**
             * Selects the redacted placeholder for the current render.
             * @returns {void}
             * @remarks Changes the captured protection mode.
             */
            redact: () => {
                mode = 'redact';
            },
            /**
             * Selects ordinary text presentation for the current render.
             * @returns {void}
             * @remarks Changes the captured protection mode.
             */
            restore: () => {
                mode = 'restore';
            }
        });
        if (node.sensitive && this.provider)
            this.provider.protect?.(handle, Object.freeze(this.state.slice()));
        // The test renderer uses generic text leaves only. A production renderer must
        // also remove inaccessible input values, previews, selection, ARIA and tooltips.
        const masked = mode === 'hide' || mode === 'redact' || mode === 'pixelate';
        node.label.textContent = masked ? (mode === 'redact' ? '[redacted]' : mode === 'pixelate' ? '[pixelated]' : '') : Array.from(node.values.values()).join(' ');
        // Blur is intentionally visual only. It must not be used as strong redaction.
        node.label.style.filter = mode === 'blur' ? `blur(${magnitude}px)` : '';
        el.hidden = mode === 'hide';
        el.dataset.protection = mode;
    }

    /**
     * Decodes the trusted fixture's binary UI patch batch and applies supported operations.
     * @param {Uint8Array} wire - Encoded patch batch.
     * @returns {void}
     * @throws {Error} On unsupported operations, invalid creation or trailing data; malformed reads can also throw.
     * @remarks Mutates the node index and DOM; this is not a production validator.
     */
    apply(wire) {
        let p = 16;
        const dv = new DataView(wire.buffer, wire.byteOffset, wire.byteLength);
        /**
         * Reads a little-endian 64-bit field and advances the cursor.
         * @returns {number} Unsigned field value.
         * @throws {RangeError} If the field is outside the view.
         */
        const u64 = () => {
            const v = dv.getBigUint64(p, true);
            p += 8;
            return Number(v);
        };

        /**
         * Reads a little-endian 128-bit identifier and advances the cursor.
         * @returns {bigint} Decoded identifier.
         * @throws {TypeError} If an absent byte cannot be converted to bigint.
         */
        const id = () => {
            let v = 0n;
            for (let i = 0; i < 16; i++)
                v |= BigInt(wire[p++]) << BigInt(8 * i);
            return v;
        };

        /**
         * Reads a supported typed demo value and advances the cursor.
         * @returns {string|boolean} Decoded text, boolean or decimal integer string.
         * @throws {Error} On unsupported tags, invalid UTF-8 or out-of-range numeric reads.
         */
        const val = () => {
            const t = wire[p++];
            if (t === 3) {
                // A tag gives the width of the length.
                const width = 1 << [0x0b, 0x22, 0x23].indexOf(wire[p++]);
                let n = 0;
                for (let i = 0; i < width; i++)
                    n += wire[p++] * 256 ** i;
                const s = new TextDecoder('utf-8', { fatal: true }).decode(wire.slice(p, p + n));
                p += n;
                return s;
            }
            if (t === 2)
                return wire[p++] === 1;
            if (t === 1) {
                const n = dv.getBigInt64(p, true);
                p += 8;
                return n.toString();
            }
            throw Error('unsupported demo value ' + t);
        };
        for (let i = 0, n = Number(dv.getBigUint64(8, true)); i < n; i++) {
            const op = wire[p++];
            if (op === 0) {
                this.root.replaceChildren();
                this.nodes.clear();
                this.order = [];
                continue;
            }
            const nodeId = u64();
            if (op === 1) {
                const component = id(), parent = u64(), slot = id(), flag = wire[p++];
                if (flag > 1 || this.nodes.has(nodeId))
                    throw Error('invalid create');
                const el = document.createElement('div'), label = document.createElement('span');
                el.append(label);
                const parentEl = parent === noParent ? this.root : this.nodes.get(parent)?.element;
                if (!parentEl)
                    throw Error('unknown parent');
                const n = {
                    id: nodeId,
                    component,
                    parent,
                    slot,
                    sensitive: flag === 1,
                    element: el,
                    label,
                    values: new Map()
                };
                this.nodes.set(nodeId, n);
                this.order.push(nodeId);
                this.render(n);
                parentEl.append(el);
            }
            else if (op === 2) {
                const n = this.nodes.get(nodeId);
                const property = id(), value = val();
                n.values.set(property, value);
                this.render(n);
            }
            else if (op === 3 || op === 6) {
                id();
            }
            else if (op === 4) {
                this.nodes.get(nodeId).element.remove();
                this.nodes.delete(nodeId);
                this.order = this.order.filter(/**
                 * Excludes the removed node from logical ordering.
                 * @param {number} n - Existing node identifier.
                 * @returns {boolean} Whether the identifier should be retained.
                 */ n => n !== nodeId);
            }
            else if (op === 5) {
                const index = u64();
                this.order = this.order.filter(/**
                 * Excludes the moved node before reinserting it at its new position.
                 * @param {number} n - Existing node identifier.
                 * @returns {boolean} Whether the identifier should be retained.
                 */ n => n !== nodeId);
                this.order.splice(index, 0, nodeId);
            }
            else
                throw Error('unknown patch ' + op);
        }
        // Require the decoder to consume the complete patch batch, including its declared operation count.
        if (p !== wire.length)
            throw Error('trailing patch data');
        // Apply logical preorder to the final host tree. No markup parsing.
        for (const nodeId of this.order) {
            const n = this.nodes.get(nodeId);
            const parent = n.parent === noParent ? this.root : this.nodes.get(n.parent).element;
            parent.append(n.element);
        }
    }
}
