import { Component, inject, signal } from '@angular/core';
import { NexaService, NexaViewComponent } from '@nexa/angular';
import type { App } from '@nexa/web';

@Component({
    selector: 'app-root',
    standalone: true,
    imports: [NexaViewComponent],
    template: `
        <nexa-view program="app.nxb" (failed)="error.set($event.message)" />
        <button type="button" id="outside" (click)="add()">Add 10 from Angular</button>
        @if (linked(); as app) { <nexa-view [program]="app" (failed)="error.set($event.message)" /> }
        <nexa-view program="static.nxb" (failed)="error.set($event.message)" />
        <nexa-view program="launch.nxb" [args]="args" [env]="env" (failed)="error.set($event.message)" />
        <nexa-view program="blocked.nxb" (failed)="blocked.set($event.message)" />
        @if (blocked()) { <p id="blocked">Stopped: {{ blocked() }}</p> }
        @if (error()) { <p role="alert">{{ error() }}</p> }
    `,
})
export class AppComponent {
    private readonly nexa = inject(NexaService);
    readonly error = signal('');
    readonly blocked = signal('');
    readonly args = ['first', 'second'];
    readonly env = { CITY: 'Köln' };
    /** A program that links a library needs the object form of `program`. **/
    readonly linked = signal<App | undefined>(undefined);

    constructor() {
        const load = async (url: string) => new Uint8Array(await (await fetch(url)).arrayBuffer());
        Promise.all([load('linked.nxb'), load('math.nxdynlb')])
            .then(([binary, library]) => this.linked.set({ binary, profile: 0x53, libraries: [{ binary: library }] }))
            .catch(error => this.error.set(String(error)));
    }

    add(): void {
        this.nexa.emit('app::Add', 10).catch(error => this.error.set(String(error)));
    }
}
