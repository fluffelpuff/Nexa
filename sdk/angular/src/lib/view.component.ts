import {
    ChangeDetectionStrategy, Component, DestroyRef, NgZone, effect, inject, input, output, signal, untracked,
} from '@angular/core';
import type { App, Execution, NexaInstance } from '@nexa/web';
import { NEXA_EVENTS } from './events';
import { NexaNodeComponent } from './node.component';
import { NexaService } from './service';
import { NexaTree, type NexaNode } from './tree';
import { toValue } from './values';

/** Runs a compiled program and draws its view with the application's components. */
@Component({
    selector: 'nexa-view',
    standalone: true,
    imports: [NexaNodeComponent],
    changeDetection: ChangeDetectionStrategy.OnPush,
    template: '@for (node of tree().roots(); track node.key) { <nexa-node [node]="node" /> }',
    providers: [{
        provide: NEXA_EVENTS,
        useFactory: () => {
            const view = inject(NexaViewComponent);
            return (node: NexaNode, event: string, payload: unknown) => view.dispatch(node, event, payload);
        },
    }],
})
export class NexaViewComponent {
    /** The compiled program, or the URL of a `.nxb` file with a view. */
    readonly program = input.required<App | string>();
    /** Arguments for this program instead of those in `provideNexa`. **/
    readonly args = input<readonly string[]>();
    /** Environment variables for this program instead of those in `provideNexa`. **/
    readonly env = input<Readonly<Record<string, string>>>();
    /** Emitted when the program cannot be started or stops with an error. */
    readonly failed = output<Error>();

    private readonly nexa = inject(NexaService);
    private readonly zone = inject(NgZone);
    protected readonly tree = signal(new NexaTree());
    private instance?: NexaInstance;
    private timer?: ReturnType<typeof setInterval>;
    private driving = false;
    private again = false;
    private run = 0;

    constructor() {
        const emitted = () => { if (this.instance) void this.drive(this.instance); };
        this.nexa.emitted.add(emitted);
        effect(() => {
            const program = this.program();
            untracked(() => void this.start(program));
        });
        inject(DestroyRef).onDestroy(() => {
            this.nexa.emitted.delete(emitted);
            this.stop();
        });
    }

    /** Delivers an output of a host component to the program. */
    dispatch(node: NexaNode, event: string, payload: unknown): void {
        const instance = this.instance, route = node.listeners.get(event);
        if (!instance || !route) return;
        const types = node.component.events[event].args;
        const payloads = types.length > 1 ? payload as unknown[] : [payload];
        const args = types.map((type, i) => toValue(type, payloads[i]));
        instance.enqueueRoute(route, args)
            .then(() => this.drive(instance))
            .catch(error => this.report(instance, error));
    }

    private async start(program: App | string): Promise<void> {
        this.stop();
        const run = this.run;
        const tree = new NexaTree();
        this.tree.set(tree);
        try {
            let app: App;
            if (typeof program === 'string') {
                const response = await fetch(program);
                if (!response.ok) throw Error(`cannot load ${program}: ${response.status}`);
                const name = decodeURIComponent(new URL(program, document.baseURI).pathname.split('/').pop()!);
                app = { binary: new Uint8Array(await response.arrayBuffer()), profile: 0x53, name };
            } else {
                app = program;
            }
            let instance: NexaInstance | undefined;
            const pending: Parameters<NexaTree['apply']>[0][] = [];
            const apply = (batch: Parameters<NexaTree['apply']>[0]) => tree.apply(batch, id => instance!.component(id));
            instance = await this.nexa.create(
                app,
                batch => { if (instance) apply(batch); else pending.push(batch); },
                reason => { if (this.instance === instance) this.failed.emit(reason); },
                { args: this.args(), env: this.env() },
            );
            if (run !== this.run) return this.nexa.release(instance);
            pending.forEach(apply);
            this.instance = instance;
            await instance.mount();
            await this.drive(instance);
            const interval = this.nexa.config.tickMs ?? 100;
            if (run !== this.run || interval <= 0) return;
            let last = performance.now();
            // Outside Angular's zone: an idle program must not cause change detection.
            this.zone.runOutsideAngular(() => this.timer = setInterval(() => {
                const now = performance.now(), elapsed = Math.floor(now - last);
                if (elapsed <= 0 || this.driving || instance!.closed) return;
                last += elapsed;
                instance!.advanceClock(elapsed).then(() => this.drive(instance!)).catch(error => this.report(instance!, error));
            }, interval));
        } catch (error) {
            if (run === this.run) this.failed.emit(error instanceof Error ? error : Error(String(error)));
        }
    }

    /** Runs queued handlers until the program has nothing left to do. */
    private async drive(instance: NexaInstance): Promise<void> {
        if (this.driving) { this.again = true; return; }
        this.driving = true;
        try {
            do {
                this.again = false;
                const turns = await instance.pump(16, true);
                for (const turn of turns) this.settle(instance, turn.execution);
                const last = turns.at(-1)?.execution.kind;
                if (last === 'host' || last === 'paused' || (last === 'completed' && turns.length === 16)) this.again = true;
            } while (this.again && !instance.closed);
        } catch (error) {
            this.report(instance, error);
        } finally {
            this.driving = false;
        }
    }

    /** Answers a host call without holding up other events while it runs. */
    private settle(instance: NexaInstance, execution: Execution): void {
        if (execution.kind !== 'host') return;
        instance.service(execution.request)
            .then(turn => { this.settle(instance, turn.execution); return this.drive(instance); })
            .catch(error => this.report(instance, error));
    }

    private report(instance: NexaInstance, error: unknown): void {
        // A replaced or closed program may still have calls in flight.
        if (this.instance === instance) this.failed.emit(error instanceof Error ? error : Error(String(error)));
    }

    private stop(): void {
        this.run++;
        if (this.timer !== undefined) clearInterval(this.timer);
        this.timer = undefined;
        const instance = this.instance;
        this.instance = undefined;
        if (instance) this.nexa.release(instance);
    }
}
