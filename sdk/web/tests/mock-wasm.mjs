import { ABI_FINGERPRINT } from '../dist/fingerprint.js';
// A tiny synthetic ABI transport fixture, NOT the NexaVM or a language test.
import { operations, ABI_VERSION_CODE } from '../dist/abi.js';
/**
 * Encodes an unsigned 32-bit number as LEB128 bytes.
 * @param {number} n - Unsigned value.
 * @returns {number[]} Encoded bytes.
 */
const leb = n => {
    const a = [];
    do {
        let b = n & 127;
        n >>>= 7;
        if (n)
            b |= 128;
        a.push(b);
    } while (n);
    return a;
};
/**
 * Encodes a vector of byte sequences with its element count.
 * @param {number[][]} a - Vector entries.
 * @returns {number[]} Flattened, length-prefixed vector.
 */
const vec = a => [...leb(a.length), ...a.flat()];
/**
 * Encodes a WASM section with its byte length.
 * @param {number} id - Section ID.
 * @param {number[]} b - Section payload.
 * @returns {number[]} Section bytes.
 */
const sec = (id, b) => [id, ...leb(b.length), ...b];
/**
 * Encodes a UTF-8 name with a byte-length prefix.
 * @param {string} s - Name.
 * @returns {number[]} Encoded name.
 */
const str = s => {
    const a = [...new TextEncoder().encode(s)];
    return [...leb(a.length), ...a];
};
const c =
    /**
     * Emits an i32.const instruction for fixture constants.
     * @param {number} n - Nonnegative fixture constant.
     * @returns {number[]} Instruction bytes.
     */
    n => [0x41, ...(n >= 64 && n < 128 ? [n | 128, 0] : leb(n))], get =
        /**
         * Emits global.get.
         * @param {number} i - Global index.
         * @returns {number[]} Instruction bytes.
         */
        i => [0x23, i], set =
        /**
         * Emits global.set.
         * @param {number} i - Global index.
         * @returns {number[]} Instruction bytes.
         */
        i => [0x24, i], local =
        /**
         * Emits local.get.
         * @param {number} i - Local index.
         * @returns {number[]} Instruction bytes.
         */
        i => [0x20, i], eq = 0x46, add = 0x6a;
/**
 * Emits an i32-valued if/else expression.
 * @param {number[]} cond - Condition instructions.
 * @param {number[]} yes - True branch.
 * @param {number[]} no - False branch.
 * @returns {number[]} Instruction bytes.
 */
const iff = (cond, yes, no) => [...cond, 0x04, 0x7f, ...yes, 0x05, ...no, 0x0b];
/**
 * Emits instructions to set the output length and return a success status.
 * @param {number} n - Output byte count.
 * @returns {number[]} Instruction bytes.
 */
const setSize = n => [...c(n), ...set(0), ...c(0)];
/**
 * Builds a synthetic WASM transport module for ABI and worker tests, not a NexaVM.
 * @param {string} fingerprint - Reported ABI fingerprint.
 * @param {string} contracts - Declarations the staged program reports (defaults to none).
 * @param {number} version - Reported ABI version code.
 * @returns {Uint8Array} WASM module bytes.
 */
