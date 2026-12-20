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
            components: { panel: PanelComponent, text: TextComponent, button: ButtonComponent },
            functions: { 'app::Double': request => value('int', (request.args[0].value as bigint) * 2n) },
            events: ['app::Add'],
            // A program that uses one of these is stopped with an error.
            disabledFeatures: ['fs', 'network', 'nsi', 'dynlibs', 'loop.unlimited'],
        }),
    ],
}).catch(error => console.error(error));
