/** Tests for generated browser asset staging without requiring a Rust toolchain. */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, rmSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { stageAssets } from './prepare-angular.mjs';

/**
 * Create a synthetic matching SDK and guest for staging tests.
 * @returns {{root: string, dist: string, wasm: string}} Temporary checkout paths.
 * @throws {Error} If fixture files cannot be created. Caller removes root.
 */
function fixture() {
    const root = mkdtempSync(join(tmpdir(), 'nexa-angular-'));
    const dist = join(root, 'sdk', 'web', 'dist');
    const wasmDir = join(root, 'target', 'wasm32-unknown-unknown', 'release');
    mkdirSync(dist, { recursive: true });
    mkdirSync(wasmDir, { recursive: true });
    const fingerprint = 'a'.repeat(64);
    writeFileSync(join(root, 'ABI-FINGERPRINT'), fingerprint + '\n');
    for (const name of ['index.js', 'worker.js', 'abi.js', 'codec.js', 'registry.js', 'protocol.js', 'references.js', 'index.d.ts']) {
        writeFileSync(join(dist, name), '// test module\n');
    }
    writeFileSync(join(dist, 'fingerprint.js'), `export const ABI_FINGERPRINT = '${fingerprint}';\n`);
    const wasm = join(wasmDir, 'nexavm.wasm');
    writeFileSync(wasm, Buffer.from([0, 97, 115, 109, 1, 0, 0, 0]));
    return { root, dist, wasm };
}

/**
 * Checks that complete asset sets are staged and outdated generated files are removed.
 * @returns {void} Removes the temporary checkout after the test.
 * @throws {Error} If staging, fixture I/O or an assertion fails.
 */
test('stages and replaces matching browser assets', () => {
    const { root, dist } = fixture();
    try {
        const assets = stageAssets(root);
        assert.ok(existsSync(join(assets, 'nexavm.wasm')));
        assert.ok(existsSync(join(assets, 'worker.js')));
        assert.ok(!existsSync(join(assets, 'index.d.ts')));
        // The SDK carries the guest and the worker itself; the staged files stay small.
        assert.equal(readFileSync(join(dist, 'embedded-wasm.js'), 'utf8'), "export const WASM_BASE64 = 'AGFzbQEAAAA=';\n");
        assert.ok(readFileSync(join(dist, 'embedded-worker.js'), 'utf8').startsWith('export const WORKER_MODULES = [["worker.js"'));
        assert.ok(!existsSync(join(assets, 'embedded-wasm.js')));
        writeFileSync(join(assets, 'stale.js'), 'stale');
        writeFileSync(join(dist, 'worker.js'), '// updated');
        stageAssets(root);
        assert.ok(!existsSync(join(assets, 'stale.js')));
        assert.equal(readFileSync(join(assets, 'worker.js'), 'utf8'), '// updated');
    } finally {
        rmSync(root, { recursive: true, force: true });
    }
});

/**
 * Checks that the worker is embedded with its modules, dependencies first, and that a module
 * the SDK could not rewrite is rejected.
 * @returns {void} Removes the temporary checkout after the test.
 * @throws {Error} If the order is wrong, a bad import is accepted, fixture I/O or an assertion fails.
 */
test('embeds the worker with the modules it imports', () => {
    const { root, dist } = fixture();
    try {
        writeFileSync(join(dist, 'worker.js'), "import { a } from './abi.js';\nimport { b } from './codec.js';\n");
        writeFileSync(join(dist, 'abi.js'), "import { b } from './codec.js';\n");
        stageAssets(root);
        const text = readFileSync(join(dist, 'embedded-worker.js'), 'utf8');
        const names = [...text.matchAll(/\["([a-z_]+\.js)",/g)].map(match => match[1]);
        assert.deepEqual(names, ['codec.js', 'abi.js', 'worker.js']);
        writeFileSync(join(dist, 'worker.js'), 'import { a } from "./abi.js";\n');
        assert.throws(() => stageAssets(root), /cannot be embedded/);
        writeFileSync(join(dist, 'worker.js'), "import { a } from 'node:fs';\n");
        assert.throws(() => stageAssets(root), /imports node:fs/);
    } finally {
        rmSync(root, { recursive: true, force: true });
    }
});

/**
 * Checks that failed input validation preserves previously staged assets.
 * @returns {void} Removes the temporary checkout after the test.
 * @throws {Error} If invalid inputs are accepted, fixture I/O or an assertion fails.
 */
test('rejects stale SDK and malformed or incomplete guest assets', () => {
    const { root, dist, wasm } = fixture();
    try {
        const assets = stageAssets(root);
        writeFileSync(join(dist, 'fingerprint.js'), 'stale');
        assert.throws(
            /** @returns {never} Rejects the mismatched SDK fingerprint. */
            () => stageAssets(root),
            /fingerprint mismatch/
        );
        assert.ok(existsSync(join(assets, 'worker.js')));
        writeFileSync(join(dist, 'fingerprint.js'), `export const ABI_FINGERPRINT = '${'a'.repeat(64)}';`);
        writeFileSync(wasm, 'invalid');
        assert.throws(
            /** @returns {never} Rejects invalid WebAssembly bytes. */
            () => stageAssets(root),
            /Invalid WASM/
        );
        writeFileSync(wasm, Buffer.from([0, 97, 115, 109, 1, 0, 0, 0]));
        rmSync(join(dist, 'references.js'));
        assert.throws(() => stageAssets(root), /Missing SDK output: references.js/);
        writeFileSync(join(dist, 'references.js'), '// test module\n');
        rmSync(join(dist, 'worker.js'));
        assert.throws(
            /** @returns {never} Rejects an incomplete generated SDK. */
            () => stageAssets(root),
            /Missing SDK output/
        );
        assert.ok(existsSync(join(assets, 'worker.js')));
    } finally {
        rmSync(root, { recursive: true, force: true });
    }
});

/**
 * Checks the exact SDK ABI validation used by the Angular preparation hook.
 * @returns {Promise<void>} Resolves after checking matching and stale guests and cleaning up.
 * @throws {Error} If staging, ABI validation or an assertion fails unexpectedly.
 */
test('validates a matching synthetic guest and rejects a stale guest', async () => {
    const { root, dist, wasm } = fixture();
    try {
        const { cpSync } = await import('node:fs');
        const { fileURLToPath } = await import('node:url');
        const { validateGuest } = await import('./prepare-angular.mjs');
        const { mockModule } = await import('../sdk/web/tests/mock-wasm.mjs');
        const sourceDist = fileURLToPath(new URL('../sdk/web/dist/', import.meta.url));
        cpSync(sourceDist, dist, { recursive: true });
        writeFileSync(join(root, 'sdk/web/package.json'), '{"type":"module"}');
        writeFileSync(wasm, mockModule());
        await validateGuest(root);
        writeFileSync(wasm, mockModule('0'.repeat(64)));
        await assert.rejects(
            /** @returns {Promise<never>} Rejects the guest with a stale ABI fingerprint. */
            () => validateGuest(root),
            /fingerprint mismatch/
        );
    } finally {
        rmSync(root, { recursive: true, force: true });
    }
});
