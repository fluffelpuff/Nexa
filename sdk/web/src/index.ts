/**
 * Public browser SDK: runtime ownership, worker isolation and explicit host-call orchestration.
 */
import { ABI_FINGERPRINT } from './fingerprint.js';
export { ABI_FINGERPRINT } from './fingerprint.js';
import { type Call, VmError, validateModule, outputLimit } from './abi.js';
import { Reader, Writer, check, integer, encodeValues, decodeValues, textBytes, readText, type Value } from './codec.js';
import { Registry, path, parseRequirements, bindHost, type ComponentContract, type HostHandler, declarationKey, type HostBindings, type Request } from './registry.js';
import { PatchState, allocateVmInstanceId, decodeBatch, decodeExecution, nsiRow, type NsiRequest, type HostBatch, type ComponentIdentity, type EventRoute, type Execution } from './protocol.js';
import { ComponentReferences } from './references.js';
import { isFsRequest, fsRequest, fsResult, providerMask, mountPath, requestToken, callProvider, type FsMode, type FileSystemProvider } from './filesystem.js';
export type { FsMode, FileSystemProvider, FileInfo } from './filesystem.js';
import { isNetworkRequest, networkRequest, networkResult, networkProtocol, networkOperations, permissionTarget, callNetworkProvider, browserFetchProvider, isTcpConnect, tcpToken, isUdpConnect, udpToken, isTlsConnect, tlsToken, isWebsocketConnect, websocketToken, isSshConnect, sshToken, sshParent, isWebRtcConnect, webrtcToken, webrtcParent, browserWebSocketProvider, type NetworkMode, type NetworkProvider, type NetworkProtocol } from './network.js';
export type { NetworkMode, NetworkProvider, NetworkProtocol, NetworkContext, HttpHeaders, HttpResponse } from './network.js';
import { browserWebRtcProvider } from "./network_webrtc.js";
export { browserWebRtcProvider, type WebRtcProvider } from "./network_webrtc.js";
import { NsiModules, NsiOp, manifestRows, type NsiCommand, type NsiImport } from './nsi.js';
export { NsiModules, type NsiImport };
export type { NsiRequest } from './protocol.js';
export { value, encodeValues, canonicalType, type Value, type ValueData } from './codec.js';
export { Registry, type Contracts, type ComponentContract, type FunctionContract, type LibraryGrant, type HostBindings, type HostHandler, type Request } from './registry.js';
export { type Patch, type Batch, type HostPatch, type HostBatch, type ComponentIdentity, type EventRoute, type Execution } from './protocol.js';
export { ComponentReferences } from './references.js';
export { ABI_VERSION, ABI_VERSION_CODE, VmError } from './abi.js';

const TEXT_PRINT = 28343590107579198145625923156207351889n;
const TEXT_PRINT_LINE = 21709676885383240568588225126721547355n;
const TEXT_READ_LINE = 272678519915590734788505571834558122596n;
const TEXT_READ_CHAR = 59361212638388068260345481077793501073n;
const TEXT_READ_KEY = 88801597234683175714967107531206465571n;
const isTextRequest = (id: bigint) => id === TEXT_PRINT || id === TEXT_PRINT_LINE || id === TEXT_READ_LINE || id === TEXT_READ_CHAR || id === TEXT_READ_KEY;

export type DestructionReason = 'remove' | 'clear' | 'close';
/**
 * A compiled library binary and, optionally, its trusted logical module path.
 */
export interface Library {
    /** Canonical module identity of the supplied NXBF library. Without it the identity the library declares is used; with it, the guest checks that both agree. */
    path?: string;
    /** Encoded NXBF bytes supplied by the trusted caller. */
    binary: Uint8Array;
}
/**
 * Host-supplied policies, contracts, resource limits and renderer callbacks.
 */
export interface InstanceOptions extends HostBindings {
    /** Default true. Disable to reject guest text input calls. */
    textInputEnabled?: boolean;
    /** Default true. Disable to reject guest text output calls. */
    textOutputEnabled?: boolean;
    /** Default false. Set true only when the host UI renderer is ready. */
    uiEnabled?: boolean;
    /** Default false. Set only after verifying source metadata for the app and every linked library. */
    trustedSourceMetadata?: boolean;
    /** Optional text input provider. Defaults to browser prompt; null cancels input. */
    readText?: (signal: AbortSignal) => string | null | Promise<string | null>;
    /** Optional single-character input provider; null cancels input. */
    readChar?: (signal: AbortSignal) => string | null | Promise<string | null>;
    /** Optional single-character input provider without echo; null cancels input. */
    readKey?: (signal: AbortSignal) => string | null | Promise<string | null>;

    /** Trusted NSI modules selected before linking; each instance gets fresh provider state. */
    nsiModules?: readonly WebAssembly.Module[];
    /** Explicit worker-local system capabilities per nsiModules index; default none. */
    nsiImports?: readonly (readonly NsiImport[])[];
    /** Explicit launch authorization, using the native grant-nsi-function/event or grant-host-event contract grammar. */
    nsiGrants?: readonly string[];
    /** Receives validated UI changes for the trusted renderer. */
    onPatches?: (batch: HostBatch) => void;
    /** Optional synchronous notifications after the renderer accepts a validated batch. */
    onComponentCreated?: (identity: ComponentIdentity) => void;
    onComponentUpdated?: (identity: ComponentIdentity, propertyId: bigint, value: Value) => void;
    /** Also runs for outstanding identities on terminal closure, including partial renderer failures. */
    onComponentDestroyed?: (identity: ComponentIdentity, reason: DestructionReason) => void;
    /** Receives the terminal reason after component cleanup (including explicit closure). */
    onClosed?: (reason: Error) => void;
    /** Instruction fuel available to a newly started guest task. */
    fuel?: number;
    /** Optional VM-wide lifetime instruction allowance; omitted means unlimited. */
    sharedFuel?: bigint | number;
    /** Optional host-only logical byte budgets. Omitted entries use VM defaults. */
    memory?: Readonly<{
        /** Logical bytes for module and component state. */
        state?: number;
        /** Logical bytes for one executing task. */
        task?: number;
        /** Aggregate logical bytes for the VM, including retained tasks and snapshots. */
        shared?: bigint | number;
        /** Logical bytes for reading and linking the program and its libraries. */
        load?: bigint | number;
    }>;
    /** Initial irreversible VM feature restrictions, applied before guest execution. */
    disabledFeatures?: readonly string[];
    /** Arguments the program reads with the package `args`, from index 1 on. **/
    args?: readonly string[];
    /** Variables the program reads with the package `env`. It sees nothing else of the host. **/
    env?: Readonly<Record<string, string>>;
    /** Host-call timeout in milliseconds. */
    hostTimeoutMs?: number;
    /** Optional trusted authorization policy evaluated before dispatching a host request. */
    authorize?: (request: Request) => boolean | Promise<boolean>;
}
/** Encodes strings as the guest reads them: a `u64` byte length before each. **/
function stringList(values: readonly string[]): Uint8Array {
    const parts = values.map(textBytes);
    const out = new Uint8Array(parts.reduce((size, part) => size + 8 + part.length, 0));
    const view = new DataView(out.buffer);
    let at = 0;
    for (const part of parts) {
        view.setBigUint64(at, BigInt(part.length), true);
        out.set(part, at + 8);
        at += 8 + part.length;
    }
    return out;
}

/**
 * Reads the `nexavm.wasm` that packaging embedded in this SDK, so that an application needs no
 * file for it. The module is only loaded when no other source is given.
 **/
async function embeddedWasm(): Promise<Uint8Array> {
    const { WASM_BASE64 } = await import('./embedded-wasm.js');
    check(WASM_BASE64.length > 0, 'this build of @nexa/web has no embedded nexavm.wasm; pass the wasm option');
    const text = atob(WASM_BASE64), bytes = new Uint8Array(text.length);
    for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);
    return bytes;
}

/** Address of the worker built from the modules that packaging embedded in this SDK. **/
let embeddedWorkerUrl: string | undefined;
let embeddedWorkerLoading: Promise<void> | undefined;

/**
 * Turns the embedded worker modules into blob URLs, the dependencies first, with their
 * imports pointing at those URLs. Without embedded modules the worker file next to this
 * file is used instead.
 **/
function loadEmbeddedWorker(): Promise<void> {
    embeddedWorkerLoading ??= (async () => {
        const { WORKER_MODULES } = await import('./embedded-worker.js');
        const urls = new Map<string, string>();
        for (const [name, source] of WORKER_MODULES) {
            const text = source.replace(/(\bfrom\s*)'\.\/([a-z_]+\.js)'/g, (_whole, from: string, dependency: string) => {
                const url = urls.get(dependency);
                check(url, 'embedded worker module order');
                return `${from}'${url}'`;
            });
            const url = URL.createObjectURL(new Blob([text], { type: 'text/javascript' }));
            urls.set(name, url);
            embeddedWorkerUrl = url;
        }
    })();
    return embeddedWorkerLoading;
}

/**
 * Process-level worker factory and bounds for concurrent guest instances.
 */
export interface RuntimeOptions {
    /** Maximum concurrently owned guest instances. */
    maxInstances?: number;
    /** Worker command watchdog timeout in milliseconds. */
    commandTimeoutMs?: number;
    /** Total timeout for downloading WASM, including the response body. */
    downloadTimeoutMs?: number;
    /** Creates an isolated worker for runtime execution. */
    workerFactory?: () => Worker;
}
/**
 * Application binary, explicitly trusted execution profile and linked libraries.
 */
export interface App {
    /** Encoded NXBF bytes supplied by the trusted caller. */
    binary: Uint8Array;
    /** Expected execution profile: 0x53 with .ui, 0x2b without .ui. Not a source language marker. */
    profile: 0x53 | 0x2b;
    /** Explicitly supplied dynamic libraries, including transitive dependencies; no automatic search. */
    libraries?: readonly Library[];
    /** Name of the program, for example `Demo.nxb`; it reads `web://Demo.nxb` as argument 0. **/
    name?: string;
}
/**
 * Host privacy observations; 0 means unknown, 1 means no and 2 means yes.
 */
export interface Privacy {
    provider: boolean;
    focused: 0 | 1 | 2;
    visible: 0 | 1 | 2;
    screenLocked: 0 | 1 | 2;
}
/**
 * A guest view handle paired with its current UI root node.
 */
export interface Root {
    handle: bigint;
    node: number;
}
/**
 * Instance-local request identity, cancellation signal and optional prepared reply.
 */
interface Pending {
    request: Request;
    controller: AbortController;
    started: boolean;
    reply?: {
        value: Value | undefined;
    };
}
/**
 * Copy typed values through the wire codec so queued operations cannot observe caller mutations.
 * @param {readonly Value[]} values - Values to snapshot.
 * @returns {Value[]} Independently decoded values.
 * @throws If a value violates wire constraints.
 */
