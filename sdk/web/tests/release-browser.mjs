import { NexaRuntime, ABI_VERSION, ABI_VERSION_CODE, value } from '../dist/index.js';
import { component, CLICK, DISABLED } from './ids.mjs';
/**
 * Enforces a release-test assertion.
 * @param {boolean} condition - Assertion result.
 * @param {string} message - Failure description.
 * @returns {void}
 * @throws {Error} If the assertion fails.
 */
const check = (condition, message) => {
    if (!condition)
        throw Error(message);
};

/**
 * Requires an operation to fail with the specified diagnostic fragment.
 * @param {() => Promise<unknown>} action - Operation under test.
 * @param {string} expected - Required message substring.
 * @returns {Promise<void>} Resolves only after the expected failure; otherwise rejects.
 */
async function rejects(action, expected) {
    try {
        await action();
    }
    catch (error) {
        check(error.message.includes(expected), `Expected ${expected}, received ${error.message}`);
        return;
    }
    throw Error(`Expected failure containing ${expected}`);
}

/**
 * Loads a compiled fixture from the local asset endpoint.
 * @param {string} name - Fixture basename without extension.
 * @returns {Promise<Uint8Array>} Fixture bytes; rejects on missing assets or fetch errors.
 */
const binary = async (name) => {
    const response = await fetch(`/assets/${name}.nxb`);
    check(response.ok, `Missing ${name}`);
    return new Uint8Array(await response.arrayBuffer());
};
// A synchronous DOM host for the conditional-events fixture.
/**
 * Creates a minimal synchronous DOM adapter for release checks.
 * @returns {Object} Root element and binding, patch, click and disposal helpers.
 * @remarks Appends a test section to the document.
 */
function renderer() {
    const root = document.createElement('section');
    document.body.append(root);
    const nodes = new Map();
    const tags = new Map([[component('column'), 'div'], [component('text'), 'span'], [component('button'), 'button']]);
    let app, lastTurn;
    return {
        root,
        /**
         * Associates the DOM adapter with its runtime instance.
         * @param {Object} instance - Instance receiving DOM events.
         * @returns {void}
         * @remarks Replaces the captured instance reference.
         */
        bind(instance) {
            app = instance;
        },
        /**
         * Disposes of the renderer's DOM and node index.
         * @returns {void}
         * @remarks Removes the root from the document and clears the map.
         */
        dispose() {
            nodes.clear();
            root.remove();
        },
        /**
         * Applies a batch of supported UI operations to the test DOM.
         * @param {Object} batch - Patch batch including its generation.
         * @returns {void}
         * @throws {Error} On unsupported components, events or patch kinds.
         * @remarks Mutates the DOM, node index and captured generation.
         */
        apply(batch) {
            for (const patch of batch.patches) {
                const node = nodes.get(patch.node);
                switch (patch.kind) {
                    case 'create':
                        {
                            check(tags.has(patch.component), 'Unexpected component');
                            const element = document.createElement(tags.get(patch.component));
                            nodes.set(patch.node, element);
                            (patch.parent === null ? root : nodes.get(patch.parent)).append(element);
                            break;
                        }
                    case 'set':
                        if (patch.property === DISABLED)
                            node.disabled = patch.value.value;
                        else
                            node.textContent = patch.value.value;
                        break;
                    case 'listen':
                        check(patch.event === CLICK, 'Unexpected event');
                        node.onclick = /**
                         * Dispatches a click with the listener identity captured at registration.
                         * @returns {void}
                         * @remarks Updates the captured lastTurn promise.
                         */ () => {
                                lastTurn = app.dispatchRoute(patch.route);
                            };
                        break;
                    case 'unlisten':
                        node.onclick = null;
                        break;
                    case 'remove':
                        node.remove();
                        nodes.delete(patch.node);
                        break;
                    case 'clear':
                        nodes.clear();
                        root.replaceChildren();
                        break;
                    default:
                        throw Error(`Unexpected patch ${patch.kind}`);
                }
            }
        },
        /**
         * Clicks a fixture button and waits for its dispatched turn, if any.
         * @param {string} label - Exact button text.
         * @returns {Promise<HTMLElement>} The clicked node; rejects on missing buttons or dispatch failure.
         */
        async click(label) {
            const node = [...nodes.values()].find(/**
             * Matches a button by tag and exact text.
             * @param {HTMLElement} element - Candidate node.
             * @returns {boolean} Whether it is the requested button.
             */ element => element.tagName === 'BUTTON' && element.textContent === label);
            check(node, `Missing button ${label}`);
            lastTurn = undefined;
            node.click();
            if (lastTurn)
                await lastTurn;
            return node;
        },
    };
}

