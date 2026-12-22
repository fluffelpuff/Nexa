/**
 * NXBC typed values, not JSON. All i64/u64/u128 use bigint.
 * Encodes and decodes canonical wire values with bounded buffers, recursive
 * type validation, and per-value resource budgets.
 * @module
 */
/** Largest count and byte length; not a preallocation size. */
import { FORMAT_COUNT, MAX_ABI_BYTES } from './limits.js';
export { FORMAT_COUNT };
/** Available-memory value accounting and actual u32 transport lengths. */
export const MAX_INPUT = MAX_ABI_BYTES, MAX_OUTPUT = MAX_ABI_BYTES;
const utf8 = new TextEncoder(), decoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });

/**
 * Encodes a string as lossless UTF-8.
 * @param s - Text to encode (string).
 * @throws Error if the input is not a string or cannot round-trip through UTF-8.
 */
export const textBytes = (s: string) => {
    if (typeof s !== 'string')
        throw Error('expected string');
    const b = utf8.encode(s);
    // Reject lossy encoding, including unpaired UTF-16 surrogates, rather than silently replacing characters.
    if (decoder.decode(b) !== s)
        throw Error('invalid Unicode');
    return b;
};

/**
 * Decodes UTF-8 without replacing malformed byte sequences.
 * @param b - Encoded bytes (Uint8Array).
 * @throws TypeError if the input is not valid UTF-8.
 */
export const readText = (b: Uint8Array) => decoder.decode(b);

/**
 * Enforces a wire-format invariant and narrows the checked value.
 * @param ok - Condition or value to test (unknown).
 * @param msg - Diagnostic message (string).
 * @returns Nothing (void); asserts that the condition holds.
 * @throws Error with the supplied message if the condition is falsy.
 */
export function check(ok: unknown, msg: string): asserts ok {
    if (!ok)
        throw Error(msg);
}

/**
 * Validates an unsigned integer against an inclusive upper bound.
 * @param n - Candidate number.
 * @param max - Maximum permitted number.
 * @throws Error if the value is fractional, negative or exceeds the bound.
 */
export function integer(n: number, max: number) {
    check(Number.isInteger(n) && n >= 0 && n <= max, 'integer range');
    return n;
}

/**
 * Validates the range of an unsigned arbitrary-precision integer.
 * @param n - Candidate integer (bigint).
 * @param bits - Bit width (number).
 * @param nonzero - Whether zero is forbidden (boolean; default false).
 * @throws Error for an out-of-range value; invalid bit widths may also fail conversion.
 */
export function bigintRange(n: bigint, bits: number, nonzero = false) {
    check(typeof n === 'bigint' && n >= (nonzero ? 1n : 0n) && n < (1n << BigInt(bits)), 'unsigned integer range');
    return n;
}

/** Tags of the unsigned widths 8, 16, 32 and 64 bits before a count. */
const countTags = [0x0b, 0x22, 0x23, 0x24];

/**
 * Accumulates bounded, little-endian host input for the Nexa wire protocol.
 */
export class Writer {
    private data = new Uint8Array(128);
    private pos = 0;

    /**
     * @param native - Writes counts as NSI v1 providers read them (boolean): 16 bits, or
     * 0xffff and 64 bits for a count that does not fit.
     */
    constructor(private readonly native = false) {
    }

    /**
     * Appends bytes to the bounded wire input buffer.
     * @param b - Bytes to append (Uint8Array).
     * @throws Error if the input limit would be exceeded.
     * @remarks Grows the backing buffer when required and advances the write cursor.
     */
    raw(b: Uint8Array) {
        check(this.pos + b.length <= MAX_INPUT, 'wire input limit');
        // Grow geometrically for amortized allocation cost while keeping capacity within MAX_INPUT.
        if (this.pos + b.length > this.data.length) {
            const a = new Uint8Array(Math.min(MAX_INPUT, Math.max(this.pos + b.length, this.data.length * 2)));
            a.set(this.data);
            this.data = a;
        }
        this.data.set(b, this.pos);
        this.pos += b.length;
        return this;
    }

    /**
     * Appends one unsigned byte.
     * @param n - Integer from 0 to 255 (number).
     * @throws Error for an invalid byte or exhausted input capacity.
     * @remarks Advances the write cursor by one byte.
     */
    u8(n: number) {
        return this.raw(Uint8Array.of(integer(n, 255)));
    }

    /**
     * Appends a count or length in the smallest of the widths 8, 16, 32 and 64 bits.
     * @param n - Integer from 0 to FORMAT_COUNT (number).
     * @throws Error for an invalid integer or exhausted input capacity.
     * @remarks Writes a tag for the width before the little-endian integer.
     */
    count(n: number) {
        integer(n, FORMAT_COUNT);
        if (this.native) return n < 0xffff ? this.uint(BigInt(n), 2) : this.uint(0xffffn, 2).uint(BigInt(n), 8);
        const width = n > 0xffff ? 2 : n > 0xff ? 1 : 0;
        return this.u8(countTags[width]).uint(BigInt(n), 1 << width);
    }