export function mockModule(fingerprint = ABI_FINGERPRINT, version = ABI_VERSION_CODE, contracts = '') {
    const fingerprintByte = [...fingerprint].reduceRight(
        /**
         * Builds a nested byte selector for the fingerprint output.
         * @param {number[]} tail - Remaining selector instructions.
         * @param {string} ch - Current character.
         * @param {number} i - Character index.
         * @returns {number[]} Extended selector instructions.
         */
        (tail, ch, i) => iff([...local(0), ...c(i), eq], c(ch.charCodeAt(0)), tail), c(0));
    // Encode the synthetic ASCII contract metadata into the output byte selector.
    const contractByte = [...contracts].reduceRight(
        /** @returns {number[]} Nested selector for the current byte. */
        (tail, ch, i) => iff([...local(0), ...c(i), eq], c(ch.charCodeAt(0)), tail), c(0));
    const names = [...operations, 'nexa_reset', 'nexa_abi_version', 'nexa_input_size', 'nexa_input_byte', 'nexa_entropy_word', 'nexa_output_size', 'nexa_output_byte'];
    /**
     * Determines the synthetic export signature.
     * @param {string} n - Export name.
     * @returns {number} Number of i32 arguments.
     */
    const arity = n => ['nexa_input_byte', 'nexa_entropy_word'].includes(n) ? 2 : ['nexa_input_size', 'nexa_load_app_as', 'nexa_clock_advance', 'nexa_output_byte', 'nexa_link', 'nexa_set_host_capabilities'].includes(n) ? 1 : 0;
    /**
     * Builds a length-prefixed WASM function body for the requested ABI export.
     * @param {string} n - Export name.
     * @returns {number[]} Function body bytes; invocation code can deliberately trap at runtime.
     */
    const body = n => {
        let b;
        switch (n) {
            case 'nexa_abi_version':
                b = c(version);
                break;
            case 'nexa_abi_fingerprint':
                b = [...c(fingerprint.length), ...set(0), ...c(3), ...set(1), ...c(0)];
                break;
            case 'nexa_requirements':
                b = [...c(contracts.length), ...set(0), ...c(4), ...set(1), ...c(0)];
                break;
            case 'nexa_language':
                b = [...c(1), ...set(0), ...c(1), ...set(1), ...c(0)];
                break;
            case 'nexa_pending_requests':
                b = [...c(8), ...set(0), ...c(0), ...set(1), ...c(0)];
                break;
            case 'nexa_ui_take':
                b = [...c(16), ...set(0), ...c(0), ...set(1), ...c(0)];
                break;
            case 'nexa_entropy_word':
                b = c(0);
                break;
            case 'nexa_input_byte':
                // Retain the first input byte as the synthetic invocation selector.
                b = [...iff([...local(0), ...c(0), eq], [...local(1), ...set(3), ...c(0)], c(0))];
                break;
            case 'nexa_invoke':
                // Selector 63 traps; other invocations increment instance-local state.
                b = [...iff([...get(3), ...c(63), eq], [0x00], [...get(2), ...c(1), add, ...set(2), ...c(10), ...set(0), ...c(2), ...set(1), ...c(0)])];
                break;
            case 'nexa_output_size':
                b = get(0);
                break;
            case 'nexa_output_byte':
                b = iff([...get(1), ...c(4), eq], contractByte, iff([...get(1), ...c(3), eq], fingerprintByte, iff([...get(1), ...c(1), eq], c(0x53), iff([...get(1), ...c(2), eq], iff([...local(0), ...c(1), eq], c(1), iff([...local(0), ...c(2), eq], get(2), c(0))), c(0)))));
                break;
            default: b = setSize(0);
        }
        const code = [0, ...b, 0x0b];
        return [...leb(code.length), ...code];
    };
    // Signed LEB for profile 83: 0xd3 0x00, rather than one byte with sign bit set.
    const bytes = [
        0, 97, 115, 109, 1, 0, 0, 0, ...sec(1, vec([0, 1, 2].map(
            /**
             * Builds a WASM function type returning i32.
             * @param {number} n - Number of i32 parameters.
             * @returns {number[]} Function type bytes.
             */
            n => [0x60, ...vec(Array(n).fill([0x7f])), 1, 0x7f]))), ...sec(3, vec(names.map(
                /**
                 * Encodes the type index corresponding to an export arity.
                 * @param {string} n - Export name.
                 * @returns {number[]} LEB128 type index.
                 */
                n => leb(arity(n))))), ...sec(6, vec(Array(4).fill([0x7f, 1, 0x41, 0, 0x0b]))), ...sec(7, vec(names.map(
                    /**
                     * Builds a function export entry.
                     * @param {string} n - Export name.
                     * @param {number} i - Function index.
                     * @returns {number[]} Export entry bytes.
                     */
                    (n, i) => [...str(n), 0, ...leb(i)]))), ...sec(10, vec(names.map(body)))
    ];
    return Uint8Array.from(bytes);
}
