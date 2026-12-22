/** Real guest check: a program loads a library and the library it needs through a file provider of the host. */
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

/** Built from tests/fixtures/dynload.nxpp, dynload-math.nxpp and dynload-base.nxpp. */
const [wasmPath, programPath, mathPath, basePath, evaluateId] = process.argv.slice(2);
assert.ok(wasmPath && programPath && mathPath && basePath && evaluateId, 'expected guest, program, libraries and export ID');
const files = new Map([
    ['math.nxdynlb', new Uint8Array(await readFile(mathPath))],
    ['demo/base.nxdynlb', new Uint8Array(await readFile(basePath))]
]);
const read = [];
const provider = {
    /**
     * Gives a library file and records the request.
     * @param {string} path - Path inside the shared folder.
     * @returns {Uint8Array} File content.
     * @throws {Error} The file does not exist.
     */
    readFile(path) {
        read.push(path);
        const file = files.get(path);
        if (!file) throw new Error(`no file ${path}`);
        return file;
    }
};
const rt = new NexaRuntime({ workerFactory: factory });
try {
    await rt.initialize(new Uint8Array(await readFile(wasmPath)));
    const vm = await rt.createInstance({ binary: new Uint8Array(await readFile(programPath)), profile: 0x2b }, {});
    await vm.shareDirectory('/plugins', provider);
    /**
     * Runs Evaluate with a library path.
     * @param {string} path - Path of the library in the VM.
     * @returns {Promise<bigint>} The result of Evaluate.
     */
    const evaluate = async path => (await vm.invoke(BigInt(evaluateId), [value('string', path)])).execution.value.value;
    assert.equal(await evaluate('/elsewhere/math.nxdynlb'), -1n, 'a path outside the shares');
    assert.deepEqual(read, [], 'no read outside the shares');
    await assert.rejects(evaluate('/plugins/missing.nxdynlb'), 'a refused read ends the call');
    assert.equal(await evaluate('/plugins/math.nxdynlb'), 42n);
    assert.deepEqual(read, ['missing.nxdynlb', 'math.nxdynlb', 'demo/base.nxdynlb']);
    assert.equal(await evaluate('/plugins/math.nxdynlb'), 42n, 'loading again');
    vm.close();
    console.log('Real WASM runtime library loading test passed.');
} finally {
    rt.close();
}