    /**
     * Appends a fixed-width unsigned integer in little-endian order.
     * @param n - Integer to encode (bigint).
     * @param bytes - Encoded width in bytes (number).
     * @throws Error for an out-of-range integer or exhausted capacity; invalid widths may also fail allocation or conversion.
     * @remarks Advances the write cursor by the encoded width.
     */
    uint(n: bigint, bytes: number) {
        bigintRange(n, bytes * 8);
        const b = new Uint8Array(bytes);
        for (let i = 0; i < bytes; i++) {
            // Emit the least significant byte first to match the little-endian wire format.
            b[i] = Number(n & 255n);
            n >>= 8n;
        }
        return this.raw(b);
    }

    /**
     * Encodes a nonzero 128-bit identifier.
     * @param n - Identifier (bigint).
     * @throws Error for zero, an out-of-range ID or exhausted capacity.
     * @remarks Appends 16 bytes to the buffer.
     */
    id(n: bigint) {
        return this.uint(bigintRange(n, 128, true), 16);
    }

    /**
     * Appends a length-prefixed UTF-8 string.
     * @param s - Text to encode (string).
     * @param max - Maximum permitted UTF-16 code units and UTF-8 bytes (number; default FORMAT_COUNT).
     * @throws Error for invalid Unicode, excessive length or exhausted input capacity.
     * @remarks Writes the byte length followed by the text; a failure may leave partial output.
     */
    string(s: string, max = FORMAT_COUNT) {
        check(typeof s === 'string' && s.length <= max, 'string limit');
        const b = textBytes(s);
        check(b.length <= max, 'string limit');
        this.count(b.length).raw(b);
        return this;
    }

    /**
     * Copies the populated portion of the wire buffer.
     * @returns Independent byte array (Uint8Array); does not reset the writer.
     */
    finish() {
        return this.data.slice(0, this.pos);
    }
}

/**
 * Consumes bounded VM output and rejects truncated or noncanonical encodings.
 */
export class Reader {
    private pos = 0;
    private nodes: number;

    /** Charges one node against the encoded input length. */
    chargeNode() {
        check(--this.nodes >= 0, 'binary structural work budget exceeded');
    }

    /**
     * Creates a reader over a bounded VM output buffer.
     * @param data - Input bytes (Uint8Array), retained by reference.
     * @param native - Reads counts in the form of NSI v1 providers (boolean).
     * @throws Error if the buffer exceeds MAX_OUTPUT.
     */
    constructor(private readonly data: Uint8Array, private readonly native = false) {
        check(data.length <= MAX_OUTPUT, 'wire output limit');
        this.nodes = data.length;
    }

    /**
     * Reports the number of unread bytes.
     */
    get remaining() {
        return this.data.length - this.pos;
    }

    /**
     * Consumes a bounded range of bytes from the current cursor.
     * @param n - Number of bytes to read (number).
     * @returns Uint8Array view into the original buffer, not a copy.
     * @throws Error for a negative, fractional or unavailable length.
     * @remarks Advances the read cursor.
     */
    raw(n: number) {
        check(Number.isInteger(n) && n >= 0 && n <= this.remaining, 'truncated wire data');
        const b = this.data.subarray(this.pos, this.pos + n);
        this.pos += n;
        return b;
    }

    /**
     * Reads one unsigned byte.
     * @throws Error if no byte remains.
     * @remarks Advances the cursor by one byte.
     */
    u8() {
        return this.raw(1)[0];
    }

    /**
     * Reads a count or length written in the smallest possible width.
     * @throws Error for an unknown width, a needlessly wide integer, a count above
     * FORMAT_COUNT or truncated input.
     */
    count() {
        if (this.native) {
            const short = this.uint(2);
            if (short !== 0xffffn) return Number(short);
            const n = this.uint(8);
            check(n >= 0xffffn, 'nonminimal count');
            check(n <= BigInt(FORMAT_COUNT), 'count limit');
            return Number(n);
        }
        const width = countTags.indexOf(this.u8());
        check(width >= 0, 'invalid count');
        const n = this.uint(1 << width);
        check(width === 0 || n >> BigInt(4 << width) !== 0n, 'nonminimal count');
        check(n <= BigInt(FORMAT_COUNT), 'count limit');
        return Number(n);
    }

    /**
     * Reads the count of elements that follow. Each takes at least one byte, so a count the
     * input cannot hold is refused before anything is allocated for it.
     */
    items(size = 1) {
        const n = this.count();
        check(n * size <= this.remaining, 'truncated wire data');
        return n;
    }

    /** Reads a fixed 64-bit node, position or count that fits a number. */
    index() {
        const n = this.uint(8);
        check(n <= BigInt(Number.MAX_SAFE_INTEGER), 'index limit');
        return Number(n);
    }

    /**
     * Reads a fixed-width little-endian unsigned integer.
     * @param n - Number of bytes to consume (number).
     * @throws Error for an invalid length or truncated input.
     * @remarks Advances the cursor by n bytes.
     */
    uint(n: number) {
        let x = 0n;
        const b = this.raw(n);
        for (let i = n - 1; i >= 0; i--)
            x = (x << 8n) | BigInt(b[i]);
        return x;
    }

