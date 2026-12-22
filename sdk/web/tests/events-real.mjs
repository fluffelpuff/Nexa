/** Real guest check of a view with a timer, component events, a host function and a host event. */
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

/** Built from sdk/angular/example/Counter.nxsh and tests/fixtures/launch.nxpp. */
const [wasmPath, programPath, launchPath, argumentsId, namesId] = process.argv.slice(2);
assert.ok(wasmPath && programPath && launchPath && argumentsId && namesId, 'expected guest, programs and export IDs');
const rt = new NexaRuntime({ workerFactory: factory });
try {
    await rt.initialize(new Uint8Array(await readFile(wasmPath)));
    const app = { binary: new Uint8Array(await readFile(programPath)), profile: 0x53 };
    const components = ['panel', 'text', 'button'];
    const functions = {
        'app::Double': /** @param {object} request - Host request. @returns {object} Typed result. */ request =>
            value('int', request.args[0].value * 2n)
    };
    await assert.rejects(rt.createInstance(app, { components, functions }), /does not provide event app::Add/);
    const buttons = [];
    let shown;
    const instance = await rt.createInstance(app, {
        components, functions, events: ['app::Add'], uiEnabled: true, authorize: () => true,
        /** @param {object} batch - UI patches. @returns {void} Records buttons and the counter text. */
        onPatches: batch => {
            for (const patch of batch.patches) {
                if (patch.kind === 'create' && instance?.component(patch.component).name === 'button') buttons.push(patch);
                if (patch.kind === 'set' && String(patch.value.value).startsWith('Count:')) shown = patch.value.value;
            }
        }
    });
    /** @returns {Promise<void>} Runs queued handlers and answers host calls until idle. */
    const settle = async () => {
        for (let busy = true; busy;) {
            busy = false;
            for (let { execution } of await instance.pump(16, true))
                while (execution.kind === 'host') {
                    ({ execution } = await instance.service(execution.request));
                    busy = true;
                }
        }
    };
    await instance.mount();
    assert.equal(buttons.length, 2);
    assert.deepEqual(instance.eventArguments('app::Add'), ['int']);
    assert.equal(instance.eventArguments('app::Other'), undefined);
    assert.equal(await instance.emit('app::Add', value('int', 1n)), 0, 'not yet subscribed');
    await instance.advanceClock(1);
    await settle();
    assert.equal(await instance.emit('app::Add', value('int', 10n)), 1);
    await settle();
    assert.equal(shown, 'Count: 11');
    await assert.rejects(instance.emit('app::Other'), /not listed/);
    await assert.rejects(instance.emit('app::Add', value('string', 'x')));
    assert.equal(await instance.emit('app::Add', value('int', 1n)), 1, 'a refused emit leaves the instance usable');
    await settle();
    assert.equal(shown, 'Count: 12');
    instance.close();
    console.log('Real WASM host event test passed.');
    const launch = { binary: new Uint8Array(await readFile(launchPath)), profile: 0x2b };
    /**
     * Starts the program and reads its arguments and the names of its variables.
     * @param {object} program - Program to start.
     * @param {object} options - Instance options.
     * @returns {Promise<string[]>} Both lists, joined with `|`.
     */
    const read = async (program, options) => {
        const vm = await rt.createInstance(program, options);
        const seen = [];
        for (const id of [argumentsId, namesId]) seen.push((await vm.invoke(BigInt(id))).execution.value.value);
        vm.close();
        return seen;
    };
    assert.deepEqual(await read({ ...launch, name: 'Demo.nxb' }, { args: ['a b', 'Köln'], env: { B: '', A: '1' } }),
        ['web://Demo.nxb|a b|Köln', 'A|B']);
    assert.deepEqual(await read(launch, {}), ['web://', '']);
    await assert.rejects(read(launch, { env: { 'A=B': '' } }), /invalid environment variable name/);
    const long = 'x'.repeat(65536);
    assert.deepEqual(await read(launch, { args: [long] }), [`web://|${long}`, '']);
    console.log('Real WASM argument and environment test passed.');
} finally {
    rt.close();
}