const snapshotValues = (values: readonly Value[]) => decodeValues(new Reader(encodeValues(values)));
/**
 * Validate an integer against an inclusive range.
 * @param {number} n - Candidate integer.
 * @param {number} min - Inclusive lower bound.
 * @param {number} max - Inclusive upper bound.
 * @throws If the candidate is outside the range or is not an integer.
 */
function limit(n: number, min: number, max: number) {
    integer(n, max);
    check(n >= min, 'limit too small');
    return n;
}
/**
 * Encode a sequence or view handle as an eight-byte little-endian value.
 * @param {bigint} n - Unsigned sequence or handle.
 * @throws If the value cannot fit the wire representation.
 */
const seq = (n: bigint) => new Writer().uint(n, 8).finish();
/**
 * Validate the size and representation of a guest binary.
 * @param {Uint8Array} b - Candidate binary.
 * @returns {Uint8Array} Original validated buffer.
 * @throws If the buffer is empty, oversized or not a byte array.
 */
const binary = (b: Uint8Array) => {
    check(b instanceof Uint8Array && b.length > 0 && b.length <= 0xffffffff, 'invalid binary size');
    return b;
};
// Even a forbidden asynchronous callback must have its rejection observed.
function invokeSync(callback: () => unknown): void {
    const result = callback();
    if (result && typeof (result as PromiseLike<unknown>).then === 'function') {
        void Promise.resolve(result).catch(() => {});
        throw Error('renderer must apply synchronously');
    }
}

/**
 * Single-flight worker transport with terminal failure handling.
 */
class WorkerChannel {
    private next = 0;
    private current?: {
        id: number;
        outputLimits: number[];
        resolve: (v: Uint8Array[]) => void;
        reject: (e: Error) => void;
        timer: ReturnType<typeof setTimeout>;
    };
    private closed = false;
    private hasProviders = false;
    /**
     * Install the worker response handlers and bind the command watchdog configuration.
     * @param {Worker} worker - Dedicated module worker.
     * @param {number} timeout - Command timeout in milliseconds.
     * @param {(reason: Error) => void} closedCallback - Application cleanup callback.
     * @param {() => void} terminatedCallback - Release the runtime worker slot.
     */
    constructor(private worker: Worker, private timeout: number, private closedCallback: (reason: Error) => void, private terminatedCallback: () => void) {
        worker.onmessage =
            // Correlate replies before accepting any guest output.
            e => {
                const p = this.current;
                if (!p || e.data?.id !== p.id) {
                    this.close(Error('unexpected worker response'));
                    return;
                }
                const r = e.data;
                if (r.fingerprint !== ABI_FINGERPRINT) {
                    this.close(Error('Nexa SDK/worker fingerprint mismatch; deploy matching assets'));
                    return;
                }
                if (r.fatal) {
                    this.close(Error(r.error));
                    return;
                }
                // A malformed reply leaves guest state uncertain. Do not reuse the worker.
                if (r.error !== undefined) {
                    if (typeof r.error !== 'string' || (r.operation !== undefined && typeof r.operation !== 'string')) {
                        this.close(Error('invalid worker reply'));
                        return;
                    }
                } else if (!Array.isArray(r.outputs) || r.outputs.length !== p.outputLimits.length ||
                    !Array.from(r.outputs).every((x: unknown, i) => x instanceof Uint8Array && x.length <= p.outputLimits[i])) {
                    this.close(Error('invalid worker reply'));
                    return;
                }
                clearTimeout(p.timer);
                this.current = undefined;
                if (r.error !== undefined)
                    p.reject(new VmError(r.operation ?? 'worker', r.error));
                else
                    p.resolve(r.outputs);
            };
        worker.onerror =
            e => {
                e.preventDefault();
                this.close(Error(e.message || 'Nexa worker error'));
            };
        worker.onmessageerror =
            () => this.close(Error('Nexa worker message error'));
    }
    /**
     * Send one module initialization or ABI command batch and await its reply.
     * @param {{module: WebAssembly.Module} | {calls: Call[]}} message - Worker command payload.
     * @returns {Promise<Uint8Array[]>} Ordered response buffers.
     * @throws If unavailable; rejects on VM or transport failure.
     * Starts a watchdog and records the single outstanding command.
     */
    send(message: {
        module: WebAssembly.Module;
    } | {
        calls: Call[];
    } | { nsiModule: WebAssembly.Module; nsiImports?: readonly NsiImport[] } | { nsiCommand: NsiCommand }): Promise<Uint8Array[]> {
        check(!this.closed && !this.current, 'worker unavailable');
        const id = ++this.next;
        if ('nsiModule' in message) this.hasProviders = true;
        return new Promise(
            (resolve, reject) => {
                const timer = setTimeout(
                    // A timeout leaves the guest state uncertain.
                    () => this.close(Error('Nexa worker watchdog timeout')), this.timeout);
                this.current = { id, outputLimits: 'calls' in message ? message.calls.map(c => outputLimit(c.op)) : 'module' in message ? [] : [0xffffffff], resolve, reject, timer };
                try {
                    this.worker.postMessage({ id, fingerprint: ABI_FINGERPRINT, ...message });
                }
                catch (e) {
                    this.close(e instanceof Error ? e : Error(String(e)));
                }
            });
    }
    /**
     * Close the application immediately. For an explicit close, give initialized
     * providers a bounded opportunity to release resources before termination.
     * Fatal transport errors still terminate immediately.
     */
    close(reason: Error, graceful = false) {
        if (this.closed)
            return;
        this.closed = true;
        const p = this.current;
        this.current = undefined;
        if (p) clearTimeout(p.timer);
        if (graceful && this.hasProviders) {
            this.shutdownProviders(p?.id);
        } else {
            try {
                this.worker.terminate();
            } catch (error) {
                reason = new AggregateError([reason, error], 'worker termination failed');
            } finally { this.terminatedCallback(); }
        }
        if (p) p.reject(reason);
        this.closedCallback(reason);
    }
    /** Drain the one in-flight command, then send one terminal worker command. */
    private shutdownProviders(inFlight?: number) {
        let finished = false;
        const shutdownId = ++this.next;
        const finish = () => {
            if (finished) return;
            finished = true;
            clearTimeout(timer);
            this.worker.onmessage = null;
            this.worker.onerror = null;
            this.worker.onmessageerror = null;
            try { this.worker.terminate(); } catch { /* The application is already closed. */ }
            finally { this.terminatedCallback(); }
        };
        // Bound both the drain and provider shutdown by the existing watchdog.
        const timer = setTimeout(finish, this.timeout);
        const sendShutdown = () => {
            try { this.worker.postMessage({ id: shutdownId, fingerprint: ABI_FINGERPRINT, nsiShutdown: true }); }
            catch { finish(); }
        };
        this.worker.onmessage = ({ data }) => {
            if (finished) return;
            if (data?.fingerprint !== ABI_FINGERPRINT) { finish(); return; }
            if (inFlight !== undefined && data.id === inFlight) {
                inFlight = undefined;
                sendShutdown();
            } else {
                // A shutdown response (success or failure), or an unexpected
                // message, is terminal. No further VM work may be issued.
                finish();
            }
        };
        this.worker.onerror = e => { e.preventDefault(); finish(); };
        this.worker.onmessageerror = finish;
        if (inFlight === undefined) sendShutdown();
    }
}
/**
 * Owns one trusted compiled WASM module and its isolated application instances.
 */
export class NexaRuntime {
    private module?: WebAssembly.Module;
    private initializing?: Promise<void>;
    private closed = false;
    private readonly instances = new Set<NexaInstance>();
    private readonly max: number;
    private readonly timeout: number;
    private readonly downloadTimeout: number;
    private downloadController?: AbortController;
    /**
     * Configure runtime instance limits, watchdog and worker creation policy.
     * @param {RuntimeOptions} options - Optional runtime configuration.
     * @throws If configured limits are invalid.
     */
    constructor(private readonly options: RuntimeOptions = {}) {
        this.max = options.maxInstances === undefined ? Infinity : limit(options.maxInstances, 1, Number.MAX_SAFE_INTEGER);
        this.timeout = limit(options.commandTimeoutMs ?? 10000, 100, 120000);
        this.downloadTimeout = limit(options.downloadTimeoutMs ?? 10000, 100, 120000);
    }
    /**
     * Load and validate the trusted WASM module before creating app instances.
     * @param {string | URL | Uint8Array | WebAssembly.Module} [source] - Trusted module URL, bytes or compiled module. Without it, the `nexavm.wasm` embedded in the released package is used.
     * @returns {Promise<void>} Resolves when the module is ready.
     * @throws Rejects on duplicate initialization, download, size, validation or closure errors.
     */
    async initialize(source?: string | URL | Uint8Array | WebAssembly.Module) {
        check(!this.closed && !this.initializing && !this.module, 'runtime already initialized or closed');
        this.initializing = (
            async () => {
                let m: WebAssembly.Module;
                if (source instanceof WebAssembly.Module)
                    m = source;
                else {
                    let b: Uint8Array;
                    if (typeof source === 'string' || source instanceof URL)
                        b = await this.download(source);
                    else
                        b = source ?? await embeddedWasm();
                    check(b.length > 0, 'empty WASM module');
                    m = await WebAssembly.compile(b as BufferSource);
                }
                validateModule(m);
                check(!this.closed, 'runtime closed');
                this.module = m;
            })();
        try {
            await this.initializing;
            if (!this.options.workerFactory) await loadEmbeddedWorker();
        }
        finally {
            this.initializing = undefined;
        }
    }
    private async download(source: string | URL): Promise<Uint8Array> {
        const controller = new AbortController(), signal = controller.signal;
        this.downloadController = controller;
        const timer = setTimeout(() => controller.abort(Error('WASM download timeout')), this.downloadTimeout);
        let rejectAbort!: () => void;
        const cancelled = new Promise<never>((_, reject) => {
            rejectAbort = () => reject(signal.reason);
            signal.addEventListener('abort', rejectAbort, { once: true });
        });
        const work = (async () => {
            const response = await fetch(source, { signal });
            // Cancel even an error response so its body does not remain open.
            if (!response.ok || signal.aborted) {
                void response.body?.cancel().catch(() => {});
                signal.throwIfAborted();
                throw Error('VM download failed');
            }
            check(response.body, 'VM download has no body');
            const reader = response.body.getReader(), chunks: Uint8Array[] = [];
            const cancelReader = () => { void reader.cancel(signal.reason).catch(() => {}); };
            signal.addEventListener('abort', cancelReader, { once: true });
            let total = 0, complete = false;
            try {
                while (true) {
                    signal.throwIfAborted();
                    const next = await reader.read();
                    signal.throwIfAborted();
                    if (next.done)
                        break;
                    total += next.value.length;
                    check(Number.isSafeInteger(total), 'WASM module size overflow');
                    chunks.push(next.value);
                }
                complete = true;
            }
            finally {
                signal.removeEventListener('abort', cancelReader);
                // Cancellation must not extend the deadline if the stream fails to cooperate.
                if (!complete)
                    cancelReader();
                reader.releaseLock();
            }
            const bytes = new Uint8Array(total);
            let offset = 0;
            for (const chunk of chunks) {
                bytes.set(chunk, offset);
                offset += chunk.length;
            }
            return bytes;
        })();
        try {
            // Abort the network request and bound the caller's wait independently.
            return await Promise.race([work, cancelled]);
        }
        finally {
            clearTimeout(timer);
            signal.removeEventListener('abort', rejectAbort);
            this.downloadController = undefined;
        }
    }

