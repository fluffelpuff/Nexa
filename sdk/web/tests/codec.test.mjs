import { test } from 'node:test';
import assert from 'node:assert/strict';
import { value, Writer, Reader, encodeValues, decodeValues, canonicalType } from '../dist/codec.js';
import { Registry, parseRequirements, bindHost, path } from '../dist/registry.js';
import { PatchState, decodeBatch, decodeExecution } from '../dist/protocol.js';
/**
 * Round-trips typed values through the binary codec.
 * @param {Array} v - Typed SDK values.
 * @returns {Array} Decoded values.
 * @throws {Error} Invalid values or wire data.
 */
const round = v => decodeValues(new Reader(encodeValues(v)));
/**
 * Checks exact scalar bytes, signed integer boundaries and byte arrays.
 * @returns {void}
 * @throws {Error} An assertion fails.
 */
test('exact wire scalars and signed integers', () => {
    assert.deepEqual([...encodeValues([value('int', -1n), value('bool', true), value('string', 'ä')])], [1, 255, 255, 255, 255, 255, 255, 255, 255, 2, 1, 3, 0x0b, 2, 195, 164]);
    assert.deepEqual(round([value('int', -(1n << 63n)), value('int', (1n << 63n) - 1n), value('float64', 42.5)]), [value('int', -(1n << 63n)), value('int', (1n << 63n) - 1n), value('float64', 42.5)]);
    assert.deepEqual(round([value('[]byte', new Uint8Array([0, 255]))]), [value('[]byte', [0, 255])]);
});
/**
 * Checks aggregate round-trips and rejection of noncanonical maps or oversized types.
 * @returns {void}
 * @throws {Error} An assertion fails.
 */
test('aggregate contracts and canonical maps', () => {
    const v = [
        value('struct(Payload,items:[]int,meta:map[string]int)', [[20n, 22n], [['a', 1n]]]), value('(?int,error,?bool)', [{ some: 42n }, null, { some: false }]), value('[2]byte', [2, 3]), value('??int', { some: null })
    ];
    assert.deepEqual(round(v), v);
    assert.throws(
        /**
         * Attempts to encode an unsorted string-key map.
         * @throws {Error} Noncanonical ordering.
         * @returns {never} Expected to throw.
         */
        () => round([value('map[string]int', [['b', 1n], ['a', 2n]])]));
    assert.throws(
        /**
         * Attempts to encode duplicate integer keys.
         * @throws {Error} Duplicate map keys.
         * @returns {never} Expected to throw.
         */
        () => round([value('map[int]int', [[1n, 2n], [1n, 3n]])]));
    // A type descriptor may denote a large aggregate without allocating it.
    assert.equal(canonicalType('[65535][65535]int'), '[65535][65535]int');
    assert.equal(canonicalType('?'.repeat(1000) + 'int'), '?'.repeat(1000) + 'int');
});
/**
 * Checks malformed wire inputs and invalid or oversized values.
 * @returns {void}
 * @throws {Error} An assertion fails.
 */
test('deep type descriptors and their values use available resources', () => {
    const type = '?'.repeat(2500) + 'int';
    assert.equal(canonicalType(type), type);
    assert.deepEqual(round([value(type, null)]), [value(type, null)]);
});

