// Full integration: compiler-generated NXBF, packaged SDK, real browser worker,
// Rust WASM guest and an independently compiled WASM NSI provider.
import { NexaRuntime, NsiModules, value } from '../dist/index.js';
import { CLICK } from './ids.mjs';

const check = (condition, message) => { if (!condition) throw Error(message); };
async function asset(name) {
    const response = await fetch('/assets/' + name);
    check(response.ok, 'Missing NSI fixture: ' + name);
    return response;
}
const bytes = async name => new Uint8Array(await (await asset(name)).arrayBuffer());
async function exportsOf(name) {
    const rows = (await (await asset(name + '.exports')).text()).trim().split(/\r?\n/);
    return new Map(rows.map(row => {
        const [id, symbol] = row.split(/\s+/);
        return [symbol, BigInt(id)];
    }));
}
async function rejects(action, fragment) {
    try { await action(); }
    catch (error) {
        check(String(error.message).includes(fragment), `Expected ${fragment}, received ${error.message}`);
        return;
    }
    throw Error('Expected rejection: ' + fragment);
}
const echo = '0x0001 0x0002 Echo 1.0 sync int int';
const later = '0x0001 0x0002 Later 1.0 async int int';
const grants = [
    'grant-nsi-function @app ' + echo,
    'grant-nsi-function @app ' + later,
    'grant-nsi-event @app 0x0001 0x0002 Ready 1.0 int'
];
const libraryGrants = ['grant-nsi-function system_test ' + echo, 'grant-nsi-function system_test ' + later];

export async function nsiChecks(components) {
    const rt = new NexaRuntime({ maxInstances: 8 });
    try {
        await rt.initialize('/assets/nexa.wasm');
        const modules = new NsiModules();
        await modules.load(new URL('/assets/nsi-provider.wasm', location.href));
        const nsiModules = modules.snapshot();
        const options = { nsiModules, nsiImports: [['clock_unix_ms', 'random_u32']], nsiGrants: [...grants, ...libraryGrants], events: ['demo::Ready'] };
        const app = { binary: await bytes('nsi-app.nxb'), profile: 0x2b,
            libraries: [{ path: 'system_test', binary: await bytes('nsi-lib.nxdynlb') }] };
        const ids = await exportsOf('nsi-app');
        const invoke = async (vm, name, args = []) => {
            check(ids.has(name), 'Missing NSI export: ' + name);
            return (await vm.invoke(ids.get(name), args)).execution;
        };
        const expectInt = async (vm, name, expected, args = []) => {
            const result = await invoke(vm, name, args);
            check(result.kind === 'completed' && result.value?.type === 'int' && result.value.value === expected,
                `Unexpected ${name} result (expected ${expected})`);
        };

        // The application grants must not authorize instructions owned by a library.
        const denied = await rt.createInstance(app, { ...options, nsiGrants: grants });
        try {
            await rejects(() => invoke(denied, 'Sync', [value('int', 42n)]), 'NSI function not granted to module');
        } finally { denied.close(); }
        await rejects(() => rt.createInstance(app, { ...options, nsiImports: [[]] }), 'not granted');
        await rejects(() => rt.createInstance(app, { ...options, nsiModules: [nsiModules[0], nsiModules[0]],
            nsiImports: [options.nsiImports[0], options.nsiImports[0]] }), 'duplicate NSI provider');

        const a = await rt.createInstance(app, options), b = await rt.createInstance(app, options);
        await expectInt(a, 'Sync', 42n, [value('int', 42n)]);
        // Both workers use the same compiled module, but each must retain its own pending result.
        await Promise.all([
            expectInt(a, 'Async', 17n, [value('int', 17n)]),
            expectInt(b, 'Async', 29n, [value('int', 29n)])
        ]);
        await expectInt(a, 'Current', 0n);
        await expectInt(b, 'Current', 0n);
        await invoke(a, 'Ephemeral');
        await a.pump();
        await expectInt(a, 'Current', 0n);
        await invoke(a, 'ListenNSI');
        await a.pump();
        await expectInt(a, 'Current', 42n);
        await expectInt(b, 'Current', 0n);
        await invoke(b, 'ListenHost');
        await b.pump();
        await expectInt(b, 'Current', 43n);
        await a.pump(); await b.pump();
        await expectInt(a, 'Current', 42n);
        await expectInt(b, 'Current', 43n);
        a.close(); b.close();

        const assembly = { binary: await bytes('nsi-assembly.nxb'), profile: 0x2b };
        const asmIds = await exportsOf('nsi-assembly');
        const asm = await rt.createInstance(assembly, { ...options, nsiGrants: grants });
        const result = (await asm.invoke(asmIds.get('Evaluate'))).execution;
        check(result.kind === 'completed' && result.value?.type === 'int' && result.value.value === 42n, 'Assembly NSI result');
        asm.close();

        // Exercise the same provider through an NX# UI callback (not NDI in WASM).
        const patches = [];
        const ui = await rt.createInstance({ binary: await bytes('nsi-ui.nxb'), profile: 0x53 },
            { ...options, nsiGrants: grants, uiEnabled: true, components, onPatches: batch => patches.push(...batch.patches) });
        const mounted = await ui.mount();
        const listener = mounted.patches.find(p => p.kind === 'listen');
        check(listener, 'Missing NSI UI listener');
        await ui.dispatch(ui.generation, listener.node, CLICK);
        check(patches.some(p => p.kind === 'set' && p.value.value === 'after'), 'NSI UI result');
        await ui.unmount();
        ui.close();
    } finally { rt.close(); }
}
