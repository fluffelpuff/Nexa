import { test } from 'node:test';
import assert from 'node:assert/strict';
import { Registry, ComponentReferences } from '../dist/index.js';
import { PatchState, decodeBatch } from '../dist/protocol.js';

const registry = new Registry({ components: { button: { id: 2n, properties: {},
    events: { click: { id: 3n, args: [] } }, slots: {} } } });
const create = node => ({ kind: 'create', node, component: 2n, parent: null, slot: null, sensitive: false });
const listen = node => ({ kind: 'listen', node, event: 3n });
const apply = (state, generation, ...patches) => state.apply({ generation, patches });
const mount = state => apply(state, 1n, create(0), listen(0));

test('component and listener identities survive reorder but not replacement', () => {
    const state = new PatchState(registry);
    const initial = apply(state, 1n, create(0), listen(0), create(1), listen(1));
    const identity = initial.patches[0].identity, route = initial.patches[1].route;
    assert.notEqual(identity.instanceId, initial.patches[2].identity.instanceId);
    assert.equal(apply(state, 2n, { kind: 'move', node: 0, index: 1 }).patches[0].identity, identity);
    assert.equal(state.routedEvent(route, 2n, []).length, 32);
    assert.throws(() => state.routedEvent(route, 1n, []), /stale event generation/);
    const replaced = apply(state, 3n, { kind: 'remove', node: 0 }, create(0), listen(0));
    assert.equal(replaced.patches[0].identity, identity);
    assert.notEqual(replaced.patches[1].identity.instanceId, identity.instanceId);
    assert.equal(state.isComponentLive(identity), false);
    assert.throws(() => state.routedEvent(route, 3n, []), /stale or foreign/);
    assert.equal(state.routedEvent(replaced.patches[2].route, 3n, []).length, 32);
});

test('listener replacement revokes only the old route; rejected batches are atomic', () => {
    const state = new PatchState(registry), initial = mount(state);
    const old = initial.patches[1].route;
    const unlisten = { kind: 'unlisten', node: 0, event: 3n };
    assert.throws(() => apply(state, 2n, unlisten, listen(0), listen(0)), /duplicate listener/);
    assert.equal(state.routedEvent(old, 1n, []).length, 32);
    const swapped = apply(state, 2n, unlisten, listen(0));
    assert.equal(swapped.patches[0].route, old);
    assert.equal(swapped.patches[1].identity, old.identity);
    assert.throws(() => state.routedEvent(old, 2n, []), /stale or foreign/);
    assert.equal(state.routedEvent(swapped.patches[1].route, 2n, []).length, 32);
});

test('foreign, cloned and cleared routes cannot be relabeled as current', () => {
    const a = new PatchState(registry), b = new PatchState(registry);
    const first = mount(a), other = mount(b), route = first.patches[1].route;
    assert.notEqual(first.vmInstanceId, other.vmInstanceId);
    assert.throws(() => b.routedEvent(route, 1n, []), /stale or foreign/);
    assert.throws(() => a.routedEvent(structuredClone(route), 1n, []), /stale or foreign/);
    assert.ok(Object.isFrozen(route) && Object.isFrozen(route.identity));
    apply(a, 1n, { kind: 'clear' });
    const remount = apply(a, 2n, create(0), listen(0));
    assert.notEqual(remount.patches[0].identity.instanceId, route.identity.instanceId);
    assert.throws(() => a.routedEvent(route, 2n, []), /stale or foreign/);
    a.clear();
    assert.throws(() => a.routedEvent(remount.patches[1].route, 0n, []), /stale or foreign/);
});

test('host reference index maps both ways and rejects stale or foreign attachments', () => {
    const a = new PatchState(registry), b = new PatchState(registry);
    const first = mount(a), other = mount(b), identity = first.patches[0].identity;
    const refs = new ComponentReferences({ vmInstanceId: first.vmInstanceId, isComponentLive: id => a.isComponentLive(id) });
    const ref = {};
    refs.attach(identity, ref);
    assert.equal(refs.get(identity), ref);
    assert.equal(refs.identityOf(ref), identity);
    assert.throws(() => refs.attach(other.patches[0].identity, {}), /stale or foreign/);
    assert.throws(() => refs.attach(identity, {}), /duplicate/);
    const next = apply(a, 2n, { kind: 'remove', node: 0 }, create(0), listen(0)).patches[1].identity;
    assert.throws(() => refs.attach(identity, {}), /stale or foreign/);
    assert.equal(refs.detach(identity), ref);
    assert.equal(refs.identityOf(ref), undefined);
    refs.attach(next, ref);
    assert.deepEqual(refs.clear(), [ref]);
    assert.equal(refs.get(next), undefined);
    assert.equal(refs.identityOf(ref), undefined);
});

test('obsolete references are hidden from lookups but remain available for cleanup', () => {
    const state = new PatchState(registry);
    const batch = apply(state, 1n, create(0), create(1));
    const first = batch.patches[0].identity, second = batch.patches[1].identity;
    const refs = new ComponentReferences({ vmInstanceId: batch.vmInstanceId, isComponentLive: id => state.isComponentLive(id) });
    const a = {}, b = {};
    refs.attach(first, a);
    refs.attach(second, b);
    apply(state, 2n, { kind: 'remove', node: 0 });
    assert.equal(refs.get(first), undefined);
    assert.equal(refs.identityOf(a), undefined);
    assert.equal(refs.get(second), b);
    assert.deepEqual(refs.prune(), [a]);
    assert.deepEqual(refs.prune(), []);
    assert.equal(refs.detach(first), undefined);
    state.clear();
    assert.equal(refs.get(second), undefined);
    assert.equal(refs.identityOf(b), undefined);
    assert.equal(refs.detach(second), b);
    assert.deepEqual(refs.clear(), []);
});


test('UI counts follow the wire range without a cache budget', () => {
    const state = new PatchState(registry);
    const patches = Array.from({ length: 800 }, (_, n) => [create(n), listen(n)]).flat();
    assert.equal(state.apply({ generation: 1n, patches }).patches.length, 1600);
    assert.equal(state.destructionOrder().length, 800);
    const constrained = new PatchState(registry, 100n);
    apply(constrained, 1n, create(0), listen(0), create(1));
    assert.equal(constrained.destructionOrder().length, 2);
    assert.equal(constrained.generation, 1n);
    assert.throws(() => apply(constrained, 2n, create(2 ** 53)), /invalid node ID/);
    assert.equal(constrained.destructionOrder().length, 2);
    assert.equal(constrained.generation, 1n);
    // The wire count and node IDs are 64 bits wide.
    const wire = new Uint8Array(16 + 1600 * 9);
    const dv = new DataView(wire.buffer);
    dv.setBigUint64(0, 2n, true);
    dv.setBigUint64(8, 1600n, true);
    for (let i = 0; i < 1600; i++) {
        wire[16 + i * 9] = 4;
        dv.setBigUint64(17 + i * 9, BigInt(i), true);
    }
    assert.equal(decodeBatch(wire).patches.length, 1600);
    // More nodes than 16 bits can count, removed again in one batch.
    const large = new PatchState(registry);
    const ids = Array.from({ length: 70000 }, (_, n) => n);
    apply(large, 1n, ...ids.map(create));
    apply(large, 2n, ...ids.map(node => ({ kind: 'remove', node })), create(65535));
    assert.equal(large.destructionOrder().length, 1);
});
