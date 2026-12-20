import { Component, input, output } from '@angular/core';
import { NexaSlotComponent } from '@nexa/angular';

@Component({
    selector: 'nx-panel',
    standalone: true,
    imports: [NexaSlotComponent],
    template: '<section><h2>{{ title() }}</h2><nexa-slot name="content" /></section>',
})
export class PanelComponent {
    readonly title = input('');
}

@Component({ selector: 'nx-text', standalone: true, template: '<p>{{ text() }}</p>' })
export class TextComponent {
    readonly text = input('');
}

@Component({
    selector: 'nx-button',
    standalone: true,
    template: '<button type="button" (click)="click.emit(); $event.stopPropagation()">{{ text() }}</button>',
})
export class ButtonComponent {
    readonly text = input('');
    readonly click = output<void>();
}
