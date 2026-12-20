# @nexa/angular

Runs Nexa programs in an Angular application and draws their views with your
Angular components. It builds on [@nexa/web](../web/README.md), so each program
runs as WebAssembly in its own Web Worker.

Works with Angular 19 and 22 and is built with Angular 19. The package has no components of its own that appear on
screen: every tag a program uses is a component your application registers.

## Build

The packages are not published to a registry; build them from the repository. You
need the tools listed in [COMPILING.md](../../docs/COMPILING.md#requirements),
including what WebAssembly needs, and Node.js with npm. npm downloads Angular and
the build tools.

From the repository root, build the Web SDK and `nexavm.wasm`:

```bash
node tools/prepare-angular.mjs
```

This puts `nexavm.wasm`, the worker and its modules into `target/angular/assets`.

Then build the Angular package:

```bash
cd sdk/angular && npm install && npm run build
```

## Run the example

```bash
cd sdk/angular/example && npm install
```

```bash
mkdir -p public/nexa && cp ../../../target/angular/assets/* public/nexa/
```

```bash
nexac compile --out public/app.nxb Counter.nxsh
```

```bash
npm run build
```

```bash
python3 -m http.server 4200 --bind 127.0.0.1 --directory dist/browser
```

Open `http://127.0.0.1:4200`. `nexac` does not overwrite files: delete
`public/app.nxb` before compiling again. After a change to the Nexa sources, run
`prepare-angular.mjs` again and copy the assets again; the SDK refuses a
`nexavm.wasm` that does not belong to it.

`./test-angular.sh` in the repository root does all of this in a temporary folder
and clicks through the example in a headless Chrome or Chromium.

## Use it in your application

Depend on the two built packages, as [example/package.json](example/package.json)
does:

```json
"@nexa/angular": "file:../dist",
"@nexa/web": "file:../../web"
```

Packages linked with `file:` need `"preserveSymlinks": true` in the build options
of `angular.json`. Without it the build can end up with Angular twice, and the
application fails at start with `NG0203`.

Serve the files of `target/angular/assets` next to your application, here under
`nexa/`.

### Register the host

```ts
import { provideNexa } from '@nexa/angular';
import { value } from '@nexa/web';

bootstrapApplication(AppComponent, {
    providers: [
        provideNexa({
            wasm: 'nexa/nexavm.wasm',
            workerFactory: () => new Worker(new URL('nexa/worker.js', document.baseURI), { type: 'module' }),
            components: { panel: PanelComponent, text: TextComponent, button: ButtonComponent },
            functions: { 'app::Double': request => value('int', (request.args[0].value as bigint) * 2n) },
            events: ['app::Add'],
        }),
    ],
});
```

`provideNexa` also takes a function that returns the configuration, so a host
function can use `inject()`.

| Option | Meaning |
|---|---|
| `wasm` | `nexavm.wasm` as URL or bytes. |
| `components` | Angular components by the name `#registry` uses. |
| `functions` | Host functions by `alias::name`. They may return a promise. |
| `events` | Host events the application can emit. |
| `workerFactory` | How the worker is created. |
| `tickMs` | How often program timers advance, in milliseconds. Default 100, 0 switches them off. |

Every other option of `createInstance` of the Web SDK is passed on, for example
`libraryGrants`, `memory`, `fuel` or `authorize`.

**Authorization:** unless you pass `authorize`, every call of a function you
registered is allowed. Pass it to check calls, for example by their arguments.

### Show a program

```ts
import { NexaViewComponent } from '@nexa/angular';
```

```html
<nexa-view program="app.nxb" (failed)="error.set($event.message)" />
```

`program` is the URL of a `.nxb` file, or `{ binary, profile: 0x53, libraries }`.
`failed` reports a program that cannot start or stops with an error, for example
because it declares something the application does not provide.

### Write a component

A component needs one input for every property and one output for every event the
program declares, with the same names. A slot is placed with `<nexa-slot>`.

```ts
@Component({
    selector: 'nx-panel',
    standalone: true,
    imports: [NexaSlotComponent],
    template: '<section><h2>{{ title() }}</h2><nexa-slot name="content" /></section>',
})
export class PanelComponent {
    readonly title = input('');
}
```

```ts
@Component({
    selector: 'nx-button',
    standalone: true,
    template: '<button type="button" (click)="click.emit(); $event.stopPropagation()">{{ text() }}</button>',
})
export class ButtonComponent {
    readonly text = input('');
    readonly click = output<void>();
}
```

For the declarations

```nexa
#registry
	component panel(string title) {
		slot content;
	}
	component button(string text) {
		event click();
	}
#end
```

An `int` arrives as a `number`, or as a `bigint` where a number would lose
precision. An output with one argument emits the value, with several arguments an
array. An element the program marks as sensitive carries the attribute
`data-nexa-sensitive`.

A DOM event such as `click` also bubbles to the parent element. Stop it if the
component's output has the same name, as above.

### Emit a host event

```ts
await inject(NexaService).emit('app::Add', 10);
```

The event goes to every running program that declares it. It must be listed in
`events`.

### Run a program without a view

`NexaService.create(app, onPatches?, onClosed?)` returns a `NexaInstance` of the
Web SDK with everything the application offers; `release(instance)` closes it.