test('invalid wire, values and sizes', () => {
    for (const a of [[1], [2, 2], [3, 2, 0, 255, 255], [12, 0, 0, 0, 0, 0, 0, 0, 128], [10, 0, 0], [4, 2, 0, 11, 1, 0, 0], [99]])
        assert.throws(
            /**
             * Decodes the current malformed byte sequence.
             * @throws {Error} The wire data is invalid.
             * @returns {never} Expected to throw.
             */
            () => decodeValues(new Reader(Uint8Array.from(a))));
    for (const v of [
        value('int', 42), value('int', 1n << 63n), value('float64', Infinity), value('string', '\ud800'), value('[70000]int', Array(65536).fill(1n))
    ])
        assert.throws(
            /**
             * Round-trips the current invalid typed value.
             * @throws {Error} The value violates codec constraints.
             * @returns {never} Expected to throw.
             */
            () => round([v]));
});
/** The former aggregate byte ceiling must not reject long string vectors. */
test('aggregate values larger than 8 MiB use available memory', () => {
    const v = value('[]string', Array(129).fill('a'.repeat(65535)));
    assert.deepEqual(round([v]), [v]);
});
/** The former aggregate-node cap must not reject nested collections. */
test('nested aggregates may contain more than 131071 value nodes', () => {
    const v = value('[][]byte', Array.from({ length: 3 }, () => Array(45000).fill(7)));
    assert.deepEqual(round([v]), [v]);
});
/**
 * Checks registry contracts and atomic patch rejection, including stale listeners.
 * @returns {void}
 * @throws {Error} An assertion fails.
 */
test('registry and patch state reject invalid contracts and stale listeners', () => {
    const reg = new Registry({
        functions: { 'demo.Echo': { id: 1n, args: ['int'], result: 'int' } }, components: {
            column: { id: 2n, properties: {}, events: {}, slots: { content: { id: 3n } } }, button: { id: 4n, properties: { text: { id: 5n, type: 'string' } }, events: { click: { id: 6n, args: [] } }, slots: {} }
        }
    });
    assert.match(reg.text, /function 1 demo Echo int int/);
    const s = new PatchState(reg);
    const w = new Writer().uint(1n, 8).uint(3n, 8).u8(1).uint(0n, 8).id(2n).uint(2n ** 64n - 1n, 8).uint(0n, 16).u8(0).u8(1).uint(1n, 8).id(4n).uint(0n, 8).id(3n).u8(0).u8(3).uint(1n, 8).id(6n);
    s.apply(decodeBatch(w.finish()));
    assert.equal(s.event(1n, 1, 6n, []).length, 32);
    assert.throws(
        /**
         * Attempts to dispatch using an obsolete generation.
         * @throws {Error} Stale event.
         * @returns {never} Expected to throw.
         */
        () => s.event(0n, 1, 6n, []));
    assert.throws(
        /**
         * Attempts an invalid root removal.
         * @throws {Error} Invalid patch.
         * @returns {never} Expected to throw.
         */
        () => s.apply({ generation: 2n, patches: [{ kind: 'remove', node: 0 }] }));
    assert.equal(s.generation, 1n);
    assert.throws(
        /**
         * Attempts to assign an integer to a string property.
         * @throws {Error} Contract mismatch.
         * @returns {never} Expected to throw.
         */
        () => s.apply({ generation: 2n, patches: [{ kind: 'set', node: 1, property: 5n, value: value('int', 1n) }] }));
    assert.equal(s.event(1n, 1, 6n, []).length, 32);
    assert.throws(
        /**
         * Attempts a host request with an invalid origin.
         * @throws {Error} Registry validation fails.
         * @returns {never} Expected to throw.
         */
        () => reg.validateRequest({ sequence: 1n, functionId: 1n, origin: 'demo/lib', args: [value('int', 1n)] }));
    assert.throws(
        /**
         * Attempts to return a boolean from an integer function.
         * @throws {Error} Result type mismatch.
         * @returns {never} Expected to throw.
         */
        () => reg.validateResult(1n, value('bool', true)));
});
/**
 * Checks full-width IDs and execution decoding, including invalid tags and zero IDs.
 * @returns {void}
 * @throws {Error} An assertion fails.
 */
