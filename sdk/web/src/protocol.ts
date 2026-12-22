/**
 * Decodes VM responses and validates UI patches and events before host dispatch.
 * @module
 */
import { readText, Reader, Writer, check, getValue, decodeValues, encodeValues, isScalar, matchValues, type Value } from './codec.js';
import { Registry, type Request } from './registry.js';
export interface NsiRequest { sequence: bigint; contract: string; args: readonly Value[] }
export function nsiRow(r: Reader): string { return readText(r.raw(Number(r.uint(4)))); }
/** Decoded execution outcome: completed, idle, paused, waiting for a stack, or awaiting a host request. */
export type Execution = {
    kind: 'completed';
    value?: Value;
} | {
    kind: 'idle';
} | {
    kind: 'paused';
} | {
    kind: 'waiting';
} | {
    kind: 'host';
    request: Request;
} | {
    kind: 'nsi';
    request: NsiRequest;
};

/**
 * Decodes the VM execution status and its associated payload.
 * @param data - Encoded execution response (Uint8Array).
 * @returns Execution representing completion, idle, pause, stack wait or a host request.
 * @throws Error for malformed data, unsupported status or a zero request sequence.
 */
export function decodeExecution(data: Uint8Array): Execution {
    const r = new Reader(data);
    const s = r.u8();
    if (s === 0) {
        const value = r.remaining ? getValue(r) : undefined;
        r.end();
        return { kind: 'completed', value };
    }
    if (s === 3) {
        r.end();
        return { kind: 'paused' };
    }
    if (s === 4) {
        r.end();
        return { kind: 'waiting' };
    }
    if (s === 2) {
        r.end();
        return { kind: 'idle' };
    }
    check(s === 1 || s === 5, 'invalid execution status');
    const sequence = r.uint(8);
    check(sequence > 0n, 'zero request sequence');
    if (s === 5) return { kind: 'nsi', request: { sequence, contract: nsiRow(r), args: decodeValues(r) } };
    return { kind: 'host', request: { sequence, functionId: r.id(), origin: null, args: decodeValues(r) } };
}
/** Validated incremental UI operation delivered to the renderer. */
export type Patch = {
    kind: 'clear';
} | {
    kind: 'create';
    node: number;
    component: bigint;
    parent: number | null;
    slot: bigint | null;
    sensitive: boolean;
} | {
    kind: 'set';
    node: number;
    property: bigint;
    value: Value;
} | {
    kind: 'listen';
    node: number;
    event: bigint;
} | {
    kind: 'unlisten';
    node: number;
    event: bigint;
} | {
    kind: 'remove';
    node: number;
} | {
    kind: 'move';
    node: number;
    index: number;
};
/** Ordered renderer changes associated with a UI generation. */
export interface Batch {
    /** Generation used for stale-event validation. */
    generation: bigint;
    /** Ordered renderer operations. */
    patches: readonly Patch[];
}

/** Stands for the missing parent of a root. */
const noParent = (1n << 64n) - 1n;

/**
 * Decodes a bounded batch of guest UI patches.
 * @param data - Encoded patch batch (Uint8Array).
 * @returns Batch with the generation and decoded patches.
 * @throws Error for malformed data, unknown patch tags, invalid parent/slot pairs or excessive patch count.
 */
export function decodeBatch(data: Uint8Array): Batch {
    const r = new Reader(data), generation = r.uint(8), n = r.index(), patches: Patch[] = [];
    check(n <= r.remaining, 'invalid patch count');
    for (let i = 0; i < n; i++) {
        const t = r.u8();
        switch (t) {
            case 0:
                patches.push({ kind: 'clear' });
                break;
            case 1: {
                const node = r.index(), component = r.id(), p = r.uint(8), s = r.uint(16);
                check((p === noParent) === (s === 0n) && (s === 0n || p <= BigInt(Number.MAX_SAFE_INTEGER)), 'invalid parent/slot');
                patches.push({ kind: 'create', node, component, parent: s === 0n ? null : Number(p), slot: s === 0n ? null : s, sensitive: r.bool() });
                break;
            }
            case 2: {
                const node = r.index(), property = r.id(), v = getValue(r);
                check(isScalar(v.type), 'non-scalar UI value');
                patches.push({ kind: 'set', node, property, value: v });
                break;
            }
            case 3:
                patches.push({ kind: 'listen', node: r.index(), event: r.id() });
                break;
            case 6:
                patches.push({ kind: 'unlisten', node: r.index(), event: r.id() });
                break;
            case 4:
                patches.push({ kind: 'remove', node: r.index() });
                break;
            case 5:
                patches.push({ kind: 'move', node: r.index(), index: r.index() });
                break;
            default: throw Error('invalid patch tag');
        }
    }
    r.end();
    return { generation, patches };
}
/** Host-local identities are not guest handles or persistent application IDs. */
export interface ComponentIdentity {
    readonly vmInstanceId: bigint;
    readonly instanceId: bigint;
    readonly componentTypeId: bigint;
    readonly node: number;
}

