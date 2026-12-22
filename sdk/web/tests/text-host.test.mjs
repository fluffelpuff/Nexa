import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ABI_FINGERPRINT, NexaRuntime } from '../dist/index.js';
import { Writer, Reader, encodeValues, decodeValues, putValue } from '../dist/codec.js';
import { mockModule } from './mock-wasm.mjs';

const PRINT = 28343590107579198145625923156207351889n;
const LINE = 21709676885383240568588225126721547355n;
const READ = 272678519915590734788505571834558122596n;
const CHAR = 59361212638388068260345481077793501073n;
const KEY = 88801597234683175714967107531206465571n;
const definitions = new TextEncoder().encode(`function ${PRINT} text Print string -\nfunction ${LINE} text PrintLine string -\nfunction ${READ} text ReadLine - string\nfunction ${CHAR} text ReadChar - string\nfunction ${KEY} text ReadKey - string\n`);
const str = value => ({ type: 'string', value });

// Exercise automatic text dispatch and the capability handshake without a WASM build.
async function fixture(options = {}, requests = [PRINT, READ, LINE], schedule = [], virtualRoot = false) {
    let pending = 0n, next = 0, flags;
    const replies = [], schedulerCalls = [];
    const step = op => {
        assert.equal(pending, 0n, 'task already pending');
        schedulerCalls.push(op);
        const next = schedule.shift();
        assert.notEqual(next, undefined, "unexpected scheduler turn");
        return next === "text" ? request() : Uint8Array.of(next);
    };
    const request = () => {
        if (next === requests.length) {
            pending = 0n;
            return putValue(new Writer().u8(0), str('done')).finish();
        }
        const id = requests[next++];
        pending = BigInt(next);
        return encodeValues((id === READ || id === CHAR || id === KEY) ? [] : [str('hello')], new Writer().u8(1).uint(pending, 8).id(id));
    };
    const runtime = new NexaRuntime({ workerFactory: () => {
        const worker = { terminate() {} };
        worker.postMessage = message => {
            if (!virtualRoot && !(flags & 4) && message.calls?.some(call => call.op === 'nexa_ui_mount')) {
                queueMicrotask(() => worker.onmessage({ data: { id: message.id, fingerprint: ABI_FINGERPRINT,
                    operation: 'nexa_ui_mount', error: 'UI host required' } }));
                return;
            }
            const outputs = (message.calls ?? []).map(call => {
                switch (call.op) {
                    case 'nexa_language': return Uint8Array.of(0x53);
                    case 'nexa_set_host_capabilities': flags = call.args[0]; break;
                    case 'nexa_requirements': return definitions;
                    case 'nexa_invoke': return request();
                    case 'nexa_poll': return step('poll');
                    case 'nexa_resume': {
                        const reader = new Reader(call.input);
                        const sequence = reader.uint(8);
                        if (sequence === 0n) return step('resume');
                        assert.equal(sequence, pending);
                        replies.push(decodeValues(reader));
                        return request();
                    }
                    case 'nexa_reject':
                    case 'nexa_task_cancel': pending = 0n; break;
                    case 'nexa_pending_requests': {
                        const w = new Writer().uint(pending ? 1n : 0n, 8);
                        if (pending) w.uint(pending, 8);
                        return w.finish();
                    }
                    case 'nexa_ui_take': return new Writer().uint(0n, 8).uint(0n, 8).finish();
                }
                return new Uint8Array();
            });
            queueMicrotask(() => worker.onmessage({ data: { id: message.id, fingerprint: ABI_FINGERPRINT, outputs } }));
        };
        return worker;
    } });
    await runtime.initialize(mockModule());
    const instance = await runtime.createInstance({ binary: Uint8Array.of(1), profile: 0x53 }, options);
    return { runtime, instance, flags, replies, schedulerCalls };
}

test('text is enabled by default, UI requires opt-in and text requests resume automatically', async t => {
    const log = t.mock.method(console, 'log', () => {});
    const { runtime, instance, flags, replies } = await fixture({ readText: () => 'Ada' });
    try {
        assert.equal(flags, 3);
        await assert.rejects(instance.mount(), /UI host required/);
        const result = await instance.invoke(1n);
        assert.deepEqual(result.execution, { kind: 'completed', value: str('done') });
        assert.deepEqual(replies, [[], [str('Ada')], []]);
        assert.deepEqual(log.mock.calls.map(c => c.arguments), [['hello'], ['hello']]);
    } finally { runtime.close(); }
});

