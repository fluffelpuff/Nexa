import { test } from 'node:test';
import assert from 'node:assert/strict';
import { Worker } from 'node:worker_threads';
import { NexaRuntime } from '../dist/index.js';
import { mockModule } from './mock-wasm.mjs';
/**
 * Adapts a Node worker thread to the browser-style worker interface used by the SDK.
 * @returns {object} Worker adapter.
 * @throws {Error} Worker creation fails. Starts a worker thread.
 */
function factory() {
    const adapter = {};
    const w = new Worker(new URL('./node-worker.mjs', import.meta.url));
    w.on('message',
        /**
         * Forwards a worker message to the browser-style callback.
         * @param {*} data - Received payload.
         * @returns {*} Callback result, if registered.
         */
        data => adapter.onmessage?.({ data }));
    w.on('error',
        /**
         * Forwards worker failure as a browser-style error event.
         * @param {Error} e - Worker error.
         * @returns {*} Callback result, if registered.
         */
        e => adapter.onerror?.({
            message: e.message,
            /**
             * Provides a no-op event cancellation hook for the Node adapter.
             * @returns {void}
             */
            preventDefault() { }
        }));
    w.on('messageerror',
        /**
         * Forwards a message deserialization failure.
         * @returns {*} Callback result, if registered.
         */
        () => adapter.onmessageerror?.());
    adapter.postMessage =
        /**
         * Sends data to the backing worker.
         * @param {*} x - Structured-cloneable payload.
         * @returns {void}
         * @throws {Error} Message cloning or delivery fails.
         */
        x => w.postMessage(x);
    adapter.terminate =
        /**
         * Terminates the backing worker thread.
         * @returns {Promise<number>} Worker exit code.
         */
        () => w.terminate();
    return adapter;
}
/**
 * Checks isolation, instance limits, trap containment and cleanup with real workers and synthetic WASM.
 * @returns {Promise<void>} Rejects on unexpected behavior; closes the runtime.
 */
test('isolated real WebAssembly instances using actual SDK worker implementation, synthetic ABI', async () => {
    const rt = new NexaRuntime({ maxInstances: 2, workerFactory: factory });
    try {
        await rt.initialize(mockModule());
        const app = { binary: Uint8Array.of(1), profile: 0x53 };
        const a = await rt.createInstance(app), b = await rt.createInstance(app);
        await assert.rejects(rt.createInstance(app));
        const results = await Promise.all([a.invoke(1n), a.invoke(1n), b.invoke(1n)]);
        assert.deepEqual(results.map(
            /**
             * Extracts the guest integer result.
             * @param {object} x - Invocation result.
             * @returns {bigint} Guest value.
             */
            x => x.execution.value.value), [1n, 2n, 1n]);
        await assert.rejects(a.invoke(63n));
        assert.equal(a.closed, true);
        assert.equal(b.closed, false);
        assert.equal(rt.instanceCount, 1);
        assert.equal((await b.invoke(1n)).execution.value.value, 2n);
    }
    finally {
        rt.close();
    }
    assert.equal(rt.instanceCount, 0);
});
/**
 * Checks that a mismatched fingerprint prevents loading and releases the failed worker.
 * @returns {Promise<void>} Rejects on assertion failure; closes the runtime.
 */
test('mismatched ABI fingerprint is rejected before app load and worker is removed', async () => {
    const rt = new NexaRuntime({ workerFactory: factory });
    try {
        await rt.initialize(mockModule('0'.repeat(64)));
        await assert.rejects(rt.createInstance({ binary: Uint8Array.of(1), profile: 0x53 }), /fingerprint mismatch/);
        assert.equal(rt.instanceCount, 0);
    }
    finally {
        rt.close();
    }
});
/**
 * Checks that a stale main-thread and worker pairing is rejected.
 * @returns {Promise<void>} Rejects on assertion failure; closes the runtime.
 */
