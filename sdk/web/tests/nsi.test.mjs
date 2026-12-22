import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';
import { Worker } from 'node:worker_threads';
import { once } from 'node:events';
import { ABI_FINGERPRINT, NexaRuntime, NsiModules, Registry } from '../dist/index.js';
import { NsiProvider, NsiOp, manifestRows } from '../dist/nsi.js';
import { Reader, Writer, decodeValues, encodeValues, textBytes } from '../dist/codec.js';
import { decodeExecution } from '../dist/protocol.js';
import { mockModule } from './mock-wasm.mjs';

const ECHO = 'nsi-function 0x0001 0x0002 Echo 1.0 sync int int';
const LATER = 'nsi-function 0x0001 0x0002 Later 1.0 async int int';
const READY = 'nsi-event 0x0001 0x0002 Ready 1.0 int';
const HOST_READY = 'host-event 90001 demo Ready int';
const rows = [ECHO, LATER, READY, HOST_READY];
const manifest = textBytes(rows.join('\n') + '\n');
const grants = [...rows.slice(0, 3).map(row => row.replace(/^nsi-(function|event) /, 'grant-nsi-$1 @app ')), 'grant-host-event @app 90001'];
const integer = n => ({ type: 'int', value: BigInt(n) });
const bytes = n => encodeValues([integer(n)]);
const empty = new Uint8Array();
function putRow(w, row) { const data = textBytes(row); return w.uint(BigInt(data.length), 4).raw(data); }
function nsiRequest(id, row, n) { return encodeValues([integer(n)], putRow(new Writer().u8(5).uint(id, 8), row)); }

async function providerModule(t, flags = []) {
    const dir = mkdtempSync(join(tmpdir(), 'nexa-nsi-wasm-'));
    try {
        const path = join(dir, 'fixture.wasm');
        const cc = spawnSync(process.env.WASM_CC || 'clang', ['--target=wasm32', ...flags, '-O2', '-ffreestanding', '-fno-builtin', '-nostdlib', '-Wl,--no-entry', '-Wl,--export-memory', '-o', path, fileURLToPath(new URL('../../../tests/fixtures/nsi_wasm_provider.c', import.meta.url))]);
        if (cc.error?.code === 'ENOENT' || (cc.status !== 0 && /(?:unable to create target|unable to execute command|wasm-ld.*not found|No available targets)/i.test(String(cc.stderr)))) { t.skip('Clang WASM toolchain unavailable'); return; }
        assert.equal(cc.status, 0, String(cc.stderr));
        return await WebAssembly.compile(readFileSync(path));
    } finally { rmSync(dir, { recursive: true, force: true }); }
}

test('NSI wire separates symbolic requests from host requests and manifest from grants', () => {
    assert.deepEqual(decodeExecution(nsiRequest(1n, ECHO, 17)), { kind: 'nsi', request: { sequence: 1n, contract: ECHO, args: [integer(17)] } });
    assert.throws(() => decodeExecution(nsiRequest(0n, ECHO, 1)), /zero request/);
    assert.throws(() => decodeExecution(Uint8Array.of(5, 1)), /truncated/);
    assert.deepEqual(manifestRows(manifest), rows);
    assert.throws(() => manifestRows(textBytes(grants[0])), /invalid NSI manifest/);
    assert.throws(() => manifestRows(textBytes(grants[3])), /invalid NSI manifest/);
    assert.throws(() => new Registry().nsiText(rows, [ECHO]), /invalid NSI grant/);
    assert.throws(() => new Registry().nsiText([ECHO + '\n' + grants[0]], []), /invalid NSI definition/);
    assert.equal(new Registry().nsiText([], []), new Registry().text);
});

