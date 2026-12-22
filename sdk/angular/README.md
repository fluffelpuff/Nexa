# @nexa/angular

Runs Nexa programs in an Angular application and draws their views with your
Angular components. It builds on [@nexa/web](../web/README.md), so each program
runs as WebAssembly in its own Web Worker.

Works with Angular 19 and 22 and is built with Angular 19. The package has no components of its own that appear on
screen: every tag a program uses is a component your application registers.

## Install

A release carries both packages as `nexa-web-<version>.tgz` and `nexa-angular-<version>.tgz`:

```bash
npm install https://github.com/fluffelpuff/Nexa/releases/download/v1.0.0/nexa-web-1.0.0.tgz https://github.com/fluffelpuff/Nexa/releases/download/v1.0.0/nexa-angular-1.0.0.tgz
```

Nothing else is needed for the VM: `nexavm.wasm` and the worker are inside
`@nexa/web`. Compile your programs with `nexac` from the release.

## Build

The packages are not published to a registry; you can also build them from the repository. You
need the tools listed in [COMPILING.md](../../docs/COMPILING.md#requirements),
including what WebAssembly needs, and Node.js with npm. npm downloads Angular and
the build tools.

From the repository root, build the Web SDK and `nexavm.wasm`:

```bash
node tools/prepare-angular.mjs
```

This embeds `nexavm.wasm` and the worker into `sdk/web/dist`, so that the application
needs no files for them, and also puts both, with the worker's modules, into
`target/angular/assets` for hosts that serve them as files.

Then build the Angular package:

```bash
cd sdk/angular && npm install && npm run build
```

## Run the example

```bash
cd sdk/angular/example && npm install
```

```bash
mkdir -p libs/demo && nexac compile --library --module demo/math --out libs/demo/math.nxdynlb Math.nxsh && cp libs/demo/math.nxdynlb public/math.nxdynlb
```

```bash
nexac compile --lib libs/demo/math.nxdynlb --out public/linked.nxb Linked.nxsh
```

```bash
nexac compile --out public/app.nxb Counter.nxsh
```

```bash
nexac compile --out public/blocked.nxb Blocked.nxsh
```

```bash
npm run build
```

```bash
python3 -m http.server 4200 --bind 127.0.0.1 --directory dist/browser
```

Open `http://127.0.0.1:4200`. `nexac` does not overwrite files: delete
`public/app.nxb` before compiling again. After a change to the Nexa sources, run
`prepare-angular.mjs` again; the SDK refuses a `nexavm.wasm` that does not belong
to it. The second program, `blocked.nxb`, runs an endless loop and is stopped,
because the example switches that feature off.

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

`nexavm.wasm` and the worker are part of `@nexa/web` (`prepare-angular.mjs` puts
`nexavm.wasm` into `sdk/web/dist`), and the Angular build ships them with your
application. You do not copy them and need no entry for them in `angular.json`.

### Register the host

```ts
import { provideNexa } from '@nexa/angular';
import { value } from '@nexa/web';

bootstrapApplication(AppComponent, {
    providers: [
        provideNexa({
            components: { panel: PanelComponent, text: TextComponent, button: ButtonComponent },
            functions: { 'app::Double': request => value('int', (request.args[0].value as bigint) * 2n) },
            events: ['app::Add'],
            disabledFeatures: ['fs', 'network', 'nsi', 'loop.unlimited'],
        }),
    ],
});
```

`provideNexa` also takes a function that returns the configuration, so a host
function can use `inject()`.

| Option | Meaning |
|---|---|
| `wasm` | `nexavm.wasm` as URL or bytes. Default: the file of `@nexa/web`. |
| `components` | Angular components by the name `#registry` uses. |
| `functions` | Host functions by `alias::name`. They may return a promise. |
| `events` | Host events the application can emit. |
| `workerFactory` | How the worker is created. Default: the worker of `@nexa/web`. |
| `disabledFeatures` | VM features that are off for every program, for example `fs`, `network`, `nsi`, `dynlibs` or `loop.unlimited`. A program that uses one is stopped with an error, which `failed` reports. The names are listed in [HOSTING.md](../../docs/HOSTING.md#switching-features-off). It cannot be switched on again. |
| `args`, `env` | Arguments and environment variables for every program. A `nexa-view` can replace them. |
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

The program reads arguments and environment variables you pass with the packages
[`args`](../../docs/STDLIB.md#args-program-arguments) and
[`env`](../../docs/STDLIB.md#env-environment-variables):

```html
<nexa-view program="app.nxb" [args]="['first', 'second']" [env]="{ CITY: 'Berlin' }" />
```

`args::Get(0)` is `web://app.nxb`, your entries start at 1. With the object form of
`program`, set the name with `name: 'app.nxb'`. The inputs apply when the program
starts; a later change does not reach it.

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

### Link libraries

Compile the library as a static library (`.nxa`) and the program with `--static-lib`
instead of `--lib`: the parts of the library the program needs are then inside the
`.nxb` file. The URL form then works and you load nothing else:

```bash
nexac compile --static-library --module demo/math --out math.nxa Math.nxsh
nexac compile --static-lib math.nxa --out public/static.nxb Linked.nxsh
```

```html
<nexa-view program="static.nxb" />
```

With `--lib` the library stays a file of its own.
`program` as a URL loads only the `.nxb` file. A program that links libraries
(`.nxdynlb`) needs the object form, with the bytes of every library, including those
a library depends on. Each library carries its module path, so you give only the
bytes:

```ts
readonly program = signal<App | undefined>(undefined);

async ngOnInit() {
    const load = async (url: string) => new Uint8Array(await (await fetch(url)).arrayBuffer());
    this.program.set({
        binary: await load('app.nxb'),
        profile: 0x53,
        libraries: [{ binary: await load('math.nxdynlb') }],
    });
}
```

```html
@if (program(); as app) { <nexa-view [program]="app" /> }
```

A library may only call host functions that you grant it with `libraryGrants`, for
example `libraryGrants: [{ library: 'demo/math', function: 'app::Double' }]`. Do not
list `dynlibs` in `disabledFeatures` if programs link libraries with `--lib`: that
feature switches libraries from outside the program file off. The example links a small library, see `Linked.nxsh` and `Math.nxsh`.

### Emit a host event

```ts
await inject(NexaService).emit('app::Add', 10);
```

The event goes to every running program that declares it. It must be listed in
`events`.

### Run a program without a view

`NexaService.create(app, onPatches?, onClosed?, { args, env }?)` returns a `NexaInstance` of the
Web SDK with everything the application offers; `release(instance)` closes it.
