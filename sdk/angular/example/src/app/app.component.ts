import { Component, inject, signal } from '@angular/core';
import { NexaService, NexaViewComponent } from '@nexa/angular';

@Component({
    selector: 'app-root',
    standalone: true,
    imports: [NexaViewComponent],
    template: `
        <nexa-view program="app.nxb" (failed)="error.set($event.message)" />
        <button type="button" id="outside" (click)="add()">Add 10 from Angular</button>
        <nexa-view program="blocked.nxb" (failed)="blocked.set($event.message)" />
        @if (blocked()) { <p id="blocked">Stopped: {{ blocked() }}</p> }
        @if (error()) { <p role="alert">{{ error() }}</p> }
    `,
})
export class AppComponent {
    private readonly nexa = inject(NexaService);
    readonly error = signal('');
    readonly blocked = signal('');

    add(): void {
        this.nexa.emit('app::Add', 10).catch(error => this.error.set(String(error)));
    }
}
