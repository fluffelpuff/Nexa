import { releaseChecks } from './release-browser.mjs';
import { nsiChecks } from './nsi-browser.mjs';
import { NexaRuntime, value } from '../dist/index.js';
import { mockModule } from './mock-wasm.mjs';
import { CLICK } from './ids.mjs';
/**
 * Checks a browser test assertion.
 * @param {boolean} x - Assertion result.
 * @param {string} m - Failure message.
 * @returns {void}
 * @throws {Error} If the assertion is false.
 */
const check = (x, m) => {
    if (!x)
        throw Error(m);
};

/**
 * Requires an asynchronous operation to reject or throw.
 * @param {() => Promise<unknown>} f - Operation under test.
 * @returns {Promise<void>} Resolves after a failure is observed.
 * @throws {Error} If the operation succeeds.
 */
const fail = async (f) => {
    let yes = false;
    try {
        await f();
    }
    catch {
        yes = true;
    }
    check(yes, 'expected rejection');
};

/**
 * Fetches a binary fixture from the local test server.
 * @param {string} p - Fixture URL.
 * @returns {Promise<Uint8Array>} Response bytes; rejects on fetch or body-reading errors.
 */
const bytes = async (p) => new Uint8Array(await (await fetch(p)).arrayBuffer());
/** The host components the example views draw. */
const components = ['column', 'text', 'button', 'input'];

/**
 * Exercises worker capacity, instance isolation, trap handling and cleanup using synthetic WASM.
 * @returns {Promise<void>} Resolves when all assertions pass; rejects on test failure.
 * @remarks Creates and closes test runtime instances.
 */
async function mock() {
    // Use synthetic guests to test the transport without depending on compiled fixtures.
    const rt = new NexaRuntime({ maxInstances: 2 });
    await rt.initialize(mockModule());
    const app = {
        binary: Uint8Array.of(1),
        profile: 0x53
    };
    const a = await rt.createInstance(app), b = await rt.createInstance(app);
    await fail(/**
     * Attempts to exceed the configured instance limit.
     * @returns {Promise<unknown>} Instance creation expected to reject.
     */ () => rt.createInstance(app));
    const x = await a.invoke(1n), y = await a.invoke(1n), z = await b.invoke(1n);
    check(x.execution.value.value === 1n && y.execution.value.value === 2n && z.execution.value.value === 1n, 'worker isolation');
    await fail(/**
     * Invokes a synthetic export that intentionally traps.
     * @returns {Promise<unknown>} Invocation expected to reject.
     */ () => a.invoke(63n));
    check(a.closed && !b.closed && rt.instanceCount === 1, 'trap isolation');
    check((await b.invoke(1n)).execution.value.value === 2n, 'unaffected VM');
    rt.close();
    check(b.closed && rt.instanceCount === 0, 'runtime cleanup');
}

/**
 * Exercises real guest event handling, host requests, cancellation and release checks.
 * @returns {Promise<void>} Resolves after the integration checks; rejects on failure.
 * @remarks Loads real WASM and bytecode fixtures and changes runtime state.
 */