test('real WASM providers isolate state, call, poll, subscribe and cancel', async t => {
    const module = await providerModule(t); if (!module) return;
    const a = await NsiProvider.create(module), b = await NsiProvider.create(module);
    assert.deepEqual(manifestRows(a.manifest()), rows);
    assert.deepEqual(a.invoke(NsiOp.Call, 1n, ECHO, bytes(17)), Uint8Array.of(0, ...bytes(17)));
    assert.deepEqual(a.invoke(NsiOp.Call, 2n, LATER, bytes(19)), Uint8Array.of(1));
    assert.deepEqual(b.invoke(NsiOp.Call, 2n, LATER, bytes(31)), Uint8Array.of(1));
    assert.deepEqual(a.invoke(NsiOp.PollCall, 2n, LATER, empty), Uint8Array.of(0, ...bytes(19)));
    assert.deepEqual(b.invoke(NsiOp.PollCall, 2n, LATER, empty), Uint8Array.of(0, ...bytes(31)));
    assert.deepEqual(a.invoke(NsiOp.Subscribe, 3n, READY, empty), Uint8Array.of(0));
    assert.deepEqual(a.invoke(NsiOp.PollEvent, 3n, READY, empty), Uint8Array.of(0, ...bytes(42)));
    assert.deepEqual(a.invoke(NsiOp.PollEvent, 3n, READY, empty), Uint8Array.of(1));
    assert.deepEqual(a.invoke(NsiOp.Unsubscribe, 3n, READY, empty), Uint8Array.of(0));
    assert.throws(() => a.invoke(NsiOp.PollEvent, 3n, READY, empty), /operation failed/);
    assert.deepEqual(a.invoke(NsiOp.Subscribe, 5n, HOST_READY, empty), Uint8Array.of(0));
    assert.throws(() => a.invoke(NsiOp.PollEvent, 5n, READY, empty), /operation failed/);
    assert.deepEqual(a.invoke(NsiOp.PollEvent, 5n, HOST_READY, empty), Uint8Array.of(0, ...bytes(43)));
    assert.deepEqual(a.invoke(NsiOp.Unsubscribe, 5n, HOST_READY, empty), Uint8Array.of(0));
    assert.throws(() => a.invoke(NsiOp.PollEvent, 5n, HOST_READY, empty), /operation failed/);
    assert.deepEqual(a.invoke(NsiOp.Call, 4n, LATER, bytes(9)), Uint8Array.of(1));
    assert.deepEqual(a.invoke(NsiOp.Cancel, 4n, LATER, empty), Uint8Array.of(0));
    assert.throws(() => a.invoke(NsiOp.PollCall, 4n, LATER, empty), /operation failed/);
});

test('actual SDK worker loads a separate provider and transports its typed result', async t => {
    const module = await providerModule(t); if (!module) return;
    const worker = new Worker(new URL('./node-worker.mjs', import.meta.url));
    let id = 0;
    const send = async payload => {
        const result = once(worker, 'message');
        worker.postMessage({ id: ++id, fingerprint: ABI_FINGERPRINT, ...payload });
        const [reply] = await result;
        assert.equal(reply.id, id); assert.equal(reply.error, undefined);
        return reply.outputs;
    };
    try {
        await send({ module: await WebAssembly.compile(mockModule()) });
        const [declarations] = await send({ nsiModule: module });
        assert.deepEqual(manifestRows(declarations), rows);
        const [result] = await send({ nsiCommand: { provider: 0, operation: NsiOp.Call, token: 1n, row: ECHO, input: bytes(33) } });
        assert.deepEqual(result, Uint8Array.of(0, ...bytes(33)));
    } finally { await worker.terminate(); }
});

