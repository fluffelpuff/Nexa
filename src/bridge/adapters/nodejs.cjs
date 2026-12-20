'use strict';
// NBP v1 peer for synchronous and asynchronous scalar, aggregate and reference Node.js contracts. The trusted host
// passes an inherited connected descriptor and a CommonJS entry module.
const fs = require('node:fs');
const path = require('node:path');
const { types } = require('node:util');
const { AsyncLocalStorage } = require('node:async_hooks');
// BEGIN GENERATED LIMITS
const MAX_PAYLOAD = 8388608;
const MAX_TEXT = 65535;
const MAX_CONTRACTS = 8388608;
const MAX_ARGUMENTS = 65535;
const MAX_TYPE_DEPTH = 64;
const MAX_PATH = 65535;
// END GENERATED LIMITS
const INDEX_TAGS = [11, 34, 35, 36, 37, 38, 39];
// Extended floats are exact little-endian Buffers, not JavaScript Numbers.
const FLOAT_FORMATS = new Map([[20,[1,5]], [21,[2,5]], [22,[4,8]], [23,[16,15]], [24,[32,19]], [25,[64,23]]]);
const SCALARS = new Set([1, 2, 3, 9, 11, 12, ...FLOAT_FORMATS.keys()]);
const REFERENCES = new Set([13, 14, 15, 16, 17, 18, 26, 27, 28, 29, 30, 31, 32, 33]);
const MAX_INDEX = (1n << 64n) - 1n;
const utf8 = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
class ProtocolError extends Error {}
class SessionClosed extends Error {}
function requireProtocol(ok, message) {
    if (!ok) throw new ProtocolError(message);
}
function byte(n) { return Buffer.from([n]); }
function index(n) {
    n = BigInt(n);
    requireProtocol(n >= 0n && n <= MAX_INDEX, 'NBP UINT overflow');
    let width = 1;
    while (n >= (1n << BigInt(width * 8))) width *= 2;
    const out = Buffer.alloc(width + 1);
    out[0] = INDEX_TAGS[Math.log2(width)];
    for (let i = 1; i <= width; i++, n >>= 8n) out[i] = Number(n & 255n);
    return out;
}
function readIndex(take) {
    const tag = take(1)[0], power = INDEX_TAGS.indexOf(tag);
    requireProtocol(power >= 0, 'invalid NBP UINT tag');
    const width = 2 ** power, raw = take(width);
    requireProtocol(width === 1 || raw.subarray(width / 2).some(Boolean), 'nonminimal NBP UINT');
    let n = 0n;
    for (let i = width - 1; i >= 0; i--) n = (n << 8n) | BigInt(raw[i]);
    requireProtocol(n <= MAX_INDEX, 'NBP UINT overflow');
    return n;
}
function bounded(n, max, message) {
    requireProtocol(n <= BigInt(max), message);
    return Number(n);
}
class Reader {
    constructor(data) { this.data = data; this.pos = 0; }
    take(n) {
        requireProtocol(n <= this.data.length - this.pos, 'truncated NBP payload');
        const out = this.data.subarray(this.pos, this.pos + n);
        this.pos += n;
        return out;
    }
    byte() { return this.take(1)[0]; }
    bool() {
        const v = this.byte();
        requireProtocol(v === 0 || v === 1, 'invalid NBP bool');
        return v === 1;
    }
    count() { return this.take(2).readUInt16LE(); }
    index() { return readIndex(n => this.take(n)); }
    text(n) {
        requireProtocol(n <= MAX_TEXT, 'NBP text limit');
        const raw = this.take(n);
        try { return utf8.decode(raw); }
        catch { throw new ProtocolError('invalid NBP UTF-8'); }
    }
    indexedText() { return this.text(bounded(this.index(), MAX_TEXT, 'NBP text limit')); }
    identity() {
        const id = this.take(16);
        requireProtocol(id.some(Boolean), 'invalid NBP symbol identity');
        return id.toString('hex');
    }
    finish() { requireProtocol(this.pos === this.data.length, 'trailing NBP payload bytes'); }
}
function text(v, indexed = false) {
    if (typeof v !== 'string') throw new TypeError('expected Nexa string');
    const raw = Buffer.from(v, 'utf8');
    if (utf8.decode(raw) !== v || raw.length > MAX_TEXT) throw new TypeError('invalid NBP text');
    const len = Buffer.alloc(2);
    len.writeUInt16LE(raw.length);
    return Buffer.concat([indexed ? index(raw.length) : len, raw]);
}
function validExtendedFloat(ty, raw) {
    const [width, exponent] = FLOAT_FORMATS.get(ty);
    if (!Buffer.isBuffer(raw) || raw.length !== width) return false;
    let allOnes = true;
    for (let bit = width * 8 - exponent - 1; bit < width * 8 - 1; bit++) {
        if (!(raw[bit >> 3] & (1 << (bit & 7)))) allOnes = false;
    }
    return !allOnes && !(raw[width - 1] === 128 && !raw.subarray(0, width - 1).some(Boolean));
}
function decodeScalar(r, ty) {
    switch (ty) {
        case 1: return r.take(8).readBigInt64LE();
        case 2: return r.bool();
        case 3: return r.text(r.count());
        case 9: return r.bool() ? r.text(r.count()) : null;
        case 11: return r.byte();
        case 12: {
            const v = r.take(8).readDoubleLE();
            requireProtocol(Number.isFinite(v) && !Object.is(v, -0), 'noncanonical NBP float');
            return v;
        }
        default: {
            if (!FLOAT_FORMATS.has(ty)) throw new ProtocolError('unsupported Node.js NBP type');
            const raw = r.take(FLOAT_FORMATS.get(ty)[0]);
            requireProtocol(validExtendedFloat(ty, raw), 'noncanonical NBP float');
            return Buffer.from(raw);
        }
    }
}
function encodeScalar(ty, v) {
    let body;
    if (ty === 1 && typeof v === 'bigint' && v >= -(1n << 63n) && v < (1n << 63n)) {
        body = Buffer.alloc(8); body.writeBigInt64LE(v);
    } else if (ty === 2 && typeof v === 'boolean') body = byte(Number(v));
    else if (ty === 3 && typeof v === 'string') body = text(v);
    else if (ty === 9 && (v === null || typeof v === 'string')) {
        body = v === null ? byte(0) : Buffer.concat([byte(1), text(v)]);
    } else if (ty === 11 && Number.isInteger(v) && v >= 0 && v <= 255) body = byte(v);
    else if (ty === 12 && typeof v === 'number' && Number.isFinite(v)) {
        body = Buffer.alloc(8); body.writeDoubleLE(v === 0 ? 0 : v);
    } else if (FLOAT_FORMATS.has(ty) && validExtendedFloat(ty, v)) body = Buffer.from(v);
    else throw new TypeError('NBP value type mismatch or out of range');
    return body;
}
function readType(r, depth = 0, allowVoid = false) {
    requireProtocol(depth < MAX_TYPE_DEPTH, 'Node.js NBP type depth limit');
    const start = r.pos, tag = r.byte();
    let parts = [];
    const child = (voidAllowed = false) => readType(r, depth + 1, voidAllowed);
    const name = () => {
        const v = r.text(r.count());
        requireProtocol(/^[A-Za-z_][A-Za-z_0-9]*$/.test(v) && !/[^A-Za-z_0-9]/.test(v), 'invalid NBP type name');
        return v;
    };
    if (SCALARS.has(tag) || (REFERENCES.has(tag) && ![13, 14, 15, 18].includes(tag))) { /* no operands */ }
    else if (tag === 0 && allowVoid) return null;
    else if (tag === 4) parts = [r.count(), child()];
    else if (tag === 5 || tag === 7) parts = [child()];
    else if (tag === 6) {
        parts = [child(), child()];
        requireProtocol([1, 2, 3, 11].includes(parts[0].tag), 'invalid NBP map key type');
    } else if (tag === 8) {
        name();
        parts = Array.from({length: r.count()}, () => [name(), child()]);
        requireProtocol(new Set(parts.map(([n]) => n)).size === parts.length, 'duplicate NBP struct field');
    } else if (tag === 10) {
        const count = r.count();
        requireProtocol(count >= 2, 'invalid NBP tuple arity');
        parts = Array.from({length: count}, () => child());
    } else if (tag === 13 || tag === 14) {
        if (r.bool()) {
            const p = r.text(r.count()), segments = p.split('/');
            requireProtocol(p.length <= MAX_PATH && !['std', 'core'].includes(segments[0]) &&
                segments.every(s => /^[A-Za-z_][A-Za-z_0-9]*$/.test(s) && !/[^A-Za-z_0-9]/.test(s)), 'invalid NBP reference path');
        }
        name(); r.take(16);
    } else if (tag === 15) {
        r.bool();
        const count = r.count();
        for (let i = 0; i < count; i++) child();
        child(true);
    } else if (tag === 18) requireProtocol(child().tag === 8, 'invalid NBP struct reference');
    else if (tag === 19) {
        name();
        const base = r.byte(), count = r.count(), names = new Set(), values = new Set();
        requireProtocol([1, 11].includes(base) && count > 0, 'invalid NBP enum');
        for (let i = 0; i < count; i++) {
            const n = name(), v = decodeScalar(r, base);
            requireProtocol(!names.has(n) && !values.has(v), 'duplicate NBP enum member');
            names.add(n); values.add(v);
        }
        parts = [base, values];
    } else throw new ProtocolError('unsupported Node.js NBP type');
    return {tag, raw: r.data.subarray(start, r.pos), parts};
}
class Reference {}
class ReferenceScope {
    constructor() { this.handles = new Map(); this.objects = new Map(); this.released = new Set(); }
    receive(ty, handle) {
        requireProtocol(handle !== 0n && !this.released.has(handle), 'invalid or released NBP handle');
        if (this.handles.has(handle)) {
            const value = this.handles.get(handle);
            requireProtocol(this.objects.get(value).ty.raw.equals(ty.raw), 'NBP handle type mismatch');
            return value;
        }
        const value = Object.freeze(new Reference());
        this.handles.set(handle, value); this.objects.set(value, {ty, handle});
        return value;
    }
    send(ty, value) {
        const grant = this.objects.get(value);
        if (!grant || !grant.ty.raw.equals(ty.raw)) throw new TypeError('ungranted, stale or mismatched NBP reference');
        return grant.handle;
    }
    release(value) {
        const grant = this.objects.get(value);
        if (!grant) throw new TypeError('ungranted or stale NBP reference');
        this.objects.delete(value); this.handles.delete(grant.handle); this.released.add(grant.handle);
        return grant.handle;
    }
    clear() { this.handles.clear(); this.objects.clear(); this.released.clear(); }
}
class ValueBudget {
    constructor(outgoing = false) { this.remaining = MAX_PAYLOAD; this.outgoing = outgoing; }
    charge(n = 64) {
        this.remaining -= n;
        if (this.remaining < 0 && this.outgoing) throw new TypeError('NBP value memory limit');
        requireProtocol(this.remaining >= 0, 'NBP value memory limit');
    }
}
function compareKeys(tag, a, b) {
    if (tag === 3) return Buffer.compare(Buffer.from(a, 'utf8'), Buffer.from(b, 'utf8'));
    return a < b ? -1 : a > b ? 1 : 0;
}
function decodeBody(r, ty, scope, budget) {
    budget.charge();
    const {tag, parts} = ty, body = child => decodeBody(r, child, scope, budget);
    if (SCALARS.has(tag)) {
        const v = decodeScalar(r, tag);
        if (typeof v === 'string') budget.charge(Buffer.byteLength(v));
        else if (FLOAT_FORMATS.has(tag)) budget.charge(v.length);
        return v;
    }
    if (REFERENCES.has(tag)) return r.bool() ? scope.receive(ty, r.index()) : null;
    if (tag === 19) {
        const v = decodeScalar(r, parts[0]);
        requireProtocol(parts[1].has(v), 'invalid NBP enum value');
        return v;
    }
    if (tag === 7) return r.bool() ? [body(parts[0])] : [];
    const count = r.count();
    if (tag === 4) requireProtocol(count === parts[0], 'NBP array length');
    if (tag === 4 || tag === 5) return Array.from({length: count}, () => body(parts.at(-1)));
    if (tag === 10) {
        requireProtocol(count === parts.length, 'NBP tuple length');
        return parts.map(body);
    }
    if (tag === 8) {
        requireProtocol(count === parts.length, 'NBP struct length');
        return Object.fromEntries(parts.map(([name, child]) => [name, body(child)]));
    }
    if (tag === 6) {
        const result = new Map(); let previous;
        for (let i = 0; i < count; i++) {
            const key = body(parts[0]);
            requireProtocol(i === 0 || compareKeys(parts[0].tag, previous, key) < 0, 'noncanonical NBP map keys');
            result.set(key, body(parts[1])); previous = key;
        }
        return result;
    }
    throw new ProtocolError('unsupported Node.js NBP type');
}
function encodeBody(ty, v, scope, budget) {
    budget.charge();
    const {tag, parts} = ty, body = (child, value) => encodeBody(child, value, scope, budget);
    const count = n => {
        if (n > 65535) throw new TypeError('NBP collection limit');
        const out = Buffer.alloc(2); out.writeUInt16LE(n); return out;
    };
    const array = Array.isArray(v);
    const items = (n, childAt) => {
        const out = [count(n)];
        for (let i = 0; i < n; i++) {
            if (!Object.hasOwn(v, i)) throw new TypeError('sparse NBP array');
            out.push(body(childAt(i), v[i]));
        }
        return Buffer.concat(out);
    };
    if (SCALARS.has(tag)) {
        const raw = encodeScalar(tag, v);
        if (typeof v === 'string') budget.charge(Buffer.byteLength(v));
        else if (FLOAT_FORMATS.has(tag)) budget.charge(raw.length);
        return raw;
    }
    if (REFERENCES.has(tag)) return v === null ? byte(0) : Buffer.concat([byte(1), index(scope.send(ty, v))]);
    if (tag === 19) {
        const raw = encodeScalar(parts[0], v);
        if (parts[1].has(v)) return raw;
    } else if (tag === 7 && array && v.length <= 1) {
        if (!v.length) return byte(0);
        if (Object.hasOwn(v, 0)) return Buffer.concat([byte(1), body(parts[0], v[0])]);
    } else if ((tag === 4 || tag === 5) && array && (tag === 5 || v.length === parts[0])) {
        return items(v.length, () => parts.at(-1));
    } else if (tag === 10 && array && v.length === parts.length) return items(v.length, i => parts[i]);
    else if (tag === 8 && v !== null && typeof v === 'object' &&
        [Object.prototype, null].includes(Object.getPrototypeOf(v)) && Reflect.ownKeys(v).length === parts.length &&
        parts.every(([name]) => Object.hasOwn(v, name))) {
        return Buffer.concat([count(parts.length), ...parts.map(([name, child]) => body(child, v[name]))]);
    } else if (tag === 6 && v instanceof Map) {
        const prefix = count(v.size);
        const keys = Array.from(v.keys(), key => [key, body(parts[0], key)]);
        keys.sort((a, b) => compareKeys(parts[0].tag, a[0], b[0]));
        return Buffer.concat([prefix, ...keys.flatMap(([key, raw]) => [raw, body(parts[1], v.get(key))])]);
    }
    throw new TypeError('NBP aggregate value type mismatch or out of range');
}
function decodeValue(r, ty, scope, budget) {
    requireProtocol(r.take(ty.raw.length).equals(ty.raw), 'NBP value type mismatch');
    return decodeBody(r, ty, scope, budget);
}
function encodeValue(ty, v, scope, budget) {
    return Buffer.concat([ty.raw, encodeBody(ty, v, scope, budget)]);
}
function contracts(r, limit) {
    const count = bounded(r.index(), limit, 'NBP contract limit'), result = new Map(), names = new Set();
    for (let i = 0; i < count; i++) {
        const id = r.identity(), name = r.indexedText();
        requireProtocol(/^[A-Za-z_][A-Za-z_0-9]*$/.test(name) && !names.has(name) && !result.has(id), 'invalid or duplicate NBP contract');
        const asynchronous = r.bool();
        const argc = r.count();
        requireProtocol(argc <= MAX_ARGUMENTS, 'NBP argument limit');
        const args = Array.from({length: argc}, () => readType(r)), resultType = readType(r, 0, true);
        result.set(id, { id, name, args, result: resultType, asynchronous });
        names.add(name);
    }
    return result;
}
function decodeArgs(r, c, scope) {
    requireProtocol(r.index() === BigInt(c.args.length), 'NBP argument count mismatch');
    const budget = new ValueBudget();
    return c.args.map(ty => decodeValue(r, ty, scope, budget));
}
function encodeArgs(c, values, scope) {
    if (values.length !== c.args.length) throw new TypeError('NBP argument count mismatch');
    const budget = new ValueBudget(true);
    return Buffer.concat([index(values.length), ...c.args.map((ty, i) => encodeValue(ty, values[i], scope, budget))]);
}
function encodeResult(c, v, scope) {
    if (c.result) return Buffer.concat([byte(1), encodeValue(c.result, v, scope, new ValueBudget(true))]);
    if (v !== undefined) throw new TypeError('void NBP function returned a value');
    return byte(0);
}
function decodeResult(r, c, scope) {
    requireProtocol(r.bool() === Boolean(c.result), 'NBP result type mismatch');
    const result = c.result ? decodeValue(r, c.result, scope, new ValueBudget()) : undefined;
    r.finish();
    return result;
}
class Peer {
    constructor(fd, writeFd = fd) {
        this.fd = fd;
        this.writeFd = writeFd;
        this.functions = new Map(); this.callbacks = new Map(); this.implementations = new Map();
        this.active = []; this.lastCall = 0n; this.nextCallback = 2n;
        this.fatal = null;
        this.context = new AsyncLocalStorage();
        this.asyncReadPending = false;
    }
    take(n) {
        const data = Buffer.alloc(n);
        for (let pos = 0; pos < n;) {
            const got = fs.readSync(this.fd, data, pos, n - pos, null);
            requireProtocol(got > 0, 'truncated NBP stream');
            pos += got;
        }
        return data;
    }
    read() {
        const tag = this.take(1)[0], size = bounded(readIndex(n => this.take(n)), MAX_PAYLOAD, 'NBP payload limit');
        const id = readIndex(n => this.take(n));
        return [tag, id, new Reader(this.take(size))];
    }
    async takeAsync(n) {
        const data = Buffer.alloc(n);
        for (let pos = 0; pos < n;) {
            const got = await new Promise((resolve, reject) => {
                this.asyncReadPending = true;
                fs.read(this.fd, data, pos, n - pos, null, (error, count) => {
                    this.asyncReadPending = false;
                    if (error) reject(error); else resolve(count);
                });
            });
            requireProtocol(got > 0, 'truncated NBP stream');
            pos += got;
        }
        return data;
    }
    async readIndexAsync() {
        const tag = await this.takeAsync(1), power = INDEX_TAGS.indexOf(tag[0]);
        requireProtocol(power >= 0, 'invalid NBP UINT tag');
        const reader = new Reader(Buffer.concat([tag, await this.takeAsync(2 ** power)]));
        return reader.index();
    }
    async readAsync() {
        const tag = (await this.takeAsync(1))[0];
        const size = bounded(await this.readIndexAsync(), MAX_PAYLOAD, 'NBP payload limit');
        const id = await this.readIndexAsync();
        return [tag, id, new Reader(await this.takeAsync(size))];
    }
    send(tag, id, payload = Buffer.alloc(0)) {
        requireProtocol(payload.length <= MAX_PAYLOAD, 'NBP payload limit');
        const data = Buffer.concat([byte(tag), index(payload.length), index(id), payload]);
        for (let pos = 0; pos < data.length;) {
            const n = fs.writeSync(this.writeFd, data, pos, data.length - pos, null);
            requireProtocol(n > 0, 'NBP write failed');
            pos += n;
        }
    }
    configure() {
        const hello = Buffer.from([78, 66, 80, 1, 0]);
        let [tag, id, r] = this.read();
        requireProtocol(tag === 1 && id === 0n && r.take(5).equals(hello), 'invalid NBP hello');
        r.finish(); this.send(1, 0n, hello);
        [tag, id, r] = this.read();
        requireProtocol(tag === 2 && id === 0n, 'expected NBP configuration');
        this.functions = contracts(r, MAX_CONTRACTS);
        for (const c of contracts(r, MAX_CONTRACTS - this.functions.size).values()) this.callbacks.set(c.name, c);
        r.finish();
    }
    bind(namespace) {
        for (const [id, c] of this.functions) {
            const fn = Object.hasOwn(namespace, c.name) ? namespace[c.name] : undefined;
            requireProtocol(typeof fn === 'function' && types.isAsyncFunction(fn) === c.asynchronous && !types.isGeneratorFunction(fn) && fn.length === c.args.length, 'invalid Node.js export: ' + c.name);
            this.implementations.set(id, fn);
        }
    }
    call(id, r, allowAsync = true) {
        requireProtocol(id % 2n === 1n && id > this.lastCall, 'invalid or replayed NBP call');
        const symbol = r.identity(), c = this.functions.get(symbol);
        requireProtocol(c !== undefined, 'undeclared NBP export');
        const scope = new ReferenceScope();
        const args = decodeArgs(r, c, scope); r.finish();
        this.lastCall = id;
        if (c.asynchronous && !allowAsync) {
            // A synchronous JavaScript callback cannot pump an asynchronous
            // nested invocation on the same thread without changing its API.
            scope.clear();
            this.send(7, id, text('asynchronous Node.js call requires an asynchronous callback', true));
            return;
        }
        const context = { id, asynchronous: c.asynchronous, pending: false, scope };
        this.active.push(id);
        if (c.asynchronous) return this.context.run(context, () => this.callAsync(id, symbol, c, args, context));
        try {
            let payload;
            try {
                const result = this.context.run(context, () => Reflect.apply(this.implementations.get(symbol), undefined, args));
                if (types.isPromise(result)) {
                    result.catch(() => {});
                    throw new TypeError('asynchronous Node.js result not supported');
                }
                payload = encodeResult(c, result, scope);
            } catch (error) {
                if (this.fatal) throw this.fatal;
                this.send(7, id, text('Node.js function failed', true));
                return;
            }
            if (this.fatal) throw this.fatal;
            this.send(4, id, payload);
        } finally { scope.clear(); this.active.pop(); }
    }
    async callAsync(id, symbol, c, args, context) {
        try {
            let payload, failed = false;
            try {
                payload = encodeResult(c, await Reflect.apply(this.implementations.get(symbol), undefined, args), context.scope);
            } catch (error) { failed = true; }
            if (this.fatal) throw this.fatal;
            if (context.pending) {
                this.fatal = new ProtocolError('Node.js call completed with a pending asynchronous callback');
                throw this.fatal;
            }
            if (failed) this.send(7, id, text('Node.js function failed', true));
            else this.send(4, id, payload);
        } finally {
            context.scope.clear();
            if (this.active.at(-1) === id) this.active.pop();
        }
    }
    control(tag, id, r) {
        if ((tag === 10 && id === 0n) || (tag === 8 && id % 2n === 1n && id <= this.lastCall)) {
            r.finish(); throw new SessionClosed();
        }
        throw new ProtocolError('unexpected NBP message');
    }
    releaseReference(value) {
        if (this.fatal) throw this.fatal;
        const context = this.context.getStore();
        if (!context || this.active.at(-1) !== context.id || context.pending) {
            throw new TypeError('NBP release requires an active call without a pending callback');
        }
        const handle = context.scope.release(value);
        try { this.send(9, 0n, index(handle)); }
        catch (error) { this.fatal = error; throw error; }
    }
    callback(name, values) {
        if (this.fatal) throw this.fatal;
        const c = this.callbacks.get(name);
        const context = this.context.getStore();
        if (!c || !context || this.active.at(-1) !== context.id || context.pending) throw new TypeError('NBP callback not granted or no active call');
        if (c.asynchronous) throw new TypeError('asynchronous NBP callback requires an asynchronous parent');
        const id = this.nextCallback;
        const payload = Buffer.concat([index(this.active.at(-1)), Buffer.from(c.id, 'hex'), encodeArgs(c, values, context.scope)]);
        this.nextCallback += 2n;
        try {
            this.send(5, id, payload);
            while (true) {
                const [tag, received, r] = this.read();
                if (tag === 6 && received === id) return decodeResult(r, c, context.scope);
                if (tag === 7 && received === id) {
                    const error = r.indexedText(); r.finish();
                    return { [CALLBACK_ERROR]: error };
                }
                if (tag === 3) this.call(received, r, false);
                else this.control(tag, received, r);
            }
        } catch (error) { this.fatal = error; throw error; }
    }
    async callbackAsync(name, values) {
        if (this.fatal) throw this.fatal;
        const c = this.callbacks.get(name), context = this.context.getStore();
        if (!c || !c.asynchronous || !context || !context.asynchronous || this.active.at(-1) !== context.id || context.pending) {
            throw new TypeError('asynchronous NBP callback requires an active asynchronous parent without a pending callback');
        }
        const id = this.nextCallback;
        const payload = Buffer.concat([index(context.id), Buffer.from(c.id, 'hex'), encodeArgs(c, values, context.scope)]);
        this.nextCallback += 2n;
        context.pending = true;
        try {
            this.send(5, id, payload);
            while (true) {
                const [tag, received, r] = await this.readAsync();
                if (this.fatal) throw this.fatal;
                if (tag === 6 && received === id) return decodeResult(r, c, context.scope);
                if (tag === 7 && received === id) {
                    const error = r.indexedText(); r.finish();
                    return { [CALLBACK_ERROR]: error };
                }
                if (tag === 3) await this.call(received, r);
                else this.control(tag, received, r);
            }
        } catch (error) { this.fatal = error; throw error; }
        finally { context.pending = false; }
    }
    async run() {
        while (true) {
            const [tag, id, r] = this.read();
            if (tag === 3) await this.call(id, r);
            else this.control(tag, id, r);
        }
    }
}
const CALLBACK_ERROR = Symbol('NBP callback error');
async function main() {
    if (process.argv.length !== 4 || (process.argv[2] !== '--stdio' && !/^\d+$/.test(process.argv[2]))) throw new Error('usage: node nodejs.cjs CONNECTED_FD|--stdio MODULE_PATH');
    const stdio = process.argv[2] === '--stdio';
    const fd = stdio ? 0 : Number(process.argv[2]);
    requireProtocol(Number.isSafeInteger(fd) && (stdio || fd >= 3), 'invalid connected descriptor');
    const peer = new Peer(fd, stdio ? 1 : fd);
    // Reserve stdout's descriptor for NBP, but keep ordinary JS output on stderr.
    if (stdio) Object.defineProperty(process, 'stdout', { value: process.stderr });
    try {
        peer.configure();
        const callbacks = Object.create(null);
        for (const [name, contract] of peer.callbacks) {
            if (contract.asynchronous) callbacks[name] = (...args) => {
                const result = peer.callbackAsync(name, args).then(value => {
                    if (value && Object.hasOwn(value, CALLBACK_ERROR)) throw new Error(value[CALLBACK_ERROR]);
                    return value;
                });
                // Detached rejections must not escape the call's error handling.
                result.catch(() => {});
                return result;
            };
            else callbacks[name] = (...args) => {
                const result = peer.callback(name, args);
                if (result && Object.hasOwn(result, CALLBACK_ERROR)) throw new Error(result[CALLBACK_ERROR]);
                return result;
            };
        }
        Object.defineProperty(globalThis, 'nexa', { value: Object.freeze(callbacks) });
        Object.defineProperty(globalThis, 'nexa_release_reference', { value: value => peer.releaseReference(value) });
        peer.bind(require(path.resolve(process.argv[3])));
        await peer.run();
    } catch (error) {
        if (!(error instanceof SessionClosed)) throw error;
    } finally {
        if (peer.asyncReadPending) {
            // A blocking descriptor read in libuv cannot be cancelled by
            // closeSync or process.exit. An abandoned callback must not leave
            // the peer and host waiting on one another indefinitely.
            try { fs.writeSync(2, 'Node.js NBP session abandoned with a pending read\n'); }
            finally { process.kill(process.pid, 'SIGKILL'); }
        }
        fs.closeSync(fd);
        if (stdio) fs.closeSync(1);
    }
}
main().then(() => process.exit(0), error => {
    console.error(error instanceof ProtocolError ? error.message : 'Node.js NBP peer failed'); process.exit(1);
});