test('input and output can be disabled independently; UI opt-in is explicit', async () => {
    for (const [options, request, flags, error] of [
        [{ textInputEnabled: false, uiEnabled: true }, READ, 6, /text input disabled/],
        [{ textInputEnabled: false, uiEnabled: true }, CHAR, 6, /text input disabled/],
        [{ textInputEnabled: false, uiEnabled: true }, KEY, 6, /text input disabled/],
        [{ textOutputEnabled: false }, PRINT, 1, /text output disabled/]
    ]) {
        const f = await fixture(options, [request]);
        try {
            assert.equal(f.flags, flags);
            await assert.rejects(f.instance.invoke(1n), error);
            assert.deepEqual(f.replies, []);
        } finally { f.runtime.close(); }
    }
});


test('ReadChar dispatches one Unicode scalar through its own provider', async () => {
    for (const char of ['A', 'ä', '😀', '\n']) {
        const f = await fixture({ readChar: async () => char }, [CHAR]);
        try {
            await f.instance.invoke(1n);
            assert.deepEqual(f.replies, [[str(char)]]);
        } finally { f.runtime.close(); }
    }
});

test('ReadChar rejects cancellation, missing input and invalid character values', async () => {
    for (const options of [{}, ...[null, '', 'ab', '\ud800'].map(char => ({ readChar: () => char }))]) {
        const f = await fixture(options, [CHAR]);
        try {
            await assert.rejects(f.instance.invoke(1n), /text input unavailable or cancelled|expected one Unicode character/);
            assert.deepEqual(f.replies, []);
        } finally { f.runtime.close(); }
    }
});

test('ReadKey uses its own provider and does not print the returned character', async t => {
    const log = t.mock.method(console, 'log', () => {});
    const f = await fixture({ readChar: () => 'a', readKey: async signal => {
        assert.ok(signal instanceof AbortSignal);
        return '😀';
    } }, [CHAR, KEY]);
    try {
        await f.instance.invoke(1n);
        assert.deepEqual(f.replies, [[str('a')], [str('😀')]]);
        assert.deepEqual(log.mock.calls, []);
    } finally { f.runtime.close(); }
});

test('ReadKey rejects missing, cancelled or invalid input without falling back to ReadChar', async () => {
    for (const options of [{ readChar: () => 'x' }, ...[null, '', 'ab', '\ud800'].map(char => ({ readKey: () => char }))]) {
        const f = await fixture(options, [KEY]);
        try {
            await assert.rejects(f.instance.invoke(1n), /text input unavailable or cancelled|expected one Unicode character/);
            assert.deepEqual(f.replies, []);
        } finally { f.runtime.close(); }
    }
});

// A committed yield/completion is not idle; an exclusive quantum must be
// resumed, not polled. These tests exercise SDK orchestration only.
test('pump can continue scheduler quanta within the requested cycle', async t => {
    const log = t.mock.method(console, 'log', () => {});
    const f = await fixture({}, [LINE], [0, 3, 'text', 2]);
    try {
        const turns = await f.instance.pump(8, true);
        assert.deepEqual(turns.map(t => t.execution.kind), ['completed', 'paused', 'completed', 'idle']);
        assert.deepEqual(f.schedulerCalls, ['poll', 'poll', 'resume', 'poll']);
        assert.deepEqual(f.replies, [[]]);
        assert.deepEqual(log.mock.calls.map(c => c.arguments), [['hello']]);
        assert.deepEqual(f.instance.requests, []);
    } finally { f.runtime.close(); }
});

test('pump retains manual pause handling and does not exceed an opted-in turn bound', async () => {
    const f = await fixture({}, [], [3, 0, 3, 0, 2]);
    try {
        assert.equal((await f.instance.pump(8)).at(-1).execution.kind, 'paused');
        assert.deepEqual(f.schedulerCalls, ['poll']);
        assert.equal((await f.instance.resumeExecution()).execution.kind, 'completed');
        assert.equal((await f.instance.pump(1, true)).at(-1).execution.kind, 'paused');
        assert.deepEqual(f.schedulerCalls, ['poll', 'resume', 'poll']);
        const turns = await f.instance.pump(8, true);
        assert.deepEqual(turns.map(t => t.execution.kind), ['completed', 'idle']);
        assert.deepEqual(f.schedulerCalls, ['poll', 'resume', 'poll', 'resume', 'poll']);
    } finally { f.runtime.close(); }
});

test('pump continues pending joins without confusing them with completion or pause', async () => {
    const f = await fixture({}, [], [4, 0, 2]);
    try {
        assert.deepEqual((await f.instance.pump(8, true)).map(t => t.execution.kind), ['waiting', 'completed', 'idle']);
        assert.deepEqual(f.schedulerCalls, ['poll', 'poll', 'poll']);
    } finally { f.runtime.close(); }
});