    /**
     * Create an isolated app instance with its own registry and worker.
     * @param {App} app - Application binary, trusted profile and optional libraries.
     * @param {InstanceOptions} options - Host contracts, handlers and lifecycle callbacks.
     * @throws Rejects on runtime or instance limits, invalid configuration or initialization failure; cleans up failed instances.
     */
    async createInstance(app: App, options: InstanceOptions = {}): Promise<NexaInstance> {
        check(this.module && !this.closed, 'runtime not initialized');
        check(this.instances.size < this.max, 'runtime instance limit');
        // Snapshot the trusted host policy before the asynchronous initialization.
        options = { ...options, functions: { ...options.functions }, components: options.components?.slice(), events: options.events?.slice(), libraryGrants: structuredClone(options.libraryGrants ?? []), nsiModules: options.nsiModules?.slice(), nsiImports: options.nsiImports?.map(imports => imports.slice()), nsiGrants: options.nsiGrants?.slice() };
        check((options.nsiImports?.length ?? 0) <= (options.nsiModules?.length ?? 0), 'NSI imports without provider');
        const registry = new Registry();
        limit(options.hostTimeoutMs ?? 30000, 100, 300000);
        const worker = this.options.workerFactory?.()
            ?? (embeddedWorkerUrl ? new Worker(embeddedWorkerUrl, { type: 'module', name: 'nexa-vm' }) : new Worker(new URL('./worker.js', import.meta.url), { type: 'module', name: 'nexa-vm' }));
        const inst = new NexaInstance(worker, this.timeout, registry, options,
            () => this.instances.delete(inst));
        this.instances.add(inst);
        try {
            await inst.initialize(this.module, app);
            return inst;
        }
        catch (e) {
            inst.close();
            throw e;
        }
    }
    /**
     * Close all active instances and discard the compiled module.
     * @returns {void} Permanently closes the runtime.
     */
    close() {
        this.closed = true;
        this.downloadController?.abort(Error('runtime closed'));
        for (const inst of [...this.instances])
            inst.close();
        this.module = undefined;
    }
    get instanceCount() {
        // A closing NSI worker retains its capacity slot until termination,
        // but is no longer an active application.
        return [...this.instances].filter(instance => !instance.closed).length;
    }
}
/**
 * Serializes guest operations and coordinates validated patches and explicit host requests.
 */
export class NexaInstance {
    readonly vmInstanceId = allocateVmInstanceId();
    private readonly channel: WorkerChannel;
    private state: PatchState;
    private tail: Promise<unknown> = Promise.resolve();
    private pumpTail?: Promise<unknown>;
    private stopped = false;
    private quantumPaused = false;
    private inPatch = false;
    private closing?: (errors: unknown[]) => void;
    private readonly pendingDestruction: Array<{ identity: ComponentIdentity; reason: DestructionReason }> = [];
    private readonly componentDisposers = new Set<(identity: ComponentIdentity) => void>();
    private readonly pending = new Map<bigint, Pending>();
    private readonly nsiEndpoints = new Map<string, number>();
    private readonly nsiPending = new Map<bigint, { request: NsiRequest; started: boolean }>();
    private readonly nsiSubscriptions = new Map<bigint, string>();
    /** Argument types of the host events the program declares, by `alias.name`. */
    private hostEvents: Readonly<Record<string, { args: readonly string[] }>> = Object.create(null);
    private readonly handlers: Map<bigint, HostHandler>;
    private fsToken = 0n;
    private readonly fsProviders = new Map<bigint, FileSystemProvider>();
    private readonly fsMounts = new Map<string, bigint>();
    private readonly networkProviders = new Map<NetworkProtocol, NetworkProvider>();
    private readonly tcpHandles = new Map<bigint, NetworkProvider>();
    private readonly udpHandles = new Map<bigint, NetworkProvider>();
    private readonly sshHandles = new Map<bigint, NetworkProvider>();
    private readonly webrtcHandles = new Map<bigint, NetworkProvider>();
    private readonly websocketHandles = new Map<bigint, NetworkProvider>();
    private readonly tlsHandles = new Map<bigint, NetworkProvider>();
    private readonly unpublishedHostHandlers = new Set<bigint>();
    private readonly hostTimeout: number;

