import { InjectionToken, signal, type WritableSignal } from '@angular/core';
import type { ComponentContract, EventRoute, HostBatch, Value } from '@nexa/web';

/** One element a program draws, as the Angular components see it. */
export interface NexaNode {
    /** Stable for the lifetime of the element; a reused node number gets a new one. */
    readonly key: bigint;
    readonly component: ComponentContract;
    readonly sensitive: boolean;
    /** Property values by name. */
    readonly properties: WritableSignal<ReadonlyMap<string, unknown>>;
    /** Child elements by slot name, in order. */
    readonly children: WritableSignal<ReadonlyMap<string, readonly NexaNode[]>>;
    /** Listener routes by event name; absent while the program does not listen. */
    readonly listeners: Map<string, EventRoute>;
}

/** Lets a host component reach its own element, which `<nexa-slot>` does. */
export const NEXA_NODE = new InjectionToken<NexaNode>('NEXA_NODE');

type Entry = NexaNode & { readonly parent: number | null; readonly slot: string | null };

/** `int` values become numbers where that is exact. */
function plain(value: Value): unknown {
    const data = value.value;
    return typeof data === 'bigint' && data >= BigInt(Number.MIN_SAFE_INTEGER) && data <= BigInt(Number.MAX_SAFE_INTEGER)
        ? Number(data) : data;
}

const nameOf = (members: Readonly<Record<string, { id: bigint }>>, id: bigint): string => {
    const found = Object.keys(members).find(name => members[name].id === id);
    if (found === undefined) throw Error(`unknown member ${id}`);
    return found;
};

/** Turns the VM's patches into a tree of signals that templates can follow. */
export class NexaTree {
    readonly roots = signal<readonly NexaNode[]>([]);
    private readonly nodes = new Map<number, Entry>();
    /** All elements in document order, parents before their children. */
    private order: number[] = [];

    apply(batch: HostBatch, describe: (component: bigint) => ComponentContract): void {
        let structure = false;
        for (const patch of batch.patches) {
            if (patch.kind === 'clear') {
                this.nodes.clear();
                this.order = [];
                structure = true;
                continue;
            }
            if (patch.kind === 'create') {
                const parent = patch.parent === null ? null : this.entry(patch.parent);
                this.nodes.set(patch.node, {
                    key: patch.identity.instanceId,
                    component: describe(patch.component),
                    sensitive: patch.sensitive,
                    properties: signal<ReadonlyMap<string, unknown>>(new Map()),
                    children: signal<ReadonlyMap<string, readonly NexaNode[]>>(new Map()),
                    listeners: new Map(),
                    parent: patch.parent,
                    slot: parent ? nameOf(parent.component.slots, patch.slot!) : null,
                });
                this.order.push(patch.node);
                structure = true;
                continue;
            }
            const node = this.entry(patch.node);
            switch (patch.kind) {
                case 'set':
                    node.properties.set(new Map(node.properties())
                        .set(nameOf(node.component.properties, patch.property), plain(patch.value)));
                    break;
                case 'listen':
                    node.listeners.set(nameOf(node.component.events, patch.event), patch.route);
                    break;
                case 'unlisten':
                    node.listeners.delete(nameOf(node.component.events, patch.event));
                    break;
                case 'remove':
                    this.nodes.delete(patch.node);
                    this.order.splice(this.order.indexOf(patch.node), 1);
                    structure = true;
                    break;
                case 'move':
                    this.order.splice(this.order.indexOf(patch.node), 1);
                    this.order.splice(patch.index, 0, patch.node);
                    structure = true;
                    break;
            }
        }
        if (structure) this.arrange();
    }

    private entry(node: number): Entry {
        const entry = this.nodes.get(node);
        if (!entry) throw Error(`unknown node ${node}`);
        return entry;
    }

    /** Rebuilds the child lists from the document order; unchanged lists keep their identity. */
    private arrange(): void {
        const roots: NexaNode[] = [];
        const children = new Map<number, Map<string, NexaNode[]>>();
        for (const id of this.order) {
            const node = this.entry(id);
            if (node.parent === null) {
                roots.push(node);
                continue;
            }
            let slots = children.get(node.parent);
            if (!slots) children.set(node.parent, slots = new Map());
            const list = slots.get(node.slot!);
            if (list) list.push(node); else slots.set(node.slot!, [node]);
        }
        const same = (a: readonly NexaNode[] | undefined, b: readonly NexaNode[]) =>
            a !== undefined && a.length === b.length && a.every((node, i) => node === b[i]);
        if (!same(this.roots(), roots)) this.roots.set(roots);
        for (const [id, node] of this.nodes) {
            const next = children.get(id) ?? new Map<string, NexaNode[]>();
            const current = node.children();
            if (current.size !== next.size || [...next].some(([slot, list]) => !same(current.get(slot), list)))
                node.children.set(next);
        }
    }
}