    /**
     * Reads and validates a nonzero 128-bit identifier.
     * @throws Error for truncated input or a zero identifier.
     * @remarks Consumes 16 bytes before checking the identifier.
     */
    id() {
        return bigintRange(this.uint(16), 128, true);
    }

    /**
     * Reads a canonical wire boolean.
     * @returns True for byte 1 and false for byte 0 (boolean).
     * @throws Error for truncated input or any other byte value.
     * @remarks Consumes one byte before validation.
     */
    bool() {
        const b = this.u8();
        check(b <= 1, 'invalid boolean');
        return b === 1;
    }

    /**
     * Reads a bounded length-prefixed UTF-8 string.
     * @param max - Maximum encoded byte length (number; default FORMAT_COUNT).
     * @throws Error for excessive length or truncated input; TypeError for malformed UTF-8.
     * @remarks Advances the cursor while reading the prefix and payload.
     */
    string(max = FORMAT_COUNT) {
        const n = this.count();
        check(n <= max, 'string limit');
        return readText(this.raw(n));
    }

    /**
     * Verifies that a complete wire payload has been consumed.
     * @throws Error if unread bytes remain.
     */
    end() {
        // Require full consumption so surplus bytes cannot be mistaken for a valid payload.
        check(this.remaining === 0, 'trailing wire data');
    }
}

/**
 * Host representation of recursive wire values; optional presence uses a some wrapper.
 */
export type ValueData = bigint | number | boolean | string | null | Uint8Array | readonly ValueData[] | {
    readonly some: ValueData;
};

/**
 * Pairs a wire type descriptor with its host value representation.
 */
export interface Value {
    readonly type: string;
    readonly value: ValueData;
}

/**
 * Creates a typed value wrapper without validating its contents.
 * @param type - Wire type descriptor (string).
 * @param data - Associated payload (ValueData).
 * @returns Value containing the supplied descriptor and payload by reference.
 */
export const value = (type: string, data: ValueData): Value => ({ type, value: data });
const tags: Record<string, number> = { int: 1, bool: 2, string: 3, error: 9, byte: 11, float64: 12, float8: 20, float16: 21, float32: 22, float128: 23, float256: 24, float512: 25 };

/**
 * Internal type tree used by the textual parser and binary codec.
 */
const floatFormats: Readonly<Record<number, readonly [number, number]>> = {
    20: [8, 5], 21: [16, 5], 22: [32, 8], 23: [128, 15], 24: [256, 19], 25: [512, 23]
};
// Wide float values cross the host boundary as exact little-endian bytes.
function checkedFloatBits(tag: number, bytes: Uint8Array): bigint {
    const [bits, exponent] = floatFormats[tag];
    check(bytes.length === bits / 8, 'invalid float width');
    let raw = 0n;
    for (let i = bytes.length - 1; i >= 0; --i) raw = (raw << 8n) | BigInt(bytes[i]);
    const fraction = BigInt(bits - exponent - 1);
    const mask = (1n << BigInt(exponent)) - 1n;
    check(((raw >> fraction) & mask) !== mask, 'non-finite float');
    check(raw !== 1n << BigInt(bits - 1), 'noncanonical float zero');
    return raw;
}
function smallFloatNumber(tag: number, raw: bigint): number {
    const [bits, exponent] = floatFormats[tag];
    const p = bits - exponent - 1, bias = 2 ** (exponent - 1) - 1;
    const field = Number((raw >> BigInt(p)) & ((1n << BigInt(exponent)) - 1n));
    const fraction = Number(raw & ((1n << BigInt(p)) - 1n));
    return (raw >> BigInt(bits - 1) ? -1 : 1) * (fraction + (field ? 2 ** p : 0)) * 2 ** (Math.max(1, field) - bias - p);
}
function smallFloatBits(tag: number, n: number): Uint8Array {
    check(Number.isFinite(n), 'finite float required');
    const [bits, exponent] = floatFormats[tag];
    const p = bits - exponent - 1, bias = 2 ** (exponent - 1) - 1;
    const min = 1 - bias;
    const abs = Math.abs(n);
    let top = Math.floor(Math.log2(abs));
    // Math.log2 may round to an adjacent integer near a power of two.
    if (2 ** top > abs) --top;
    else if (2 ** (top + 1) <= abs) ++top;
    let raw = 0n;
    if (abs !== 0 && top >= min - p - 1) {
        check(top <= bias, 'non-finite float');
        top = Math.max(top, min);
        const scaled = abs / 2 ** (top - p);
        let q = Math.floor(scaled);
        const remainder = scaled - q;
        if (remainder > .5 || (remainder === .5 && q % 2 !== 0)) ++q;
        if (q >= 2 ** (p + 1)) { q /= 2; ++top; }
        check(top <= bias, 'non-finite float');
        if (q >= 2 ** p) raw = BigInt(top + bias) << BigInt(p) | BigInt(q - 2 ** p);
        else raw = BigInt(q);
        if (raw !== 0n && n < 0) raw |= 1n << BigInt(bits - 1);
    }
    const bytes = new Uint8Array(bits / 8);
    for (let i = 0; i < bytes.length; i++) { bytes[i] = Number(raw & 255n); raw >>= 8n; }
    return bytes;
}