    /**
     * Initialize instance-local state and transport; construct through NexaRuntime.createInstance.
     * @param {Worker} worker - Dedicated guest worker.
     * @param {number} timeout - Worker command watchdog in milliseconds.
     * @param {Registry} registry - Trusted host registry.
     * @param {InstanceOptions} options - Instance policy and callbacks.
     * @param {() => void} removed - Runtime bookkeeping callback.
     * @throws If host timeout configuration is invalid.
     */
    constructor(worker: Worker, timeout: number, private registry: Registry, private readonly options: InstanceOptions, removed: () => void) {
        this.hostTimeout = limit(options.hostTimeoutMs ?? 30000, 100, 300000);
        this.state = new PatchState(registry, this.vmInstanceId);
        this.handlers = new Map();
        // These built-in functions are host capabilities, not user-supplied handlers.
        const print: HostHandler = request => {
            check(options.textOutputEnabled !== false, 'text output disabled by host');
            console.log(request.args[0].value);
            return undefined;
        };
        this.handlers.set(TEXT_PRINT, print);
        this.handlers.set(TEXT_PRINT_LINE, print);
        this.handlers.set(TEXT_READ_LINE, async (_request, signal) => {
            check(options.textInputEnabled !== false, 'text input disabled by host');
            const text = options.readText ? await options.readText(signal) :
                typeof globalThis.prompt === 'function' ? globalThis.prompt('Nexa input') : null;
            check(typeof text === 'string', 'text input unavailable or cancelled');
            return { type: 'string', value: text };
        });
        const readCharacter = (kind: 'readChar' | 'readKey'): HostHandler => async (_request, signal) => {
            check(options.textInputEnabled !== false, 'text input disabled by host');
            const text = options[kind] ? await options[kind]!(signal) : null;
            check(typeof text === 'string', 'text input unavailable or cancelled');
            const cp = text.codePointAt(0);
            check(cp !== undefined && (cp < 0xd800 || cp > 0xdfff) &&
                text.length === (cp > 0xffff ? 2 : 1), 'expected one Unicode character');
            return { type: 'string', value: text };
        };
        this.handlers.set(TEXT_READ_CHAR, readCharacter('readChar'));
        this.handlers.set(TEXT_READ_KEY, readCharacter('readKey'));
        this.channel = new WorkerChannel(worker, timeout,
            // Abort host work before exposing the terminal state to the caller.
            reason => {
                this.stopped = true;
                for (const p of this.pending.values())
                    p.controller.abort(reason);
                this.pending.clear();
                this.nsiPending.clear();
                this.nsiSubscriptions.clear();
                this.handlers.clear();
                this.fsProviders.clear(); this.fsMounts.clear();
                const tcpErrors: unknown[] = [];
                for (const [token, provider] of this.tcpHandles) {
                    try { invokeSync(()=>provider.tcpRelease!(token)); } catch(error) { tcpErrors.push(error); }
                }
                this.tcpHandles.clear();
                for (const [token, provider] of this.udpHandles) {
                    try { invokeSync(()=>provider.udpRelease!(token)); } catch(error) { tcpErrors.push(error); }
                }
                this.udpHandles.clear();
                for (const [token, provider] of this.tlsHandles) {
                    try { invokeSync(()=>provider.tlsRelease!(token)); } catch(error) { tcpErrors.push(error); }
                }
                this.tlsHandles.clear();
                for (const [token, provider] of this.websocketHandles) {
                    try { invokeSync(()=>provider.websocketRelease!(token)); } catch(error) { tcpErrors.push(error); }
                }
                this.websocketHandles.clear();
                for (const [token, provider] of this.sshHandles) {
                    try { invokeSync(()=>provider.sshRelease!(token)); } catch(error) { tcpErrors.push(error); }
                }
                this.sshHandles.clear();
                for (const [token, provider] of this.webrtcHandles) {
                    try { invokeSync(()=>provider.webrtcRelease!(token)); } catch(error) { tcpErrors.push(error); }
                }
                this.webrtcHandles.clear();
                this.networkProviders.clear();
                for (const identity of this.state.destructionOrder())
                    this.pendingDestruction.push({ identity, reason: 'close' });
                this.state.clear();
                const finish = (errors: unknown[]) => {
                    errors.push(...tcpErrors);
                    while (this.pendingDestruction.length)
                        this.destroyNext(errors);
                    this.componentDisposers.clear();
                    const terminal = errors.length ? new AggregateError([reason, ...errors], 'component cleanup failed') : reason;
                    try {
                        invokeSync(() => options.onClosed?.(terminal));
                    } catch { /* A terminal observer cannot reopen the instance. */ }
                };
                // A renderer may close its VM during a callback. Finish that callback before disposal.
                if (this.inPatch) this.closing = finish;
                else finish([]);
            }, removed);
    }
    get closed() {
        return this.stopped;
    }
    get generation() {
        return this.state.generation;
    }
    /** The declared shape of the host component behind `id`, as it appears in patches:
     * its name and its properties, events and slots by name. */
    component(id: bigint): ComponentContract {
        return this.registry.component(id);
    }
    /** Register or replace a handler for an existing host contract on this instance.
     * The existing request validation, authorization and response validation remain in force.
     * An already started request continues with its originally selected handler.
     */
    registerHostOverride(id: bigint, handler: HostHandler): void {
        check(!this.stopped, 'VM closed');
        this.registry.function(id);
        check(typeof handler === 'function', 'invalid host override handler');
        this.handlers.set(id, handler);
        if (!isTextRequest(id)) this.unpublishedHostHandlers.add(id);
    }
    /** Irreversibly tighten the VM profile. Unsupported names reject the entire request. */
    disableFeatures(names: readonly string[]): Promise<void> {
        const input = this.featureProfileInput(names);
        return this.serial(async () => {
            if (input.length) await this.raw('nexa_disable_features', input);
            if (names.includes('fs')) { this.abortFsRequests(); await this.refreshPending(); }
            if(names.some(n=>n==='network'||n==='network.full'||n==='fetch'||n==='dns'||n==='tcp'||n==='udp'||n==='tls'||n==='websocket'||n==='ssh'||n==='webrtc'||n==='reference'||n.startsWith('fetch.')||n.startsWith('dns.')||n.startsWith('tcp.')||n.startsWith('udp.')||n.startsWith('tls.')||n.startsWith('websocket.')||n.startsWith('ssh.')||n.startsWith('webrtc.'))) { this.abortNetworkRequests(); await this.refreshPending(); }
        });
    }
    /** Filesystem access can only be tightened once the instance is linked. */
    setFsMode(mode: FsMode): Promise<void> {
        check(['full','restricted','disabled'].includes(mode), 'invalid filesystem mode');
        return this.serial(async () => { await this.raw('nexa_fs_configure', textBytes(`mode\n${mode}`)); if(mode==='disabled') { this.abortFsRequests(); await this.refreshPending(); } });
    }
    shareDirectory(path: string, provider: FileSystemProvider, options: { writable?: boolean } = {}): Promise<void> {
        path = mountPath(path); const writable = options.writable === true; const mask=providerMask(provider);
        return this.serial(async () => {
            const token=++this.fsToken;
            await this.raw('nexa_fs_configure',textBytes(`share\n${path}\ndir\n${writable?'rw':'ro'}\n${token}\n${mask}`));
            this.fsProviders.set(token,provider); this.fsMounts.set(path,token);
        });
    }
    shareResources(path: string): Promise<void> {
        path=mountPath(path); return this.serial(async()=>{ await this.raw('nexa_fs_configure',textBytes(`resources\n${path}`)); });
    }
    shareMemory(path: string, options: { writable?: boolean } = {}): Promise<void> {
        path=mountPath(path); const writable=options.writable===true;
        return this.serial(async()=>{ await this.raw('nexa_fs_configure',textBytes(`memory\n${path}\n${writable?'rw':'ro'}`)); });
    }
    shareFile(path: string, data: Uint8Array, options: { writable?: boolean } = {}): Promise<void> {
        const name=textBytes(mountPath(path)); const input=new Writer().uint(options.writable===true?1n:0n,1).uint(BigInt(name.length),2).raw(name).raw(data.slice()).finish();
        return this.serial(async()=>{ await this.raw('nexa_fs_share_file',input); });
    }
    unshareFile(path: string): Promise<void> { return this.unshareFs(path,'file'); }
    unshareDirectory(path: string): Promise<void> { return this.unshareFs(path,'dir'); }
    private unshareFs(path:string, kind:'file'|'dir'): Promise<void> {
        path=mountPath(path);
        return this.serial(async()=>{
            await this.raw('nexa_fs_configure',textBytes(`unshare\n${path}\n${kind}`));
            const token=this.fsMounts.get(path); if(token!==undefined){this.fsMounts.delete(path);this.fsProviders.delete(token);this.abortFsRequests(token); await this.refreshPending();}
        });
    }
    private abortFsRequests(token?:bigint):void {
        for(const p of this.pending.values()) if(isFsRequest(p.request.functionId) && (token===undefined||requestToken(p.request)===token)) p.controller.abort(Error('filesystem grant revoked'));
    }
    /** Register or remove trusted provider callbacks. Browser callbacks are async-only. */
    registerNetworkProvider(protocol: NetworkProtocol, provider: NetworkProvider | undefined, options: { synchronous?: boolean; asynchronous?: boolean } = {}): Promise<void> {
        check(protocol==='fetch'||protocol==='dns'||protocol==='tcp'||protocol==='udp'||protocol==='tls'||protocol==='websocket'||protocol==='ssh'||protocol==='webrtc','unsupported network protocol');
        const operations=networkOperations(protocol,provider);
        const modes=(options.synchronous===true?1:0)|(options.asynchronous===false?0:2);
        check(!provider||modes!==0,'provider requires a call mode');
        return this.serial(async()=>{
            this.abortNetworkRequests();
            for(const op of operations) await this.raw('nexa_network_configure',textBytes(`provider\n${op.id}\n${op.available?modes:0}`));
            if(provider)this.networkProviders.set(protocol,provider);else this.networkProviders.delete(protocol);
            await this.refreshPending();
        });
    }
    setNetworkMode(mode:NetworkMode):Promise<void>{check(['full','restricted','disabled'].includes(mode),'invalid network mode');return this.networkConfig(`mode\n${mode}`,true).then(()=>{});}
    getNetworkMode():Promise<NetworkMode>{return this.networkConfig('get-mode').then(b=>{const mode=readText(b);check(['full','restricted','disabled'].includes(mode),'invalid network mode response');return mode as NetworkMode;});}
    allowConnection(target:string):Promise<void>{return this.networkConfig(`allow\n${permissionTarget(target)}`).then(()=>{});}
    revokeConnection(target:string):Promise<void>{return this.networkConfig(`revoke\n${permissionTarget(target)}`,true).then(()=>{});}
    clearNetworkPermissions():Promise<void>{return this.networkConfig('clear',true).then(()=>{});}
    listNetworkPermissions():Promise<readonly string[]>{return this.networkConfig('list').then(b=>{const s=readText(b);return s?s.split('\n'):[];});}
    private networkConfig(command:string,revoke=false):Promise<Uint8Array>{return this.serial(async()=>{const out=await this.raw('nexa_network_configure',textBytes(command));if(revoke){this.abortNetworkRequests();await this.refreshPending();}return out;});}
    private abortNetworkRequests():void{for(const p of this.pending.values())if(isNetworkRequest(p.request.functionId))p.controller.abort(Error('network permission or provider revoked'));}
    private async handleNetwork(r:Request, provider:NetworkProvider, signal:AbortSignal):Promise<Value> {
        if(networkProtocol(r.functionId)==='udp') {
            const token=udpToken(r), connecting=isUdpConnect(r.functionId);
            if(connecting) {
                check(!this.udpHandles.has(token)&&typeof provider.udpRelease==='function','invalid UDP provider socket');
                this.udpHandles.set(token,provider);
            } else check(this.udpHandles.get(token)===provider,'closed UDP provider socket');
            try {
                const permissions=await this.listNetworkPermissions();
                return await callNetworkProvider(r,provider,signal,permissions);
            } catch(error) {
                if(connecting) {
                    this.udpHandles.delete(token);
                    invokeSync(()=>provider.udpRelease!(token));
                }
                throw error;
            }
        }
        if(networkProtocol(r.functionId)==='tls') {
            const token=tlsToken(r), connecting=isTlsConnect(r.functionId);
            if(connecting) {
                check(!this.tlsHandles.has(token)&&typeof provider.tlsRelease==='function','invalid TLS provider connection');
                this.tlsHandles.set(token,provider);
            } else check(this.tlsHandles.get(token)===provider,'closed TLS provider connection');
            try {
                const permissions=await this.listNetworkPermissions();
                return await callNetworkProvider(r,provider,signal,permissions);
            } catch(error) {
                if(connecting) {
                    this.tlsHandles.delete(token);
                    invokeSync(()=>provider.tlsRelease!(token));
                }
                throw error;
            }
        }
        if(networkProtocol(r.functionId)==='websocket') {
            const token=websocketToken(r), connecting=isWebsocketConnect(r.functionId);
            if(connecting) {
                check(!this.websocketHandles.has(token)&&typeof provider.websocketRelease==='function','invalid WebSocket provider connection');
                this.websocketHandles.set(token,provider);
            } else check(this.websocketHandles.get(token)===provider,'closed WebSocket provider connection');
            try {
                const permissions=await this.listNetworkPermissions();
                return await callNetworkProvider(r,provider,signal,permissions);
            } catch(error) {
                if(connecting) {
                    this.websocketHandles.delete(token);
                    invokeSync(()=>provider.websocketRelease!(token));
                }
                throw error;
            }
        }
        if(networkProtocol(r.functionId)==='ssh') {
            const token=sshToken(r), connecting=isSshConnect(r.functionId);
            const parent=sshParent(r);
            if(parent!==undefined) check(this.sshHandles.get(parent)===provider,'closed SSH parent session');
            if(connecting) {
                check(!this.sshHandles.has(token)&&typeof provider.sshRelease==='function','invalid SSH provider connection');
                this.sshHandles.set(token,provider);
            } else check(this.sshHandles.get(token)===provider,'closed SSH provider connection');
            try {
                const permissions=await this.listNetworkPermissions();
                return await callNetworkProvider(r,provider,signal,permissions);
            } catch(error) {
                if(connecting) {
                    this.sshHandles.delete(token);
                    invokeSync(()=>provider.sshRelease!(token));
                }
                throw error;
            }
        }
        if(networkProtocol(r.functionId)==='webrtc') {
            const token=webrtcToken(r), connecting=isWebRtcConnect(r.functionId);
            const parent=webrtcParent(r);
            if(parent!==undefined) check(this.webrtcHandles.get(parent)===provider,'closed WebRTC parent peer');
            if(connecting) {
                check(!this.webrtcHandles.has(token)&&typeof provider.webrtcRelease==='function','invalid WebRTC provider connection');
                this.webrtcHandles.set(token,provider);
            } else check(this.webrtcHandles.get(token)===provider,'closed WebRTC provider connection');
            try {
                const permissions=await this.listNetworkPermissions();
                return await callNetworkProvider(r,provider,signal,permissions);
            } catch(error) {
                if(connecting) {
                    this.webrtcHandles.delete(token);
                    invokeSync(()=>provider.webrtcRelease!(token));
                }
                throw error;
            }
        }
        if(networkProtocol(r.functionId)!=='tcp') return callNetworkProvider(r,provider,signal);
        const token=tcpToken(r), connecting=isTcpConnect(r.functionId);
        if(connecting) {
            check(!this.tcpHandles.has(token)&&typeof provider.tcpRelease==='function','invalid TCP provider connection');
            this.tcpHandles.set(token,provider);
        } else check(this.tcpHandles.get(token)===provider,'closed TCP provider connection');
        try {
            const permissions=await this.listNetworkPermissions();
            return await callNetworkProvider(r,provider,signal,permissions);
        } catch(error) {
            if(connecting) {
                this.tcpHandles.delete(token);
                invokeSync(()=>provider.tcpRelease!(token));
            }
            throw error;
        }
    }
    private validateHostRequest(r:Request):void { if(isFsRequest(r.functionId)) fsRequest(r); else if(isNetworkRequest(r.functionId)) networkRequest(r); else this.registry.validateRequest(r); }
    private validateHostResult(id:bigint,v:Value|undefined):void { if(isFsRequest(id)) fsResult(id,v); else if(isNetworkRequest(id)) networkResult(id,v); else this.registry.validateResult(id,v); }
    private featureProfileInput(names: readonly string[]): Uint8Array {
        check(names.every(name => typeof name === 'string' && /^[a-z0-9.]+$/.test(name)), 'invalid feature name');
        return textBytes(names.join('\n'));
    }
    /**
     * Return a snapshot of the currently tracked host requests.
     * @returns {readonly Request[]} Instance-scoped request objects.
     */
    get requests(): readonly Request[] {
        return [...this.pending.values()].map(
            x => x.request);
    }
    /**
     * Terminate the app and abort tracked host operations.
     * @returns {void} Closes the worker channel.
     */
    close() {
        this.channel.close(Error('Nexa instance closed'), true);
    }
    /**
     * Serialize guest commands while rejecting reentrancy.
     * @template T - Result type of the operation.
     * @param {() => Promise<T>} f - Deferred operation.
     * @returns {Promise<T>} Result of the queued command.
     * @throws Rejects if closed or reentrant.
     */
    private serial<T>(f: () => Promise<T>): Promise<T> {
        if (this.stopped || this.inPatch)
            return Promise.reject(Error('instance closed or reentrant renderer'));
        const p = this.tail.then(
            () => {
                check(!this.stopped, 'instance closed');
                return f();
            });
        this.tail = p.catch(
            // Keep the queue usable after an individual command fails.
            () => { });
        return p;
    }
    /**
     * Issue a single ABI call over the worker channel.
     * @param {Call['op']} op - ABI export name.
     * @param {Uint8Array} [input] - Optional staged input bytes.
     * @param {number[]} [args] - Optional numeric ABI arguments.
     * @throws Rejects on guest/transport errors or unexpected output count.
     */
    private async raw(op: Call['op'], input?: Uint8Array, args?: number[]) {
        const result = await this.channel.send({ calls: [{ op, input, args }] });
        check(result.length === 1, 'invalid worker output');
        return result[0];
    }
    private async publishHostHandlers(): Promise<void> {
        const ids = [...this.unpublishedHostHandlers];
        if (!ids.length) return;
        const writer = new Writer();
        for (const id of ids) writer.id(id);
        await this.raw('nexa_register_host_handlers', writer.finish());
        for (const id of ids) this.unpublishedHostHandlers.delete(id);
    }
    /**
     * Register contracts, load the trusted app profile and libraries, and link the guest.
     * @param {WebAssembly.Module} module - Validated WASM module.
     * @param {App} app - Binary, trusted profile and libraries.
     * @returns {Promise<void>} Resolves after profile confirmation.
     * @throws Rejects invalid limits, duplicates, binaries, profiles or guest failures.
     */
    async initialize(module: WebAssembly.Module, app: App) {
        const fuel = limit(this.options.fuel ?? 100000, 1, 0xffffffff);
        check(app.profile === 0x53 || app.profile === 0x2b, 'trusted profile required');
        const appBytes = binary(app.binary).slice(), libs = app.libraries ?? [];
        const seen = new Set<string>();
        const libraryInputs = libs.map(
            // Encode a library path and binary while enforcing unique paths and the u32 ABI size.
            // Without a path the alias is empty and the guest takes the identity from the library.
            l => {
                const p = l.path === undefined ? undefined : path(l.path);
                if (p !== undefined) {
                    check(!seen.has(p), 'duplicate library path');
                    seen.add(p);
                }
                const b = binary(l.binary);
                const a = p === undefined ? new Uint8Array() : textBytes(p);
                check(8 + a.length + b.length <= 0xffffffff, 'ABI input limit');
                const input = new Uint8Array(8 + a.length + b.length);
                new DataView(input.buffer).setBigUint64(0, BigInt(a.length), true);
                input.set(a, 8);
                input.set(b, 8 + a.length);
                return input;
            });
        const memory = this.options.memory;
        const memoryInput = new Uint8Array(8);
        const view = new DataView(memoryInput.buffer);
        // Preserve the ABI field order and defaults shared with the Rust VM.
        const budgets = [
            memory?.state ?? 0,
            memory?.task ?? 0
        ];
        for (let i = 0; i < budgets.length; i++)
            view.setUint32(i * 4, limit(budgets[i], 0, 0xfffffffe), true);
        const sharedInput = new Uint8Array(27);
        const sharedView = new DataView(sharedInput.buffer);
        const sharedBudgets = [this.options.sharedFuel, memory?.shared, memory?.load];
        for (let i = 0; i < sharedBudgets.length; i++) {
            const value = sharedBudgets[i];
            if (value === undefined) continue;
            check(typeof value === 'bigint' || (typeof value === 'number' && Number.isSafeInteger(value)), 'invalid shared budget');
            const exact = BigInt(value);
            check(exact >= 0n && exact <= 0xffffffffffffffffn, 'invalid shared budget');
            sharedInput[i * 9] = 1;
            sharedView.setBigUint64(i * 9 + 1, exact, true);
        }
        await this.channel.send({ module });
        await this.raw('nexa_set_memory_limits', memoryInput);
        await this.raw('nexa_set_shared_budgets', sharedInput);
        const flags = (this.options.textInputEnabled === false ? 0 : 1)
            | (this.options.textOutputEnabled === false ? 0 : 2)
            | (this.options.uiEnabled === true ? 4 : 0)
            | (this.options.trustedSourceMetadata === true ? 8 : 0);
        await this.raw('nexa_set_host_capabilities', undefined, [flags]);
        const rows: string[] = [];
        for (const [provider, module] of (this.options.nsiModules ?? []).entries()) {
            const [manifest] = await this.channel.send({ nsiModule: module, nsiImports: this.options.nsiImports?.[provider] });
            for (const row of manifestRows(manifest)) {
                check(!this.nsiEndpoints.has(row), 'duplicate NSI provider');
                this.nsiEndpoints.set(row, provider);
                rows.push(row);
            }
        }
        // Stage the program first: it says itself what it needs from the host.
        await this.channel.send({ calls: [
            { op: 'nexa_load_app_as', input: appBytes, args: [app.profile] },
            ...libraryInputs.map(input => ({ op: 'nexa_add_library' as const, input })),
        ] });
        // The guest is already fingerprint-checked; its declarations grant nothing.
        const required = parseRequirements(readText(await this.raw('nexa_requirements')));
        const host = bindHost(required, this.options, isTextRequest, rows);
        this.hostEvents = required.events;
        this.registry = new Registry(host.contracts);
        this.state = new PatchState(this.registry, this.vmInstanceId);
        for (const [id, handler] of host.handlers) this.handlers.set(id, handler);
        const grants = [...new Set([...(this.options.nsiGrants ?? []), ...host.grants])];
        const contractText = this.registry.nsiText([...host.providers, ...host.rows], grants);
        if (rows.length) await this.raw('nexa_register_nsi', textBytes(rows.join('\n')));
        const calls: Call[] = [
            { op: 'nexa_register_contract', input: textBytes(contractText) },
            { op: 'nexa_link', args: [fuel] }
        ];
        // Preserve registration order in a single worker request.
        await this.channel.send({ calls });
        if (this.options.disabledFeatures?.length) {
            await this.raw('nexa_disable_features', this.featureProfileInput(this.options.disabledFeatures));
        }
        for (const id of this.handlers.keys()) {
            if (isTextRequest(id)) continue;
            // Unregistered handlers were never callable under the existing registry.
            try { this.registry.function(id); } catch { continue; }
            this.unpublishedHostHandlers.add(id);
        }
        await this.publishHostHandlers();
        if(typeof globalThis.fetch==='function') {
            const provider=browserFetchProvider();
            for(const op of networkOperations('fetch',provider)) await this.raw('nexa_network_configure',textBytes(`provider\n${op.id}\n${op.available?2:0}`));
            this.networkProviders.set('fetch',provider);
        }
        if(typeof globalThis.WebSocket==='function') {
            const provider=browserWebSocketProvider();
            for(const op of networkOperations('websocket',provider)) await this.raw('nexa_network_configure',textBytes(`provider\n${op.id}\n${op.available?2:0}`));
            this.networkProviders.set('websocket',provider);
        }
        if(typeof globalThis.RTCPeerConnection==='function') {
            const provider=browserWebRtcProvider();
            for(const op of networkOperations('webrtc',provider)) await this.raw('nexa_network_configure',textBytes(`provider\n${op.id}\n${op.available?2:0}`));
            this.networkProviders.set('webrtc',provider);
        }
        if (app.name !== undefined || this.options.args?.length)
            await this.raw('nexa_set_arguments', stringList([`web://${app.name ?? ''}`, ...this.options.args ?? []]));
        const env = Object.entries(this.options.env ?? {});
        if (env.length) await this.raw('nexa_set_environment', stringList(env.flat()));
        const p = await this.raw('nexa_language');
        check(p.length === 1 && p[0] === app.profile, 'unexpected VM profile');
    }
    /**
     * Close the instance after an unrecoverable invariant or transport failure.
     * @param {unknown} e - Original failure.
     * @returns {never} Always throws a normalized Error.
     */
    private fatal(e: unknown): never {
        const reason = e instanceof Error ? e : Error(String(e));
        this.channel.close(reason);
        throw reason;
    }
    /**
     * Reconcile host request bookkeeping with the guest's pending sequence list.
     * @returns {Promise<void>} Resolves after reconciliation.
     * @throws Rejects malformed or untracked guest sequences; aborts requests no longer live.
     */
    private async refreshPending() {
        const r = new Reader(await this.raw('nexa_pending_requests'));
        const n = r.index();
        check(r.remaining === n * 8, 'invalid request count');
        const ids = new Set<bigint>();
        for (let i = 0; i < n; i++) {
            const id = r.uint(8);
            check(id > 0n && !ids.has(id), 'invalid request sequence');
            ids.add(id);
        }
        r.end();
        for (const [id, p] of this.pending)
            if (!ids.has(id)) {
                p.controller.abort(Error('VM request ended'));
                this.pending.delete(id);
            }
        for (const [id, p] of this.nsiPending) if (!ids.has(id)) {
            this.nsiPending.delete(id);
            if (p.started) await this.nsiControl(NsiOp.Cancel, id, p.request.contract);
        }
        for (const id of ids)
            check(this.pending.has(id) || this.nsiPending.has(id), 'untracked VM request');
        if(this.tcpHandles.size) {
            const raw=readText(await this.raw('nexa_network_configure',textBytes('tcp-live')));
            const live=new Set(raw?raw.split('\n').map(s=>{check(/^[1-9][0-9]*$/.test(s),'invalid TCP live token');return BigInt(s);}):[]);
            for(const [token,provider] of this.tcpHandles) if(!live.has(token)) {
                this.tcpHandles.delete(token);
                invokeSync(()=>provider.tcpRelease!(token));
            }
        }
        if(this.udpHandles.size) {
            const raw=readText(await this.raw('nexa_network_configure',textBytes('udp-live')));
            const live=new Set(raw?raw.split('\n').map(s=>{check(/^[1-9][0-9]*$/.test(s),'invalid UDP live token');return BigInt(s);}):[]);
            for(const [token,provider] of this.udpHandles) if(!live.has(token)) {
                this.udpHandles.delete(token);
                invokeSync(()=>provider.udpRelease!(token));
            }
        }
        if(this.tlsHandles.size) {
            const raw=readText(await this.raw('nexa_network_configure',textBytes('tls-live')));
            const live=new Set(raw?raw.split('\n').map(s=>{check(/^[1-9][0-9]*$/.test(s),'invalid TLS live token');return BigInt(s);}):[]);
            for(const [token,provider] of this.tlsHandles) if(!live.has(token)) {
                this.tlsHandles.delete(token);
                invokeSync(()=>provider.tlsRelease!(token));
            }
        }
        if(this.websocketHandles.size) {
            const raw=readText(await this.raw('nexa_network_configure',textBytes('websocket-live')));
            const live=new Set(raw?raw.split('\n').map(s=>{check(/^[1-9][0-9]*$/.test(s),'invalid WebSocket live token');return BigInt(s);}):[]);
            for(const [token,provider] of this.websocketHandles) if(!live.has(token)) {
                this.websocketHandles.delete(token);
                invokeSync(()=>provider.websocketRelease!(token));
            }
        }
        if(this.sshHandles.size) {
            const raw=readText(await this.raw('nexa_network_configure',textBytes('ssh-live')));
            const live=new Set(raw?raw.split('\n').map(s=>{check(/^[1-9][0-9]*$/.test(s),'invalid SSH live token');return BigInt(s);}):[]);
            for(const [token,provider] of this.sshHandles) if(!live.has(token)) {
                this.sshHandles.delete(token);
                invokeSync(()=>provider.sshRelease!(token));
            }
        }
        if(this.webrtcHandles.size) {
            const raw=readText(await this.raw('nexa_network_configure',textBytes('webrtc-live')));
            const live=new Set(raw?raw.split('\n').map(s=>{check(/^[1-9][0-9]*$/.test(s),'invalid WebRTC live token');return BigInt(s);}):[]);
            for(const [token,provider] of this.webrtcHandles) if(!live.has(token)) {
                this.webrtcHandles.delete(token);
                invokeSync(()=>provider.webrtcRelease!(token));
            }
        }
    }
    /** Create an index whose attached host references are disposed on removal or VM closure. */
    createComponentReferences<T extends object>(destroy: (reference: T, identity: ComponentIdentity) => void): ComponentReferences<T> {
        check(!this.stopped && !this.inPatch && typeof destroy === 'function', 'closed instance, reentrant renderer or invalid disposer');
        const references = new ComponentReferences<T>(this);
        this.componentDisposers.add(identity => {
            const reference = references.detach(identity);
            if (reference !== undefined)
                invokeSync(() => destroy(reference, identity));
        });
        return references;
    }

