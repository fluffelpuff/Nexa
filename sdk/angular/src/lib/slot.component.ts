import { ChangeDetectionStrategy, Component, computed, inject, input } from '@angular/core';
import { NexaNodeComponent } from './node.component';
import { NEXA_NODE } from './tree';

/** Put `<nexa-slot name="content" />` where a host component shows the children of a slot. */
@Component({
    selector: 'nexa-slot',
    standalone: true,
    imports: [NexaNodeComponent],
    changeDetection: ChangeDetectionStrategy.OnPush,
    template: '@for (child of children(); track child.key) { <nexa-node [node]="child" /> }',
    host: { style: 'display: contents' },
})
export class NexaSlotComponent {
    readonly name = input.required<string>();
    private readonly node = inject(NEXA_NODE);
    protected readonly children = computed(() => this.node.children().get(this.name()) ?? []);
}
