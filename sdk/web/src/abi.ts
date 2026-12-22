/**
 * Validates the WebAssembly ABI and mediates bounded calls between the host and VM.
 * @module
 */
import { ABI_FINGERPRINT } from './fingerprint.js';
import { check, MAX_INPUT, MAX_OUTPUT, readText } from './codec.js';

// File-like outputs use the actual u32 ABI length; other operations retain their guard.
export function outputLimit(op: string): number {
    return op === 'nexa_persist_snapshot' || op === 'nexa_requirements' ? 0xffffffff : MAX_OUTPUT;
}

/** Host/VM ABI version, encoded as major << 16 | minor << 8 | patch. */
export const ABI_VERSION = '1.0.0' as const;
/** Packed numeric ABI version used by WASM validation. */
export const ABI_VERSION_CODE = 0x00010000;
/** Operations callable through the worker ABI transport. */
export const operations = [
    'nexa_register_nsi',
    'nexa_resume_nsi',
    'nexa_reject_nsi',
    'nexa_nsi_subscriptions',
    'nexa_nsi_event_enqueue',
    'nexa_register_contract',
    'nexa_register_host_handlers',
    'nexa_disable_features',
    'nexa_set_arguments',
    'nexa_set_environment',
    'nexa_fs_configure',
    'nexa_network_configure',
    'nexa_fs_share_file',
    'nexa_load_app_as',
    'nexa_add_library',
    'nexa_link',
    'nexa_set_memory_limits',
    'nexa_set_shared_budgets',
    'nexa_set_host_capabilities',
    'nexa_language',
    'nexa_invoke',
    'nexa_resume',
    'nexa_reject',
    'nexa_ui_mount',
    'nexa_ui_unmount',
    'nexa_ui_take',
    'nexa_ui_dispatch',
    'nexa_ui_suspend',
    'nexa_ui_resume',
    'nexa_clock_advance',
    'nexa_event_enqueue',
    'nexa_poll',
    'nexa_pending_requests',
    'nexa_privacy_update',
    'nexa_privacy_get',
    'nexa_persist_snapshot',
    'nexa_persist_restore',
    'nexa_view_open',
    'nexa_view_close',
    'nexa_view_roots',
    'nexa_view_suspend',
    'nexa_view_resume',
    'nexa_task_cancel',
    'nexa_pending_origin',
    'nexa_abi_fingerprint',
    'nexa_requirements',
    'nexa_host_event'
] as const;
/** Name of an operation supported by the transport. */
export type Op = typeof operations[number];
/** Complete required function export set for a compatible guest module. */
export const requiredExports = [
    ...operations,
    'nexa_reset',
    'nexa_abi_version',
    'nexa_input_size',
    'nexa_input_byte',
    'nexa_entropy_word',
    'nexa_output_size',
    'nexa_output_byte'
] as const;
const withInput = new Set<Op>([
    'nexa_register_nsi', 'nexa_resume_nsi', 'nexa_reject_nsi', 'nexa_nsi_event_enqueue', 'nexa_host_event',
    'nexa_register_contract',
    'nexa_register_host_handlers',
    'nexa_disable_features',
    'nexa_set_arguments',
    'nexa_set_environment',
    'nexa_fs_configure',
    'nexa_network_configure',
    'nexa_fs_share_file',
    'nexa_load_app_as',
    'nexa_add_library',
    'nexa_set_memory_limits',
    'nexa_set_shared_budgets',
    'nexa_invoke',
    'nexa_resume',
    'nexa_reject',
    'nexa_ui_dispatch',
    'nexa_event_enqueue',
    'nexa_privacy_update',
    'nexa_persist_restore',
    'nexa_view_open',
    'nexa_view_close',
    'nexa_view_suspend',
    'nexa_view_resume',
    'nexa_task_cancel',
    'nexa_pending_origin'
]);

// Host-supplied entropy is never an application argument or a worker call.
const executionOps = new Set<Op>([
    'nexa_resume_nsi', 'nexa_reject_nsi', 'nexa_nsi_event_enqueue',
    'nexa_invoke', 'nexa_resume', 'nexa_reject', 'nexa_ui_mount', 'nexa_ui_unmount',
    'nexa_ui_dispatch', 'nexa_ui_suspend', 'nexa_ui_resume', 'nexa_clock_advance',
    'nexa_event_enqueue', 'nexa_poll', 'nexa_privacy_update', 'nexa_persist_restore',
    'nexa_view_open', 'nexa_view_close', 'nexa_view_suspend', 'nexa_view_resume',
    'nexa_task_cancel', 'nexa_link'
]);

/**
 * Returns the number of scalar arguments required by a WASM export.
 * @param n - Export name (string).
 * @returns Number of scalar arguments (number); defaults to zero.
 */
export const arity = (n: string) => ['nexa_input_byte', 'nexa_entropy_word'].includes(n) ? 2 : ['nexa_input_size', 'nexa_load_app_as', 'nexa_clock_advance', 'nexa_output_byte', 'nexa_link', 'nexa_set_host_capabilities'].includes(n) ? 1 : 0;
/** Request to execute one ABI operation with optional byte input and scalar arguments. */
export interface Call {
    /** ABI operation to invoke. */
    op: Op;
    /** Optional byte payload copied into the guest input buffer. */
    input?: Uint8Array;
    /** Scalar WebAssembly arguments in export signature order. */
    args?: number[];
}
/** Error reported by a guest ABI operation. */
export class VmError extends Error {
    /**
     * Constructs an error reported by a VM operation.
     * @param operation - Failing export name (string).
     * @param message - VM diagnostic text (string).
     */
    constructor(public readonly operation: string, message: string) {
        super(message);
        this.name = 'VmError';
    }
}

