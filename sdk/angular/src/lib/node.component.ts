import {
    ChangeDetectionStrategy, Component, ComponentRef, DestroyRef, Injector, OnInit, ViewContainerRef,
    effect, inject, input, reflectComponentType, untracked, viewChild,
} from '@angular/core';
import { NEXA_CONFIG } from './config';
import { NEXA_NODE, type NexaNode } from './tree';
import { NEXA_EVENTS } from './events';

/** Creates the application's Angular component for one element and keeps it up to date. */
@Component({
    selector: 'nexa-node',
    standalone: true,
    changeDetection: ChangeDetectionStrategy.OnPush,
    template: '<ng-container #anchor />',
    host: { style: 'display: contents', '[attr.data-nexa-sensitive]': 'node().sensitive || null' },
})
export class NexaNodeComponent implements OnInit {
    readonly node = input.required<NexaNode>();
    private readonly anchor = viewChild.required('anchor', { read: ViewContainerRef });
    private readonly config = inject(NEXA_CONFIG);
    private readonly events = inject(NEXA_EVENTS);
    private readonly injector = inject(Injector);
    private readonly destroy = inject(DestroyRef);
    private ref?: ComponentRef<unknown>;

    ngOnInit(): void {
        // The anchor exists once the view is initialised.
        const created = effect(() => {
            const anchor = this.anchor();
            if (this.ref) return;
            /** The component and its children create effects, which Angular forbids inside one. **/
            untracked(() => this.create(anchor));
        }, { injector: this.injector, manualCleanup: true });
        this.destroy.onDestroy(() => created.destroy());
    }

    private create(anchor: ViewContainerRef): void {
        const node = this.node();
        const name = node.component.name!;
        const type = this.config.components?.[name];
        if (!type) throw Error(`no Angular component is registered for ${name}`);
        const mirror = reflectComponentType(type);
        if (!mirror) throw Error(`${name} is not an Angular component`);
        for (const property of Object.keys(node.component.properties))
            if (!mirror.inputs.some(i => i.templateName === property))
                throw Error(`the Angular component for ${name} has no input ${property}`);
        const outputs = Object.keys(node.component.events).map(event => {
            const output = mirror.outputs.find(o => o.templateName === event);
            if (!output) throw Error(`the Angular component for ${name} has no output ${event}`);
            return { event, field: output.propName };
        });
        const injector = Injector.create({ providers: [{ provide: NEXA_NODE, useValue: node }], parent: this.injector });
        const ref = this.ref = anchor.createComponent(type, { injector });
        for (const { event, field } of outputs) {
            const emitter = (ref.instance as Record<string, { subscribe(next: (payload: unknown) => void): unknown }>)[field];
            emitter.subscribe(payload => this.events(node, event, payload));
        }
        const update = effect(() => {
            for (const [property, value] of node.properties()) ref.setInput(property, value);
        }, { injector: this.injector, manualCleanup: true });
        this.destroy.onDestroy(() => update.destroy());
    }
}
