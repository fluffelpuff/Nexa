import { test } from 'node:test';
import assert from 'node:assert/strict';
import { setImmediate } from 'node:timers/promises';
import { ABI_FINGERPRINT, NexaRuntime } from '../dist/index.js';
import { Writer, putValue } from '../dist/codec.js';
import { mockModule } from './mock-wasm.mjs';

const app = { binary: Uint8Array.of(1), profile: 0x53 };
const declarations = 'component 2 column\nslot 2 3 content\ncomponent 4 button\nproperty 4 5 text string\nevent 4 6 click -\n';
const components = ['column', 'button'];
const root = w => w.u8(1).uint(0n, 8).id(2n).uint(2n ** 64n - 1n, 8).uint(0n, 16).u8(0);
const child = w => w.u8(1).uint(1n, 8).id(4n).uint(0n, 8).id(3n).u8(0);
const listen = w => w.u8(3).uint(1n, 8).id(6n);
const remove = w => w.u8(4).uint(1n, 8);
const set = w => putValue(w.u8(2).uint(1n, 8).id(5n), { type: 'string', value: 'ready' });
const batch = (generation, ...patches) => {
    const w = new Writer().uint(generation, 8).uint(BigInt(patches.length), 8);
    for (const patch of patches) patch(w);
    return w.finish();
};
const mounted = batch(1n, root, child, set, listen);
const replaced = batch(2n, remove, child, listen);
const cleared = batch(2n, w => w.u8(0));

// Synthetic replies exercise the host lifecycle independently of the Rust compiler.
async function fixture(batches, options = {}, config = {}) {
    let worker;
    const calls = [];
    const runtime = new NexaRuntime({ commandTimeoutMs: 100, workerFactory: () => {
        worker = { terminate() { if (config.failTerminate) throw Error('termination failed'); } };
        worker.postMessage = message => {
            if (config.stall) return;
            const outputs = (message.calls ?? []).map(call => {
                calls.push(call.op);
                switch (call.op) {
                    case 'nexa_requirements': return new TextEncoder().encode(declarations);
                    case 'nexa_language': return Uint8Array.of(0x53);
                    case 'nexa_pending_requests': return new Uint8Array(8);
                    case 'nexa_ui_dispatch': return Uint8Array.of(0);
                    case 'nexa_ui_take': return batches.shift();
                    default: return new Uint8Array();
                }
            });
            queueMicrotask(() => {
                worker.onmessage({ data: { id: message.id, fingerprint: ABI_FINGERPRINT, outputs } });
                if (config.closeAfterReply && message.calls?.some(c => c.op === 'nexa_ui_take'))
                    worker.onerror({ message: 'worker crashed after reply', preventDefault() {} });
            });
        };
        return worker;
    } });
    await runtime.initialize(mockModule(undefined, undefined, declarations));
    const instance = await runtime.createInstance(app, { components, uiEnabled: true, ...options });
    return { runtime, instance, worker, calls };
}

function tracking() {
    let refs;
    const events = [], disposed = [];
    const options = {
        onPatches(b) {
            for (const p of b.patches)
                if (p.kind === 'create') refs.attach(p.identity, { identity: p.identity });
        },
        onComponentCreated(id) { events.push(['create', id]); },
        onComponentUpdated(id, property, value) { events.push(['set', id, property, value]); },
        onComponentDestroyed(id, reason) { events.push([reason, id]); },
        onClosed(reason) { events.push(['closed', reason]); }
    };
    return { events, disposed, options, bind(instance) {
        refs = instance.createComponentReferences((ref, id) => {
            assert.equal(ref.identity, id);
            assert.equal(refs.identityOf(ref), undefined);
            disposed.push(id);
        });
        return refs;
    } };
}

test('create, update, replace and clear preserve identity and release descendants first', async () => {
    const t = tracking();
    const { runtime, instance, calls } = await fixture([mounted, replaced, cleared], t.options);
    try {
        const refs = t.bind(instance);
        const initial = await instance.mount();
        const parent = initial.patches[0].identity, first = initial.patches[1].identity;
        const route = initial.patches[3].route;
        assert.deepEqual(t.events, [['create', parent], ['create', first], ['set', first, 5n, { type: 'string', value: 'ready' }]]);
        assert.ok(Object.isFrozen(initial.patches[2].value));
        assert.ok(refs.get(first));
        const replacement = await instance.resume();
        const second = replacement.patches[1].identity;
        assert.notEqual(first, second);
        assert.deepEqual(t.disposed, [first]);
        assert.deepEqual(t.events.slice(3), [['remove', first], ['create', second]]);
        const before = calls.length;
        await assert.rejects(instance.dispatchRoute(route), /stale or foreign/);
        assert.equal(calls.length, before);
        const result = await instance.unmount();
        assert.deepEqual(result.patches[0].destroyed, [second, parent]);
        assert.ok(Object.isFrozen(result.patches[0].destroyed));
        assert.deepEqual(t.disposed, [first, second, parent]);
        assert.deepEqual(t.events.slice(5), [['clear', second], ['clear', parent]]);
        assert.deepEqual(refs.clear(), []);
        instance.close();
        assert.equal(t.events.at(-1)[0], 'closed');
        assert.equal(t.disposed.length, 3);
    } finally { runtime.close(); }
});