// Synthetic VM transport; real provider and real SDK orchestration. No Rust runtime claimed.
test('SDK services NSI, retains prepared replies, and reconciles committed events', async t => {
    const module = await providerModule(t, ['-DNSI_TEST_IMPORTS']); if (!module) return;
    const nsi = new NsiModules(); await nsi.load(module);
    let provider, pending = 0n, next = 0n, subscribed = false, delivered = false, blocked = true;
    const dispatches = [], hostDispatches = [], registration = [];
    const runtime = new NexaRuntime({ workerFactory: () => {
        const worker = { terminate() {} };
        worker.postMessage = async message => {
            try {
                let outputs;
                if (message.nsiModule) { assert.deepEqual(message.nsiImports, ['clock_unix_ms', 'random_u32']); provider = await NsiProvider.create(message.nsiModule, message.nsiImports); outputs = [provider.manifest()]; }
                else if (message.nsiShutdown) { provider.shutdown(); outputs = []; }
                else if (message.nsiCommand) {
                    const c = message.nsiCommand; dispatches.push(c.operation); if (c.row === HOST_READY) hostDispatches.push(c.operation);
                    outputs = [provider.invoke(c.operation, c.token, c.row, c.input)];
                } else outputs = (message.calls ?? []).map(call => {
                    switch (call.op) {
                        case 'nexa_language': return Uint8Array.of(0x53);
                        case 'nexa_register_nsi': case 'nexa_register_contract': registration.push(new TextDecoder().decode(call.input)); break;
                        case 'nexa_invoke': {
                            const entry = new Reader(call.input).uint(16);
                            if (entry === 3n || entry === 4n) { subscribed = entry === 3n ? READY : HOST_READY; return Uint8Array.of(0); }
                            pending = ++next;
                            return nsiRequest(pending, entry === 1n ? ECHO : LATER, entry === 1n ? 17 : 19);
                        }
                        case 'nexa_resume_nsi': {
                            const r = new Reader(call.input); assert.equal(r.uint(8), pending);
                            if (pending === 2n && blocked) { blocked = false; throw Error('synchronous host call still pending'); }
                            pending = 0n; return encodeValues(decodeValues(r), new Writer().u8(0));
                        }
                        case 'nexa_pending_requests': return pending ? new Writer().uint(1n, 8).uint(pending, 8).finish() : new Writer().uint(0n, 8).finish();
                        case 'nexa_ui_take': return new Writer().uint(0n, 8).uint(0n, 8).finish();
                        case 'nexa_nsi_subscriptions': return subscribed ? putRow(new Writer().u8(1).uint(subscribed === HOST_READY ? 2n : 1n, 8), subscribed).finish() : Uint8Array.of(1);
                        case 'nexa_nsi_event_enqueue': {
                            const r = new Reader(call.input); assert.equal(r.uint(8), subscribed === HOST_READY ? 2n : 1n);
                            assert.deepEqual(decodeValues(r), [integer(subscribed === HOST_READY ? 43 : 42)]); delivered = true; break;
                        }
                        case 'nexa_poll': subscribed = false; return delivered ? Uint8Array.of(0) : Uint8Array.of(2);
                    }
                    return empty;
                });
                worker.onmessage({ data: { id: message.id, fingerprint: ABI_FINGERPRINT, outputs } });
            } catch (error) {
                worker.onmessage({ data: { id: message.id, fingerprint: ABI_FINGERPRINT, error: error.message, operation: 'nexa_resume_nsi' } });
            }
        };
        return worker;
    } });
    try {
        await runtime.initialize(mockModule());
        const vm = await runtime.createInstance({ binary: Uint8Array.of(1), profile: 0x53 }, { nsiModules: nsi.snapshot(), nsiImports: [['clock_unix_ms', 'random_u32']], nsiGrants: grants });
        assert.equal(registration[0], rows.join('\n'));
        assert.ok(registration[1].includes(grants[0]));
        assert.equal((await vm.invoke(1n)).execution.value.value, 17n);
        assert.equal((await vm.invoke(2n)).execution.value.value, 19n);
        assert.deepEqual(dispatches, [NsiOp.Call, NsiOp.Call, NsiOp.PollCall]);
        await vm.invoke(3n);
        assert.equal(dispatches.at(-1), NsiOp.Subscribe);
        await vm.poll();
        assert.equal(delivered, true);
        assert.deepEqual(dispatches.slice(-3), [NsiOp.Subscribe, NsiOp.PollEvent, NsiOp.Unsubscribe]);
        delivered = false;
        await vm.invoke(4n);
        await vm.poll();
        assert.equal(delivered, true);
        assert.deepEqual(hostDispatches, [NsiOp.Subscribe, NsiOp.PollEvent, NsiOp.Unsubscribe]);
        assert.ok(registration[1].includes(grants[3]));
    } finally { runtime.close(); }
});


test('provider imports require explicit per-module grants and cannot import memory or unknown functions', async t => {
    const module = await providerModule(t, ['-DNSI_TEST_IMPORTS']); if (!module) return;
    await assert.rejects(NsiProvider.create(module), /not granted/);
    await assert.rejects(NsiProvider.create(module, ['clock_unix_ms']), /not granted: random_u32/);
    await assert.rejects(NsiProvider.create(module, ['random_u32']), /not granted: clock_unix_ms/);
    await assert.rejects(NsiProvider.create(module, ['unknown']), /unknown NSI import capability/);
    const allowed = ['clock_unix_ms', 'random_u32'];
    const a = await NsiProvider.create(module, allowed);
    assert.deepEqual(manifestRows(a.manifest()), rows);
    assert.deepEqual(a.invoke(NsiOp.Call, 1n, ECHO, bytes(81)), Uint8Array.of(0, ...bytes(81)));
    await assert.rejects(NsiProvider.create(module), /not granted/);
    const unknown = await providerModule(t, ['-DNSI_TEST_UNKNOWN_IMPORT']);
    await assert.rejects(NsiProvider.create(unknown, allowed), /unknown NSI import/);
    const memory = await providerModule(t, ['-Wl,--import-memory']);
    await assert.rejects(NsiProvider.create(memory, allowed), /forbidden NSI import/);
});