test('execution and full-width IDs', () => {
    const id = (1n << 128n) - 1n;
    const r = decodeExecution(new Writer().u8(1).uint(9n, 8).id(id).raw(encodeValues([value('int', 42n)])).finish());
    assert.deepEqual(decodeExecution(Uint8Array.of(4)), { kind: 'waiting' });
    assert.throws(() => decodeExecution(Uint8Array.of(4, 0)));
    assert.equal(r.request.functionId, id);
    assert.deepEqual(r.request.args, [value('int', 42n)]);
    assert.throws(
        /**
         * Attempts to decode a truncated execution record.
         * @throws {Error} Invalid wire data.
         * @returns {never} Expected to throw.
         */
        () => decodeExecution(Uint8Array.of(2, 0)));
    assert.throws(
        /**
         * Attempts to encode the reserved zero ID.
         * @throws {Error} Invalid identifier.
         * @returns {never} Expected to throw.
         */
        () => new Writer().id(0n));
});
/**
 * Checks listener replacement, generation advancement and rollback after duplicate unlisten.
 * @returns {void}
 * @throws {Error} An assertion fails.
 */
test('conditional listener patches preserve nodes, advance generation and reject stale callbacks', () => {
    const reg = new Registry({
        components: { button: { id: 4n, properties: { text: { id: 5n, type: 'string' } }, events: { click: { id: 6n, args: [] } }, slots: {} } }
    }), s = new PatchState(reg);
    s.apply({
        generation: 1n, patches: [{ kind: 'create', node: 0, component: 4n, parent: null, slot: null, sensitive: false }, { kind: 'listen', node: 0, event: 6n }]
    });
    const replacement = new Writer().uint(2n, 8).uint(2n, 8).u8(6).uint(0n, 8).id(6n).u8(3).uint(0n, 8).id(6n).finish();
    const batch = decodeBatch(replacement);
    assert.deepEqual(batch.patches.map(
        /**
         * Extracts a decoded patch discriminator.
         * @param {object} p - Decoded patch.
         * @returns {string} Patch kind.
         */
        p => p.kind), ['unlisten', 'listen']);
    s.apply(batch);
    assert.throws(
        /**
         * Attempts dispatch using the previous listener generation.
         * @throws {Error} Stale event.
         * @returns {never} Expected to throw.
         */
        () => s.event(1n, 0, 6n, []));
    assert.equal(s.event(2n, 0, 6n, []).length, 32);
    assert.throws(
        /**
         * Attempts to remove the same listener twice in one batch.
         * @throws {Error} Invalid patch sequence.
         * @returns {never} Expected to throw.
         */
        () => s.apply({ generation: 3n, patches: [{ kind: 'unlisten', node: 0, event: 6n }, { kind: 'unlisten', node: 0, event: 6n }] }));
    assert.equal(s.generation, 2n);
    assert.equal(s.event(2n, 0, 6n, []).length, 32);
    s.apply({ generation: 3n, patches: [{ kind: 'unlisten', node: 0, event: 6n }] });
    assert.throws(
        /**
         * Attempts dispatch after the listener has been removed.
         * @throws {Error} No active listener.
         * @returns {never} Expected to throw.
         */
        () => s.event(3n, 0, 6n, []));
    s.apply({ generation: 4n, patches: [{ kind: 'listen', node: 0, event: 6n }] });
    assert.equal(s.event(4n, 0, 6n, []).length, 32);
});

/**
 * Verifies that a program's declarations are matched with the host purely by name.
 * @returns {void}
 * @throws {Error} An assertion fails.
 */