test('runtime close and worker crash dispose exactly once and revoke routes', async () => {
    for (const crash of [false, true]) {
        const t = tracking();
        const { runtime, instance, worker } = await fixture([mounted], t.options);
        try {
            const refs = t.bind(instance);
            const result = await instance.mount();
            const parent = result.patches[0].identity, child = result.patches[1].identity;
            if (crash) worker.onerror({ message: 'worker crashed', preventDefault() {} });
            else runtime.close();
            assert.equal(instance.closed, true);
            assert.equal(runtime.instanceCount, 0);
            assert.deepEqual(t.disposed, [child, parent]);
            assert.deepEqual(t.events.slice(3, 5), [['close', child], ['close', parent]]);
            assert.equal(t.events.at(-1)[0], 'closed');
            await assert.rejects(instance.dispatchRoute(result.patches[3].route), /closed/);
            assert.deepEqual(refs.clear(), []);
            instance.close();
            assert.equal(t.disposed.length, 2);
        } finally { runtime.close(); }
    }
});

test('failed replacement renderer releases removed and newly attached references', async () => {
    const t = tracking();
    const apply = t.options.onPatches;
    t.options.onPatches = b => { apply(b); if (b.generation === 2n) throw Error('renderer failed'); };
    const { runtime, instance } = await fixture([mounted, replaced], t.options);
    try {
        const refs = t.bind(instance);
        const initial = await instance.mount();
        await assert.rejects(instance.resume(), /renderer failed/);
        assert.equal(instance.closed, true);
        assert.deepEqual(t.disposed.map(id => id.node), [1, 1, 0]);
        assert.equal(t.disposed[0], initial.patches[1].identity);
        assert.notEqual(t.disposed[0], t.disposed[1]);
        assert.deepEqual(refs.clear(), []);
        assert.deepEqual(t.events.slice(3).map(e => e[0]), ['remove', 'close', 'close', 'closed']);
    } finally { runtime.close(); }
});

test('destructor failure does not skip other identities and reaches the terminal observer', async () => {
    const t = tracking();
    const { runtime, instance } = await fixture([mounted, batch(1n, w => w.u8(0))], t.options);
    try {
        t.bind(instance);
        const extra = instance.createComponentReferences((ref, id) => { throw Error(`failed ${id.node}`); });
        const initial = await instance.mount();
        for (const p of initial.patches) if (p.kind === 'create') extra.attach(p.identity, {});
        await assert.rejects(instance.unmount(), error => error instanceof AggregateError && error.errors.length === 2);
        assert.equal(instance.closed, true);
        assert.equal(t.disposed.length, 2);
        assert.deepEqual(extra.clear(), []);
        assert.equal(t.events.at(-1)[0], 'closed');
        assert.match(t.events.at(-1)[1].message, /component cleanup failed/);
    } finally { runtime.close(); }
});

test('close inside renderer defers destruction until the callback exits', async () => {
    const t = tracking();
    const apply = t.options.onPatches;
    let instance;
    t.options.onPatches = b => {
        apply(b);
        instance.close();
        assert.equal(t.disposed.length, 0);
    };
    const f = await fixture([mounted], t.options); instance = f.instance;
    try {
        const refs = t.bind(instance);
        await assert.rejects(instance.mount(), /closed during renderer/);
        assert.deepEqual(t.disposed.map(id => id.node), [1, 0]);
        assert.deepEqual(t.events.map(e => e[0]), ['close', 'close', 'closed']);
        assert.deepEqual(refs.clear(), []);
    } finally { f.runtime.close(); }
});

test('async lifecycle rejection is observed and closes the instance', async () => {
    const t = tracking();
    t.options.onComponentCreated = async () => { await setImmediate(); throw Error('async lifecycle'); };
    const { runtime, instance } = await fixture([mounted], t.options);
    try {
        t.bind(instance);
        await assert.rejects(instance.mount(), /synchronously/);
        await setImmediate(); await setImmediate();
        assert.deepEqual(t.disposed.map(id => id.node), [1, 0]);
        assert.equal(instance.closed, true);
    } finally { runtime.close(); }
});

test('malformed batches do not produce lifecycle notifications', async () => {
    const t = tracking();
    const { runtime, instance } = await fixture([mounted, batch(2n, w => w.u8(4).uint(0n, 8))], t.options);
    try {
        t.bind(instance);
        await instance.mount();
        await assert.rejects(instance.resume(), /parent removed before child/);
        assert.deepEqual(t.events.slice(3).map(e => e[0]), ['close', 'close', 'closed']);
        assert.deepEqual(t.disposed.map(id => id.node), [1, 0]);
    } finally { runtime.close(); }
});

