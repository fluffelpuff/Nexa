import { MAX_PATH } from './limits.js';
/**
 * Normalizes host contracts and enforces function, component and library permissions.
 * @module
 */
import { bigintRange, canonicalType, check, FORMAT_COUNT, isScalar, matchValues, type Value } from './codec.js';
/** Typed host function declaration, separate from its implementation and authorization. */
export interface FunctionContract {
    id: bigint;
    args: readonly string[];
    result: string;
}
/** Host component definition with typed properties, events and slots. */
export interface ComponentContract {
    /** The name NX# uses for the component; filled in by the registry. */
    name?: string;
    id: bigint;
    properties: Readonly<Record<string, {
        id: bigint;
        type: string;
    }>>;
    events: Readonly<Record<string, {
        id: bigint;
        args: readonly string[];
    }>>;
    slots: Readonly<Record<string, {
        id: bigint;
    }>>;
}
/** Explicit authorization for a library to call a registered host function. */
export interface LibraryGrant {
    library: string;
    id: bigint;
}
/** Trusted host declarations and optional explicit library grants. */
export interface Contracts {
    functions?: Readonly<Record<string, FunctionContract>>;
    components?: Readonly<Record<string, ComponentContract>>;
    libraryGrants?: readonly LibraryGrant[];
}
/** Guest host-call request correlated by sequence and origin. */
export interface Request {
    /** Request sequence used to correlate the response. */
    sequence: bigint;
    /** Registered function requested by the guest. */
    functionId: bigint;
    /** Originating library path, or null for the root application. */
    origin: string | null;
    /** Validated arguments in signature order. */
    args: readonly Value[];
}
/** Trusted implementation returning a typed result or a promise; receives a cancellation signal. */
export type HostHandler = (request: Request, signal: AbortSignal) => Value | undefined | Promise<Value | undefined>;

/**
 * Validates an identifier against the contract naming grammar.
 * @param s - Candidate identifier (string).
 * @returns The validated identifier (string).
 * @throws Error for invalid syntax or length.
 */
const name = (s: string) => {
    check(s.length <= FORMAT_COUNT && /^[A-Za-z_][A-Za-z0-9_]*$/.test(s), 'invalid contract name');
    return s;
};

/**
 * Validates a slash-separated contract namespace or library path.
 * @param s - Candidate path (string).
 * @returns The validated path (string).
 * @throws Error for an invalid path length or segment.
 */
export const path = (s: string) => {
    // Import/library path length follows the NXBC wire field.
    check(typeof s === 'string' && s.length <= MAX_PATH, 'invalid path');
    s.split('/').forEach(name);
    return s;
};

/**
 * Rejects namespaces reserved for built-in functionality.
 * @param p - Validated namespace path (string).
 * @returns The non-reserved path (string).
 * @throws Error if the first segment is std or core.
 */
const nonReserved = (p: string) => {
    check(!['std', 'core'].includes(p.split('/')[0]), 'reserved namespace');
    return p;
};

/**
 * Canonicalizes argument type descriptors within the contract arity limit.
 * @param a - Readonly array of type strings.
 * @returns Array of canonical type strings (string[]).
 * @throws Error for excessive arity or an invalid type.
 */
const types = (a: readonly string[]) => {
    check(a.length <= FORMAT_COUNT, 'argument count');
    return a.map(canonicalType);
};

/**
 * Formats argument types for the textual registry protocol.
 * @param a - Readonly array of canonical type strings.
 * @returns Comma-separated types or the empty-list marker (string).
 */
const typeList = (a: readonly string[]) => a.length ? a.join(',') : '-';
/**
 * Splits the canonical contract argument list without splitting nested types.
 * @param text - Comma-separated type expressions, or `-` for an empty list.
 * @returns Individual type expressions.
 * @throws Error if nesting or argument count is invalid.
 */
function contractArgs(text: string): string[] {
    if (text === '-') return [];
    const stack: string[] = [], result: string[] = [];
    let start = 0;
    for (let i = 0; i < text.length; i++) {
        const ch = text[i];
        if (ch === '(' || ch === '[') {
            stack.push(ch);
        } else if (ch === ')' || ch === ']') {
            check(stack.pop() === (ch === ')' ? '(' : '['), 'contract type delimiter');
        } else if (ch === ',' && stack.length === 0) {
            result.push(text.slice(start, i));
            start = i + 1;
            check(result.length < FORMAT_COUNT, 'contract arity');
        }
    }
    check(stack.length === 0, 'contract type delimiter');
    result.push(text.slice(start));
    return result;
}