/** A capability for one listener lifetime, revoked on unlisten or removal. */
export interface EventRoute {
    readonly identity: ComponentIdentity;
    readonly event: bigint;
    readonly listenerId: bigint;
}

type WithIdentity<P> = P extends { kind: 'clear' } ? P & { readonly destroyed: readonly ComponentIdentity[] } :
    P extends { kind: 'listen' | 'unlisten' } ? P & { readonly identity: ComponentIdentity; readonly route: EventRoute } :
    P & { readonly identity: ComponentIdentity };
export type HostPatch = WithIdentity<Patch>;
export interface HostBatch extends Batch {
    readonly vmInstanceId: bigint;
    readonly patches: readonly HostPatch[];
}

// IDs are diagnostic within this SDK module's lifetime, not cross-process identifiers.
let nextVmInstanceId = 0n;
export function allocateVmInstanceId(): bigint { return ++nextVmInstanceId; }

type Node = {
    identity: ComponentIdentity;
    component: bigint;
    parent: number | null;
    sensitive: boolean;
    listeners: Map<bigint, EventRoute>;
};

/** Independently checks guest patches before giving a complete batch to the renderer. */
export class PatchState {
    private nodes = new Map<number, Node>();
    private order: number[] = [];
    private gen = 0n;
    private nextIdentity = 0n;
    private nextListener = 0n;

    /**
     * Creates an empty patch validator using host component contracts.
     * @param registry - Registry used to validate guest component and event IDs.
     */
    constructor(private readonly registry: Registry, private readonly vmInstanceId = allocateVmInstanceId()) {
    }

    get generation() {
        return this.gen;
    }

    /** Reverse preorder releases descendants before their parents. */
    destructionOrder(): readonly ComponentIdentity[] {
        return Object.freeze(this.order.slice().reverse().map(id => this.nodes.get(id)!.identity));
    }

    /**
     * Resets the tracked UI state and generation.
     * @remarks Removes all nodes and ordering entries and resets the generation to zero.
     */
    clear() {
        this.nodes.clear();
        this.order.length = 0;
        this.gen = 0n;
    }