test('stale main-thread SDK and worker pairing is rejected', async () => {
    const rt = new NexaRuntime({
        workerFactory:
            /**
             * Creates a worker adapter that deliberately sends an incorrect fingerprint.
             * @returns {object} Modified adapter. Starts a worker thread.
             */
            () => {
                const w = factory(), send = w.postMessage;
                w.postMessage =
                    /**
                     * Overrides the message fingerprint to simulate a stale SDK.
                     * @param {object} x - Outgoing message.
                     * @returns {void} Forwards a modified payload.
                     */
                    x => send({ ...x, fingerprint: '0'.repeat(64) });
                return w;
            }
    });
    try {
        await rt.initialize(mockModule());
        await assert.rejects(rt.createInstance({ binary: Uint8Array.of(1), profile: 0x53 }), /SDK\/worker fingerprint mismatch/);
        assert.equal(rt.instanceCount, 0);
    }
    finally {
        rt.close();
    }
});
/**
 * Checks rejection of ABI version zero and cleanup after initialization failure.
 * @returns {Promise<void>} Rejects on assertion failure; closes the runtime.
 */
test('ABI 0 is rejected and the failed worker is removed', async () => {
    const rt = new NexaRuntime({ workerFactory: factory });
    try {
        await rt.initialize(mockModule(undefined, 0));
        await assert.rejects(rt.createInstance({ binary: Uint8Array.of(1), profile: 0x53 }), /unsupported ABI version/);
        assert.equal(rt.instanceCount, 0);
    }
    finally {
        rt.close();
    }
});
/**
 * Checks that a stalled worker triggers the watchdog and releases its instance.
 * @returns {Promise<void>} Rejects on assertion failure; closes the runtime.
 */
test('worker watchdog terminates an unresponsive worker and releases the instance', async () => {
    let terminated = false;
    const rt = new NexaRuntime({
        commandTimeoutMs: 100,
        workerFactory:
            /**
             * Creates a deliberately unresponsive worker stub.
             * @returns {object} Fake worker interface.
             */
            () => ({
                /**
                 * Discards outgoing messages to simulate a stalled worker.
                 * @returns {void}
                 */
                postMessage() { },
                /**
                 * Records that the watchdog requested termination.
                 * @returns {void} Updates the captured termination flag.
                 */
                terminate() {
                    terminated = true;
                }
            }),
    });
    try {
        await rt.initialize(mockModule());
        await assert.rejects(rt.createInstance({ binary: Uint8Array.of(1), profile: 0x53 }), /watchdog timeout/);
        assert.equal(terminated, true);
        assert.equal(rt.instanceCount, 0);
    }
    finally {
        rt.close();
    }
});

/**
 * Verifies that the SDK reads definitions from a fingerprint-checked guest before applying host grants.
 * @returns {Promise<void>} Rejects on assertion failure; closes all test workers.
 */
test('worker discovers embedded definitions before applying explicit grants', async () => {
    const rt = new NexaRuntime({ workerFactory: factory });
    try {
        await rt.initialize(mockModule(undefined, undefined, 'function 81001 fixture Echo int int\n'));
        const app = { binary: Uint8Array.of(1), profile: 0x53 };
        const functions = { 'fixture::Echo': () => ({ type: 'int', value: 1n }) };
        const instance = await rt.createInstance(app, { functions, libraryGrants: [{ library: 'fixture/lib', function: 'fixture::Echo' }] });
        assert.equal((await instance.invoke(1n)).execution.value.value, 1n);
        instance.close();
        await assert.rejects(rt.createInstance(app, {}), /does not provide function fixture::Echo/);
        assert.equal(rt.instanceCount, 0);
    } finally {
        rt.close();
    }
});

/** Verifies that only valid host resource options are forwarded to a new instance.
 * @returns {Promise<void>} Resolves after checking accepted and rejected options.
 */