/** What a program and its libraries declare about their host, as reported by the VM. */
export interface Requirements {
    functions: Record<string, FunctionContract>;
    components: Record<string, ComponentContract>;
    events: Record<string, { id: bigint; args: string[] }>;
}

/** What an application offers the program. Names are the only thing to get right. */
export interface HostBindings {
    /** Implementations by `alias::name`, as declared in `#registry`. */
    functions?: Readonly<Record<string, HostHandler>>;
    /** Names of the host components the renderer implements. */
    components?: readonly string[];
    /** Host events this host can emit, by `alias::name`; granted to the application. */
    events?: readonly string[];
    /** Libraries that may call a host function. */
    libraryGrants?: readonly { library: string; function: string }[];
}

/**
 * Parses the declarations the VM reports for the staged program.
 * @param text - Declaration rows, without grants.
 * @returns Functions, components and host events keyed by name.
 * @throws Error for malformed or duplicate declarations.
 */
export function parseRequirements(text: string): Requirements {
    type MutableComponent = {
        name: string;
        id: bigint;
        properties: Record<string, { id: bigint; type: string }>;
        events: Record<string, { id: bigint; args: string[] }>;
        slots: Record<string, { id: bigint }>;
    };
    const functions: Record<string, FunctionContract> = Object.create(null);
    const components: Record<string, MutableComponent> = Object.create(null);
    const events: Record<string, { id: bigint; args: string[] }> = Object.create(null);
    const byId = new Map<bigint, MutableComponent>();
    const has = (o: object, k: string) => Object.prototype.hasOwnProperty.call(o, k);
    for (const line of text.split('\n')) {
        const row = line.trim();
        if (!row) continue;
        const fields = row.split(/\s+/);
        const [kind, first, second, third, fourth, fifth] = fields;
        check(/^[0-9]+$/.test(first ?? ''), 'invalid declaration ID');
        const id = BigInt(first);
        if (kind === 'function' && fields.length === 6) {
            const key = `${second}.${third}`;
            check(!has(functions, key), 'duplicate function declaration');
            functions[key] = { id, args: contractArgs(fourth), result: fifth === '-' ? 'void' : fifth };
        } else if (kind === 'host-event' && fields.length === 5) {
            const key = `${second}.${third}`;
            check(!has(events, key), 'duplicate event declaration');
            events[key] = { id, args: contractArgs(fourth) };
        } else if (kind === 'component' && fields.length === 3) {
            check(!byId.has(id) && !has(components, second), 'duplicate component declaration');
            const component: MutableComponent = { name: second, id, properties: Object.create(null), events: Object.create(null), slots: Object.create(null) };
            components[second] = component;
            byId.set(id, component);
        } else {
            const component = byId.get(id);
            check(component && /^[0-9]+$/.test(second ?? ''), 'invalid declaration row');
            const member = BigInt(second);
            if (kind === 'property' && fields.length === 5) {
                check(!has(component.properties, third), 'duplicate property declaration');
                component.properties[third] = { id: member, type: fourth };
            } else if (kind === 'event' && fields.length === 5) {
                check(!has(component.events, third), 'duplicate component event declaration');
                component.events[third] = { id: member, args: contractArgs(fourth) };
            } else if (kind === 'slot' && fields.length === 4) {
                check(!has(component.slots, third), 'duplicate slot declaration');
                component.slots[third] = { id: member };
            } else {
                throw Error('invalid declaration row');
            }
        }
    }
    return { functions, components, events };
}