type T = {
    tag: number;
    name?: string;
    n?: number;
    children: T[];
    fields?: string[];
    enumBase?: number;
    enumValues?: bigint[];
};

/**
 * Validates a wire identifier against the naming grammar.
 * @param s - Candidate identifier (string).
 * @returns Validated identifier (string).
 * @throws Error if the syntax or length is invalid.
 */
const ident = (s: string) => {
    check(s.length <= FORMAT_COUNT && /^[A-Za-z_][A-Za-z0-9_]*$/.test(s), 'invalid identifier');
    return s;
};

/**
 * Determines whether a type is permitted as a map key.
 * @param t - Parsed type descriptor (T).
 * @returns Whether the tag represents an integer, boolean, string or byte (boolean).
 */
const keyType = (t: T) => [1, 2, 3, 11].includes(t.tag);

/**
 * Validates a type tree and calculates the node count of its zero value.
 * @param t - Parsed type descriptor (T).
 * @param d - Current nesting depth (number; default 0).
 * @param b - Shared remaining type-node budget ({ nodes: number }).
 * @returns Zero-value node count (number).
 * @throws Error for excessive complexity, invalid map keys, invalid field names or arity violations.
 * @remarks Decrements the shared budget during recursive traversal.
 */
function validateType(t: T): number {
    const pending: { node: T; done: boolean }[] = [{ node: t, done: false }];
    const sizes = new Map<T, number>();
    while (pending.length) {
        const { node, done } = pending.pop()!;
        if (!done) {
            pending.push({ node, done: true });
            for (let i = node.children.length - 1; i >= 0; i--)
                pending.push({ node: node.children[i], done: false });
            continue;
        }
        const childSizes = node.children.map(x => sizes.get(x)!);
        let size = 1;
        switch (node.tag) {
            case 19: {
                ident(node.name!);
                const names = node.fields!, values = node.enumValues!;
                check((node.enumBase === 1 || node.enumBase === 11) && names.length > 0 && names.length <= FORMAT_COUNT
                    && names.length === values.length && new Set(names).size === names.length
                    && new Set(values).size === values.length, 'invalid enum type');
                for (const n of names) ident(n);
                for (const n of values) check(node.enumBase === 11 ? n >= 0n && n <= 255n
                    : n >= -(1n << 63n) && n < (1n << 63n), 'enum value range');
                break;
            }
            case 4:
                check(node.n! <= FORMAT_COUNT, 'array limit');
                size += node.n! * childSizes[0];
                break;
            case 6:
                check(keyType(node.children[0]), 'map key type');
                break;
            case 8:
                ident(node.name!);
                check(node.fields!.length <= FORMAT_COUNT && new Set(node.fields).size === node.fields!.length, 'struct field limit');
                for (const f of node.fields!) {
                    ident(f);
                    check(!f.startsWith('_nexa_param_') && !f.startsWith('_nexa_arg_'), 'reserved field');
                }
                size += childSizes.reduce((a, b) => a + b, 0);
                break;
            case 10:
                check(childSizes.length >= 2 && childSizes.length <= FORMAT_COUNT, 'tuple arity');
                size += childSizes.reduce((a, b) => a + b, 0);
                break;
        }
        check(Number.isSafeInteger(size), 'zero value size overflow');
        sizes.set(node, size);
    }
    return sizes.get(t)!;
}

/**
 * Parses and validates a complete textual wire type descriptor.
 * @param type - Type expression (string).
 * @returns Validated type tree (T).
 * @throws Error for malformed syntax, trailing text, invalid types or excessive complexity.
 */
