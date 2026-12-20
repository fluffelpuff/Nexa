import { InjectionToken, Type, makeEnvironmentProviders, type EnvironmentProviders } from '@angular/core';
import type { InstanceOptions, RuntimeOptions } from '@nexa/web';
import { NexaService } from './service';

/** What an Angular application offers its Nexa programs. */
export interface NexaConfig extends Omit<InstanceOptions, 'components' | 'onPatches' | 'onClosed' | 'uiEnabled'> {
    /** `nexavm.wasm`, as a URL or as bytes. Without it, the file that ships with `@nexa/web` is used. **/
    wasm?: string | URL | Uint8Array;
    /** Angular components by the name `#registry` uses for them. */
    components?: Record<string, Type<unknown>>;
    /** How the worker is created. Without it, the worker that ships with `@nexa/web` is used. **/
    workerFactory?: RuntimeOptions['workerFactory'];
    /** Interval in milliseconds in which program timers advance; 0 switches them off. Default 100. */
    tickMs?: number;
}

export const NEXA_CONFIG = new InjectionToken<NexaConfig>('NEXA_CONFIG');

/**
 * Registers the Nexa host of an application. Pass a function to build the
 * configuration with `inject()`, for example when a host function needs a service.
 */
export function provideNexa(config: NexaConfig | (() => NexaConfig)): EnvironmentProviders {
    return makeEnvironmentProviders([
        typeof config === 'function' ? { provide: NEXA_CONFIG, useFactory: config } : { provide: NEXA_CONFIG, useValue: config },
        NexaService,
    ]);
}
