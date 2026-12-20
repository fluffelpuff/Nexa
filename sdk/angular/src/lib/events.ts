import { InjectionToken } from '@angular/core';
import type { NexaNode } from './tree';

/** How an element hands an Angular output to the view that runs the program. */
export const NEXA_EVENTS = new InjectionToken<(node: NexaNode, event: string, payload: unknown) => void>('NEXA_EVENTS');