test('host memory options are bounded before linking', async () => {
    const rt = new NexaRuntime({ workerFactory: factory });
    try {
        await rt.initialize(mockModule());
        const app = { binary: Uint8Array.of(1), profile: 0x53 };
        const unlimited = await rt.createInstance(app, { memory: { task: 0 } });
        unlimited.close();
        await assert.rejects(rt.createInstance(app, { memory: { state: 0xffffffff } }));
        const instance = await rt.createInstance(app, { memory: { task: 8 * 1048576, state: 64 * 1048576 + 1 }, fuel: 2000000 });
        assert.equal((await instance.invoke(1n)).execution.value.value, 1n);
    } finally {
        rt.close();
    }
});

test('invalid worker output count closes a running instance', async () => {
    let corrupt = false;
    const rt = new NexaRuntime({ workerFactory: () => {
        const w = factory();
        let handler;
        Object.defineProperty(w, 'onmessage', {
            get: () => event => handler(corrupt ? { data: { ...event.data, outputs: [] } } : event),
            set: value => { handler = value; }
        });
        return w;
    } });
    try {
        await rt.initialize(mockModule());
        const instance = await rt.createInstance({ binary: Uint8Array.of(1), profile: 0x53 });
        corrupt = true;
        await assert.rejects(instance.invoke(1n), /invalid worker reply/);
        assert.equal(instance.closed, true);
        assert.equal(rt.instanceCount, 0);
    } finally {
        rt.close();
    }
});

test('explicit library bytes are staged unchanged and missing libraries are not fetched or retried', async () => {
    const { ABI_FINGERPRINT } = await import('../dist/index.js');
    const requests = [];
    let failLink = false;
    const runtime = new NexaRuntime({ workerFactory: () => {
        const worker = {};
        worker.postMessage = message => {
            const calls = message.calls ?? [];
            requests.push(...calls);
            const reply = { id: message.id, fingerprint: ABI_FINGERPRINT };
            if (failLink && calls.some(c => c.op === 'nexa_link')) {
                reply.error = 'missing library: math';
                reply.operation = 'nexa_link';
            } else {
                reply.outputs = calls.map(c => c.op === 'nexa_language' ? Uint8Array.of(0x2b) : new Uint8Array());
            }
            queueMicrotask(() => worker.onmessage({ data: reply }));
        };
        worker.terminate = () => {};
        return worker;
    } });
    try {
        await runtime.initialize(mockModule());
        const app = { binary: Uint8Array.of(10), profile: 0x2b };
        const libraries = [
            { path: 'math', binary: Uint8Array.of(11, 12) },
            { path: 'demo/models', binary: Uint8Array.of(13, 14) },
            { binary: Uint8Array.of(15, 16) },
        ];
        const instance = await runtime.createInstance({ ...app, libraries });
        const staging = requests.filter(c => c.op === 'nexa_add_library');
        assert.equal(staging.length, libraries.length);
        for (let i = 0; i < libraries.length; i++) {
            const { path, binary } = libraries[i];
            // A library without a path is sent with an empty alias.
            const name = new TextEncoder().encode(path ?? '');
            assert.deepEqual(staging[i].input, Uint8Array.of(name.length, 0, 0, 0, 0, 0, 0, 0, ...name, ...binary));
        }
        assert.ok(requests.indexOf(staging[1]) < requests.findIndex(c => c.op === 'nexa_link'));
        instance.close();
        requests.length = 0;
        failLink = true;
        await assert.rejects(runtime.createInstance(app), /missing library: math/);
        assert.equal(requests.filter(c => c.op === 'nexa_link').length, 1);
        assert.equal(requests.filter(c => c.op === 'nexa_add_library').length, 0);
        assert.equal(runtime.instanceCount, 0);
    } finally { runtime.close(); }
});