    private destroyNext(errors: unknown[]): void {
        const { identity, reason } = this.pendingDestruction.shift()!;
        // Detach before invoking host code. A failing destructor must not skip the remaining ones.
        for (const dispose of this.componentDisposers) {
            try { dispose(identity); } catch (error) { errors.push(error); }
        }
        try {
            invokeSync(() => this.options.onComponentDestroyed?.(identity, reason));
        } catch (error) { errors.push(error); }
    }

    /** Deliver only committed batches; remember removals even if the renderer fails halfway through. */
    private async drain() {
        const data = await this.raw('nexa_ui_take');
        check(!this.stopped, 'instance closed');
        const b = this.state.apply(decodeBatch(data));
        for (const patch of b.patches) {
            if (patch.kind === 'remove')
                this.pendingDestruction.push({ identity: patch.identity, reason: 'remove' });
            else if (patch.kind === 'clear')
                for (const identity of patch.destroyed)
                    this.pendingDestruction.push({ identity, reason: 'clear' });
        }
        this.inPatch = true;
        const errors: unknown[] = [];
        try {
            if (b.patches.length)
                invokeSync(() => this.options.onPatches?.(b));
            for (const patch of b.patches) {
                check(!this.stopped, 'instance closed during renderer callback');
                switch (patch.kind) {
                    case 'create':
                        invokeSync(() => this.options.onComponentCreated?.(patch.identity));
                        break;
                    case 'set':
                        invokeSync(() => this.options.onComponentUpdated?.(patch.identity, patch.property, patch.value));
                        break;
                    case 'remove':
                        this.destroyNext(errors);
                        break;
                    case 'clear':
                        for (const _ of patch.destroyed) {
                            if (this.stopped) break;
                            this.destroyNext(errors);
                        }
                        break;
                }
                if (errors.length) throw new AggregateError(errors, 'component cleanup failed');
            }
            check(!this.stopped, 'instance closed during renderer callback');
        } finally {
            this.inPatch = false;
            const finish = this.closing;
            this.closing = undefined;
            finish?.(errors);
        }
        return b;
    }
    /**
     * Execute a guest mutation, track host requests, apply UI patches and reconcile pending work.
     * @param {Call['op']} op - ABI export name.
     * @param {Uint8Array} [input] - Staging payload.
     * @param {number[]} [args] - Numeric ABI arguments.
     * @param {boolean} [execution=false] - Whether to decode an execution outcome.
     * @returns {Promise<{output: Uint8Array, execution: Execution | undefined, patches: HostBatch}>} Mutation output and patches.
     * @throws Rejects VM faults and closes on post-execution invariant violations.
     */
    private async mutate(op: Call['op'], input?: Uint8Array, args?: number[], execution = false) {
        await this.publishHostHandlers();
        let output: Uint8Array;
        // Once a resume is attempted the prior pause may have been consumed,
        // even on guest failure. Successful execution results establish the new state.
        if (op === 'nexa_resume' && input?.length === 8 && input.every(b => b === 0))
            this.quantumPaused = false;
        try {
            output = await this.raw(op, input, args);
        }
        catch (e) {
            if (e instanceof VmError && !this.stopped) {
                try {
                    await this.refreshPending();
                    if (this.nsiEndpoints.size) await this.syncNsiSubscriptions(false);
                }
                catch (err) {
                    this.fatal(err);
                }
            }
            throw e;
        }
        try {
            let result: Execution | undefined;
            if (execution) {
                result = decodeExecution(output);
                this.quantumPaused = result.kind === 'paused';
                if (result.kind === 'host') {
                    const r = result.request;
                    const origin = readText(await this.raw('nexa_pending_origin', seq(r.sequence)));
                    const request: Request = { ...r, origin: origin ? path(origin) : null };
                    this.validateHostRequest(request);
                    check(!this.pending.has(r.sequence), 'duplicate pending request');
                    /**
                     * Recursively freeze request argument objects before exposing them to the host.
                     * @param {unknown} x - Candidate nested argument.
                     * @returns {void} Freezes object descendants in place.
                     */
                    const freeze = (x: unknown): void => {
                        if (x && typeof x === 'object') {
                            for (const v of Object.values(x))
                                freeze(v);
                            Object.freeze(x);
                        }
                    };
                    freeze(request.args);
                    const frozen = Object.freeze(request);
                    this.pending.set(r.sequence, { request: frozen, controller: new AbortController(), started: false });
                    result = { kind: 'host', request: frozen };
                } else if (result.kind === 'nsi') {
                    const r = result.request;
                    check(this.nsiEndpoints.has(r.contract) && /^nsi-function\s/.test(r.contract), 'unknown NSI function');
                    check(!this.nsiPending.has(r.sequence) && !this.pending.has(r.sequence), 'duplicate NSI request');
                    this.nsiPending.set(r.sequence, { request: r, started: false });
                }
            }
            if (op === 'nexa_ui_unmount' || (op === 'nexa_reject' && input?.length === 8 && input.every(b => b === 0)))
                this.quantumPaused = false;
            const patches = await this.drain();
            await this.refreshPending();
            if (this.nsiEndpoints.size) await this.syncNsiSubscriptions(false);
            check(!this.stopped, 'instance closed');
            return { output, execution: result, patches };
        }
        catch (e) {
            return this.fatal(e);
        }
    }
    private async nsiCall(operation: number, token: bigint, row: string, input = new Uint8Array()): Promise<Uint8Array> {
        const provider = this.nsiEndpoints.get(row);
        check(provider !== undefined, 'unknown NSI provider contract');
        const [output] = await this.channel.send({ nsiCommand: { provider, operation, token, row, input } });
        check(output.length >= 1 && (output[0] === 0 || (output[0] === 1 && output.length === 1)), 'invalid NSI provider reply');
        return output;
    }
    private async nsiControl(operation: number, token: bigint, row: string) {
        const output = await this.nsiCall(operation, token, row);
        check(output.length === 1 && output[0] === 0, 'invalid NSI control response');
    }
    private async syncNsiSubscriptions(poll: boolean) {
        const r = new Reader(await this.raw('nexa_nsi_subscriptions'));
        const canPoll = r.u8();
        check(canPoll <= 1, 'invalid NSI poll flag');
        const committed = new Map<bigint, string>();
        while (r.remaining) {
            const token = r.uint(8), row = nsiRow(r);
            check(token > 0n && !committed.has(token) && /^(nsi-event|host-event)\s/.test(row) && this.nsiEndpoints.has(row), 'invalid NSI subscription');
            committed.set(token, row);
        }
        for (const [token, row] of this.nsiSubscriptions) if (committed.get(token) !== row) {
            await this.nsiControl(NsiOp.Unsubscribe, token, row);
            this.nsiSubscriptions.delete(token);
        }
        for (const [token, row] of committed) if (!this.nsiSubscriptions.has(token)) {
            await this.nsiControl(NsiOp.Subscribe, token, row);
            this.nsiSubscriptions.set(token, row);
        }
        if (poll && canPoll) for (const [token, row] of committed) {
            const output = await this.nsiCall(NsiOp.PollEvent, token, row);
            if (output[0] === 0) {
                // Decode with the existing value codec, then let the VM check the exact event signature.
                const args = decodeValues(new Reader(output.subarray(1), true));
                await this.raw('nexa_nsi_event_enqueue', encodeValues(args, new Writer().uint(token, 8)));
            }
        }
    }
    private async serviceNsi(request: NsiRequest): Promise<{ execution: Execution; patches: HostBatch }> {
        const deadline = Date.now() + this.hostTimeout;
        const p = this.nsiPending.get(request.sequence);
        check(p && p.request === request && !p.started, 'stale NSI request');
        let prepared: Uint8Array | undefined;
        try {
            for (;;) {
                const turn = await this.serial(async () => {
                    check(this.nsiPending.get(request.sequence) === p, 'NSI request ended');
                    check(Date.now() < deadline, 'NSI provider timeout');
                    if (!prepared) {
                        const first = !p.started;
                        p.started = true;
                        const output = await this.nsiCall(first ? NsiOp.Call : NsiOp.PollCall, request.sequence, request.contract, first ? encodeValues(request.args, new Writer(true)) : new Uint8Array());
                        if (output[0] === 1) {
                            check(request.contract.trim().split(/\s+/)[5] === 'async', 'synchronous NSI call returned pending');
                            return undefined;
                        }
                        const values = decodeValues(new Reader(output.subarray(1), true));
                        check(values.length <= 1, 'invalid NSI response arity');
                        prepared = encodeValues(values, new Writer().uint(request.sequence, 8));
                        p.started = false;
                    }
                    try {
                        const result = await this.mutate('nexa_resume_nsi', prepared, undefined, true);
                        return { execution: result.execution!, patches: result.patches };
                    } catch (error) {
                        // A prepared result is never obtained twice. Retry only temporary VM-state conflicts.
                        if (error instanceof VmError && this.nsiPending.get(request.sequence) === p &&
                            ['view suspended', 'window suspended', 'synchronous host call still pending', 'drain UI patches first'].includes(error.message)) return undefined;
                        throw error;
                    }
                });
                if (turn) return turn;
                // Do not monopolize the guest command queue while the provider is pending.
                await new Promise<void>(resolve => setTimeout(resolve, 10));
            }
        } catch (error) {
            if (!this.stopped && this.nsiPending.get(request.sequence) === p) {
                await this.serial(async () => {
                    if (this.nsiPending.get(request.sequence) !== p) return;
                    try { await this.mutate('nexa_reject_nsi', seq(request.sequence)); }
                    catch (e) { this.fatal(e); }
                });
            }
            throw error;
        }
    }
    /** Service built-in text requests outside the guest command queue. */
    private async autoText(turn: { execution: Execution; patches: HostBatch }): Promise<{ execution: Execution; patches: HostBatch; batches?: readonly HostBatch[] }> {
        const batches: HostBatch[] = [];
        while (turn.execution.kind === 'nsi' || (turn.execution.kind === 'host' && (isTextRequest(turn.execution.request.functionId) || isFsRequest(turn.execution.request.functionId) || isNetworkRequest(turn.execution.request.functionId)))) {
            if (turn.patches.patches.length) batches.push(turn.patches);
            turn = turn.execution.kind === 'nsi' ? await this.serviceNsi(turn.execution.request) : await this.serviceOnce(turn.execution.request);
        }
        // Every intermediate batch has already reached onPatches. Pull-style renderers
        // can use the ordered batches instead of only the final patch batch.
        if (batches.length) return { ...turn, batches: [...batches, turn.patches] };
        return turn;
    }
    /**
     * Queue an execution-producing guest operation.
     * @param {Call['op']} op - ABI export name.
     * @param {Uint8Array} [input] - Staged bytes.
     * @param {number[]} [args] - ABI arguments.
     * @throws Rejects command or guest failures.
     */
    private turn(op: Call['op'], input?: Uint8Array, args?: number[]) {
        return this.serial(
            async () => {
                if (op === 'nexa_poll' && this.nsiEndpoints.size) await this.syncNsiSubscriptions(true);
                const r = await this.mutate(op, input, args, true);
                return { execution: r.execution!, patches: r.patches };
            }).then(turn => this.autoText(turn));
    }
    /**
     * Queue a guest operation that returns UI patches without an execution outcome.
     * @param {Call['op']} op - ABI export name.
     * @param {Uint8Array} [input] - Staged bytes.
     * @param {number[]} [args] - ABI arguments.
     * @throws Rejects command or guest failures.
     */
    private action(op: Call['op'], input?: Uint8Array, args?: number[]) {
        return this.serial(
            async () => (await this.mutate(op, input, args)).patches);
    }
    /** Continue the next bytecode quantum of a paused task. */
    resumeExecution() {
        return this.turn('nexa_resume', seq(0n));
    }
    /** Stop a paused task and roll back its uncommitted turn. */
    stopExecution() {
        return this.action('nexa_reject', seq(0n));
    }
    /**
     * The argument types the program declares for the host event `alias::name`,
     * or undefined if it does not declare it.
     */
    eventArguments(event: string): readonly string[] | undefined {
        return this.hostEvents[declarationKey(event)]?.args;
    }
    /**
     * Emit a host event listed in `events`. Subscribed handlers run at the next `pump`.
     * @param {string} event - `alias::name`.
     * @param {readonly Value[]} [args=[]] - Values of the declared types.
     * @returns {Promise<number>} Subscriptions that received it; 0 if the program does not listen.
     * @throws If the event is not listed, the values do not match, or the guest fails.
     */
    async emit(event: string, ...args: readonly Value[]): Promise<number> {
        const key = declarationKey(event);
        check((this.options.events ?? []).some(listed => declarationKey(listed) === key),
            `event ${event} is not listed in events`);
        const name = textBytes(event);
        const captured = snapshotValues(args);
        return this.serial(async () => {
            const { output } = await this.mutate('nexa_host_event',
                encodeValues(captured, new Writer().uint(BigInt(name.length), 8).raw(name)));
            const reader = new Reader(output);
            const received = Number(reader.uint(4));
            reader.end();
            return received;
        });
    }
    /**
     * Invoke an exported guest function by its numeric identifier.
     * @param {bigint} id - Function identifier.
     * @param {readonly Value[]} [args=[]] - Typed function arguments.
     * @throws On invalid encoding or rejected guest invocation.
     */
    invoke(id: bigint, args: readonly Value[] = []) {
        return this.turn('nexa_invoke', encodeValues(args, new Writer().id(id)));
    }
    /**
     * Mount the application root view.
     * @throws Rejects invalid lifecycle transitions or guest failures.
     */
    mount() {
        // The VM distinguishes a headless virtual root from a visual root.
        return this.action('nexa_ui_mount');
    }
    /**
     * Unmount the application UI.
     * @throws Rejects invalid lifecycle transitions or guest failures.
     */
    unmount() {
        return this.action('nexa_ui_unmount');
    }
    /**
     * Suspend the application UI lifecycle.
     * @throws Rejects invalid lifecycle transitions or guest failures.
     */
    suspend() {
        return this.action('nexa_ui_suspend');
    }
    /**
     * Resume the application UI lifecycle.
     * @throws Rejects invalid lifecycle transitions or guest failures.
     */
    resume() {
        return this.action('nexa_ui_resume');
    }
    /** Check whether this exact rendered instance still belongs to the live tree. */
    isComponentLive(identity: ComponentIdentity): boolean {
        return !this.stopped && this.state.isComponentLive(identity);
    }

