// Test-only adapter for the browser Worker global. The SDK has no Node runtime dependency.
import { parentPort } from 'node:worker_threads';
globalThis.self = {
    postMessage:
        /**
         * Forwards a browser-style worker message to the parent thread.
         * @param {*} v - Structured-cloneable payload.
         * @param {Array} transfer - Transfer list.
         * @returns {void}
         * @throws {Error} Invalid message or transfer list.
         */
        (v, transfer) => parentPort.postMessage(v, transfer)
};
await import('../dist/worker.js');
parentPort.on('message',
    /**
     * Delivers parent-thread messages to the SDK worker handler.
     * @param {*} data - Received payload.
     * @returns {void}
     */
    data => self.onmessage({ data }));