test('library loading exceeds the former byte ceilings and has no fixed worker batch limit', async () => {
    const rt = new NexaRuntime({ workerFactory: factory });
    try {
        await rt.initialize(mockModule());
        const libraries = Array.from({ length: 130 }, (_, i) => ({
            path: `fixture/lib${i}`, binary: Uint8Array.of(1)
        }));
        const app = { binary: Uint8Array.of(1), profile: 0x53, libraries };
        const instance = await rt.createInstance(app);
        assert.equal((await instance.invoke(1n)).execution.value.value, 1n);
        instance.close();
        const large = new Uint8Array(8 * 1048576 + 1);
        const larger = Array.from({ length: 4 }, (_, i) => ({
            path: `fixture/large${i}`, binary: large
        }));
        const largerInstance = await rt.createInstance({ ...app, binary: large, libraries: larger });
        assert.equal((await largerInstance.invoke(1n)).execution.value.value, 1n);
        largerInstance.close();
        assert.equal(rt.instanceCount, 0);
    } finally {
        rt.close();
    }
});

test('SDK rejects stale, foreign and queued routes before worker dispatch', async () => {
    // Synthetic UI responses exercise the real SDK queue, not guest rendering.
    const { Writer } = await import('../dist/codec.js');
    const { ABI_FINGERPRINT } = await import('../dist/index.js');
    const mount = new Writer().uint(1n, 8).uint(2n, 8).u8(1).uint(0n, 8).id(2n).uint(2n ** 64n - 1n, 8).uint(0n, 16).u8(0).u8(3).uint(0n, 8).id(3n).finish();
    const replace = new Writer().uint(2n, 8).uint(2n, 8).u8(6).uint(0n, 8).id(3n).u8(3).uint(0n, 8).id(3n).finish();
    const empty = new Writer().uint(2n, 8).uint(0n, 8).finish();
    let dispatches = 0;
    const runtime = new NexaRuntime({ workerFactory: () => {
        let worker = {}, batches = [mount, replace, empty];
        worker.postMessage = message => {
            const outputs = (message.calls ?? []).map(call => {
                switch (call.op) {
                    case 'nexa_requirements': return new TextEncoder().encode('component 2 button\nevent 2 3 click -\n');
                    case 'nexa_language': return Uint8Array.of(0x53);
                    case 'nexa_ui_take': return batches.shift() ?? empty;
                    case 'nexa_pending_requests': return new Uint8Array(8);
                    case 'nexa_ui_dispatch': dispatches++; return Uint8Array.of(0);
                    default: return new Uint8Array();
                }
            });
            queueMicrotask(() => worker.onmessage({ data: { id: message.id, fingerprint: ABI_FINGERPRINT, outputs } }));
        };
        worker.terminate = () => {};
        return worker;
    } });
    try {
        await runtime.initialize(mockModule(undefined, undefined, 'component 2 button\nevent 2 3 click -\n'));
        const app = { binary: Uint8Array.of(1), profile: 0x53 };
        const options = { uiEnabled: true, components: ['button'] };
        const a = await runtime.createInstance(app, options), b = await runtime.createInstance(app, options);
        const first = (await a.mount()).patches[1].route;
        const foreign = (await b.mount()).patches[1].route;
        await assert.rejects(a.dispatchRoute(foreign), /stale or foreign/);
        const turn = a.dispatchRoute(first);
        const queued = assert.rejects(a.enqueueRoute(first), /stale or foreign/);
        const current = (await turn).patches.patches[1].route;
        await queued;
        await assert.rejects(a.dispatchRoute(first), /stale or foreign/);
        assert.equal(dispatches, 1);
        await a.dispatchRoute(current);
        assert.equal(dispatches, 2);
        a.close();
        assert.equal(a.isComponentLive(current.identity), false);
        await assert.rejects(a.dispatchRoute(current), /instance closed/);
    } finally { runtime.close(); }
});

/**
 * Confirms host command serialization without a fixed 64-operation cap, and
 * explicit scheduler pump bounds derived from the returned array type.
 */