/**
 * Validates the published ABI and real guest release behavior.
 * @param {string[]} components - Names of the host components the renderer draws.
 * @returns {Promise<void>} Resolves on success; rejects on assertion or runtime failure.
 * @remarks Creates guests and a DOM host; closes the runtime and renderer in finally after entering the test block.
 */
export async function releaseChecks(components) {
    check(ABI_VERSION === '1.0.0' && ABI_VERSION_CODE === 0x10000, 'Published ABI version');
    const rt = new NexaRuntime();
    await rt.initialize('/assets/nexa.wasm');
    const host = renderer();
    try {
        const conditional = await rt.createInstance({
            binary: await binary('conditional-events'),
            profile: 0x53
        }, {
            uiEnabled: true,
            components,
            /**
             * Forwards runtime patch batches to the DOM adapter.
             * @param {Object} batch - UI patch batch.
             * @returns {void}
             * @remarks Updates the test DOM.
             */
            onPatches: batch => host.apply(batch),
            /**
             * Removes the renderer when its instance closes.
             * @returns {void}
             */
            onClosed: () => host.dispose(),
        });
        host.bind(conditional);
        const mounted = await conditional.mount();
        const login = mounted.patches.find(/**
         * Finds the initial conditional listener.
         * @param {Object} patch - UI patch.
         * @returns {boolean} Whether it binds an event.
         */ patch => patch.kind === 'listen').node;
        const originalRoute = mounted.patches.find(p => p.kind === 'listen').route;
        const generation = conditional.generation;
        await conditional.enqueue(generation, login, CLICK);
        const element = await host.click('Log in');
        check(element.textContent === 'Log out', 'Conditional listener updates label');
        check((await conditional.poll()).execution.kind === 'idle', 'Stale queued click discarded');
        await rejects(/**
         * Attempts to dispatch an obsolete generation.
         * @returns {Promise<unknown>} Dispatch expected to reject.
         */ () => conditional.dispatch(generation, login, CLICK), 'stale event');
        await rejects(() => conditional.dispatchRoute(originalRoute), 'stale or foreign event route');
        check(await host.click('Log out') === element, 'Listener switch preserves DOM node');
        await host.click('+5');
        check(host.root.textContent.includes('Count: 0'), 'Inactive listener has no effect');
        await host.click('Toggle permission');
        await host.click('+5');
        check(host.root.textContent.includes('Count: 5'), 'Enabled listener receives explicit argument');
        await host.click('Toggle permission');
        await host.click('+5');
        check(host.root.textContent.includes('Count: 5'), 'Removed DOM listener stays inactive');
        conditional.close();
        check(!host.root.isConnected, 'Closed renderer cleaned up');
        const dashboard = await rt.createInstance({
            binary: await binary('dashboard'),
            profile: 0x53
        }, { uiEnabled: true, components });
        const initial = await dashboard.mount();
        const save = initial.patches.find(/**
         * Locates the dashboard Save control's text patch.
         * @param {Object} patch - UI patch.
         * @returns {boolean} Whether it sets Save.
         */ patch => patch.kind === 'set' && patch.value.value === 'Save').node;
        await dashboard.dispatch(dashboard.generation, save, CLICK);
        const snapshot = await dashboard.snapshot();
        await rejects(/**
         * Attempts to restore persistent state while mounted.
         * @returns {Promise<unknown>} Restore expected to reject.
         */ () => dashboard.restore(snapshot), 'unmounted idle');
        await dashboard.unmount();
        await dashboard.restore(snapshot);
        const restored = await dashboard.mount();
        check(restored.patches.some(/**
         * Recognizes the restored persistent value.
         * @param {Object} patch - UI patch.
         * @returns {boolean} Whether it sets Saved: 11.
         */ patch => patch.kind === 'set' && patch.value.value === 'Saved: 11'), 'Snapshot restores persistent state');
        dashboard.close();
        const app = {
            binary: await binary('task-cancel'),
            profile: 0x53
        };
        let calls = 0;
        const instance = await rt.createInstance(app, {
            uiEnabled: true,
            components,
            /**
             * Permits requests for the trusted host-service fixture.
             * @returns {boolean} Always true.
             */
            authorize: () => true,
            functions: { 'demo::Double': /**
             * Counts calls and doubles the requested integer to test result reuse.
             * @param {Object} request - Host request with an integer argument.
             * @returns {Object} Typed integer result.
             * @remarks Increments the captured call counter.
             */ request => {
                    calls++;
                    return value('int', request.args[0].value * 2n);
                } },
        });
        await instance.mount();
        let request = (await instance.dispatch(instance.generation, 1, CLICK)).execution.request;
        await instance.suspend();
        await rejects(/**
         * Attempts service while the instance is suspended.
         * @returns {Promise<unknown>} Service expected to reject.
         */ () => instance.service(request), 'suspended');
        await instance.resume();
        const reply = await instance.service(request);
        check(calls === 1 && reply.patches.patches.some(/**
         * Matches the expected host reply patch.
         * @param {Object} patch - UI patch.
         * @returns {boolean} Whether it sets Result: 42.
         */ patch => patch.kind === 'set' && patch.value.value === 'Result: 42'), 'Service retry reuses one host result');
        instance.close();
        let signal;
        let started;
        const handlerStarted = new Promise(/**
         * Captures a resolver to signal that the cancellable handler has started.
         * @param {() => void} resolve - Promise resolver.
         * @returns {void}
         * @remarks Assigns the captured started callback.
         */ resolve => {
                started = resolve;
            });
        const cancellable = await rt.createInstance(app, {
            uiEnabled: true,
            components,
            /**
             * Permits requests for the trusted cancellation fixture.
             * @returns {boolean} Always true.
             */
            authorize: () => true,
            functions: { 'demo::Double': /**
             * Starts host work that settles only when cancelled.
             * @param {Object} _request - Unused host request.
             * @param {AbortSignal} abortSignal - Cancellation notification.
             * @returns {Promise<never>} Rejects with the abort reason.
             * @remarks Stores the signal and notifies the waiting test.
             */ (_request, abortSignal) => {
                    signal = abortSignal;
                    started();
                    return new Promise(/**
                         * Registers a one-shot abort listener for the pending host operation.
                         * @param {Function} _resolve - Unused fulfillment callback.
                         * @param {Function} reject - Promise rejection callback.
                         * @returns {void}
                         * @remarks Attaches a listener to the captured signal.
                         */ (_resolve, reject) => signal.addEventListener('abort', /**
                         * Rejects the pending operation with the signal's reason.
                         * @returns {void}
                         */ () => reject(signal.reason), { once: true }));
                } },
        });
        await cancellable.mount();
        request = (await cancellable.dispatch(cancellable.generation, 1, CLICK)).execution.request;
        const cancelled = rejects(/**
         * Services a request expected to end through guest cancellation.
         * @returns {Promise<unknown>} Service expected to reject.
         */ () => cancellable.service(request), 'VM request ended');
        // Wait for the host handler to register its abort listener before cancelling the guest request.
        await handlerStarted;
        await cancellable.dispatch(cancellable.generation, 2, CLICK);
        await cancelled;
        check(signal.aborted && cancellable.requests.length === 0, 'Guest cancellation aborts host work');
        cancellable.close();
        const timed = await rt.createInstance(app, {
            uiEnabled: true,
            components,
            /**
             * Permits requests for the trusted timeout fixture.
             * @returns {boolean} Always true.
             */
            authorize: () => true,
            hostTimeoutMs: 100,
            functions: { 'demo::Double': /**
             * Simulates a host handler that never settles.
             * @returns {Promise<never>} Permanently pending promise.
             */ () => new Promise(/**
             * Intentionally leaves the timeout fixture promise unresolved.
             * @returns {void}
             */ () => {
                }) },
        });
        await timed.mount();
        request = (await timed.dispatch(timed.generation, 1, CLICK)).execution.request;
        await rejects(/**
         * Services a request whose host handler must time out.
         * @returns {Promise<unknown>} Service expected to reject.
         */ () => timed.service(request), 'host handler timeout');
        check(timed.requests.length === 0 && !timed.closed, 'Timed-out host request rejected and VM remains usable');
        timed.close();
        check(rt.instanceCount === 0, 'All workers released');
    }
    finally {
        rt.close();
        host.dispose();
    }
}
