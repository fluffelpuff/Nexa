# Embedding Nexa in your application

Nexa is compiled. You build a program with `nexac` on your build machine, ship the
`.nxb` file, and your application loads and runs it. The application never
compiles source.

| Host | Use | Page section |
|---|---|---|
| Angular | `@nexa/angular` on top of the Web SDK | [Angular](#angular) |
| Browser without Angular | `@nexa/web` | [sdk/web/README.md](../sdk/web/README.md) |
| Rust | the `nexa-vm` crate | [Rust](#rust) |
| C and C++ | `libnexa_c` and `include/nexa/nexa.h` | [C](#c) |
| Go | `sdk/go` on top of the C library | [Go](#go) |

## The idea

The program says in its source what it needs. The host provides it by name. There
are no IDs to choose and no separate description file.

This program is [sdk/angular/example/Counter.nxsh](../sdk/angular/example/Counter.nxsh).
All sections below run it.

```nexa
#registry
	component panel(string title) {
		slot content;
	}
	component text(string text) {}
	component button(string text) {
		event click();
	}
	function app::Double(int) -> int
	event app::Add(int)
#end

@use app "app"

component Main() {
	state int count = 1;

	/** Subscriptions are not allowed in lifecycle hooks, so a timer starts this one. **/
	timer after 1 {
		HostSubscription sub = subscribeHost(app::Add, add);
	}

	fn add(int amount) {
		count = count + amount;
	}

	fn increment() {
		count++;
	}

	async fn double() {
		count = await app::Double(count);
	}

	viewnml {
		<panel title="Counter">
			<text>Count: {count}</text>
			<button on:click={increment}>Add one</button>
			<button on:click={double}>Double in Angular</button>
			<if when={count > 10}>
				<text>More than ten</text>
			</if>
		</panel>
	}
}
```

```bash
nexac compile --out app.nxb sdk/angular/example/Counter.nxsh
```

The host has to provide the three components, the function `app::Double` and the
event `app::Add`. Loading fails with a message naming the first thing that is
missing. The syntax of the declarations is in
[LANGUAGE.md](LANGUAGE.md#host-declarations).

While a handler waits at `await`, other events still run. In a host that answers
calls asynchronously, such as Angular, an `app::Add` that arrives while `double`
waits for its reply is overwritten when `double` assigns the result.

No host comes with built-in components. A view consists of the components your
application provides.

## Angular

The package is [sdk/angular](../sdk/angular/README.md). Its README lists the build
steps and the full API. The registration looks like this:

```ts
provideNexa({
    components: { panel: PanelComponent, text: TextComponent, button: ButtonComponent },
    functions: { 'app::Double': request => value('int', (request.args[0].value as bigint) * 2n) },
    events: ['app::Add'],
    disabledFeatures: ['fs', 'network', 'nsi', 'loop.unlimited'],
})
```

The released `@nexa/web` carries `nexavm.wasm` and its worker, so the registration
needs neither. See [Where the VM comes from](../sdk/web/README.md#where-the-vm-comes-from).

```html
<nexa-view program="app.nxb" (failed)="error.set($event.message)" />
```

```ts
inject(NexaService).emit('app::Add', 10);
```

## Rust

The `nexa-vm` crate re-exports the VM. Building it needs no Python. If Python 3.11
or newer is missing, the build prints a warning and skips the check that the source
tree and its fingerprint match.

```toml
[dependencies]
nexa-vm = { path = "../nexa/crates/nexa-vm", default-features = false, features = ["stdlib-backends"] }
```

`default-features = false` leaves out the command line runner and its network
clients.

The order of use:

1. `linker::Program::requirements` lists what the program declares.
2. `Registry::offer` takes the names the application implements. Grant libraries
   with `Registry::grant_named`.
3. `linker::Program::link_with_registry`, then `vm::Vm::new` with limits, or
   `new_with_capabilities`.
4. Implement host functions with `register_host_override`.
5. Call an exported function with `start(vm.entry("Name"), args)`, or `mount` a
   view. Answer `AwaitingHost` with `dispatch_host_override` until the execution is
   `Completed`.
6. `emit_host_event("app::Add", args)` delivers a host event; `poll` runs the
   handlers.

[crates/nexa-vm/examples/embed.rs](../crates/nexa-vm/examples/embed.rs) does exactly
this with the program next to it:

```bash
nexac compile --out app.nxb crates/nexa-vm/examples/embed.nxpp
```

```bash
cargo run -p nexa-vm --example embed -- app.nxb
```

A view needs `HostCapabilities { ui_enabled: true, .. }` and a renderer for the
patches from `take_patches`.

With the Cargo feature `jit` (a default feature; add it to `features` next to
`default-features = false`), `Vm::new` translates the `#jit` code of every module
with the JIT flag on macOS on ARM64. `vm.disable_features(&["jit".to_string()])`
keeps that code in the interpreter. `jit_statistics()` counts translated functions
and machine code runs. The [JIT section of TOOLS.md](TOOLS.md#jit) describes what
can be translated.

## C

The interface is [include/nexa/nexa.h](../include/nexa/nexa.h), which documents
every function.

```bash
cargo build --profile capi -p nexa-capi
```

This writes `target/capi/libnexa_c.a` and the shared library next to it
(`libnexa_c.so`, `libnexa_c.dylib` or `nexa_c.dll`). The `capi` profile is a
release build that unwinds on panic, so that an internal error returns
`NEXA_PANICKED` and your process keeps running. Do not build the library with
`--release`.

[crates/nexa-capi/examples/embed.c](../crates/nexa-capi/examples/embed.c) runs the
counter program:

```bash
cc -std=c11 -Iinclude crates/nexa-capi/examples/embed.c -Ltarget/capi -lnexa_c -o embed
```

```bash
LD_LIBRARY_PATH=target/capi DYLD_LIBRARY_PATH=target/capi ./embed app.nxb
```

The order of use:

1. `nexa_new`, `nexa_load`, and `nexa_add_library` for each library.
2. `nexa_provide_function`, `nexa_provide_event`, `nexa_provide_component`.
   `nexa_requirements` lists what the program declares.
3. Optional: `nexa_set_arguments`, `nexa_set_environment` for the packages `args` and
   `env`, see [HOSTING.md](HOSTING.md#arguments-and-environment-variables).
4. `nexa_on_output` to receive printed text, `nexa_on_patch` to show a view.
5. `nexa_set_limits`, then `nexa_link`.
6. `nexa_call`, `nexa_emit` with `nexa_run_pending`, `nexa_mount`, `nexa_dispatch`,
   `nexa_advance_time`.
7. `nexa_free`.

## Go

The package is [sdk/go](../sdk/go/README.md). It links the static C library, so
build that first.

```go
vm, err := nexa.New()
defer vm.Close()
vm.Load(program)
for _, name := range []string{"panel", "text", "button"} {
    vm.ProvideComponent(name)
}
vm.ProvideEvent("app::Add")
vm.ProvideFunction("app::Double", func(args []any) (any, error) {
    return args[0].(int64) * 2, nil
})
vm.OnPatch(func(p nexa.Patch) { /** draw the change **/ })
vm.Link()
vm.Mount()
```

Every method returns an error; check them.

## What C and Go hosts can and cannot do

The C interface, and with it the Go package, is smaller than the Rust API and the
Web SDK:

| | C and Go |
|---|---|
| Values | `int`, `byte`, `bool`, `float`, `string`, `error`. A program that exchanges arrays, structs, maps or other types with the host is refused at link time. |
| Host functions | Synchronous. They return before the program continues. |
| Native service modules (NSI) | Not available. |
| Text input | Not available. Output goes to your callback, or to standard output. |
| Files and network | Not available. There is no function to share files or allow connections. |
| Threads | An instance may move between threads, one caller at a time. A second call, also from a callback, returns `NEXA_BUSY`. |
| Entry points | `nexa_call` runs exported functions: `export fn`, and the `fn Main` of an NX++ program. Nothing runs by itself. |

Two things to set up yourself:

* **Run time.** Without `max_quanta` in `nexa_set_limits`, a program with an endless
  loop never returns. One quantum is 100,000 instructions.
* **Memory.** There is no cap unless you set one with `nexa_set_limits`. The
  budgets count logical bytes, not the memory of your process. `nexa_set_load_budget`
  does the same for reading and linking a program you did not build yourself.

## Timers

Timers exist in NX# only. They run while the program is mounted and only when the
host reports that time has passed: `advance_time` in Rust, `nexa_advance_time` in
C, `AdvanceTime` in Go, `advanceClock` in the Web SDK. `<nexa-view>` does this by
itself.

A program with `virtual component Main()` has timers without showing anything. C
and Go hosts still set a patch callback before linking and then mount.