test('worker receives import permissions only for the selected provider', async t => {
    const module = await providerModule(t, ['-DNSI_TEST_IMPORTS']); if (!module) return;
    const worker = new Worker(new URL('./node-worker.mjs', import.meta.url));
    let id = 0;
    const send = async payload => {
        const result = once(worker, 'message');
        worker.postMessage({ id: ++id, fingerprint: ABI_FINGERPRINT, ...payload });
        const [reply] = await result; assert.equal(reply.id, id); return reply;
    };
    try {
        assert.equal((await send({ module: await WebAssembly.compile(mockModule()) })).error, undefined);
        const permitted = await send({ nsiModule: module, nsiImports: ['clock_unix_ms', 'random_u32'] });
        assert.equal(permitted.error, undefined);
        assert.deepEqual(manifestRows(permitted.outputs[0]), rows);
        const result = await send({ nsiCommand: { provider: 0, operation: NsiOp.Call, token: 1n, row: ECHO, input: bytes(33) } });
        assert.deepEqual(result.outputs[0], Uint8Array.of(0, ...bytes(33)));
        assert.match((await send({ nsiModule: module })).error, /not granted/);
    } finally { await worker.terminate(); }
});

test('provider shutdown releases pending calls and subscriptions and requires an empty OK reply', async t => {
    const module = await providerModule(t, ['-DNSI_TEST_SHUTDOWN_ACTIVE']); if (!module) return;
    const provider = await NsiProvider.create(module);
    provider.invoke(NsiOp.Call, 1n, LATER, bytes(19));
    provider.invoke(NsiOp.Subscribe, 2n, READY, empty);
    provider.shutdown();
    assert.throws(() => provider.invoke(NsiOp.PollCall, 1n, LATER, empty), /operation failed/);
    assert.throws(() => provider.invoke(NsiOp.PollEvent, 2n, READY, empty), /operation failed/);
    for (const flag of ['-DNSI_TEST_SHUTDOWN_ERROR', '-DNSI_TEST_SHUTDOWN_PENDING', '-DNSI_TEST_SHUTDOWN_OUTPUT']) {
        const rejected = await NsiProvider.create(await providerModule(t, [flag]));
        assert.throws(() => rejected.shutdown(), /NSI (provider operation failed|shutdown response)/);
    }
});

test('actual worker shuts down all initialized providers even after a provider failure', async t => {
    const good = await providerModule(t, ['-DNSI_TEST_SHUTDOWN_ACTIVE']); if (!good) return;
    const bad = await providerModule(t, ['-DNSI_TEST_SHUTDOWN_ERROR']);
    const partial = await providerModule(t, ['-DNSI_TEST_MANIFEST_ERROR', '-DNSI_TEST_SHUTDOWN_ERROR']);
    const worker = new Worker(new URL('./node-worker.mjs', import.meta.url));
    let id = 0;
    const send = async payload => {
        const result = once(worker, 'message');
        worker.postMessage({ id: ++id, fingerprint: ABI_FINGERPRINT, ...payload });
        const [reply] = await result; assert.equal(reply.id, id); return reply;
    };
    try {
        assert.equal((await send({ module: await WebAssembly.compile(mockModule()) })).error, undefined);
        for (const module of [bad, good]) assert.equal((await send({ nsiModule: module })).error, undefined);
        const failedManifest = await send({ nsiModule: partial });
        assert.match(failedManifest.error, /operation failed/);
        assert.equal(failedManifest.fatal, false);
        assert.equal((await send({ nsiCommand: { provider: 1, operation: NsiOp.Call, token: 1n, row: LATER, input: bytes(19) } })).error, undefined);
        assert.equal((await send({ nsiCommand: { provider: 1, operation: NsiOp.Subscribe, token: 2n, row: READY, input: empty } })).error, undefined);
        const reply = await send({ nsiShutdown: true });
        assert.equal(reply.operation, 'nsi_shutdown');
        assert.match(reply.error, /provider 0:/);
        assert.match(reply.error, /provider 2:/);
        assert.doesNotMatch(reply.error, /provider 1:/);
        assert.match((await send({ nsiShutdown: true })).error, /worker shut down/);
    } finally { await worker.terminate(); }
});

