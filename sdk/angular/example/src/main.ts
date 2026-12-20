import { bootstrapApplication } from '@angular/platform-browser';
import { provideExperimentalZonelessChangeDetection } from '@angular/core';
import { provideNexa } from '@nexa/angular';
import { value } from '@nexa/web';
import { AppComponent } from './app/app.component';
import { ButtonComponent, PanelComponent, TextComponent } from './app/components';

bootstrapApplication(AppComponent, {
    providers: [
        provideExperimentalZonelessChangeDetection(),
        provideNexa({
            wasm: 'nexa/nexavm.wasm',
            // The SDK's worker and its modules are served as assets, see README.md.
            workerFactory: () => new Worker(new URL('nexa/worker.js', document.baseURI), { type: 'module' }),
            components: { panel: PanelComponent, text: TextComponent, button: ButtonComponent },
            functions: { 'app::Double': request => value('int', (request.args[0].value as bigint) * 2n) },
            events: ['app::Add'],
        }),
    ],
}).catch(error => console.error(error));