function parse(type: string): T {
    check(typeof type === 'string', 'type length');
    let i = 0;
    const take = (token: string) => {
        if (!type.startsWith(token, i)) return false;
        i += token.length;
        return true;
    };
    const need = (token: string) => check(take(token), 'expected ' + token);
    const name = () => {
        const m = /^[A-Za-z_][A-Za-z0-9_]*/.exec(type.slice(i));
        check(m && m[0].length <= FORMAT_COUNT, 'expected name');
        i += m[0].length;
        return m[0];
    };
    type Step = { kind: 'type'; into: T[] } | { kind: 'need'; token: string } |
        { kind: 'struct'; node: T } | { kind: 'tuple'; node: T };
    const root: T[] = [];
    const pending: Step[] = [{ kind: 'type', into: root }];
    while (pending.length) {
        const step = pending.pop()!;
        if (step.kind === 'need') { need(step.token); continue; }
        if (step.kind === 'struct') {
            if (!take(',')) { need(')'); continue; }
            check(step.node.fields!.length < FORMAT_COUNT, 'field count');
            step.node.fields!.push(name());
            need(':');
            pending.push(step);
            pending.push({ kind: 'type', into: step.node.children });
            continue;
        }
        if (step.kind === 'tuple') {
            if (!take(',')) { need(')'); continue; }
            check(step.node.children.length < FORMAT_COUNT, 'arity');
            pending.push(step);
            pending.push({ kind: 'type', into: step.node.children });
            continue;
        }
        const into = step.into;
        if (take('[]')) {
            const node: T = { tag: 5, children: [] }; into.push(node);
            pending.push({ kind: 'type', into: node.children });
        } else if (take('?')) {
            const node: T = { tag: 7, children: [] }; into.push(node);
            pending.push({ kind: 'type', into: node.children });
        } else if (take('map[')) {
            const node: T = { tag: 6, children: [] }; into.push(node);
            pending.push({ kind: 'type', into: node.children });
            pending.push({ kind: 'need', token: ']' });
            pending.push({ kind: 'type', into: node.children });
        } else if (take('[')) {
            const m = /^\d{1,10}/.exec(type.slice(i));
            check(m, 'array length'); i += m[0].length; need(']');
            const node: T = { tag: 4, n: Number(m[0]), children: [] }; into.push(node);
            pending.push({ kind: 'type', into: node.children });
        } else if (take('enum(')) {
            const node: T = { tag: 19, name: name(), fields: [], enumValues: [], children: [] };
            need(',');
            const base = name();
            check(base === 'byte' || base === 'int', 'invalid enum base');
            node.enumBase = tags[base];
            while (take(',')) {
                check(node.fields!.length < FORMAT_COUNT, 'enum member limit');
                node.fields!.push(name()); need(':');
                const m = /^-?\d{1,19}/.exec(type.slice(i));
                check(m, 'invalid enum member value'); i += m[0].length;
                node.enumValues!.push(BigInt(m[0]));
            }
            need(')'); into.push(node);
        } else if (take('struct(')) {
            const node: T = { tag: 8, name: name(), fields: [], children: [] }; into.push(node);
            pending.push({ kind: 'struct', node });
        } else if (take('(')) {
            const node: T = { tag: 10, children: [] }; into.push(node);
            pending.push({ kind: 'tuple', node });
            pending.push({ kind: 'type', into: node.children });
        } else {
            const n = name(); check(Object.hasOwn(tags, n), 'unknown type');
            into.push({ tag: tags[n], children: [] });
        }
    }
    check(i === type.length, 'trailing type');
    validateType(root[0]);
    return root[0];
}

/**
 * Formats a validated type tree into its canonical textual representation.
 * @param t - Validated type descriptor (T).
 */
function format(t: T): string {
    const result: string[] = [];
    const pending: (string | T)[] = [t];
    while (pending.length) {
        const item = pending.pop()!;
        if (typeof item === 'string') { result.push(item); continue; }
        switch (item.tag) {
            case 4: pending.push(item.children[0], `[${item.n}]`); break;
            case 5: pending.push(item.children[0], '[]'); break;
            case 6: pending.push(item.children[1], ']', item.children[0], 'map['); break;
            case 7: pending.push(item.children[0], '?'); break;
            case 19:
                result.push(`enum(${item.name},${item.enumBase === 11 ? 'byte' : 'int'}${item.fields!.map((n, i) => `,${n}:${item.enumValues![i]}`).join('')})`);
                break;
            case 8:
                pending.push(')');
                for (let i = item.children.length - 1; i >= 0; i--)
                    pending.push(item.children[i], `,${item.fields![i]}:`);
                pending.push(`struct(${item.name}`);
                break;
            case 10:
                pending.push(')');
                for (let i = item.children.length - 1; i >= 0; i--) {
                    pending.push(item.children[i]);
                    if (i !== 0) pending.push(',');
                }
                pending.push('(');
                break;
            default:
                result.push(Object.keys(tags).find(k => tags[k] === item.tag)!);
        }
    }
    return result.join('');
}

/**
 * Normalizes and validates a textual wire type descriptor.
 * @param s - Candidate type string.
 * @throws Error for invalid syntax or type constraints.
 */
export const canonicalType = (s: string) => format(parse(s));

/**
 * Writes a validated type tree in the binary wire format.
 * @param w - Destination Writer.
 * @param t - Validated type descriptor (T).
 * @throws Error if metadata cannot be encoded or the input capacity is exhausted.
 * @remarks Appends tags and type metadata recursively; failures may leave partial output.
 */
function putType(w: Writer, t: T) {
    const pending: ({ node: T } | { field: string })[] = [{ node: t }];
    while (pending.length) {
        const item = pending.pop()!;
        if ('field' in item) { w.string(item.field, FORMAT_COUNT); continue; }
        const node = item.node;
        w.u8(node.tag);
        if (node.tag === 4) w.count(node.n!);
        if (node.tag === 8) w.string(node.name!, FORMAT_COUNT).count(node.children.length);
        if (node.tag === 10) w.count(node.children.length);
        if (node.tag === 19) {
            w.string(node.name!, FORMAT_COUNT).u8(node.enumBase!).count(node.fields!.length);
            for (let i = 0; i < node.fields!.length; i++) {
                w.string(node.fields![i], FORMAT_COUNT);
                const n = node.enumValues![i];
                if (node.enumBase === 11) w.u8(Number(n));
                else w.uint(BigInt.asUintN(64, n), 8);
            }
        }
        for (let i = node.children.length - 1; i >= 0; i--) {
            pending.push({ node: node.children[i] });
            if (node.tag === 8) pending.push({ field: node.fields![i] });
        }
    }
}

