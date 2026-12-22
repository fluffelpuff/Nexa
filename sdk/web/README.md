# @nexa/web

Runs Nexa programs in a browser with `nexavm.wasm`. Each instance runs in its own
Web Worker. The package has no runtime dependencies.

## Usage

```ts
import { NexaRuntime, value } from '@nexa/web';

const runtime = new NexaRuntime();
await runtime.initialize(); // uses the nexavm.wasm that comes with the package

const binary = new Uint8Array(await (await fetch('./app.nxb')).arrayBuffer());
const instance = await runtime.createInstance(
    { binary, profile: 0x53 },
    {
        uiEnabled: true,
        // What this application offers, by the names the program uses.
        components: ['column', 'text', 'button'],
        functions: { 'demo::Double': request => value('int', (request.args[0].value as bigint) * 2n) },
        authorize: () => true,
        onPatches: batch => render(batch),
    },
);
await instance.mount();
```

The program declares what it needs from its host, and the host provides it by
name. There are no IDs to choose and no separate contract file:

```nexa
#registry
	component button(string text, bool disabled) {
		event click();
	}
	function demo::Double(int) -> int
	event demo::Ready(int)
#end
```

`createInstance` fails with a message naming the first component, function or
event the program declares and the host does not provide.

`render` is your renderer. It must apply a batch synchronously. Patches carry
IDs; `instance.component(patch.component)` returns the component's name and its
properties, events and slots by name.

* `profile` is `0x53` for a program with UI and `0x2b` without.
* `libraries: [{ binary }]` supplies linked libraries, including indirect ones.
  Nothing is searched. A library carries its module path (`--module` of `nexac`);
  `path` is optional and, if given, must be the same.
* `invoke(id, args)` calls an exported function; `nexac exports` prints the IDs.
* `dispatch`, `advanceClock`, `pump` and `tick` deliver events and time.
* `close()` ends an instance, `runtime.close()` all of them.

## What the program may do

Nothing is granted unless the host passes it:

| Option or method | Grants |
|---|---|
| `functions` | Implementations of host functions, by `alias::name` |
| `components` | Names of the host components the renderer draws |
| `events` | Host events the host can emit, by `alias::name` |
| `libraryGrants` | Libraries that may call a host function: `{ library, function }` |
| `authorize` | A final check before each host call |
| `shareMemory`, `shareFile`, `shareDirectory` | Files under virtual paths |
| `registerNetworkProvider`, `allowConnection` | Network access |
| `nsiModules`, `nsiImports`, `nsiGrants` | Native service modules |

`args` and `env` are the arguments and environment variables the program reads with
the packages `args` and `env`; the environment is empty without `env`. The `name` of
the program, for example `app.nxb`, makes argument 0 `web://app.nxb`.

`fuel`, `sharedFuel` and `memory` limit resources; `memory.load` is the budget for
reading and linking a program. `disabledFeatures` switches VM
features off before any guest code runs.

## Instance methods

All return promises unless noted.

| Method | Purpose |
|---|---|
| `invoke(id, args)` | Call an exported function. |
| `mount()`, `unmount()`, `suspend()`, `resume()` | View lifecycle. |
| `dispatch(generation, node, event, args)`, `enqueue(...)` | Deliver a UI event. |
| `dispatchRoute(route, args)`, `enqueueRoute(route, args)` | The same by event route. |
| `emit(event, ...args)` | Emit a host event listed in `events`. Resolves to the number of handlers reached; `pump` runs them. |
| `eventArguments(event)` (not a promise) | The argument types the program declares for a host event, or `undefined`. |
| `advanceClock(ms)`, `poll()`, `pump(max, resumePaused)`, `tick(ms, max)` | Drive timers and queued work. |
| `resumeExecution()`, `stopExecution()` | Continue or stop a paused execution. |
| `openView(component)`, `closeView(handle)`, `suspendView`, `resumeView`, `roots()` | Additional root views. |
| `respond(request, value)`, `reject(request)`, `cancel(request)`, `service(request)` | Answer host requests. |
| `registerHostOverride(id, handler)` (not a promise) | Replace a host function. |
| `snapshot()`, `restore(bytes)` | Save and restore `persist` state. |
| `privacy()`, `updatePrivacy(state)` | Screen privacy state. |
| `setFsMode`, `shareDirectory`, `shareFile`, `shareMemory`, `shareResources`, `unshareFile`, `unshareDirectory` | Filesystem. |
| `setNetworkMode`, `getNetworkMode`, `allowConnection`, `revokeConnection`, `clearNetworkPermissions`, `listNetworkPermissions` | Network permissions. |
| `registerNetworkProvider(protocol, provider)` | Implementation of `fetch`, `dns`, `tcp`, `udp`, `tls`, `websocket`, `ssh` or `webrtc`. |
| `disableFeatures(names)` | Switch VM features off. |
| `close()` (not a promise) | End the instance. |

Text input and output are controlled with `textInputEnabled` and `textOutputEnabled`;
input comes from your `readText`, `readChar` and `readKey` functions.
`RuntimeOptions` limits the number of instances and the time a command or download
may take.

## Building the package

From the repository root, see [COMPILING.md](../../docs/COMPILING.md).

## Where the VM comes from

The released package carries `nexavm.wasm` and the worker inside its JavaScript, as
two modules that are loaded only when needed. With a bundler such as the Angular
build they become separate chunks (about 2 MB compressed for the VM), and the
application needs no extra files and no settings for them. Pass your own instead to
serve the VM from a CDN or to cache it separately:

```ts
await runtime.initialize('/vm/nexavm.wasm'); // a URL, bytes or a compiled module
new NexaRuntime({ workerFactory: () => new Worker('/vm/worker.js', { type: 'module' }) });
```

`nexavm.wasm` is in the package as a file too, under `dist/`. The worker is created
from a `blob:` address, so a Content-Security-Policy needs `worker-src blob:`, or
a `workerFactory`. A build from the repository has neither module: run
`node tools/prepare-angular.mjs` to put them into `sdk/web/dist`, or pass the
`nexavm.wasm` and the worker yourself.

## Version

The SDK and `nexavm.wasm` must come from the same sources. The SDK checks the ABI
version and fingerprint and refuses a module that does not match, see
[ABI.md](../../docs/ABI.md).

## Development

```bash
npm ci
```

```bash
npm test
```