test('declarations bind to the host by name without inheriting permissions', () => {
    const text = 'function 81001 fixture Echo (int,string),int int\nhost-event 81004 fixture Ready int\ncomponent 81002 fixtureRoot\nproperty 81002 81003 text string\n';
    const required = parseRequirements(text);
    const echo = () => ({ type: 'int', value: 1n });
    const host = { functions: { 'fixture::Echo': echo, 'fixture::Unused': echo }, components: ['fixtureRoot', 'other'], events: ['fixture::Ready'] };
    const bound = bindHost(required, host, () => false);
    assert.equal(bound.handlers.get(81001n), echo);
    assert.equal(bound.handlers.size, 1);
    assert.deepEqual(bound.rows, ['host-event 81004 fixture Ready int']);
    assert.deepEqual(bound.grants, ['grant-host-event @app 81004']);
    const registry = new Registry(bound.contracts);
    assert.equal(registry.component(81002n).name, 'fixtureRoot');
    assert.doesNotMatch(registry.text, /library-host/);
    const granted = bindHost(required, { ...host, libraryGrants: [{ library: 'fixture/lib', function: 'fixture::Echo' }] }, () => false);
    assert.match(new Registry(granted.contracts).text, /library-host fixture\/lib 81001/);
    assert.throws(() => bindHost(required, { ...host, functions: {} }, () => false), /does not provide function fixture::Echo/);
    assert.throws(() => bindHost(required, { ...host, components: [] }, () => false), /does not provide component fixtureRoot/);
    assert.throws(() => bindHost(required, { ...host, events: [] }, () => false), /does not provide event fixture::Ready/);
    const provided = bindHost(required, { ...host, events: [] }, () => false, ['host-event 7 fixture Ready int']);
    assert.deepEqual(provided.providers, ['host-event - fixture Ready int']);
    assert.deepEqual(provided.rows, []);
    assert.throws(() => parseRequirements(text + 'library-host fixture/lib 81001\n'));
});

/**
 * Verifies the widths of counts around their boundaries.
 * @returns {void} Completes after round-tripping all boundary values.
 * @throws {Error} If encoding, decoding or an assertion fails.
 */
test('expanded format boundaries', () => {
    const text = value('string', 'x'.repeat(65535));
    const bytes = encodeValues([text]);
    assert.deepEqual([...bytes.slice(0, 3)], [3, 0x22, 255]);
    assert.deepEqual([...encodeValues([value('string', 'x'.repeat(65536))]).slice(0, 6)], [3, 0x23, 0, 0, 1, 0]);
    // Providers of the NSI keep their 16-bit counts and get a wide form only for more.
    for (const [length, prefix] of [[2, [2, 0]], [65535, [255, 255, 255, 255, 0, 0, 0, 0, 0, 0]]]) {
        const v = value('string', 'x'.repeat(length));
        const native = encodeValues([v], new Writer(true));
        assert.deepEqual([...native.slice(1, 1 + prefix.length)], prefix);
        assert.deepEqual(decodeValues(new Reader(native, true)), [v]);
    }
    // Counts must use the smallest width and cannot exceed the input.
    for (const bad of [[3, 0x22, 1, 0, 65], [3, 0x0c, 0], [5, 1, 0x24, 0, 0, 0, 0, 0, 1, 0, 0], [5, 1, 0x23, 255, 255, 255, 127]])
        assert.throws(() => decodeValues(new Reader(Uint8Array.from(bad))));
    assert.deepEqual(round([text]), [text]);
    const array = value('[65535]byte', new Uint8Array(65535));
    assert.equal(round([array])[0].value.length, 65535);
    const map = value('map[int]byte', Array.from({ length: 65536 },
        /**
         * Generates a unique map entry for each position.
         * @param {unknown} _ - Unused array item.
         * @param {number} i - Zero-based entry index.
         * @returns {[bigint, number]} Integer key and zero byte value.
         */
        (_, i) => [BigInt(i), 0]
    ));
    assert.deepEqual(round([map]), [map]);
});

test('wire buffers use u32 lengths rather than the former MiB ceilings', () => {
    const bytes = new Uint8Array(32 * 1048576 + 1);
    bytes[bytes.length - 1] = 42;
    const reader = new Reader(new Writer().raw(bytes).finish());
    assert.equal(reader.remaining, bytes.length);
    assert.equal(reader.raw(bytes.length - 1).length, bytes.length - 1);
    assert.equal(reader.u8(), 42);
});