/**
 * Reads a binary type tree with bounded recursion and arity.
 * @param r - Source Reader.
 * @param d - Current nesting depth (number; default 0).
 * @param b - Shared remaining type-node budget ({ nodes: number }).
 * @returns Decoded type descriptor (T); full semantic validation is performed separately.
 * @throws Error for unknown tags, invalid identifiers, truncation or exceeded limits; malformed UTF-8 may throw TypeError.
 * @remarks Advances the reader and consumes the shared budget.
 */
function getType(r: Reader): T {
    const readNode = (): { node: T; count: number } => {
        r.chargeNode();
        const tag = r.u8();
        const node: T = { tag, children: [] };
        switch (tag) {
            case 1: case 2: case 3: case 9: case 11: case 12:
            case 20: case 21: case 22: case 23: case 24: case 25: return { node, count: 0 };
            case 4: node.n = r.count(); return { node, count: 1 };
            case 5: case 7: return { node, count: 1 };
            case 6: return { node, count: 2 };
            case 8: node.name = ident(r.string(FORMAT_COUNT)); node.fields = []; return { node, count: r.items() };
            case 10: return { node, count: r.items() };
            case 19: {
                node.name = ident(r.string(FORMAT_COUNT)); node.enumBase = r.u8();
                check(node.enumBase === 1 || node.enumBase === 11, 'invalid enum base');
                node.fields = []; node.enumValues = [];
                const count = r.items();
                for (let i = 0; i < count; i++) {
                    r.chargeNode();
                    node.fields.push(ident(r.string(FORMAT_COUNT)));
                    node.enumValues.push(node.enumBase === 11 ? BigInt(r.u8()) : BigInt.asIntN(64, r.uint(8)));
                }
                return { node, count: 0 };
            }
            default: throw Error('unknown type tag');
        }
    };
    type Frame = { node: T; remaining: number };
    const root = readNode();
    const pending: Frame[] = [{ node: root.node, remaining: root.count }];
    while (pending.length) {
        const parent = pending[pending.length - 1];
        if (parent.remaining === 0) { pending.pop(); continue; }
        parent.remaining--;
        if (parent.node.tag === 8) parent.node.fields!.push(ident(r.string(FORMAT_COUNT)));
        const child = readNode();
        parent.node.children.push(child.node);
        pending.push({ node: child.node, remaining: child.count });
    }
    return root.node;
}

/**
 * Compares two validated map keys in canonical wire order.
 * @param t - Map key type descriptor (T).
 * @param a - First key (ValueData).
 * @param b - Second key (ValueData).
 * @returns Negative, zero or positive number according to ordering.
 * @throws Error if a string key cannot be encoded losslessly.
 */
function compare(t: T, a: ValueData, b: ValueData): number {
    // Compare strings by encoded UTF-8 bytes rather than JavaScript UTF-16 code units.
    if (t.tag === 3) {
        const aa = textBytes(a as string), bb = textBytes(b as string);
        for (let i = 0; i < Math.min(aa.length, bb.length); i++)
            if (aa[i] !== bb[i])
                return aa[i] - bb[i];
        return aa.length - bb.length;
    }
    if (t.tag === 2)
        return Number(a) - Number(b);
    return (a as bigint) < (b as bigint) ? -1 : (a as bigint) > (b as bigint) ? 1 : 0;
}

/**
 * Validates and writes a value body according to its declared type.
 * @param w - Destination Writer.
 * @param t - Validated type descriptor (T).
 * @param v - Value payload (ValueData).
 * @throws Error for invalid values, noncanonical map ordering or exhausted capacity.
 * @remarks Iteratively appends data; errors can leave partial output.
 */