test('manual stop clears the retained quantum before the next pump', async () => {
    const f = await fixture({}, [], [3, 2]);
    try {
        await f.instance.pump(1, true);
        await f.instance.stopExecution();
        assert.equal((await f.instance.pump(1, true))[0].execution.kind, 'idle');
        assert.deepEqual(f.schedulerCalls, ['poll', 'poll']);
    } finally { f.runtime.close(); }
});

// Both calls enqueue before the first result is known. The second must
// observe the first command's pause, rather than issuing another poll.
test('overlapping pumps select poll or resume inside the command queue', async () => {
    const f = await fixture({}, [], [3, 0, 2]);
    try {
        const [first, second] = await Promise.all([
            f.instance.pump(1, true), f.instance.pump(1, true)
        ]);
        assert.equal(first[0].execution.kind, 'paused');
        assert.equal(second[0].execution.kind, 'completed');
        assert.equal((await f.instance.pump(1, true))[0].execution.kind, 'idle');
        assert.deepEqual(f.schedulerCalls, ['poll', 'resume', 'poll']);
    } finally { f.runtime.close(); }
});

test('queued stop is observed before an automatic pump resumes', async () => {
    const f = await fixture({}, [], [3, 2]);
    try {
        await f.instance.pump(1, true);
        const stop = f.instance.stopExecution();
        const pump = f.instance.pump(1, true);
        await stop;
        assert.equal((await pump)[0].execution.kind, 'idle');
        assert.deepEqual(f.schedulerCalls, ['poll', 'poll']);
    } finally { f.runtime.close(); }
});

// Keep the mock's exclusive host request pending until the provider returns.
// A second pump must not poll the VM before that request has been resolved.
test('overlapping pumps wait for automatic text input with either pause policy', async () => {
    for (const [id, provider] of [[CHAR, 'readChar'], [KEY, 'readKey'], [READ, 'readText']]) {
        let entered, release;
        const started = new Promise(resolve => { entered = resolve; });
        const reply = new Promise(resolve => { release = resolve; });
        const f = await fixture({ [provider]: () => { entered(); return reply; } }, [id], ['text', 2]);
        const first = f.instance.pump(1, true);
        const second = f.instance.pump(1);
        const both = Promise.allSettled([first, second]);
        try {
            await started;
            await new Promise(resolve => setImmediate(resolve));
            assert.deepEqual(f.schedulerCalls, ['poll']);
            release('ä');
            const results = await both;
            assert.deepEqual(results.map(r => r.status), ['fulfilled', 'fulfilled']);
            assert.equal(results[0].value[0].execution.kind, 'completed');
            assert.equal(results[1].value[0].execution.kind, 'idle');
            assert.deepEqual(f.replies, [[str('ä')]]);
            assert.deepEqual(f.schedulerCalls, ['poll', 'poll']);
        } finally { release('ä'); f.runtime.close(); await both; }
    }
});

test('cancellation of a text provider releases the overlapping pump without blocking the command queue', async () => {
    let entered;
    const started = new Promise(resolve => { entered = resolve; });
    const f = await fixture({ readKey: signal => {
        entered();
        return new Promise((_, reject) => signal.addEventListener('abort', () => reject(signal.reason), { once: true }));
    } }, [KEY], ['text', 2]);
    const first = f.instance.pump(1);
    const second = f.instance.pump(1, true);
    const both = Promise.allSettled([first, second]);
    try {
        await started;
        await f.instance.cancel(f.instance.requests[0]);
        const results = await both;
        assert.equal(results[0].status, 'rejected');
        assert.equal(results[1].status, 'fulfilled');
        assert.equal(results[1].value[0].execution.kind, 'idle');
        assert.deepEqual(f.replies, []);
        assert.deepEqual(f.schedulerCalls, ['poll', 'poll']);
    } finally { f.runtime.close(); await both; }
});

test('timed out text provider rejects its request and releases the next pump', async () => {
    const f = await fixture({ hostTimeoutMs: 100, readKey: () => new Promise(() => {}) }, [KEY], ['text', 2]);
    try {
        const results = await Promise.allSettled([f.instance.pump(1, true), f.instance.pump(1, true)]);
        assert.equal(results[0].status, 'rejected');
        assert.match(String(results[0].reason), /host handler timeout/);
        assert.equal(results[1].status, 'fulfilled');
        assert.equal(results[1].value[0].execution.kind, 'idle');
        assert.deepEqual(f.instance.requests, []);
        assert.deepEqual(f.replies, []);
    } finally { f.runtime.close(); }
});

// The SDK must permit the verified VM to mount a virtual root without enabling NDI.
test('virtual root can mount without UI capability', async () => {
    const { runtime, instance, flags } = await fixture({}, [], [], true);
    try {
        assert.equal(flags, 3);
        assert.deepEqual((await instance.mount()).patches, []);
        assert.deepEqual((await instance.unmount()).patches, []);
    } finally { runtime.close(); }
});