/** `a::b::name` as the registry key `a/b.name`. */
export function declarationKey(qualified: string): string {
    const parts = qualified.split('::');
    check(parts.length > 1, `expected alias::name, got ${qualified}`);
    const last = parts.pop()!;
    return `${parts.join('/')}.${last}`;
}
const spoken = (key: string) => key.replace(/\//g, '::').replace('.', '::');

/**
 * Matches what a program requires against what the host offers.
 * @param required - Declarations reported by the VM.
 * @param host - Names and implementations the application provides.
 * @param builtin - Recognizes the functions the SDK implements itself.
 * @param providerRows - NSI provider declarations; their host events need no `events` entry.
 * @returns The contracts to register, handlers by ID and extra declaration and grant rows.
 * @throws Error naming the first function, component or event the host does not provide.
 */
export function bindHost(required: Requirements, host: HostBindings, builtin: (id: bigint) => boolean, providerRows: readonly string[] = []) {
    const has = (o: object, k: string) => Object.prototype.hasOwnProperty.call(o, k);
    const offered = new Map<string, HostHandler>();
    for (const [name, handler] of Object.entries(host.functions ?? {})) {
        check(typeof handler === 'function', `invalid implementation for ${name}`);
        offered.set(declarationKey(name), handler);
    }
    const handlers = new Map<bigint, HostHandler>();
    for (const [key, spec] of Object.entries(required.functions)) {
        if (builtin(spec.id)) continue;
        const handler = offered.get(key);
        check(handler, `the host does not provide function ${spoken(key)}`);
        handlers.set(spec.id, handler);
    }
    const drawn = new Set(host.components ?? []);
    for (const name of Object.keys(required.components))
        check(drawn.has(name), `the host does not provide component ${name}`);
    const fromProviders = new Set<string>();
    const providers = providerRows.map(row => {
        const fields = row.trim().split(/\s+/);
        if (fields[0] !== 'host-event') return row;
        fromProviders.add(`${fields[2]}.${fields[3]}`);
        return [fields[0], '-', ...fields.slice(2)].join(' ');
    });
    const emitted = new Set((host.events ?? []).map(declarationKey));
    const rows: string[] = [], grants: string[] = [];
    for (const [key, spec] of Object.entries(required.events)) {
        check(emitted.has(key) || fromProviders.has(key), `the host does not provide event ${spoken(key)}`);
        const dot = key.lastIndexOf('.');
        if (!fromProviders.has(key))
            rows.push(`host-event ${spec.id} ${key.slice(0, dot)} ${key.slice(dot + 1)} ${typeList(spec.args)}`);
        if (emitted.has(key)) grants.push(`grant-host-event @app ${spec.id}`);
    }
    const libraryGrants = (host.libraryGrants ?? []).flatMap(grant => {
        const key = declarationKey(grant.function);
        // A grant for something the program does not call has no effect.
        return has(required.functions, key) ? [{ library: grant.library, id: required.functions[key].id }] : [];
    });
    const contracts: Contracts = { functions: required.functions, components: required.components, libraryGrants };
    return { contracts, handlers, providers, rows, grants };
}

export class Registry {
    /** Append declarations and independently selected launch grants. Rust validates exact contracts and module identities. */
    nsiText(rows: readonly string[], grants: readonly string[]): string {
        for (const row of rows) check(/^(nsi-function|nsi-event|host-event)\s/.test(row) && !/[\r\n#]/.test(row), 'invalid NSI definition');
        for (const row of grants) check(/^grant-(nsi-function|nsi-event|host-event)\s/.test(row) && !/[\r\n#]/.test(row), 'invalid NSI grant');
        return [this.text, ...rows, ...grants].join('\n');
    }

    private readonly f = new Map<bigint, FunctionContract>();
    private readonly c = new Map<bigint, ComponentContract>();
    private readonly grants = new Set<string>();
    readonly text: string;

    /**
     * Builds an independent registry from host contracts and library grants.
     * @param contracts - Contracts configuration; defaults to an empty registry.
     * @throws Error for invalid names, types, duplicate ID or reserved IDs, unauthorized grant targets or exceeded limits.
     * @remarks Populates lookup tables, freezes normalized contract descriptions and creates the textual registry payload.
     */
    constructor(contracts: Contracts = {}) {
        // Track IDs across all contract categories to prevent collisions between functions, components and members.
        const ids = new Set<bigint>(), lines: string[] = [];
        /**
         * Reserves a unique nonzero contract identifier.
         * @param n - Candidate 128-bit identifier (bigint).
         * @returns The reserved identifier (bigint).
         * @throws Error if the ID is invalid, reserved, or already registered.
         * @remarks Adds the identifier to the constructor-local set.
         */
        const id = (n: bigint) => {
            bigintRange(n, 128, true);
            check(n >> 64n !== 0x4e45584153544400n && !ids.has(n), 'duplicate ID or reserved ID');
            ids.add(n);
            return n;
        };
        for (const [qualified, f] of Object.entries(contracts.functions ?? {})) {
            const i = qualified.lastIndexOf('.');
            check(i > 0, 'expected namespace.function');
            const ns = nonReserved(path(qualified.slice(0, i))), fn = name(qualified.slice(i + 1));
            const spec = Object.freeze({ id: id(f.id), args: Object.freeze(types(f.args)), result: f.result === 'void' ? 'void' : canonicalType(f.result) });
            this.f.set(spec.id, spec);
            lines.push(`function ${spec.id} ${ns} ${fn} ${typeList(spec.args)} ${spec.result === 'void' ? '-' : spec.result}`);
        }
        for (const [n, c] of Object.entries(contracts.components ?? {})) {
            name(n);
            const cid = id(c.id);
            lines.push(`component ${cid} ${n}`);
            // Use null-prototype dictionaries so contract names cannot interact with inherited object properties.
            const properties: Record<string, {
                id: bigint;
                type: string;
            }> = Object.create(null), events: Record<string, {
                id: bigint;
                args: readonly string[];
            }> = Object.create(null), slots: Record<string, {
                id: bigint;
            }> = Object.create(null);
            for (const [k, p] of Object.entries(c.properties)) {
                name(k);
                const t = canonicalType(p.type);
                check(isScalar(t), 'UI property must be scalar');
                properties[k] = Object.freeze({ id: id(p.id), type: t });
                lines.push(`property ${cid} ${p.id} ${k} ${t}`);
            }
            for (const [k, e] of Object.entries(c.events)) {
                name(k);
                const a = Object.freeze(types(e.args));
                check(a.every(isScalar), 'UI event must be scalar');
                events[k] = Object.freeze({ id: id(e.id), args: a });
                lines.push(`event ${cid} ${e.id} ${k} ${typeList(a)}`);
            }
            for (const [k, s] of Object.entries(c.slots)) {
                name(k);
                slots[k] = Object.freeze({ id: id(s.id) });
                lines.push(`slot ${cid} ${s.id} ${k}`);
            }
            this.c.set(cid, Object.freeze({ name: n, id: cid, properties: Object.freeze(properties), events: Object.freeze(events), slots: Object.freeze(slots) }));
        }
        // Grant library access only to registered host functions and reject duplicate grants.
        for (const g of contracts.libraryGrants ?? []) {
            const p = nonReserved(path(g.library)), key = `${p}:${g.id}`;
            check(this.f.has(g.id) && !this.grants.has(key), 'invalid library grant');
            this.grants.add(key);
            lines.push(`library-host ${p} ${g.id}`);
        }
        this.text = lines.join('\n') + '\n';
    }

    /**
     * Resolves a registered host function by ID.
     * @param id - Host function identifier (bigint).
     * @returns The corresponding FunctionContract.
     * @throws Error if the ID is unknown.
     */
    function(id: bigint) {
        const f = this.f.get(id);
        check(f, 'unknown host function');
        return f;
    }

    /**
     * Resolves a registered UI component by ID.
     * @param id - Component identifier (bigint).
     * @returns The corresponding ComponentContract.
     * @throws Error if the ID is unknown.
     */
    component(id: bigint) {
        const c = this.c.get(id);
        check(c, 'unknown component');
        return c;
    }

    /**
     * Checks a guest request against host contracts and library grants.
     * @param r - Request with function ID, origin and typed arguments.
     * @throws Error for an unknown function, missing library grant or invalid arguments.
     */
    validateRequest(r: Request) {
        const f = this.function(r.functionId);
        if (r.origin !== null)
            check(this.grants.has(`${r.origin}:${r.functionId}`), 'ungranted library function');
        matchValues(f.args, r.args);
    }

    /**
     * Checks a host result against its declared function return type.
     * @param id - Host function identifier (bigint).
     * @param v - Returned Value, or undefined for no value.
     * @throws Error for an unknown function or a result that violates its contract.
     */
    validateResult(id: bigint, v: Value | undefined) {
        const t = this.function(id).result;
        matchValues(t === 'void' ? [] : [t], v === undefined ? [] : [v]);
    }
}
