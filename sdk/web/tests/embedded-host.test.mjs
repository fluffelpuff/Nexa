// Exercise generic host registration and an origin-aware test policy without a WASM guest.
import test from 'node:test';
import assert from 'node:assert/strict';
import { Registry, parseRequirements } from '../dist/registry.js';

/**
 * Checks that an explicit grant is encoded and that the test policy rejects other origins.
 * Returns void; throws on an unexpected registry or policy result.
 */
test('Embedded library host contract and explicit origin policy', () => {
    const id = 12345678901234567890123456789011n;
    const origin = 'fixture/host';
    const registry = new Registry({
        functions: { 'demo.Double': { id, args: ['int'], result: 'int' } },
        libraryGrants: [{ library: origin, id }],
        components: {}
    });
    /**
     * Allows only the registered test function from the intended library.
     * @param {{functionId: bigint, origin: string|null}} request - Host request metadata.
     * @returns {boolean} Whether the request matches the test policy.
     */
    const authorize = request => request.functionId === id && request.origin === origin;
    assert.match(registry.text, /library-host fixture\/host 12345678901234567890123456789011/);
    assert.equal(authorize({ functionId: id, origin }), true);
    assert.equal(authorize({ functionId: id, origin: null }), false);
    assert.equal(authorize({ functionId: 1n, origin }), false);
});

// Trusted contract declarations, component IDs and explicit grants exceed the old count.
test('trusted registry exceeds former count and byte limits', () => {
    const functions = Object.fromEntries(Array.from({ length: 1025 }, (_, i) =>
        [`demo.f${i}`, { id: BigInt(i + 1), args: [], result: 'void' }]));
    const registry = new Registry({ functions, libraryGrants: Array.from({ length: 1025 }, (_, i) =>
        ({ library: `lib/m${i}`, id: 1n })) });
    assert.equal(registry.function(1025n).id, 1025n);
    assert.match(registry.text, /library-host lib\/m1024 1/);
    const definitions = registry.text.split('library-host')[0];
    const large = new Registry(parseRequirements(definitions + ' '.repeat(8 * 1048576)));
    assert.equal(large.function(1025n).id, 1025n);
});
