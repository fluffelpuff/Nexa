/** Capability-controlled NSI provider transport. Runs in the dedicated VM worker. */
import { check, readText, textBytes } from './codec.js';

export const NsiOp = { Manifest: 0, Call: 1, PollCall: 2, Cancel: 3, Subscribe: 4, Unsubscribe: 5, PollEvent: 6, Shutdown: 7 } as const;
export interface NsiCommand { provider: number; operation: number; token: bigint; row: string; input: Uint8Array }

/** Synchronous, worker-local system imports. None are enabled by default. */
export type NsiImport = 'clock_unix_ms' | 'random_u32';

export class NsiProvider {
    private constructor(private readonly exports: WebAssembly.Exports) {}
    static async create(module: WebAssembly.Module, allowed: readonly NsiImport[] = []) {
        check(Array.isArray(allowed) && allowed.every(name => name === 'clock_unix_ms' || name === 'random_u32'), 'unknown NSI import capability');
        const capabilities = new Set(allowed);
        const functions: WebAssembly.ModuleImports = Object.create(null);
        for (const entry of WebAssembly.Module.imports(module)) {
            check(entry.module === 'nexa_nsi' && entry.kind === 'function', 'forbidden NSI import');
            switch (entry.name) {
                case 'clock_unix_ms':
                    check(capabilities.has(entry.name), 'NSI import not granted: ' + entry.name);
                    functions[entry.name] = () => BigInt(Date.now());
                    break;
                case 'random_u32':
                    check(capabilities.has(entry.name), 'NSI import not granted: ' + entry.name);
                    check(typeof globalThis.crypto?.getRandomValues === 'function', 'NSI secure randomness unavailable');
                    functions[entry.name] = () => globalThis.crypto.getRandomValues(new Uint32Array(1))[0];
                    break;
                default: throw Error('unknown NSI import: ' + entry.name);
            }
        }
        const { exports } = await WebAssembly.instantiate(module, { nexa_nsi: functions });
        for (const [name, arity] of Object.entries({ nsi_input_size: 1, nsi_input_byte: 2, nexa_nsi_wasm_v1: 3, nsi_output_size: 0, nsi_output_byte: 1 }))
            check(typeof exports[name] === 'function' && exports[name].length === arity, 'missing or incompatible NSI export ' + name);
        check(exports.memory instanceof WebAssembly.Memory && exports.memory.buffer instanceof ArrayBuffer, 'NSI requires its own nonshared memory');
        return new NsiProvider(exports);
    }
    private fn(name: string, ...args: (number | bigint)[]): number {
        return (this.exports[name] as (...a: (number | bigint)[]) => number)(...args);
    }
    invoke(operation: number, token: bigint, row: string, input: Uint8Array): Uint8Array {
        const symbol = textBytes(row);
        check(symbol.length + input.length <= 0xffffffff, 'NSI input size');
        check(this.fn('nsi_input_size', symbol.length + input.length) === 0, 'NSI input allocation');
        let i = 0;
        for (const bytes of [symbol, input]) for (const b of bytes)
            check(this.fn('nsi_input_byte', i++, b) === 0, 'NSI input write');
        const status = this.fn('nexa_nsi_wasm_v1', operation, token, symbol.length);
        check(status === 0 || status === 1, 'NSI provider operation failed');
        const size = this.fn('nsi_output_size') >>> 0;
        check(status === 0 || size === 0, 'pending NSI output');
        const out = new Uint8Array(size + 1);
        out[0] = status;
        for (let j = 0; j < size; j++) {
            const b = this.fn('nsi_output_byte', j);
            check(Number.isInteger(b) && b >= 0 && b <= 255, 'NSI output byte');
            out[j + 1] = b;
        }
        return out;
    }
    /** SHUTDOWN must acknowledge completion without a payload. */
    shutdown(): void {
        const out = this.invoke(NsiOp.Shutdown, 0n, '', new Uint8Array());
        check(out.length === 1 && out[0] === 0, 'invalid NSI shutdown response');
    }
    manifest(): Uint8Array {
        const out = this.invoke(NsiOp.Manifest, 0n, '', new Uint8Array());
        check(out[0] === 0, 'pending NSI manifest');
        return out.slice(1);
    }
}

/** Pre-link provider collection. Each VM instantiates these modules independently. */
export class NsiModules {
    private modules: WebAssembly.Module[] = [];
    async load(source: string | URL | Uint8Array | WebAssembly.Module): Promise<void> {
        let module: WebAssembly.Module;
        if (source instanceof WebAssembly.Module) module = source;
        else if (source instanceof Uint8Array) module = await WebAssembly.compile(source.slice());
        else {
            const response = await fetch(source);
            check(response.ok, 'NSI module download failed');
            module = await WebAssembly.compile(await response.arrayBuffer());
        }
        this.modules.push(module);
    }
    snapshot(): readonly WebAssembly.Module[] { return this.modules.slice(); }
}

/** Provider definitions only. Authorization is supplied separately by the trusted host. */
export function manifestRows(bytes: Uint8Array): string[] {
    return readText(bytes).split('\n').map(s => s.trim()).filter(s => s && !s.startsWith('#')).map(row => {
        check(/^(nsi-function|nsi-event|host-event)\s/.test(row) && !row.includes('#'), 'invalid NSI manifest row');
        return row;
    });
}
