import { check } from './codec.js';
import type { ComponentIdentity } from './protocol.js';

/** Bidirectional renderer index, scoped to one VM. The host owns reference destruction. */
export class ComponentReferences<T extends object> {
    private readonly byIdentity = new Map<ComponentIdentity, T>();
    private readonly byReference = new WeakMap<T, ComponentIdentity>();

    constructor(private readonly owner: { readonly vmInstanceId: bigint; isComponentLive(identity: ComponentIdentity): boolean }) { }

    attach(identity: ComponentIdentity, reference: T): void {
        check(identity.vmInstanceId === this.owner.vmInstanceId && this.owner.isComponentLive(identity), 'stale or foreign component identity');
        check((typeof reference === 'object' && reference !== null) || typeof reference === 'function', 'invalid component reference');
        check(!this.byIdentity.has(identity) && !this.byReference.has(reference), 'duplicate component reference');
        this.byIdentity.set(identity, reference);
        this.byReference.set(reference, identity);
    }

    get(identity: ComponentIdentity): T | undefined {
        return this.owner.isComponentLive(identity) ? this.byIdentity.get(identity) : undefined;
    }

    identityOf(reference: T): ComponentIdentity | undefined {
        const identity = this.byReference.get(reference);
        return identity && this.owner.isComponentLive(identity) ? identity : undefined;
    }

    /** Release obsolete entries and return their references for host-side destruction. */
    prune(): T[] {
        const obsolete: T[] = [];
        for (const identity of this.byIdentity.keys()) {
            if (!this.owner.isComponentLive(identity)) {
                const reference = this.detach(identity);
                if (reference !== undefined)
                    obsolete.push(reference);
            }
        }
        return obsolete;
    }

    detach(identity: ComponentIdentity): T | undefined {
        const reference = this.byIdentity.get(identity);
        if (reference) {
            this.byIdentity.delete(identity);
            this.byReference.delete(reference);
        }
        return reference;
    }

    /** Release the index before the host destroys references, including on VM closure. */
    clear(): T[] {
        const references = [...this.byIdentity.values()];
        for (const reference of references) this.byReference.delete(reference);
        this.byIdentity.clear();
        return references;
    }
}
