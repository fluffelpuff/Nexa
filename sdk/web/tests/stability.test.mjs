import { test } from 'node:test';
import assert from 'node:assert/strict';
import { setImmediate } from 'node:timers/promises';
import { ABI_FINGERPRINT, NexaRuntime } from '../dist/index.js';
import { Writer } from '../dist/codec.js';
import { mockModule } from './mock-wasm.mjs';

const app = { binary: Uint8Array.of(1), profile: 0x53 };
const declarations = 'component 2 button\nevent 2 3 click -\n';
const components = ['button'];
const mount = new Writer().uint(1n, 8).uint(2n, 8)
    .u8(1).uint(0n, 8).id(2n).uint(2n ** 64n - 1n, 8).uint(0n, 16).u8(0)
    .u8(3).uint(0n, 8).id(3n).finish();
const empty = new Writer().uint(1n, 8).uint(0n, 8).finish();

// Synthetic ABI responses isolate SDK failure handling from guest execution.
function runtimeFixture() {
    const calls = [];
    const runtime = new NexaRuntime({ workerFactory: () => {
        let mounted = false;
        const worker = { terminate() {} };
        worker.postMessage = message => {
            const outputs = (message.calls ?? []).map(call => {
                calls.push(call.op);
                switch (call.op) {
                    case 'nexa_requirements': return new TextEncoder().encode(declarations);
                    case 'nexa_language': return Uint8Array.of(0x53);
                    case 'nexa_ui_take': {
                        const batch = mounted ? empty : mount;
                        mounted = true;
                        return batch;
                    }
                    case 'nexa_pending_requests': return new Uint8Array(8);
                    case 'nexa_ui_dispatch': return Uint8Array.of(0);
                    default: return new Uint8Array();
                }
            });
            queueMicrotask(() => worker.onmessage({ data: { id: message.id, fingerprint: ABI_FINGERPRINT, outputs } }));
        };
        return worker;
    } });
    return { runtime, calls };
}

test('async renderer rejection is observed and the instance is closed once', async () => {
    const { runtime } = runtimeFixture();
    try {
        await runtime.initialize(mockModule(undefined, undefined, declarations));
        let closed = 0;
        const instance = await runtime.createInstance(app, { uiEnabled: true, components,
            onPatches: async () => { await setImmediate(); throw Error('renderer failed'); },
            onClosed: reason => { assert.match(reason.message, /renderer must apply synchronously/); closed++; }
        });
        await assert.rejects(instance.mount(), /renderer must apply synchronously/);
        await setImmediate();
        await setImmediate();
        assert.equal(instance.closed, true);
        assert.equal(runtime.instanceCount, 0);
        assert.equal(closed, 1);
    } finally { runtime.close(); }
});

test('synchronous renderer exceptions also close the instance', async () => {
    const { runtime } = runtimeFixture();
    try {
        await runtime.initialize(mockModule(undefined, undefined, declarations));
        const instance = await runtime.createInstance(app, { uiEnabled: true, components,
            onPatches: () => { throw Error('renderer failed'); }
        });
        await assert.rejects(instance.mount(), /renderer failed/);
        assert.equal(instance.closed, true);
        assert.equal(runtime.instanceCount, 0);
    } finally { runtime.close(); }
});

test('all event entry points reject malformed payloads through promises', async () => {
    const { runtime, calls } = runtimeFixture();
    try {
        await runtime.initialize(mockModule(undefined, undefined, declarations));
        const instance = await runtime.createInstance(app, { uiEnabled: true, components });
        const route = (await instance.mount()).patches[1].route;
        const before = calls.length;
        for (const submit of [
            () => instance.dispatchRoute(route, null),
            () => instance.enqueueRoute(route, null),
            () => instance.dispatch(1n, 0, 3n, null),
            () => instance.enqueue(1n, 0, 3n, null),
        ]) {
            let promise;
            assert.doesNotThrow(() => { promise = submit(); });
            assert.ok(promise instanceof Promise);
            await assert.rejects(promise);
        }
        assert.equal(calls.length, before);
        assert.equal(instance.closed, false);
        await instance.dispatchRoute(route);
    } finally { runtime.close(); }
});

test('download timeout aborts a pending fetch and permits initialization retry', async t => {
    let signal;
    t.mock.method(globalThis, 'fetch', (_, options) => {
        signal = options.signal;
        return new Promise(() => {});
    });
    const runtime = new NexaRuntime({ downloadTimeoutMs: 100 });
    try {
        await assert.rejects(runtime.initialize('https://example.invalid/vm.wasm'), /WASM download timeout/);
        assert.equal(signal.aborted, true);
        await runtime.initialize(mockModule());
    } finally { runtime.close(); }
});

test('download timeout includes a stalled response body and cancels its reader', async t => {
    let cancelled = 0;
    const stream = new ReadableStream({
        start(controller) { controller.enqueue(Uint8Array.of(0)); },
        cancel() { cancelled++; return new Promise(() => {}); }
    });
    t.mock.method(globalThis, 'fetch', async () => new Response(stream));
    const runtime = new NexaRuntime({ downloadTimeoutMs: 100 });
    try {
        await assert.rejects(runtime.initialize('https://example.invalid/vm.wasm'), /WASM download timeout/);
        await setImmediate();
        assert.equal(cancelled, 1);
        assert.equal(stream.locked, false);
    } finally { runtime.close(); }
});

test('runtime closure aborts a download without waiting for its timeout', async t => {
    let signal;
    t.mock.method(globalThis, 'fetch', (_, options) => {
        signal = options.signal;
        return new Promise(() => {});
    });
    const runtime = new NexaRuntime({ downloadTimeoutMs: 120000 });
    const initializing = runtime.initialize('https://example.invalid/vm.wasm');
    runtime.close();
    await assert.rejects(initializing, /runtime closed/);
    assert.equal(signal.aborted, true);
    await assert.rejects(runtime.initialize(mockModule()), /already initialized or closed/);
});

test('successful downloads still compile and validate the module', async t => {
    t.mock.method(globalThis, 'fetch', async () => new Response(mockModule()));
    const runtime = new NexaRuntime({ downloadTimeoutMs: 1000 });
    try { await runtime.initialize('https://example.invalid/vm.wasm'); }
    finally { runtime.close(); }
});

test('download timeout configuration is bounded', () => {
    for (const downloadTimeoutMs of [0, 99, 120001, NaN, 100.5])
        assert.throws(() => new NexaRuntime({ downloadTimeoutMs }));
});

test('trusted WASM modules larger than 16 MiB initialize from bytes and downloads', async t => {
    const base = mockModule();
    // Valid trailing custom section with an empty name and a large payload.
    const payload = 16 * 1048576 + 1;
    let n = payload;
    const length = [];
    do { const b = n & 127; n >>>= 7; length.push(b | (n ? 128 : 0)); } while (n);
    const bytes = new Uint8Array(base.length + 1 + length.length + payload);
    bytes.set(base);
    bytes.set([0, ...length], base.length);
    t.mock.method(globalThis, 'fetch', async () => new Response(bytes));
    for (const source of [bytes, 'https://example.invalid/vm.wasm']) {
        const runtime = new NexaRuntime({ maxInstances: 129, downloadTimeoutMs: 10000 });
        try { await runtime.initialize(source); }
        finally { runtime.close(); }
    }
});