    /** Dispatch using the route captured at listener registration. Capture generation at event arrival
     * if the host defers forwarding; never reconstruct a route from a node number. */
    async dispatchRoute(route: EventRoute, args: readonly Value[] = [], generation = this.generation) {
        const captured = snapshotValues(args);
        return this.serial(async () => {
            const r = await this.mutate('nexa_ui_dispatch', this.state.routedEvent(route, generation, captured), undefined, true);
            return { execution: r.execution!, patches: r.patches };
        }).then(turn => this.autoText(turn));
    }

    /** Queue an event with the same listener-lifetime and generation checks as dispatchRoute. */
    async enqueueRoute(route: EventRoute, args: readonly Value[] = [], generation = this.generation) {
        const captured = snapshotValues(args);
        return this.serial(async () => (await this.mutate('nexa_event_enqueue',
            this.state.routedEvent(route, generation, captured))).patches);
    }

    /**
     * Low-level dispatch for trusted protocol clients. Renderers should use dispatchRoute.
     * Dispatch a typed event using its captured generation and listener route.
     * @param {bigint} generation - Generation captured when accepting the event.
     * @param {number} node - Local node handle.
     * @param {bigint} event - Registered event identifier.
     * @param {readonly Value[]} [args=[]] - Typed event payload.
     * @throws On invalid values, stale listeners or guest failures.
     */
    async dispatch(generation: bigint, node: number, event: bigint, args: readonly Value[] = []) {
        const captured = snapshotValues(args);
        return this.serial(
            async () => {
                const r = await this.mutate('nexa_ui_dispatch', this.state.event(generation, node, event, captured), undefined, true);
                return { execution: r.execution!, patches: r.patches };
            }).then(turn => this.autoText(turn));
    }
    /**
     * Low-level queue for trusted protocol clients. Renderers should use enqueueRoute.
     * Queue a typed UI event without executing it immediately.
     * @param {bigint} generation - Captured UI generation.
     * @param {number} node - Local node handle.
     * @param {bigint} event - Registered event identifier.
     * @param {readonly Value[]} [args=[]] - Typed payload.
     * @throws On invalid values, stale listeners or guest failures.
     */
    async enqueue(generation: bigint, node: number, event: bigint, args: readonly Value[] = []) {
        const captured = snapshotValues(args);
        return this.serial(
            async () => (await this.mutate('nexa_event_enqueue', this.state.event(generation, node, event, captured))).patches);
    }
    /**
     * Advance the host-driven guest clock by a bounded interval.
     * @param {number} ms - Elapsed milliseconds, representable as an unsigned 32-bit integer.
     * @throws On invalid interval or guest failure.
     */
    advanceClock(ms: number) {
        return this.action('nexa_clock_advance', undefined, [integer(ms, 0xffff_ffff)]);
    }
    /**
     * Execute one scheduler polling turn.
     * @throws Rejects command or guest failures.
     */
    poll() {
        return this.turn('nexa_poll');
    }