test('serial commands beyond 64 and pump above 64 turns', async () => {
    const rt = new NexaRuntime({ workerFactory: factory });
    try {
        await rt.initialize(mockModule());
        const inst = await rt.createInstance({ binary: Uint8Array.of(1), profile: 0x53 });
        const results = await Promise.all(Array.from({ length: 80 }, () => inst.invoke(1n)));
        assert.deepEqual(results.map(x => x.execution.value.value),
            Array.from({ length: 80 }, (_, i) => BigInt(i + 1)));
        let count = 0;
        inst.poll = async () => { count++; return { execution: { kind: 'completed' }, patches: {} }; };
        assert.equal((await inst.pump(65)).length, 65);
        assert.equal(count, 65);
        await assert.rejects(inst.pump(0));
        await assert.rejects(inst.pump(0x1_0000_0000));
        inst.close();
    } finally { rt.close(); }
});

/** Linking passes only the instruction quantum. */
test('linking passes only the instruction quantum', async () => {
    const linkArgs = [];
    const runtime = new NexaRuntime({ workerFactory: () => {
        const worker = factory();
        const send = worker.postMessage;
        worker.postMessage = message => {
            for (const call of message.calls ?? []) {
                if (call.op === 'nexa_link') linkArgs.push(call.args);
            }
            send(message);
        };
        return worker;
    } });
    try {
        await runtime.initialize(mockModule());
        const app = { binary: Uint8Array.of(1), profile: 0x53 };
        const first = await runtime.createInstance(app);
        first.close();
        const second = await runtime.createInstance(app, { fuel: 5 });
        second.close();
        assert.deepEqual(linkArgs, [[100000], [5]]);
    } finally {
        runtime.close();
    }
});

/** Shared caps travel independently of the existing task quantum and memory caps. */
test('shared budget options preserve all u64 values and distinguish omission from zero', async () => {
    const calls = [];
    const runtime = new NexaRuntime({ workerFactory: () => {
        const worker = factory();
        const send = worker.postMessage;
        worker.postMessage = message => {
            calls.push(...(message.calls ?? []));
            send(message);
        };
        return worker;
    } });
    try {
        await runtime.initialize(mockModule());
        const app = { binary: Uint8Array.of(1), profile: 0x53 };
        (await runtime.createInstance(app)).close();
        (await runtime.createInstance(app, { sharedFuel: 0, memory: { shared: 0xffffffffffffffffn }, fuel: 7 })).close();
        (await runtime.createInstance(app, { sharedFuel: 2n ** 63n, memory: { shared: 1024, load: 4096 } })).close();
        const payloads = calls.filter(c => c.op === 'nexa_set_shared_budgets').map(c => c.input);
        assert.equal(payloads.length, 3);
        assert.deepEqual(payloads[0], new Uint8Array(27));
        assert.deepEqual(payloads[1], Uint8Array.of(1, ...Array(8).fill(0), 1, ...Array(8).fill(255), ...Array(9).fill(0)));
        const view = new DataView(payloads[2].buffer, payloads[2].byteOffset, payloads[2].byteLength);
        assert.equal(view.getUint8(0), 1);
        assert.equal(view.getBigUint64(1, true), 2n ** 63n);
        assert.equal(view.getUint8(9), 1);
        assert.equal(view.getBigUint64(10, true), 1024n);
        assert.equal(view.getUint8(18), 1);
        assert.equal(view.getBigUint64(19, true), 4096n);
        assert.deepEqual(calls.filter(c => c.op === 'nexa_link').map(c => c.args), [[100000], [7], [100000]]);
        for (const bad of [-1, 0.5, Number.MAX_SAFE_INTEGER + 1, -1n, 2n ** 64n, NaN, '1']) {
            await assert.rejects(runtime.createInstance(app, { sharedFuel: bad }), /invalid shared budget/);
            await assert.rejects(runtime.createInstance(app, { memory: { shared: bad } }), /invalid shared budget/);
        }
        assert.equal(runtime.instanceCount, 0);
        assert.equal(calls.filter(c => c.op === 'nexa_link').length, 3);
    } finally { runtime.close(); }
});