function putBody(w: Writer, t: T, v: ValueData) {
    type Step = { kind: 'visit'; type: T; data: ValueData } |
        { kind: 'checkMap'; type: T; previous: ValueData; current: ValueData };
    const pending: Step[] = [{ kind: 'visit', type: t, data: v }];
    while (pending.length) {
        const step = pending.pop()!;
        if (step.kind === 'checkMap') {
            check(compare(step.type, step.previous, step.current) < 0, 'unordered or duplicate map key');
            continue;
        }
        const t = step.type, v = step.data, c = t.children;
        switch (t.tag) {
            case 19: {
                if (t.enumBase === 11) {
                    check(typeof v === 'number' && Number.isInteger(v) && v >= 0 && v <= 255
                        && t.enumValues!.includes(BigInt(v)), 'undeclared enum value');
                    w.u8(v);
                } else {
                    check(typeof v === 'bigint' && t.enumValues!.includes(v), 'undeclared enum value');
                    w.uint(BigInt.asUintN(64, v), 8);
                }
                break;
            }
            case 1:
                check(typeof v === 'bigint' && v >= -(1n << 63n) && v < (1n << 63n), 'i64 range');
                w.uint(BigInt.asUintN(64, v), 8);
                break;
            case 2:
                check(typeof v === 'boolean', 'expected boolean');
                w.u8(+v);
                break;
            case 3:
                check(typeof v === 'string', 'expected string');
                w.string(v);
                break;
            case 9:
                w.u8(v === null ? 0 : 1);
                if (v !== null) {
                    check(typeof v === 'string', 'expected error string');
                    w.string(v);
                }
                break;
            case 11:
                check(typeof v === 'number', 'expected byte');
                w.u8(v);
                break;
            case 20: case 21: case 22: case 23: case 24: case 25: {
                const bytes = typeof v === 'number' && t.tag <= 22 ? smallFloatBits(t.tag, v) : v;
                check(bytes instanceof Uint8Array, 'expected float bits');
                checkedFloatBits(t.tag, bytes);
                w.raw(bytes);
                break;
            }
            case 12: {
                check(typeof v === 'number' && Number.isFinite(v), 'finite float required');
                const bytes = new Uint8Array(8);
                new DataView(bytes.buffer).setFloat64(0, v === 0 ? 0 : v, true);
                w.raw(bytes);
                break;
            }
            case 7:
                w.u8(v === null ? 0 : 1);
                if (v !== null) {
                    check(typeof v === 'object' && Object.hasOwn(v, 'some'), 'optional requires {some}');
                    pending.push({ kind: 'visit', type: c[0], data: (v as { some: ValueData }).some });
                }
                break;
            case 4: case 5: case 8: case 10: {
                check(Array.isArray(v) || (v instanceof Uint8Array && [4, 5].includes(t.tag) && c[0].tag === 11), 'expected ordered values');
                const items = v as readonly ValueData[];
                check(items.length <= FORMAT_COUNT && (t.tag === 4 ? items.length === t.n : t.tag === 8 || t.tag === 10 ? items.length === c.length : true), 'aggregate arity');
                w.count(items.length);
                for (let i = items.length - 1; i >= 0; i--)
                    pending.push({ kind: 'visit', type: t.tag === 8 || t.tag === 10 ? c[i] : c[0], data: items[i] });
                break;
            }
            case 6: {
                check(Array.isArray(v) && v.length <= FORMAT_COUNT, 'map entries');
                w.count(v.length);
                for (let i = v.length - 1; i >= 0; i--) {
                    const entry = v[i];
                    check(Array.isArray(entry) && entry.length === 2, 'map pair');
                    pending.push({ kind: 'visit', type: c[1], data: entry[1] });
                    if (i !== 0) {
                        const prior = v[i - 1];
                        check(Array.isArray(prior) && prior.length === 2, 'map pair');
                        pending.push({ kind: 'checkMap', type: c[0], previous: prior[0], current: entry[0] });
                    }
                    pending.push({ kind: 'visit', type: c[0], data: entry[0] });
                }
                break;
            }
            default: throw Error('invalid value');
        }
    }
}

/**
 * Decodes a value body using a validated type descriptor.
 * @param r - Source Reader.
 * @param t - Validated type descriptor (T).
 * @throws Error for invalid or truncated values, noncanonical encodings or exceeded format limits.
 */