    /**
     * Drive at most the requested number of scheduler turns, stopping at idle or a host request.
     * By default also stops at a quantum pause. A logic-only host may opt into
     * continuing a paused turn across bounded cycles, without replenishing lifetime fuel.
     * @param {number} [max=16] - Maximum turns (1 through the JavaScript array-length limit).
     * @param {boolean} [resumePaused=false] - Resume retained quantum pauses, including from earlier cycles.
     * @throws Rejects invalid bounds or polling failures.
     */
    async pump(max = 16, resumePaused = false) {
        limit(max, 1, 0xffff_ffff);
        check(!this.stopped && !this.inPatch, 'instance closed or reentrant renderer');
        const turns = [];
        for (let i = 0; i < max; i++) {
            // Serialize complete pump turns, including automatic text service,
            // separately from the guest queue: responses and cancellation must
            // still be able to enter that queue while a provider is pending.
            const run = () => resumePaused ? this.serial(async () => {
                    // Read the pause state only when this command reaches the
                    // head of the queue, after all preceding mutations.
                    if (!this.quantumPaused && this.nsiEndpoints.size) await this.syncNsiSubscriptions(true);
                    const r = this.quantumPaused
                        ? await this.mutate('nexa_resume', seq(0n), undefined, true)
                        : await this.mutate('nexa_poll', undefined, undefined, true);
                    return { execution: r.execution!, patches: r.patches };
                }).then(turn => this.autoText(turn)) : this.poll();
            const turn = this.pumpTail ? this.pumpTail.then(run) : run();
            const tail = turn.catch(() => {});
            this.pumpTail = tail;
            const t = await turn.finally(() => {
                if (this.pumpTail === tail) this.pumpTail = undefined;
            });
            turns.push(t);
            const paused = t.execution.kind === 'paused' && resumePaused;
            if (t.execution.kind !== 'completed' && t.execution.kind !== 'waiting' && !paused)
                break;
        }
        return turns;
    }
    /**
     * Open an additional view root from a registered component.
     * @param {bigint} component - Component identifier.
     * @returns {Promise<{handle: bigint, patches: HostBatch}>} View handle and patches.
     * @throws Rejects invalid component or guest failures.
     */
    openView(component: bigint) {
        if (this.options.uiEnabled !== true) return Promise.reject(Error('UI host required'));
        return this.serial(
            async () => {
                const t = await this.mutate('nexa_view_open', new Writer().id(component).finish());
                const r = new Reader(t.output), handle = r.uint(8);
                r.end();
                return { handle, patches: t.patches };
            });
    }
    /**
     * Close an additional view.
     * @param {bigint} handle - View handle.
     * @throws On invalid handle or guest failure.
     */
    closeView(handle: bigint) {
        return this.action('nexa_view_close', seq(handle));
    }
    /**
     * Suspend the specified view root.
     * @param {bigint} handle - View handle.
     * @throws On invalid handle or lifecycle transition.
     */
    suspendView(handle: bigint) {
        return this.action('nexa_view_suspend', seq(handle));
    }
    /**
     * Resume the specified view root.
     * @param {bigint} handle - View handle.
     * @throws On invalid handle or lifecycle transition.
     */
    resumeView(handle: bigint) {
        return this.action('nexa_view_resume', seq(handle));
    }
    /**
     * Query the live view roots and their node handles.
     * @throws Rejects malformed responses or guest failures.
     */
    roots() {
        return this.serial(
            // Decode the bounded list of view roots and require full buffer consumption.
            async () => {
                const r = new Reader(await this.raw('nexa_view_roots')), n = r.index(), a: Root[] = [];
                check(r.remaining === n * 16, 'invalid root count');
                const handles = new Set<bigint>(), nodes = new Set<number>();
                for (let i = 0; i < n; i++) {
                    const handle = r.uint(8), node = r.index();
                    check(!handles.has(handle) && !nodes.has(node), 'invalid view root');
                    handles.add(handle);
                    nodes.add(node);
                    a.push({ handle, node });
                }
                r.end();
                return a;
            });
    }
    /**
     * Read the guest's current privacy observations.
     * @returns {Promise<Privacy>} Provider and tri-state signals.
     * @throws Rejects malformed output or guest failure.
     */
    privacy() {
        return this.serial(
            // Validate the exact privacy wire representation before returning host-readable signals.
            async () => {
                const b = await this.raw('nexa_privacy_get');
                check(b.length === 4 && b[0] <= 1 && b.slice(1).every(
                    x => x <= 2), 'invalid privacy state');
                return { provider: b[0] === 1, focused: b[1], visible: b[2], screenLocked: b[3] } as Privacy;
            });
    }
    /**
     * Submit trusted privacy observations to the guest.
     * @param {Privacy} p - Provider availability and tri-state signals.
     * @throws On invalid observations or guest failure.
     */
    updatePrivacy(p: Privacy) {
        check(typeof p.provider === 'boolean', 'privacy provider');
        return this.action('nexa_privacy_update', Uint8Array.of(+p.provider, integer(p.focused, 2), integer(p.visible, 2), integer(p.screenLocked, 2)));
    }
    /**
     * Read the persistent guest state snapshot.
     * @throws Rejects guest or transport failures. The host owns durable storage and identity binding.
     */
    snapshot() {
        return this.serial(
            () => this.raw('nexa_persist_snapshot'));
    }
    /**
     * Restore persistent state from a copied snapshot buffer.
     * @param {Uint8Array} b - Encoded snapshot.
     * @throws On invalid bytes or incompatible guest state.
     */
    restore(b: Uint8Array) {
        return this.action('nexa_persist_restore', binary(b).slice());
    }
    /**
     * Resolve an instance-scoped request by both sequence and object identity.
     * @param {Request} r - Request previously emitted by this instance.
     * @throws If the request is stale or belongs to another instance.
     */
    private current(r: Request) {
        const p = this.pending.get(r.sequence);
        check(p && p.request === r, 'stale or foreign request');
        return p;
    }
    /**
     * Resume a pending host call with a validated typed response; caller must independently authorize manual replies.
     * @param {Request} r - Current request.
     * @param {Value} [v] - Optional typed result.
     * @throws On stale requests, invalid results or guest rejection.
     */
    respond(r: Request, v?: Value) {
        return this.respondOnce(r, v).then(turn => this.autoText(turn));
    }
    private respondOnce(r: Request, v?: Value) {
        const captured = v === undefined ? undefined : snapshotValues([v])[0];
        return this.serial(
            // Validate request identity and result type before resuming the guest.
            async () => {
                this.current(r);
                this.validateHostResult(r.functionId, captured);
                const t = await this.mutate('nexa_resume', encodeValues(captured === undefined ? [] : [captured], new Writer().uint(r.sequence, 8)), undefined, true);
                return { execution: t.execution!, patches: t.patches };
            });
    }
    /**
     * Reject a pending host request.
     * @param {Request} r - Current instance-scoped request.
     * @throws Rejects stale requests or guest failures.
     */
    reject(r: Request) {
        return this.serial(
            // Reject the request only after checking its identity within the queue.
            async () => {
                this.current(r);
                return (await this.mutate('nexa_reject', seq(r.sequence))).patches;
            });
    }
    /**
     * Cancel the pending guest task associated with a host request.
     * @param {Request} r - Current instance-scoped request.
     * @throws Rejects stale requests or guest failures.
     */
    cancel(r: Request) {
        return this.serial(
            // Cancel the request only after checking its identity within the queue.
            async () => {
                this.current(r);
                return (await this.mutate('nexa_task_cancel', seq(r.sequence))).patches;
            });
    }