    /**
     * Validates a complete UI patch batch before committing its structural state.
     * @param batch - Batch containing generation and ordered patches.
     * @throws Error for stale or invalid generations, unknown contracts, invalid structural changes, invalid values or exceeded limits.
     * @remarks Commits node, listener, ordering and generation changes only after all checks succeed.
     */
    apply(batch: Batch) {
        const structural = batch.patches.some(
            p => ['create', 'remove', 'move', 'listen', 'unlisten'].includes(p.kind));
        check(batch.generation === (structural ? this.gen + 1n : this.gen), 'invalid patch generation');
        // Work on a separate node map and listener sets so rejected batches cannot partially mutate committed state.
        const nodes = new Map([...this.nodes].map(
            ([k, v]) => [k, { ...v, listeners: new Map(v.listeners) }])), order = this.order.slice();
        /**
         * Resolves a node in the tentative patch state.
         * @param id - Node identifier (number).
         * @returns Tracked Node.
         * @throws Error if the node does not exist.
         */
        const node = (id: number) => {
            const n = nodes.get(id);
            check(n, 'unknown node');
            return n;
        };
        let nextIdentity = this.nextIdentity, nextListener = this.nextListener;
        const patches: HostPatch[] = [];
        // Removed nodes leave the order together, and children are counted once, so that
        // removing a large view does not search it again for every node.
        const removed = new Set<number>();
        const flush = () => {
            if (!removed.size) return;
            const kept = order.filter(id => !removed.has(id));
            order.length = 0;
            for (const id of kept) order.push(id);
            removed.clear();
        };
        const children = new Map<number, number>();
        for (const { parent } of nodes.values())
            if (parent !== null) children.set(parent, (children.get(parent) ?? 0) + 1);
        for (const p of batch.patches) {
            if (p.kind !== 'clear') check(Number.isSafeInteger(p.node) && p.node >= 0, 'invalid node ID');
            // Resolve removals against the old node, before a later create can reuse its handle.
            const previous = p.kind === 'clear' || p.kind === 'create' ? undefined : node(p.node);
            let route: EventRoute | undefined;
            switch (p.kind) {
                case 'clear':
                    check(batch.patches.length === 1, 'mixed clear batch');
                    patches.push(Object.freeze({ ...p, destroyed: this.destructionOrder() }));
                    nodes.clear();
                    order.length = 0;

                    break;
                case 'create': {
                    check(!nodes.has(p.node), 'duplicate node');
                    if (removed.has(p.node)) flush();

                    this.registry.component(p.component);
                    if (p.parent !== null) {
                        const parent = node(p.parent);
                        check(Object.values(this.registry.component(parent.component).slots).some(
                            s => s.id === p.slot), 'unknown parent slot');
                        // A descendant must retain the sensitivity protection of its parent.
                        check(!parent.sensitive || p.sensitive, 'lost sensitive inheritance');
                    }
                    const identity = Object.freeze({ vmInstanceId: this.vmInstanceId, instanceId: ++nextIdentity,
                        componentTypeId: p.component, node: p.node });
                    nodes.set(p.node, { identity, component: p.component, parent: p.parent, sensitive: p.sensitive, listeners: new Map() });
                    if (p.parent !== null) children.set(p.parent, (children.get(p.parent) ?? 0) + 1);
                    order.push(p.node);
                    break;
                }
                case 'set': {
                    const c = this.registry.component(node(p.node).component), prop = Object.values(c.properties).find(
                        x => x.id === p.property);
                    check(prop, 'unknown property');
                    matchValues([prop.type], [p.value]);
                    break;
                }
                case 'listen': {
                    const n = node(p.node);
                    check(Object.values(this.registry.component(n.component).events).some(
                        x => x.id === p.event) && !n.listeners.has(p.event), 'unknown or duplicate listener');

                    route = Object.freeze({ identity: n.identity, event: p.event, listenerId: ++nextListener });
                    n.listeners.set(p.event, route);
                    break;
                }
                case 'unlisten':
                    route = previous!.listeners.get(p.event);
                    check(route && previous!.listeners.delete(p.event), 'unknown listener removal');

                    break;
                case 'remove': {
                    const { parent } = node(p.node);
                    // Require child removal first to prevent orphaned nodes.
                    check(!children.get(p.node), 'parent removed before child');
                    if (parent !== null) children.set(parent, children.get(parent)! - 1);
                    nodes.delete(p.node);
                    removed.add(p.node);
                    break;
                }
                case 'move':
                    node(p.node);
                    flush();
                    check(p.index < order.length, 'move index');
                    order.splice(order.indexOf(p.node), 1);
                    order.splice(p.index, 0, p.node);
                    break;
            }
            if (p.kind !== 'clear') {
                const identity = (previous ?? node(p.node)).identity;
                if (p.kind === 'listen' || p.kind === 'unlisten')
                    patches.push(Object.freeze({ ...p, identity, route: route! }));
                else if (p.kind === 'set')
                    patches.push(Object.freeze({ ...p, value: Object.freeze({ ...p.value }), identity }));
                else
                    patches.push(Object.freeze({ ...p, identity }));
            }
        }

        flush();
        // Validate preorder traversal by tracking the active ancestor chain.
        const ancestors: number[] = [];
        for (const id of order) {
            const p = node(id).parent;
            if (p === null)
                ancestors.length = 0;
            else {
                while (ancestors.length && ancestors.at(-1) !== p)
                    ancestors.pop();
                check(ancestors.length > 0, 'invalid preorder');
            }
            ancestors.push(id);
        }
        // Commit the tentative state only after the entire batch has passed validation.
        this.nodes = nodes;
        this.order = order;
        this.gen = batch.generation;
        this.nextIdentity = nextIdentity;
        this.nextListener = nextListener;
        return Object.freeze({ vmInstanceId: this.vmInstanceId, generation: this.gen, patches: Object.freeze(patches) });
    }

    isComponentLive(identity: ComponentIdentity): boolean {
        return this.nodes.get(identity.node)?.identity === identity;
    }

    /** Validate the exact listener object, not just its recyclable node/event numbers. */
    routedEvent(route: EventRoute, generation: bigint, args: readonly Value[]) {
        const n = this.nodes.get(route?.identity?.node);
        check(n && n.listeners.get(route.event) === route, 'stale or foreign event route');
        return this.event(generation, route.identity.node, route.event, args);
    }

    /**
     * Validates and encodes an event from the current UI generation.
     * @param generation - UI generation (bigint).
     * @param node - Target node identifier (number).
     * @param event - Event identifier (bigint).
     * @param args - Readonly array of typed Value arguments.
     * @returns Uint8Array containing the encoded event payload.
     * @throws Error for stale generations, unknown listeners or events, or invalid arguments.
     */
    event(generation: bigint, node: number, event: bigint, args: readonly Value[]) {
        // Reject events from obsolete render generations before resolving the listener.
        check(generation === this.gen, 'stale event generation');
        const n = this.nodes.get(node);
        check(n && n.listeners.has(event), 'unknown listener');
        const e = Object.values(this.registry.component(n.component).events).find(
            e => e.id === event);
        check(e, 'unknown event');
        matchValues(e.args, args);
        return encodeValues(args, new Writer().uint(generation, 8).uint(BigInt(node), 8).id(event));
    }
}