test('explicit instance and runtime close await real worker shutdown before termination', async t => {
    const module = await providerModule(t); if (!module) return;
    const records = [];
    const runtime = new NexaRuntime({ workerFactory: () => {
        const thread = new Worker(new URL('./node-worker.mjs', import.meta.url));
        const record = { messages: [], exited: once(thread, 'exit') }; records.push(record);
        const adapter = {
            postMessage(message) { if (message.nsiShutdown) { record.shutdownId = message.id; record.messages.push('shutdown'); } thread.postMessage(message); },
            terminate() { record.messages.push('terminate'); return thread.terminate(); }
        };
        thread.on('message', data => {
            if (data.id === record.shutdownId) { record.reply = data; record.messages.push('reply'); }
            adapter.onmessage?.({ data });
        });
        thread.on('error', error => adapter.onerror?.({ message: error.message, preventDefault() {} }));
        return adapter;
    } });
    try {
        await runtime.initialize(mockModule());
        const app = { binary: Uint8Array.of(1), profile: 0x53 };
        const a = await runtime.createInstance(app, { nsiModules: [module], nsiGrants: grants });
        const b = await runtime.createInstance(app, { nsiModules: [module], nsiGrants: grants });
        a.close(); a.close();
        assert.equal(a.closed, true);
        await assert.rejects(a.invoke(1n), /closed/);
        runtime.close();
        assert.equal(b.closed, true);
        await Promise.all(records.map(r => r.exited));
        for (const record of records) {
            assert.deepEqual(record.messages, ['shutdown', 'reply', 'terminate']);
            assert.equal(record.reply.error, undefined);
            assert.deepEqual(record.reply.outputs, []);
        }
    } finally { runtime.close(); }
});

test('closing drains an in-flight command and watchdog terminates a stalled shutdown', async () => {
    const module = await WebAssembly.compile(mockModule());
    let worker, held, shutdown, terminate;
    const terminated = new Promise(resolve => { terminate = resolve; });
    let holdInvoke = false;
    const runtime = new NexaRuntime({ maxInstances: 1, commandTimeoutMs: 100, workerFactory: () => {
        worker = {
            terminate() { terminate(); },
            postMessage(message) {
                if (message.nsiShutdown) { shutdown = message; return; }
                if (holdInvoke && message.calls?.some(c => c.op === 'nexa_invoke')) { held = message; return; }
                const outputs = message.nsiModule ? [manifest] : (message.calls ?? []).map(c => c.op === 'nexa_language' ? Uint8Array.of(0x53) : empty);
                queueMicrotask(() => worker.onmessage?.({ data: { id: message.id, fingerprint: ABI_FINGERPRINT, outputs } }));
            }
        };
        return worker;
    } });
    try {
        await runtime.initialize(module);
        const vm = await runtime.createInstance({ binary: Uint8Array.of(1), profile: 0x53 }, { nsiModules: [module], nsiGrants: grants });
        holdInvoke = true;
        const invocation = vm.invoke(1n);
        await new Promise(resolve => setImmediate(resolve));
        assert.ok(held);
        vm.close();
        await assert.rejects(invocation, /closed/);
        assert.equal(vm.closed, true);
        assert.equal(shutdown, undefined);
        assert.equal(runtime.instanceCount, 0);
        await assert.rejects(runtime.createInstance({ binary: Uint8Array.of(1), profile: 0x53 }), /instance limit/);
        worker.onmessage({ data: { id: held.id, fingerprint: ABI_FINGERPRINT, outputs: [Uint8Array.of(0)] } });
        assert.equal(shutdown.nsiShutdown, true);
        await terminated;
        assert.equal(runtime.instanceCount, 0);
        holdInvoke = false;
        const next = await runtime.createInstance({ binary: Uint8Array.of(1), profile: 0x53 });
        assert.equal(runtime.instanceCount, 1);
        next.close();
    } finally { runtime.close(); }
});