test('identifiers and library paths may exceed 16 bits', () => {
    const long = 'A'.repeat(129);
    const v = value(`struct(${long},${long}:int)`, [42n]);
    assert.deepEqual(round([v]), [v]);
    const longer = 'A'.repeat(65536);
    assert.equal(canonicalType(`struct(${longer},a:int)`), `struct(${longer},a:int)`);
    assert.equal(path(longer), longer);
});

test('nominal enum wire uses the integer base and preserves its type', () => {
    const byte = 'enum(E,byte,A:0,B:255)';
    const int = 'enum(Signed,int,Negative:-9223372036854775808,Positive:9223372036854775807)';
    const vals = [value(byte, 255), value(int, -(1n << 63n)), value('[]' + byte, [0, 255])];
    assert.deepEqual(round(vals), vals);
    assert.deepEqual([...encodeValues([value(byte, 255)])], [19, 0x0b, 1, 69, 11, 0x0b, 2, 0x0b, 1, 65, 0, 0x0b, 1, 66, 255, 255]);
    assert.equal(canonicalType(byte), byte);
});

test('enum metadata and payload reject undeclared or duplicate values', () => {
    const t = 'enum(E,byte,A:0,B:255)';
    for (const bad of ['enum(E,byte)', 'enum(E,byte,A:256)', 'enum(E,byte,A:0,A:1)',
        'enum(E,byte,A:0,B:0)', 'enum(E,int,A:9223372036854775808)', 'enum(E,float64,A:0)']) {
        assert.throws(() => canonicalType(bad));
    }
    assert.throws(() => round([value(t, 1)]));
    assert.throws(() => round([value(t, 255n)]));
    const bytes = encodeValues([value(t, 255)]);
    bytes[bytes.length - 1] = 1;
    assert.throws(() => decodeValues(new Reader(bytes)));
    assert.throws(() => decodeValues(new Reader(bytes.slice(0, -2))));
});

test('all added float widths keep exact wire widths and finite canonical values', () => {
    for (const [type, tag, size, exponent] of [['float8',20,1,5], ['float16',21,2,5], ['float32',22,4,8], ['float128',23,16,15], ['float256',24,32,19], ['float512',25,64,23]]) {
        const raw = new Uint8Array(size);
        const fraction = BigInt(size * 8 - exponent - 1);
        let bits = BigInt(2 ** (exponent - 1) - 1) << fraction;
        for (let i = 0; i < size; ++i) { raw[i] = Number(bits & 255n); bits >>= 8n; }
        const input = value(type, size <= 4 ? 1 : raw);
        assert.deepEqual([...encodeValues([input])], [tag, ...raw]);
        assert.deepEqual(round([input]), [input]);
        const negativeZero = new Uint8Array(size); negativeZero[size-1] = 128;
        assert.throws(() => round([value(type, negativeZero)]));
        assert.throws(() => round([value(type, new Uint8Array(size-1))]));
        const inf = new Uint8Array(size);
        let infBits = ((1n << BigInt(exponent))-1n) << fraction;
        for (let i = 0; i < size; ++i) { inf[i] = Number(infBits & 255n); infBits >>= 8n; }
        assert.throws(() => round([value(type, inf)]));
        assert.throws(() => decodeValues(new Reader(Uint8Array.from([tag, ...inf]))));
    }
    assert.equal(round([value('float8', 1.125)])[0].value, 1);
    assert.equal(round([value('float8', 1.375)])[0].value, 1.5);
    assert.equal(round([value('float16', 2 ** -24)])[0].value, 2 ** -24);
    assert.equal(round([value('float32', 1/3)])[0].value, Math.fround(1/3));
    assert.throws(() => round([value('float8', 1e20)]));
    assert.deepEqual(round([value('float128', Uint8Array.from([1,...Array(15).fill(0)]))]), [value('float128', Uint8Array.from([1,...Array(15).fill(0)]))]);
});
