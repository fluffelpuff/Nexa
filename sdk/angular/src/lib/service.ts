import { Injectable, OnDestroy, inject } from '@angular/core';
import { NexaRuntime, type App, type HostBatch, type InstanceOptions, type NexaInstance } from '@nexa/web';
import { NEXA_CONFIG } from './config';
import { toValue } from './values';

/** Owns the VM runtime and the running programs of an application. */
@Injectable()
export class NexaService implements OnDestroy {
    readonly config = inject(NEXA_CONFIG);
    private starting?: Promise<NexaRuntime>;
    private runtime?: NexaRuntime;
    private readonly running = new Set<NexaInstance>();
    private destroyed = false;

    /**
     * Starts a program with everything the application offers. A program that
     * declares a component, function or event the application does not provide is
     * refused. Close the instance with `release`. `launch` replaces the arguments
     * and environment variables of the configuration for this program.
     */
    async create(
        app: App,
        onPatches?: (batch: HostBatch) => void,
        onClosed?: (reason: Error) => void,
        launch: Pick<InstanceOptions, 'args' | 'env'> = {},
    ): Promise<NexaInstance> {
        const runtime = await this.ready();
        const { wasm, components, workerFactory, tickMs, ...options } = this.config;
        const instance = await runtime.createInstance(app, {
            // Offering a function by name is the application's decision to run it;
            // which library may call it is still governed by `libraryGrants`.
            authorize: () => true,
            ...options,
            args: launch.args ?? options.args,
            env: launch.env ?? options.env,
            components: Object.keys(components ?? {}),
            uiEnabled: true,
            onPatches,
            onClosed: reason => { this.running.delete(instance); onClosed?.(reason); },
        });
        this.running.add(instance);
        return instance;
    }

    release(instance: NexaInstance): void {
        this.running.delete(instance);
        if (!instance.closed) instance.close();
    }

    /**
     * Emits a host event, for example `emit('ticks::Tick', 1)`, to every running
     * program that declares it. The name must be listed in `events`.
     */
    async emit(event: string, ...args: unknown[]): Promise<void> {
        if (!this.config.events?.includes(event)) throw Error(`event ${event} is not listed in events`);
        await Promise.all([...this.running].map(async instance => {
            const types = instance.eventArguments(event);
            if (!types) return;
            if (types.length !== args.length) throw Error(`event ${event} takes ${types.length} arguments`);
            await instance.emit(event, ...types.map((type, i) => toValue(type, args[i])));
        }));
        for (const listener of this.emitted) listener();
    }

    /** Views use this to run the handlers of an emitted event. */
    readonly emitted = new Set<() => void>();

    ngOnDestroy(): void {
        this.destroyed = true;
        this.running.clear();
        this.runtime?.close();
    }

    private ready(): Promise<NexaRuntime> {
        this.starting ??= (async () => {
            const { wasm, workerFactory } = this.config;
            const runtime = new NexaRuntime(workerFactory ? { workerFactory } : {});
            await runtime.initialize(wasm);
            if (this.destroyed) runtime.close();
            return this.runtime = runtime;
        })();
        return this.starting;
    }
}
