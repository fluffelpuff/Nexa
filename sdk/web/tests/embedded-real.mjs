/** Real guest integration check for the test-only embedded catalog. */
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { Worker } from 'node:worker_threads';
import { NexaRuntime, value } from '../dist/index.js';

/**
 * Creates a Node-backed browser worker adapter for the real SDK transport.
 * @returns {object} Worker-compatible adapter.
 * @throws {Error} Worker creation fails.
 */
function factory() {
    const worker = new Worker(new URL('./node-worker.mjs', import.meta.url));
    const adapter = {
        /** @param {object} data - SDK message. @returns {void} */
        postMessage(data) { worker.postMessage(data); },
        /** @returns {Promise<number>} Worker exit code. */
        terminate() { return worker.terminate(); }
    };
    worker.on('message', /** @param {object} data - Worker message. @returns {void} */ data => adapter.onmessage?.({ data }));
    worker.on('error', /** @param {Error} error - Worker failure. @returns {void} */ error => adapter.onerror?.({
        message: error.message,
        /** @returns {void} Node has no default browser error action. */
        preventDefault() { }
    }));
    worker.on('messageerror', /** @returns {void} Forwards a message decoding failure. */() => adapter.onmessageerror?.());
    return adapter;
}

const [wasmPath, purePath, hostPath, pureId, hostId] = process.argv.slice(2);
assert.ok(wasmPath && purePath && hostPath && pureId && hostId, 'expected guest, binaries and export IDs');
const rt = new NexaRuntime({ workerFactory: factory });
try {
    await rt.initialize(new Uint8Array(await readFile(wasmPath)));
    const pure = { binary: new Uint8Array(await readFile(purePath)), profile: 0x53 };
    const host = { binary: new Uint8Array(await readFile(hostPath)), profile: 0x53 };
    const components = ['bundleRoot'];
    const instance = await rt.createInstance(pure, { uiEnabled: true, components });
    assert.ok((await instance.mount()).patches.some(/** @param {object} p - UI patch. @returns {boolean} Matches the declared component. */ p => p.kind === 'create' && instance.component(p.component).name === 'bundleRoot'));
    assert.equal((await instance.invoke(BigInt(pureId))).execution.value.value, 42n);
    instance.close();
    await assert.rejects(rt.createInstance(host, { components }), /does not provide function demo::Double/);
    let calls = 0;
    const functions = { 'demo::Double': /** @param {object} request - Host request. @returns {object} Typed result. */ request => {
        calls++;
        return value('int', request.args[0].value * 2n);
    } };
    await assert.rejects(rt.createInstance(host, { components, functions }), /not granted/);
    const libraryGrants = [{ library: 'fixture/host', function: 'demo::Double' }];
    const missing = await rt.createInstance(host, { components, functions, libraryGrants });
    const pending = (await missing.invoke(BigInt(hostId))).execution;
    assert.equal(pending.kind, 'host');
    await assert.rejects(missing.service(pending.request), /missing handler or authorization/);
    missing.close();
    const authorized = await rt.createInstance(host, {
        components,
        functions,
        libraryGrants,
        /** @param {object} request - Host request. @returns {boolean} Explicit origin authorization. */
        authorize: request => request.origin === 'fixture/host'
    });
    const requested = (await authorized.invoke(BigInt(hostId))).execution;
    assert.equal(requested.kind, 'host');
    assert.equal(requested.request.origin, 'fixture/host');
    assert.equal((await authorized.service(requested.request)).execution.value.value, 43n);
    assert.equal(calls, 1);
    authorized.close();
    console.log('Real embedded WASM/SDK smoke tests passed.');
} finally {
    rt.close();
}
