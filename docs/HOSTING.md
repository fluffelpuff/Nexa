# Hosting: host declarations, permissions, limits

A Nexa program can only do what its host gives it. The one broad default to know:
the native `nxvm run` and `nxvm console` commands give full filesystem access, see
[Files](#files).

## What a program needs from its host

A program declares it in its source, in a `#registry` block
([syntax](LANGUAGE.md#host-declarations)):

```nexa
#registry
	component button(string text, bool disabled) {
		event click();
	}
	function demo::Double(int) -> int
	event demo::Ready(int)
#end
```

The compiler writes the declarations into the binary. There is no separate contract
file and there are no IDs to choose: host and program find each other by name, and
the VM checks types and names when the program is loaded. A host that does not
provide something the program declares is refused at that point.

| Host | How it provides |
|---|---|
| [Web SDK](../sdk/web/README.md) | `functions`, `components` and `events` of `createInstance`. |
| [Angular](EMBEDDING.md#angular) | `functions`, `components` and `events` of `provideNexa`. |
| [Rust](EMBEDDING.md#rust) | `Program::requirements` lists what is declared; `Registry::offer` takes the names the application implements. |
| [C](EMBEDDING.md#c), [Go](EMBEDDING.md#go) | One call for each function, event and component. |
| `nxvm` | Offers what the program declares. It implements no host functions of your own. |

A call of a host function stops `nxvm run` with `host response required`. For
experiments, `nxvm console --demo-host` implements `demo::Double(int) -> int`,
`demo::Notify(int)` and `demo::TryDouble(int) -> (int,error)`, and lets you answer
calls by hand with `host manual` and `reply SEQ TYPE VALUE`.

### Grants

Declaring something does not allow using it everywhere. The application may call the
host functions it declares. A library may only call a host function the host grants
to it, and native service functions need a grant for every module that uses them.

```bash
nxvm console --demo-host --grant 'demo/math=demo::Double' app.nxb
```

A grant is `MODULE=SYMBOL`. `MODULE` is `@app` for the application or a library path.
`SYMBOL` is `alias::name` or, for native services,
`manufacturer:namespace:name@version`. `--grant` works with `run`, `console` and
`link-check`. In Rust use `Registry::grant_named`, in the Web SDK `libraryGrants` and
`nsiGrants`.

## Files

| Mode | Meaning |
|---|---|
| `full` | The host file system, with the rights of the process. |
| `restricted` | Only what the host has shared. |
| `disabled` | No filesystem functions. |

**`nxvm run` and `nxvm console` start in `full`.** A program can read and overwrite
any file your user can. For programs you do not trust:

```bash
nxvm run --fs-mode restricted --share-dir ./data:/data:ro app.nxb
```

A VM created through the Rust API or WebAssembly starts in `restricted` and sees
only what is shared. A running VM's mode can only be tightened.

A program that [loads a library while running](LANGUAGE.md#libraries-loaded-while-running)
reads the library files through the same file system. A host that provides files
itself gets one `ReadFile` request per file, as for any other read.

## Network

Network access starts in `restricted`: each destination must be allowed.

```bash
nxvm run --allow-connect https://example.com:443 app.nxb
```

A permission is `scheme://host:port` or `scheme://host:first-last`. The scheme is
one of `http`, `https`, `ws`, `wss`, `tcp`, `udp`, `tls`, `ssh`, `webrtc`, `dns`.
The host is a name, `*.name` for subdomains, an IP address or a CIDR block.

## Native service functions

A program declares functions of a native service module in the source:

```nexa
#registry
	0x0001:0x0002 Connect@1.0 (string) -> int = CONNECT
	0x0001:0x0002 async Receive@1.0 (int) -> string = RECEIVE
	0x0001:0x0002 event DataReceived@1.0 (int, string) = DATA
#end

fn Main() {
}
```

The declaration alone grants nothing. The host needs a module that provides the
function and a grant, for example `--grant '@app=0x0001:0x0002:Connect@1.0'`.
`nxvm` loads modules from `--nsi-dir`, or
from the `nsi` directory next to the executable. A module is a shared library that
exports `nexa_nsi_v1`, specified in [include/nexa/nsi.h](../include/nexa/nsi.h).

A display library for graphical applications is specified in
[include/nexa/ndi.h](../include/nexa/ndi.h). `nxvm run` needs one to show an NX#
view; without it use `ui-preview`.

> Native service and display modules are ordinary native code with the rights of
> the process. Load only modules you trust.

## Text input and output

`nxvm` connects the `text` functions to the terminal. `--no-text-input` and
`--no-text-output` refuse them; an embedding host decides the same through its
settings.

## Arguments and environment variables

```bash
nxvm run app.nxb -- first second
```

```bash
nxvm run --env-mode restricted --env HOME --env LANG app.nxb
```

The program reads both with the packages [`args`](STDLIB.md#args-program-arguments)
and [`env`](STDLIB.md#env-environment-variables).

> `nxvm` and standalone executables show a program **all** environment variables of
> their process, access tokens included. For a program you do not trust use
> `--env-mode disabled` or `--env-mode restricted`.

With `restricted`, the program sees only the variables named with `--env`; others
are missing from `env::Names` too. With `disabled` it sees none and cannot set any.
An argument that is not valid UTF-8 stops `nxvm` before the program starts.

An embedding host passes both itself. Without that, the environment is empty:

| Host | Arguments | Variables |
|---|---|---|
| Angular | `[args]` on `nexa-view`, or `args` in `provideNexa` | `[env]`, or `env` |
| Web SDK | `args` in the options, `name` of the program | `env` |
| Rust | `Vm::set_arguments` | `Vm::set_environment` |
| C | `nexa_set_arguments` | `nexa_set_environment` |
| Go | `SetArguments` | `SetEnvironment` |

Each VM has its own copy. A host can replace it until the program first reads it;
C and Go hosts until `nexa_link` or `Link`.

## Switching features off

```bash
nxvm run --disable-feature network --disable-feature fs app.nxb
```

A disabled feature is checked when the program is loaded and when it runs. Names
are capability names such as `fs`, `fs.full`, `network`, `network.full`, `fetch`,
`websocket`, `webrtc`, `tcp`, `udp`, `tls`, `ssh`, `dns`, `nsi`, `ndi`, `dynlibs`,
`assembly`, `resources`, `async`, `await`, `events`, `generics`, `interfaces` and
`methods`. `dynlibs` concerns libraries that come from outside the program file; those
[inside it](COMPILING.md#static-libraries-nxa) keep working. With `dynlibs`
switched off, `LoadLib` loads nothing. A program can also give up features itself with `restrictFeature`, see
[LANGUAGE.md](LANGUAGE.md#system-functions).

## Source information in modules

A module can carry information about its source. It is ignored for decisions
unless the host trusts it (`--trust-source-metadata`). Trust it only for modules
you built yourself.

## Embedding

How to load and run programs from your own application in Angular, Rust, C or Go:
[EMBEDDING.md](EMBEDDING.md).

## Limits

| Limit | Default |
|---|---|
| Instructions per execution quantum | 100,000; then the task pauses and can be resumed. |
| Logical memory for state and per task | No cap. A host can set both, and VM-wide budgets. |
| Logical memory for reading and linking binaries | No cap. A host can set a load budget. Without one, the types a binary refers to may expand to 64 MiB or 64 times its size, whichever is more. |
| Instructions, locals, functions, names, texts, collections | None of their own; they count against the budgets above. Sizes and indices are 64 bits wide in the file format. A library function that needs more memory than the system gives stops with `out of memory`. |
| Parts of one struct type, counting the parts of nested types | 1,000,000, checked by the compiler |
| One network message or HTTP response | 256 MiB |

The `nxvm` command line has no options for memory budgets. Untrusted programs need
a host that sets them through the Rust API, the C or Go interface or the Web SDK. The budgets count
logical bytes and are not a limit on the process's real memory use.

## Built-in libraries

Libraries found under [stdlib/](../stdlib/README.md) are compiled into the tools
and the VM at build time. `nexac bundle-list` shows them.