test('worker closure between reply and patch processing cannot resurrect UI', async () => {
    const t = tracking();
    const { runtime, instance } = await fixture([mounted], t.options, { closeAfterReply: true });
    try {
        t.bind(instance);
        await assert.rejects(instance.mount(), /closed/);
        assert.equal(instance.closed, true);
        assert.deepEqual(t.events.map(e => e[0]), ['closed']);
        assert.deepEqual(t.disposed, []);
    } finally { runtime.close(); }
});

test('throwing worker termination does not skip managed reference disposal', async () => {
    const t = tracking();
    const { runtime, instance } = await fixture([mounted], t.options, { failTerminate: true });
    try {
        t.bind(instance);
        await instance.mount();
        assert.doesNotThrow(() => instance.close());
        assert.deepEqual(t.disposed.map(id => id.node), [1, 0]);
        assert.match(t.events.at(-1)[1].message, /termination failed/);
        assert.equal(runtime.instanceCount, 0);
    } finally { runtime.close(); }
});

test('terminal cleanup reports all failing destructors and still calls onClosed', async () => {
    const t = tracking();
    const { runtime, instance } = await fixture([mounted], t.options);
    try {
        t.bind(instance);
        const extra = instance.createComponentReferences(async () => { throw Error('async destructor'); });
        const initial = await instance.mount();
        for (const p of initial.patches) if (p.kind === 'create') extra.attach(p.identity, {});
        instance.close();
        await setImmediate();
        const reason = t.events.at(-1)[1];
        assert.ok(reason instanceof AggregateError);
        assert.equal(reason.errors.length, 3);
        assert.equal(t.disposed.length, 2);
        assert.deepEqual(extra.clear(), []);
    } finally { runtime.close(); }
});

test('property-only patches retain the identity without a creation or destruction event', async () => {
    const t = tracking();
    const { runtime, instance } = await fixture([mounted, batch(1n, set)], t.options);
    try {
        const refs = t.bind(instance);
        const initial = await instance.mount();
        const child = initial.patches[1].identity, ref = refs.get(child);
        const changed = await instance.resume();
        assert.equal(changed.patches[0].identity, child);
        assert.equal(refs.get(child), ref);
        assert.deepEqual(t.events.slice(3), [['set', child, 5n, { type: 'string', value: 'ready' }]]);
        assert.deepEqual(t.disposed, []);
    } finally { runtime.close(); }
});

test('watchdog expiry releases all attached references', async () => {
    const config = {}, t = tracking();
    const { runtime, instance } = await fixture([mounted], t.options, config);
    try {
        t.bind(instance);
        await instance.mount();
        config.stall = true;
        await assert.rejects(instance.resume(), /watchdog timeout/);
        assert.deepEqual(t.disposed.map(id => id.node), [1, 0]);
        assert.equal(runtime.instanceCount, 0);
        assert.equal(t.events.at(-1)[0], 'closed');
    } finally { runtime.close(); }
});

test('a destructor that closes the instance and throws still reports its failure', async () => {
    const t = tracking();
    const { runtime, instance } = await fixture([mounted, replaced], t.options);
    try {
        t.bind(instance);
        const extra = instance.createComponentReferences(() => {
            instance.close();
            throw Error('reentrant destructor failed');
        });
        const initial = await instance.mount();
        extra.attach(initial.patches[1].identity, {});
        await assert.rejects(instance.resume(), /component cleanup failed/);
        assert.equal(t.disposed.length, 3);
        const reason = t.events.at(-1)[1];
        assert.ok(reason instanceof AggregateError);
        assert.ok(reason.errors.some(error => error.message === 'reentrant destructor failed'));
    } finally { runtime.close(); }
});

test('invalid host references cannot partially populate the managed index', async () => {
    const { runtime, instance } = await fixture([mounted]);
    try {
        const refs = instance.createComponentReferences(() => {});
        const identity = (await instance.mount()).patches[0].identity;
        for (const invalid of [null, 1, 'ref']) {
            assert.throws(() => refs.attach(identity, invalid), /invalid component reference/);
            assert.equal(refs.get(identity), undefined);
        }
        const ref = {};
        refs.attach(identity, ref);
        assert.equal(refs.get(identity), ref);
    } finally { runtime.close(); }
});

// The clock ABI is u32, not a one-day interval. Reject values that cannot fit.
test('host clock accepts the complete unsigned 32-bit delta range', async () => {
    const { runtime, instance, calls } = await fixture([mounted, batch(1n), batch(1n)]);
    try {
        await instance.mount();
        await instance.advanceClock(0);
        await instance.advanceClock(0xffff_ffff);
        assert.equal(calls.filter(op => op === 'nexa_clock_advance').length, 2);
        for (const invalid of [-1, 0x1_0000_0000, 0.5])
            assert.throws(() => instance.advanceClock(invalid), /integer range/);
    } finally { runtime.close(); }
});