function getBody(r: Reader, t: T): ValueData {
    type Step = { kind: 'read'; type: T } |
        { kind: 'optional' } | { kind: 'array'; count: number } |
        { kind: 'map'; count: number; keyType: T };
    const pending: Step[] = [{ kind: 'read', type: t }];
    const values: ValueData[] = [];
    while (pending.length) {
        const step = pending.pop()!;
        if (step.kind === 'optional') {
            check(values.length >= 1, 'invalid optional value');
            values.push({ some: values.pop()! });
            continue;
        }
        if (step.kind === 'array') {
            check(values.length >= step.count, 'invalid aggregate value');
            values.push(values.splice(values.length - step.count, step.count));
            continue;
        }
        if (step.kind === 'map') {
            check(values.length >= step.count * 2, 'invalid map value');
            const parts = values.splice(values.length - step.count * 2, step.count * 2);
            const items: ValueData[][] = [];
            for (let i = 0; i < parts.length; i += 2) {
                if (items.length) check(compare(step.keyType, items[items.length - 1][0], parts[i]) < 0, 'unordered or duplicate map key');
                items.push([parts[i], parts[i + 1]]);
            }
            values.push(items);
            continue;
        }
        r.chargeNode();
        const t = step.type, c = t.children;
        switch (t.tag) {
            case 19: {
                const n = t.enumBase === 11 ? BigInt(r.u8()) : BigInt.asIntN(64, r.uint(8));
                check(t.enumValues!.includes(n), 'undeclared enum value');
                values.push(t.enumBase === 11 ? Number(n) : n);
                break;
            }
            case 1: values.push(BigInt.asIntN(64, r.uint(8))); break;
            case 2: values.push(r.bool()); break;
            case 3:
            case 9: {
                if (t.tag === 9 && !r.bool()) { values.push(null); break; }
                const text = r.string();
                values.push(text);
                break;
            }
            case 11: values.push(r.u8()); break;
            case 20: case 21: case 22: case 23: case 24: case 25: {
                const bytes = r.raw(floatFormats[t.tag][0] / 8);
                const raw = checkedFloatBits(t.tag, bytes);
                values.push(t.tag <= 22 ? smallFloatNumber(t.tag, raw) : bytes.slice());
                break;
            }
            case 12: {
                const bytes = r.raw(8);
                const n = new DataView(bytes.buffer, bytes.byteOffset, 8).getFloat64(0, true);
                check(Number.isFinite(n) && !Object.is(n, -0), 'invalid float');
                values.push(n);
                break;
            }
            case 7:
                if (!r.bool()) values.push(null);
                else { pending.push({ kind: 'optional' }); pending.push({ kind: 'read', type: c[0] }); }
                break;
            case 4: case 5: case 8: case 10: {
                const n = r.items();
                check((t.tag === 4 ? n === t.n : t.tag === 8 || t.tag === 10 ? n === c.length : true), 'aggregate arity');
                pending.push({ kind: 'array', count: n });
                for (let i = n - 1; i >= 0; i--)
                    pending.push({ kind: 'read', type: t.tag === 8 || t.tag === 10 ? c[i] : c[0] });
                break;
            }
            case 6: {
                const n = r.items(2);
                pending.push({ kind: 'map', count: n, keyType: c[0] });
                for (let i = n - 1; i >= 0; i--) {
                    pending.push({ kind: 'read', type: c[1] });
                    pending.push({ kind: 'read', type: c[0] });
                }
                break;
            }
            default: throw Error('invalid value');
        }
    }
    check(values.length === 1, 'invalid value');
    return values[0];
}

/**
 * Appends one self-describing typed value to a wire buffer.
 * @param w - Destination Writer.
 * @param v - Typed Value to encode.
 * @throws Error for invalid type descriptors, invalid payloads or exceeded limits.
 * @remarks Failures may leave partial output in the writer.
 */
export function putValue(w: Writer, v: Value) {
    const t = parse(v.type);
    putType(w, t);
    putBody(w, t, v.value);
    return w;
}

/**
 * Reads one self-describing typed value from a wire buffer.
 * @param r - Source Reader.
 * @returns Decoded Value with its canonical type string.
 * @throws Error for invalid or truncated wire data or exceeded limits; malformed UTF-8 may throw TypeError.
 * @remarks Advances the reader.
 */
export function getValue(r: Reader): Value {
    // Validate decoded type metadata before allocating or interpreting its value body.
    const t = getType(r);
    validateType(t);
    return value(format(t), getBody(r, t));
}

/**
 * Encodes a bounded sequence of typed arguments.
 * @param v - Readonly array of Value arguments.
 * @param w - Destination Writer; defaults to a new instance.
 * @returns Copy of all populated writer bytes (Uint8Array).
 * @throws Error for invalid values or exceeded limits.
 * @remarks Appends to the supplied writer without resetting it; failures may leave partial output.
 */
export function encodeValues(v: readonly Value[], w = new Writer()) {
    check(v.length <= FORMAT_COUNT, 'argument limit');
    for (const x of v)
        putValue(w, x);
    return w.finish();
}

/**
 * Decodes typed arguments until the input buffer is exhausted.
 * @param r - Source Reader.
 * @returns Array of decoded values (Value[]).
 * @throws Error for invalid or truncated data, or exceeded limits; malformed UTF-8 may throw TypeError.
 * @remarks Advances the reader until no bytes remain on success.
 */
export function decodeValues(r: Reader): Value[] {
    const a: Value[] = [];
    while (r.remaining) {
        check(a.length < FORMAT_COUNT, 'argument limit');
        a.push(getValue(r));
    }
    return a;
}

/**
 * Validates arguments against declared canonical types and encoding limits.
 * @param types - Readonly array of expected type strings.
 * @param values - Readonly array of supplied Value arguments.
 * @throws Error for mismatched arity or types, invalid values or exceeded encoding limits.
 * @remarks Encodes into a temporary writer to check payload validity without retaining the resulting bytes.
 */
export function matchValues(types: readonly string[], values: readonly Value[]) {
    check(types.length === values.length, 'argument arity');
    for (let i = 0; i < types.length; i++)
        check(canonicalType(types[i]) === canonicalType(values[i].type), 'argument type mismatch');
    // Validate actual payloads and resource limits, not just their declared type names.
    encodeValues(values);
}

/**
 * Determines whether a validated type is a scalar supported by this predicate.
 * @param type - Candidate type descriptor (string).
 * @returns Whether the tag is int, bool, string, byte or float64 (boolean).
 * @throws Error for invalid type descriptors.
 */
export const isScalar = (type: string) => [1, 2, 3, 11, 12, 20, 21, 22, 23, 24, 25].includes(parse(type).tag);