    /**
     * Run an authorized host handler once outside the guest command queue; retain a validated reply for explicit resume.
     * @param {Request} r - Current instance-scoped request.
     * @throws Rejects missing authorization, denial, repeated execution, timeout, cancellation or invalid result.
     * Starts a bounded host operation; external work must cooperate with cancellation.
     */
    async handle(r: Request): Promise<Value | undefined> {
        const p = this.current(r);
        check(!p.started, 'request already being handled');
        const fs = isFsRequest(r.functionId);
        const provider = fs ? this.fsProviders.get(requestToken(r)) : undefined;
        const net=isNetworkRequest(r.functionId);
        const netProvider=net?this.networkProviders.get(networkProtocol(r.functionId)):undefined;
        const handler: HostHandler | undefined = fs ? (provider ? (r, signal) => callProvider(r,provider,signal) : undefined) : net ? (netProvider ? (r,signal)=>this.handleNetwork(r,netProvider,signal) : undefined) : this.handlers.get(r.functionId);
        check(handler && (fs || net || isTextRequest(r.functionId) || this.options.authorize), 'missing handler or authorization policy');
        p.started = true;
        const signal = p.controller.signal;
        const timer = setTimeout(
            () => p.controller.abort(Error('host handler timeout')), this.hostTimeout);
        let abort!: () => void;
        try {
            const cancelled = new Promise<never>(
                (_, reject) => {
                    abort =
                        () => reject(signal.reason ?? Error('request cancelled'));
                    signal.addEventListener('abort', abort, { once: true });
                    if (signal.aborted)
                        abort();
                });
            const work = (
                // Validate and authorize the request before invoking the registered host handler.
                async () => {
                    this.validateHostRequest(r);
                    if (!fs && this.options.authorize)
                        check(await this.options.authorize(r), 'host request denied');
                    check(!signal.aborted, 'request cancelled');
                    // Overrides must not bypass the built-in text capability policy.
                    if (r.functionId === TEXT_PRINT || r.functionId === TEXT_PRINT_LINE)
                        check(this.options.textOutputEnabled !== false, 'text output disabled by host');
                    else if (isTextRequest(r.functionId))
                        check(this.options.textInputEnabled !== false, 'text input disabled by host');
                    return handler(r, signal);
                })();
            const result = await Promise.race([work, cancelled]);
            check(!signal.aborted, 'request cancelled');
            this.validateHostResult(r.functionId, result);
            const copy = result === undefined ? undefined : structuredClone(result);
            p.reply = { value: copy };
            return result;
        }
        finally {
            clearTimeout(timer);
            signal.removeEventListener('abort', abort);
        }
    }

    /**
     * Execute an authorized handler once and resume the VM; retry uses the prepared reply rather than repeating external work.
     * @param {Request} r - Current instance-scoped request.
     * @throws Rejects stale requests, failed handlers or blocked resume; rejects the guest request after handler failure when still live.
     */
    async service(r: Request) {
        return this.autoText(await this.serviceOnce(r));
    }
    private async serviceOnce(r: Request) {
        const p = this.current(r);
        if (!p.reply) {
            check(!p.started, 'handler already in progress or failed');
            try {
                await this.handle(r);
            }
            catch (e) {
                if (this.pending.get(r.sequence) === p)
                    await this.reject(r);
                throw e;
            }
        }
        check(p.reply, 'host reply not prepared');
        return this.respondOnce(r, p.reply.value);
    }

    /**
     * Advance the host-driven clock and perform a bounded polling cycle.
     * @param {number} milliseconds - Elapsed time in milliseconds.
     * @param {number} [max=16] - Maximum polling turns.
     * @returns {Promise<Array<{execution: Execution, patches: HostBatch}>>} Ordered execution turns.
     * @throws Rejects invalid time or polling limits and guest failures.
     */
    async tick(milliseconds: number, max = 16) {
        await this.advanceClock(milliseconds);
        return this.pump(max);
    }
}
