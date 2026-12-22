# Nexa for Go

Runs compiled Nexa programs from Go. The package calls the C library of the
NexaVM through cgo. What a host can and cannot do with it is listed in
[EMBEDDING.md](../../docs/EMBEDDING.md#what-c-and-go-hosts-can-and-cannot-do).

## Build

You need Go 1.22 or newer, a C compiler and the Rust toolchain. From the repository
root:

```bash
cargo build --profile capi -p nexa-capi
```

The package links `target/capi/libnexa_c.a` of this checkout, by a path relative
to the package. Keep it inside the repository, for example with a `replace` line in
your `go.mod`:

```text
require github.com/fluffelpuff/nexa/sdk/go v0.0.0
replace github.com/fluffelpuff/nexa/sdk/go => ../nexa/sdk/go
```

Tested on macOS. The linker flags for Linux are untested, and there are none for
Windows.

## Example

[example/main.go](example/main.go) runs the counter program of the Angular example:

```bash
nexac compile --out app.nxb sdk/angular/example/Counter.nxsh
```

```bash
cd sdk/go && go run ./example ../../app.nxb
```

The tests compile the same program with `target/release/nexac`, or with the
compiler named in `NEXAC`:

```bash
cd sdk/go && go test ./...
```

## Use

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

| Method | Purpose |
|---|---|
| `New`, `Close` | Create and release an instance. |
| `Load`, `AddLibrary` | The program and its libraries. |
| `Requirements` | What the program declares. |
| `ProvideFunction`, `ProvideEvent`, `ProvideComponent`, `Grant` | What the host offers. |
| `SetArguments`, `SetEnvironment` | What the program reads with the packages `args` and `env`. |
| `OnOutput`, `OnPatch` | Receive text and view changes. |
| `SetLimits` | Memory budgets and the number of instruction quanta. |
| `SetLoadBudget` | Memory budget for reading and linking the program. |
| `Link` | Check the program against what was offered. |
| `Call` | Run an exported function. |
| `Emit`, `RunPending` | Deliver a host event and run its handlers. |
| `Mount`, `Unmount`, `Dispatch`, `AdvanceTime` | Views and timers. |

| Nexa | Go result | Go argument |
|---|---|---|
| `int` | `int64` | `int`, `int32`, `int64` |
| `byte` | `uint8` | `uint8` |
| `bool` | `bool` | `bool` |
| `float` | `float64` | `float32`, `float64` |
| `string` | `string` | `string` |
| `error` | `nexa.ErrorValue` | `nexa.ErrorValue` |

A host function that returns an error, or panics, fails the program's call with
that message. A call while the instance is running another one, also from a
callback, returns `nexa.ErrBusy`.
