import { test } from 'node:test';
import assert from 'node:assert/strict';
import { Abi, arity, requiredExports } from '../dist/abi.js';
import { readFile } from 'node:fs/promises';
import { ABI_FINGERPRINT, ABI_VERSION, ABI_VERSION_CODE } from '../dist/index.js';
import { mockModule } from './mock-wasm.mjs';
/**
 * Checks the published ABI version against Rust and rejects unsupported versions.
 * @returns {Promise<void>} Resolves when all assertions pass; rejects on assertion, file or WASM errors.
 */
test('ABI 1.0.0 agrees across Rust and SDK and rejects unsupported versions', async () => {
    const rust = await readFile(new URL('../../../src/lib.rs', import.meta.url), 'utf8');
    assert.equal(ABI_VERSION, '1.0.0');
    assert.equal(ABI_VERSION_CODE, 0x00010000);
    assert.equal(rust.match(/pub const ABI_VERSION: &str = "([^"]+)"/)[1], ABI_VERSION);
    assert.equal(Number(rust.match(/pub const ABI_VERSION_CODE: u32 = (0x[0-9a-f]+)/i)[1]), ABI_VERSION_CODE);
    await Abi.create(await WebAssembly.compile(mockModule()));
    for (const version of [0, 0x00010001, 0x00010100, 0x00020000]) {
        await assert.rejects(Abi.create(await WebAssembly.compile(mockModule(ABI_FINGERPRINT, version))), /unsupported ABI version; expected 1\.0\.0/);
    }
});
/**
 * Checks that ABI calls enforce input presence, arity and unsigned scalar bounds.
 * @returns {Promise<void>} Resolves on success; rejects on unexpected transport behavior.
 */
test('ABI requires explicit input and exact scalar argument count', async () => {
    const abi = await Abi.create(await WebAssembly.compile(mockModule()));
    assert.match(ABI_FINGERPRINT, /^[a-f0-9]{64}$/);
    assert.throws(
        /**
         * Attempts invocation without mandatory input.
         * @throws {Error} Missing input is rejected.
         * @returns {never} Expected to throw.
         */
        () => abi.call({ op: 'nexa_invoke' }), /input presence/);
    assert.throws(
        /**
         * Attempts polling with forbidden input.
         * @throws {Error} Unexpected input is rejected.
         * @returns {never} Expected to throw.
         */
        () => abi.call({ op: 'nexa_poll', input: Uint8Array.of(1) }), /input presence/);
    assert.throws(
        /**
         * Attempts linking with too few scalar arguments.
         * @throws {Error} Invalid arity is rejected.
         * @returns {never} Expected to throw.
         */
        () => abi.call({ op: 'nexa_link', args: [1, 2] }), /scalar arguments/);
    assert.throws(
        /**
         * Attempts to advance the clock with a negative scalar.
         * @throws {Error} The unsigned range is enforced.
         * @returns {never} Expected to throw.
         */
        () => abi.call({ op: 'nexa_clock_advance', args: [-1] }), /scalar arguments/);
    assert.throws(
        /**
         * Attempts to advance the clock past the unsigned 32-bit range.
         * @throws {Error} The scalar is rejected.
         * @returns {never} Expected to throw.
         */
        () => abi.call({ op: 'nexa_clock_advance', args: [2 ** 32] }), /scalar arguments/);
    assert.equal(new TextDecoder().decode(abi.call({ op: 'nexa_abi_fingerprint' })), ABI_FINGERPRINT);
});
/**
 * Compares Rust ABI exports and arities with the SDK allowlist.
 * @returns {Promise<void>} Resolves on agreement; rejects on file or assertion errors.
 */
test('Rust ABI source and SDK cover the same exported functions and scalar arities', async () => {
    const rust = await readFile(new URL('../../../crates/nexa-wasm/src/wasm.rs', import.meta.url), 'utf8');
    const exports = [...rust.matchAll(/extern "C" fn (nexa_\w+)\(([^)]*)\)/g)].map(
        /**
         * Extracts the export name and parameter count.
         * @param {RegExpMatchArray} match - Rust signature match.
         * @returns {[string, number]} Export name and arity.
         */
        ([, name, args]) => [name, args ? args.split(',').length : 0]);
    // The untrusted-profile loader is intentionally not exposed by the SDK.
    const names = exports.filter(
        /**
         * Excludes the untrusted-profile loader from the SDK comparison.
         * @param {[string, number]} entry - Export and arity.
         * @returns {boolean} Whether the export is exposed by the SDK.
         */
        ([name]) => name !== 'nexa_load_app');
    assert.deepEqual(names.map(
        /**
         * Extracts the name for set comparison.
         * @param {[string, number]} entry - Export and arity.
         * @returns {string} Export name.
         */
        ([name]) => name).sort(), [...requiredExports].sort());
    for (const [name, n] of names)
        assert.equal(arity(name), n, name);
});

test('ABI rejects non-byte-array inputs before staging guest memory', async () => {
    const abi = await Abi.create(await WebAssembly.compile(mockModule()));
    for (const input of ['123', [1, 2], new Uint16Array([1]), { length: 0 }]) {
        assert.throws(() => abi.call({ op: 'nexa_invoke', input }), /input must be a byte array/);
    }
    assert.equal(new TextDecoder().decode(abi.call({ op: 'nexa_abi_fingerprint' })), ABI_FINGERPRINT);
});

test('entropy supply is host-only, not an ordinary worker operation', async () => {
    const abi = await Abi.create(await WebAssembly.compile(mockModule()));
    assert.equal(arity('nexa_entropy_word'), 2);
    assert.throws(() => abi.call({ op: 'nexa_entropy_word', args: [0, 0] }), /unsupported ABI operation/);
});