async function real() {
    const rt = new NexaRuntime();
    await rt.initialize('/assets/nexa.wasm');
    const binary = await bytes('/assets/event-arguments.nxb');
    const app = {
        binary,
        profile: 0x53
    };
    const opts = { uiEnabled: true, components };
    const a = await rt.createInstance(app, opts), b = await rt.createInstance(app, opts);
    await a.mount();
    await b.mount();
    const turn = await a.dispatch(a.generation, 3, CLICK);
    check(turn.patches.patches.some(/**
     * Identifies the first instance's expected count patch.
     * @param {Object} p - UI patch.
     * @returns {boolean} Whether the patch sets Count: 1.
     */ p => p.kind === 'set' && p.value.value === 'Count: 1'), 'real event args');
    const t = await b.dispatch(b.generation, 4, CLICK);
    check(t.patches.patches.some(/**
     * Identifies the independent second instance's expected count patch.
     * @param {Object} p - UI patch.
     * @returns {boolean} Whether the patch sets Count: 5.
     */ p => p.kind === 'set' && p.value.value === 'Count: 5'), 'real isolation');
    await a.unmount();
    await b.unmount();
    const d = await rt.createInstance({
        binary: await bytes('/assets/conditional-events.nxb'),
        profile: 0x53
    }, opts);
    const db = await d.mount();
    const login = db.patches.find(/**
     * Locates the initial event binding.
     * @param {Object} p - UI patch.
     * @returns {boolean} Whether it installs a listener.
     */ p => p.kind === 'listen').node;
    // Keep the previous generation to verify rejection of stale listener events.
    const old = d.generation;
    const changed = (await d.dispatch(old, login, CLICK)).patches;
    check(changed.patches.some(/**
     * Detects removal of the previous login listener.
     * @param {Object} p - UI patch.
     * @returns {boolean} Whether it unbinds the login node.
     */ p => p.kind === 'unlisten' && p.node === login) && changed.patches.some(/**
     * Detects installation of the replacement login listener.
     * @param {Object} p - UI patch.
     * @returns {boolean} Whether it binds the login node.
     */ p => p.kind === 'listen' && p.node === login) && !changed.patches.some(/**
     * Detects unwanted node replacement during listener switching.
     * @param {Object} p - UI patch.
     * @returns {boolean} Whether it creates or removes a node.
     */ p => p.kind === 'create' || p.kind === 'remove'), 'conditional listener retained');
    await fail(/**
     * Attempts to dispatch an event with an outdated generation.
     * @returns {Promise<unknown>} Dispatch expected to reject.
     */ () => d.dispatch(old, login, CLICK));
    await d.dispatch(d.generation, login, CLICK);
    await d.unmount();
    const c = await rt.createInstance({
        binary: await bytes('/assets/task-cancel.nxb'),
        profile: 0x53
    }, {
        uiEnabled: true,
        components,
        functions: {
            /**
             * Implements the fixture's integer doubling host function.
             * @param {Object} r - Host request containing an integer argument.
             * @returns {Object} Typed integer result.
             */
            'demo::Double': r => value('int', r.args[0].value * 2n)
        },
        /**
         * Allows all host requests in this trusted test fixture only.
         * @returns {boolean} Always true.
         */
        authorize: () => true
    });
    await c.mount();
    let r = (await c.dispatch(c.generation, 1, CLICK)).execution.request;
    const result = await c.handle(r);
    await fail(/**
     * Attempts to handle the same request twice.
     * @returns {Promise<unknown>} Handling expected to reject.
     */ () => c.handle(r));
    await c.suspend();
    await fail(/**
     * Attempts to reply while the guest is suspended.
     * @returns {Promise<unknown>} Response expected to reject.
     */ () => c.respond(r, result));
    await c.resume();
    const reply = await c.respond(r, result);
    check(reply.patches.patches.some(/**
     * Recognizes the successful host reply in the UI.
     * @param {Object} p - UI patch.
     * @returns {boolean} Whether it sets Result: 42.
     */ p => p.kind === 'set' && p.value.value === 'Result: 42'), 'real host reply');
    r = (await c.dispatch(c.generation, 1, CLICK)).execution.request;
    await c.dispatch(c.generation, 2, CLICK);
    check(c.requests.length === 0, 'guest cancels SDK request');
    await fail(/**
     * Attempts to reply to a request already cancelled by the guest.
     * @returns {Promise<unknown>} Response expected to reject.
     */ () => c.respond(r, value('int', 42n)));
    rt.close();
    await releaseChecks(components);
    await nsiChecks(components);
}
try {
    await (new URL(location.href).searchParams.has('real') ? real() : mock());
    await fetch('/result', {
        method: 'POST',
        body: 'PASS'
    });
}
catch (e) {
    await fetch('/result', {
        method: 'POST',
        body: 'FAIL ' + (e?.stack ?? e)
    });
}
