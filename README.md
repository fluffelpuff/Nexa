<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/nexa-logo-dark.svg">
    <img src="assets/logo/nexa-logo-light.svg" alt="Nexa" width="296" height="96">
  </picture>
</p>

# Nexa

Nexa is a small language family with its own bytecode and virtual machine, written
in Rust. This is version 1.0.0 Beta 2.

> **Beta: the interfaces are not stable yet.** The WebAssembly ABI, the Rust, C and Go
> interfaces, the Web and Angular SDKs and the protocols for native and display
> libraries can change without a new version number; they stay at 1.0.0 during the beta.
> Use the VM, the SDK and the headers from the same release, and rebuild your hosts and
> native libraries when you update.

* **NX++** (`.nxpp`): programs without a user interface.
* **NX#** (`.nxsh`): components and reactive views.
* **NexaAssembly** (`.nxasm`): bytecode written by hand.

Programs are compiled to a verified binary format and run by `nxvm` or, in a
browser, by `nexavm.wasm`. What a program can reach is decided by the host.

## Quick start

Requires Rust 1.88.0, Python 3.11 or newer and a C compiler. On Linux and macOS
the VM also needs `perl` and `make`, because it builds OpenSSL.

```bash
./build-native.sh
```

Save this as `hello.nxpp`:

```nexa
@use text

fn Main() {
	text::PrintLine("Hello from Nexa");
}
```

```bash
target/release/nexac compile --out hello.nxb hello.nxpp
```

```bash
target/release/nxvm run hello.nxb
```

> `nxvm run` gives a program full access to your files. Run programs you do not
> trust with `--fs-mode disabled` or `--fs-mode restricted`. It also shows a program
> all your environment variables; `--env-mode disabled` prevents that.

## What you can build

| Goal | Result | How |
|---|---|---|
| Command line program | `.nxb`, run with `nxvm` | [Application](docs/COMPILING.md#application-nxb) |
| Reusable library | `.nxdynlb`, loaded at run time | [Library](docs/COMPILING.md#library-nxdynlb) |
| Plug-ins chosen while the program runs | `.nxdynlb`, loaded with `LoadLib` | [Libraries loaded while running](docs/LANGUAGE.md#libraries-loaded-while-running) |
| Static library | `.nxa`, built into programs like `.a` in C | [Static libraries](docs/COMPILING.md#static-libraries-nxa) |
| Project with dependencies from folders or Git | `nexa.toml`, `nexac build` | [Projects](docs/COMPILING.md#projects-with-nexatoml) |
| Program that keeps data in its own file | `--dynamic-data`, `ReadChunk` | [Dynamic data](docs/LANGUAGE.md#dynamic-data) |
| Single executable for Linux, macOS or Windows | one file with the VM inside | [Standalone](docs/COMPILING.md#standalone-executable) |
| Program or UI in a browser | `.nxb` with `nexavm.wasm` and the Web SDK | [WebAssembly](docs/COMPILING.md#webassembly) |
| Graphical application | NX# views, drawn by a renderer you provide, or by your Angular components | [UI.md](docs/UI.md) |
| Nexa inside your own application | The VM in Angular, Rust, C or Go | [EMBEDDING.md](docs/EMBEDDING.md) |

The language has structs, enums, generics, interfaces, methods, events, `async`
and `await`, timers, maps, slices and optionals. The standard library covers text,
numbers, dates, JSON, XML, YAML, TOML, CSV, Markdown, compression, archives,
cryptography, Bitcoin keys, files, networking and starting programs.

On macOS with Apple silicon, `nxvm` translates the code a developer puts between
`#jit` and `#end` to machine code ([JIT](docs/TOOLS.md#jit)). Not included in this version:
the JIT on other systems, ahead-of-time compilation (AOT) and foreign language
integration. Native applications get no ready-made renderer apart from a
one-button sample for Linux.

## Documentation

| Document | Read it for |
|---|---|
| [docs/COMPILING.md](docs/COMPILING.md) | Building the tools and compiling programs, every option |
| [docs/LANGUAGE.md](docs/LANGUAGE.md) | The language |
| [docs/STDLIB.md](docs/STDLIB.md) | Every standard function |
| [docs/UI.md](docs/UI.md) | Components and views |
| [docs/TOOLS.md](docs/TOOLS.md) | `nexac`, `nxvm`, `nxldd` and the console |
| [docs/EMBEDDING.md](docs/EMBEDDING.md) | Using the VM from Angular, Rust, C and Go |
| [docs/HOSTING.md](docs/HOSTING.md) | Host declarations, permissions, limits |
| [docs/ASSEMBLY.md](docs/ASSEMBLY.md) | NexaAssembly |
| [sdk/web/README.md](sdk/web/README.md) | Web SDK |
| [sdk/angular/README.md](sdk/angular/README.md) | Angular package |
| [sdk/go/README.md](sdk/go/README.md) | Go package |
| [docs/ABI.md](docs/ABI.md) | WebAssembly interface |
| [docs/RELEASE.md](docs/RELEASE.md) | Builds and releases |

## Layout

| Path | Content |
|---|---|
| `src/` | Shared core: binary format, verifier, linker, VM, standard packages, command line |
| `crates/` | `nexa-compiler`, `nexa-vm`, `nexa-wasm`, `nexa-capi` |
| `sdk/web/`, `sdk/angular/`, `sdk/go/` | TypeScript SDK, Angular package, Go package |
| `editors/vscode/` | VS Code extension |
| `include/nexa/` | C headers: the VM, native service and display modules |
| `stdlib/` | Built-in libraries |
| `examples/`, `tests/` | Examples and tests |
| `tools/` | Build and check scripts |

## License

BSD-3-Clause, see [LICENSE](LICENSE).