/**
 * Checks that the module exposes the complete import-free Nexa ABI.
 * @param m - Compiled WebAssembly module.
 * @throws Error if the module imports dependencies or lacks a required function export.
 */
export function validateModule(m: WebAssembly.Module) {
    // Reject imported capabilities so the module cannot acquire undeclared host functions.
    check(WebAssembly.Module.imports(m).length === 0, 'NexaVM must have no imports');
    const exports = new Map(WebAssembly.Module.exports(m).map(
        x => [x.name, x.kind]));
    for (const n of requiredExports)
        check(exports.get(n) === 'function', 'missing WASM export ' + n);
}
export class Abi {
    /**
     * Stores the validated instance export table.
     * @param exports - WebAssembly.Exports of the instantiated module.
     */
    private constructor(private readonly exports: WebAssembly.Exports) { }

    /**
     * Instantiates and verifies a VM before accepting host operations.
     * @param m - Compiled WebAssembly module.
     * @returns Promise<Abi> resolving to the initialized ABI wrapper.
     * @throws Rejects on instantiation failure, incompatible exports, ABI version or fingerprint, or a failed VM call.
     * @remarks Resets the newly instantiated VM before checking its source fingerprint.
     */
    static async create(m: WebAssembly.Module) {
        validateModule(m);
        const instance = await WebAssembly.instantiate(m, {}), a = new Abi(instance.exports);
        check(requiredExports.every(
            n => a.fn(n).length === arity(n)), 'WASM export arity mismatch');
        check(a.fn('nexa_abi_version')() === ABI_VERSION_CODE, `unsupported ABI version; expected ${ABI_VERSION}`);
        // Reset before fingerprint verification so the compatibility query runs in the initial VM state.
        a.fn('nexa_reset')();
        check(readText(a.call({ op: 'nexa_abi_fingerprint' })) === ABI_FINGERPRINT, 'NexaVM/SDK fingerprint mismatch; rebuild and deploy both together');
        return a;
    }

    /**
     * Retrieves an export as a numeric ABI function.
     * @param n - Export name (string).
     * @returns Function accepting numeric arguments and returning a number.
     */
    private fn(n: string) {
        return this.exports[n] as (...args: number[]) => number;
    }

    /**
     * Copies and validates the VM output buffer.
     * @returns Uint8Array containing the current output bytes.
     * @throws Error if the output exceeds the size limit or contains an invalid byte; WASM traps may propagate.
     */
    private output(max = MAX_OUTPUT) {
        // Interpret the ABI length as unsigned before enforcing the allocation limit.
        const n = this.fn('nexa_output_size')() >>> 0;
        check(n <= max, 'ABI output limit');
        const b = new Uint8Array(n), read = this.fn('nexa_output_byte');
        for (let i = 0; i < n; i++) {
            const x = read(i);
            check(Number.isInteger(x) && x >= 0 && x <= 255, 'ABI output byte');
            b[i] = x;
        }
        return b;
    }

    /**
     * Validates and executes one host-to-VM operation.
     * @param c - Call containing the operation, optional input bytes and scalar arguments.
     * @returns Uint8Array containing the operation output.
     * @throws VmError for a VM-reported failure; Error for invalid input, output or status. WASM traps may propagate.
     * @remarks Writes the VM input buffer when supplied and invokes the export, potentially mutating VM state.
     */
    call(c: Call) {
        check(operations.includes(c.op), 'unsupported ABI operation');
        check(withInput.has(c.op) === (c.input !== undefined), 'ABI input presence mismatch');
        check((c.args ?? []).length === arity(c.op) && (c.args ?? []).every(
            n => Number.isInteger(n) && n >= 0 && n <= 0xffffffff), 'ABI scalar arguments mismatch');
        // Stage input only for operations that accept it; reject invalid lengths before copying bytes.
        if (c.input !== undefined) {
            check(c.input instanceof Uint8Array, 'ABI input must be a byte array');
            const fileInput = c.op === 'nexa_load_app_as' || c.op === 'nexa_add_library' ||
                c.op === 'nexa_register_contract' || c.op === 'nexa_persist_restore';
            check(c.input.length <= (fileInput ? 0xffffffff : MAX_INPUT), 'ABI input limit');
            if (this.fn('nexa_input_size')(c.input.length) !== 0)
                throw new VmError('nexa_input_size', readText(this.output()));
            const write = this.fn('nexa_input_byte');
            for (let i = 0; i < c.input.length; i++)
                check(write(i, c.input[i]) === 0, 'ABI input byte rejected');
        }
        if (executionOps.has(c.op) && typeof globalThis.crypto?.getRandomValues === 'function') {
            // Supply a fresh pool after staging input. Never fall back to Math.random.
            const entropy = new Uint32Array(64);
            try {
                globalThis.crypto.getRandomValues(entropy);
                const word = this.fn('nexa_entropy_word');
                for (let i = 0; i < entropy.length; i++)
                    check(word(i, entropy[i]) === 0, 'entropy batch rejected');
            } finally {
                entropy.fill(0);
            }
        }
        const s = this.fn(c.op)(...(c.args ?? [])), out = this.output(outputLimit(c.op));
        // Distinguish a reported guest error from an invalid transport status.
        if (s === 1)
            throw new VmError(c.op, readText(out));
        check(s === 0, 'invalid ABI operation status');
        return out;
    }
}
