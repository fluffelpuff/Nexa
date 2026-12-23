# Compiling

Two different things are compiled: the Nexa tools themselves (Rust) and your Nexa
programs (with `nexac`).

- [Part 1: build the tools](#part-1-build-the-tools)
- [Part 2: compile a program](#part-2-compile-a-program)
- [Part 3: what you can build from a program](#part-3-what-you-can-build-from-a-program)
- [Part 4: build a reduced VM](#part-4-build-a-reduced-vm)
- [Common errors](#common-errors)

## Part 1: build the tools

### Requirements

| Tool | Needed for |
|---|---|
| Rust 1.88.0 | Everything. `rust-toolchain.toml` selects it, with `rustfmt`, `clippy` and the `wasm32-unknown-unknown` target. |
| Python 3.11 or newer | Everything. The build checks a source fingerprint. |
| A C compiler | Everything. Some dependencies contain C or assembly. |
| `perl` and `make` | `nxvm` on Linux and macOS. OpenSSL, used by `ssh`, is built from source and linked in. |
| Node.js | The WebAssembly build (compression). |
| npm | The Web SDK. |
| `bash` | The `.sh` scripts. Without it, call the Python scripts in `tools/` directly. |

Cargo dependencies are taken from the local cache when possible. The build scripts
fetch them from the registry if the cache is missing something. They never change
`Cargo.lock`: if it no longer matches the `Cargo.toml` files, the build stops. Run
`cargo fetch` to update it, and check the new versions before you release them.

### Build scripts

Run them from the repository root.

| Command | Builds | Output |
|---|---|---|
| `./build.sh` | Everything below except standalone templates | |
| `./build-native.sh` | Compiler, VM, dependency lister | `target/release/nexac`, `nxvm`, `nxldd` |
| `./build-wasm.sh` | WebAssembly VM | `target/wasm32-unknown-unknown/release/nexavm.wasm`, `.wasm.gz`, `.wasm.br` |
| `./build-sdk.sh` | Web SDK npm package | `target/sdk/nexa-web-1.0.0.tgz` |
| `./build-bundle.sh` | Only the built-in library catalog | `target/embedded/` |
| `cargo build --profile capi -p nexa-capi` | C library, see [EMBEDDING.md](EMBEDDING.md#c) | `target/capi/libnexa_c.a` and a shared library |

None of the `build*.sh` scripts builds the C library.

The same without `bash`, for example on Windows:

```bash
python3 tools/build_distribution.py native
```

`build_distribution.py` accepts `native`, `wasm`, `all`, `standalone-elf`,
`standalone-pe`, `standalone-macho` and `standalone-all`. A build does these steps
in order:

1. Fetch the Cargo dependencies.
2. Write the source fingerprint (`ABI-FINGERPRINT`).
3. Build a first `nexac` into `target/bootstrap`.
4. Compile the libraries in [stdlib/](../stdlib/README.md) with it.
5. Build the final tools, which contain those libraries.

### Plain Cargo

```bash
cargo build --release -p nexa-compiler
```

```bash
cargo build --release -p nexa-vm
```

```bash
cargo build --release -p nexa-wasm --target wasm32-unknown-unknown
```

A plain Cargo build does not include libraries from `stdlib/`. After you change a
source file, write the fingerprint again, or the build stops with
`NexaVM/SDK source pairing is stale`:

```bash
./sync-abi.sh --write
```

### Tests and releases

| Command | Purpose |
|---|---|
| `cargo test --workspace` | Rust tests. |
| `./test-native.sh` | Native checks and tests, including the Rust and C embedding examples, and the Go tests if `go` is installed. |
| `./test-wasm.sh` | WebAssembly tests in a real browser (Chrome or Chromium, `NEXA_BROWSER` overrides the search). |
| `./test-sdk.sh` | Tests of the packaged Web SDK. |
| `./test.sh` | The three above. |
| `./test-angular.sh` | Builds the Angular package and clicks through its example in a browser, as a production and as a development build. Downloads Angular from npm; `test.sh` does not run it. |
| `./fuzz.sh` | Fuzzing. `NEXA_FUZZ_CASES` sets the number of cases. |
| `./release.sh` | Full release, see [RELEASE.md](RELEASE.md). |

### Fuzzing

`./fuzz.sh` runs four suites.

`tests/fuzz.rs` damages bytecode and source text. Nothing may crash.

`tests/syntax_stability.rs` takes the programs in `examples/` and `tests/`,
rearranges their lines, adds comments and changes single tokens. `nexac fmt` may
only change white space, a second run must change nothing, and a valid program
must compile to the same bytes as before.

`tests/bytecode_fuzz.rs` changes the instructions of compiled programs and the
words of NexaAssembly files. Whatever the verifier still accepts is run, with
events, timers, clicks and host answers. A program may fail, but the VM must not
crash, and no case may take 5 seconds (30 seconds in a debug build, where the VM
also checks its memory accounting against a full walk).

`tests/grammar_fuzz.rs` writes random programs and computes their result
itself. The compiler and the VM must agree with it, also on whether the program
stops with an error.

| Test | Programs | Also checked |
|---|---|---|
| `generated_expressions` | One expression of numbers, `bool`, text, enums, arrays, maps, generic structs. | The same as a constant and with temporary variables. With a wrong type it must not compile. |
| `generated_programs` | Variables, slices, maps, `if`, `for`, `range`, `switch`, `break`, `continue`. | With one broken rule it must not compile. |
| `generated_declarations` | Structs, methods, interfaces, generic functions, recursion. | With one bad declaration it must not compile. |
| `generated_state_machines` | Calls on `persist` state in random order. | A failing call changes nothing. Snapshot and restore keep the state. |
| `generated_events_and_tasks` | Module events, events of struct values, `async` functions that wait for the host. They are started, delivered, answered, rejected and cancelled in random order. | The state after every step, the arguments of host calls, the order of events. |
| `generated_timers` | NX#: `scheduleTimer`, `cancelTimer`, `cancelTask`, a component timer. | One delivery per timer and advance, no delivery while the function still waits, unmount ends everything. |
| `generated_components` | NX#: keyed lists, conditions, child components, events to the parent, clicks, input, unmount and mount. | The patches are applied to a tree, which must equal the expected one. |

The first four tests are NX++. `generated_timers` and `generated_components` each
use one fixed program; only the actions are random.

`fuzz.sh` then runs the programs of the first three tests in the WebAssembly VM
as well (`tools/fuzz_wasm.mjs`).

`cargo test` runs 3000 cases of the second and third suite and 300 of each test
in the table. A failure names its seed; the second suite and the table's tests
also save the program in `target/fuzz-failures/`. This repeats one case:

```bash
NEXA_FUZZ_SEED=4 NEXA_FUZZ_CASES=1 cargo test -p nexa-core --release --test grammar_fuzz
```

The generated programs use no libraries, windows or `store` state, and no code
coverage is measured.

## Part 2: compile a program

The examples assume the tools are on your `PATH`. From a checkout, write
`target/release/nexac` and `target/release/nxvm` instead.

### The three steps

```bash
nexac fmt Main.nxpp
```

```bash
nexac compile --out app.nxb Main.nxpp
```

```bash
nxvm run app.nxb
```

`fmt` rewrites the file in the one accepted layout. `compile` refuses a file that
is not in that layout. `compile` never overwrites: delete `app.nxb` before building
again.

### Source files

| Extension | Language | Format check |
|---|---|---|
| `.nxpp` | NX++, no user interface | yes |
| `.nxsh` | NX#, components and views | yes |
| `.nxasm` | NexaAssembly | no |

All files of one module are given on one command line. They share one set of names,
so they need no imports among each other. Files of different languages cannot be
mixed in one module.

```bash
nexac compile --out app.nxb Main.nxpp Model.nxpp Helpers.nxpp
```

### All compile options

| Option | Meaning |
|---|---|
| `--out FILE` | Required. Ends in `.nxb` for an application, `.nxdynlb` for a library, `.nxa` for a static library. A standalone executable may have any name. |
| `--library` | Build a library instead of an application. |
| `--static-library` | Build a [static library](#static-libraries-nxa) (`.nxa`). |
| `--module PATH` | Identity of the library, for example `demo/math`. Required with `--library` and `--static-library`. |
| `--library-version X.Y.Z` | Version of the library. Default `1.0.0`. |
| `--lib FILE.nxdynlb` | Use a library that stays a file of its own. Repeatable. |
| `--static-lib FILE.nxa` | Put the needed parts of a static library [into the output](#static-libraries-nxa). Works for programs and libraries. Repeatable. |
| `-D NAME=VALUE` | Compile-time definition. `-D NAME` means `true`. |
| `--disable-feature NAME` | Reject programs that use a feature. Repeatable. |
| `--fs-mode restricted\|disabled` | Records that the program must run without full (or without any) filesystem access. |
| `--net-mode restricted\|disabled` | The same for the network. |
| `--target wasm32-unknown-unknown` | Compile for the WebAssembly VM. |
| `--standalone --target NAME` | Build a self-contained executable. |
| `--dynamic-data BYTES` | Give the program a [dynamic data section](LANGUAGE.md#dynamic-data) of at most BYTES (1 to 65536). Only for applications. |

### Compile-time definitions

```nexa
@use text

fn Main() {
	#if MODE == "debug"
		text::PrintLine("debug build");
	#else
		text::PrintLine("release build");
	#end
}
```

```bash
nexac compile -D 'MODE="debug"' --out app.nxb Main.nxpp
```

A value is a compile-time expression: a number, `true`, `false` or a quoted string.
Defining a name twice is an error. The directives are listed in
[LANGUAGE.md](LANGUAGE.md#directives).

### Host functions and components

A program declares the host functions, components and events it needs in a
[`#registry` block](LANGUAGE.md#host-declarations). The block can stand in the
program itself or in a source file of its own that several programs share:

```bash
nexac compile --out app.nxb Main.nxsh examples/ui.host.nxsh
```

```bash
nxvm ui-preview app.nxb
```

## Part 3: what you can build from a program

### Application (`.nxb`)

NX++ needs `fn Main()` without parameters and result. NX# needs `component Main()`.
An `.nxb` file does not depend on the machine it was built on: the same file runs in
`nxvm` and in `nexavm.wasm`, as far as that host offers what it uses.

### Library (`.nxdynlb`)

A library source marks what it offers with `export`:

```nexa
export fn Double(int value) int {
	return value * 2;
}
```

```bash
nexac compile --library --module demo/math --out libs/demo/math.nxdynlb Math.nxpp
```

The application imports it by its module path:

```nexa
@use demo::math

fn Main() {
	int n = math::Double(21);
}
```

```bash
nexac compile --lib libs/demo/math.nxdynlb --out app.nxb Main.nxpp
```

Rules:

- The folder names follow the module path: `demo/math` is found as
  `libs/demo/math.nxdynlb`.
- The application and library above must use the same language family: an NX++
  module can only depend on NX++ libraries.
- A generic function is published per type with `export specialize Name[int];`.
- A dependency is satisfied by the same major version that is at least the version
  the program was built with.
- If a library uses other libraries, pass them with `--lib` or `--static-lib` as
  well, unless it contains them.
- A program can also load a library only while it runs, with `LoadLib`; it needs no
  `--lib` for it. See [LANGUAGE.md](LANGUAGE.md#libraries-loaded-while-running).

### Static libraries (`.nxa`)

A static library works like an `.a` file in C. It is only for building: the VM
neither runs nor loads it, and `--lib` does not take it. `--static-lib` puts the
parts of it that are needed into the file you build, which then needs no library
file beside it, in `nxvm` as well as in a browser, Angular, C or Go:

```bash
nexac compile --static-library --module demo/math --out math.nxa Math.nxpp
nexac compile --static-lib math.nxa --out app.nxb Main.nxpp
```

A dynamic library can contain static ones in the same way:

```bash
nexac compile --library --module demo/tools --static-lib math.nxa --out libs/demo/tools.nxdynlb Tools.nxpp
```

| | `--lib` | `--static-lib` |
|---|---|---|
| File | `.nxdynlb` | `.nxa` |
| Library file needed at run time | yes | no |
| A new version of the library takes effect | with the new file | after compiling again |
| Feature `dynlibs` switched off | using the library fails | works, if it is inside the program |

- Only what is needed goes in. For a program, that is what it can reach: callbacks,
  event handlers, timers, interface methods and functions it asks for with
  `vm_feature_available` count as well. For a dynamic library, it is what its own
  functions can reach. A static library that nothing needs is left out.
- An `.nxa` holds only its own library, like an `.a` file in C. If it uses other
  libraries, they are only known to the compiler; give them with `--static-lib` or
  `--lib` again where it is linked. `--static-library` cannot be combined with
  `--library`, `--standalone` or `--target`.
- Every library keeps its name, version and state. A program has each library once,
  no matter how many others contain it. Two copies must be identical. If two dynamic
  libraries contain different parts of the same static library, linking fails with
  `library NAME in A differs from the NAME of another library`. Give that library to
  them with `--lib` instead, or link all of them into the program as static
  libraries.
- A program cannot call functions of a library inside a dynamic library that the
  dynamic library itself does not use: they are not in it.
- Host functions need the same [grant](HOSTING.md#grants) as with `--lib`.
- A library inside another one is not found by its name alone: a program that uses
  it needs the file that contains it.
- Both options can be mixed. A library with `--static-lib` may use one with `--lib`.
  In a program, a library with `--lib` cannot use or contain one that the program
  has with `--static-lib`: give both the same option.
- A VM from before this option refuses such files with
  `unknown required NXBF section: .libs`. Files without contained libraries have not
  changed.

### Projects with `nexa.toml`

`nexac build` builds a project described by a `nexa.toml`. It compiles every
dependency from its sources to a static library in `build/deps/NAME.nxa` and then
links what the project needs, as C does with `.a` files. Compiling without a
`nexa.toml` works as before.

```toml
[project]
name = "app"
type = "bin"

[dependencies]
utils = { path = "../utils" }
parser = { git = "https://github.com/vendor/parser.git", tag = "v2.0.0" }
```

```bash
nexac build            # the project in the current folder
nexac build ../app     # or in another one; prints the path of the output
```

`[project]`:

| Key | Meaning |
|---|---|
| `type` | `"bin"` builds `build/NAME.nxb`, `"lib"` a dynamic library `build/NAME.nxdynlb`, `"static"` a static library `build/NAME.nxa`. NAME is the last part of `name`. |
| `name` | A program's name (letters, digits, `_`), or a library's module path such as `"vendor/parser"`. Other projects import a library by this path. |
| `version` | `"MAJOR.MINOR.PATCH"`, required for libraries. |
| `sources` | Files and folders with the `.nxsh` or `.nxpp` sources, inside the project. Default `["src"]`; folders are searched with their subfolders. |
| `dynamic-data` | Only for `"bin"`: size of the [dynamic data section](LANGUAGE.md#dynamic-data) in bytes, 1 to 65536, like `--dynamic-data`. |

`[dependencies]`, one line per library, each a project with its own `nexa.toml`
of type `"lib"` or `"static"`:

| Key | Meaning |
|---|---|
| `path` | Folder of the project, relative to this `nexa.toml`. |
| `git` | Address of a Git repository, anything `git clone` accepts. |
| `tag`, `branch`, `rev` | For `git`: one of them; `rev` is a full commit hash. Without one, the repository's default branch. |
| `dir` | For `git`: folder of the project inside the repository. |
| `link` | Only `"static"`, which is also the default. |
| `version` | `"MAJOR.MINOR.PATCH"`: the dependency's `project.version` must be exactly this, else the build stops. There are no ranges. |
| `alias` | The name the library has in this project: with `alias = "u"`, `@use u` imports it and calls are written `u::Name()`. It applies only to this project. `std`, `core` and the names of standard packages are not allowed. |

- Dependencies of dependencies are built as well. Each library exists once; the same
  library from two different places or commits, and cycles, are errors.
- `nexa.lock` records the commit of every Git dependency. Later builds use that
  commit even if the branch or tag has moved, and need no network once the commit is
  in the cache. `nexac update` looks up all commits again and writes `nexa.lock`
  anew. Keep `nexa.lock` with the project's sources.
- Git dependencies are fetched with the `git` program into
  `~/.nexa/cache/git/COMMIT` (`%USERPROFILE%\.nexa\cache` on Windows), or into
  `NEXA_CACHE_DIR/git/COMMIT`. A cached copy that was changed is refused.
- A project from a Git repository may use other projects with `path` only inside
  that repository.
- `--out FILE`, `-D`, `--disable-feature`, `--fs-mode` and `--net-mode` work as for
  `compile`; `-D` applies only to the project itself. The other compile options
  come from `nexa.toml`. `build` overwrites its earlier output.
- `--target wasm32-unknown-unknown` builds the project and its dependencies for the
  [WebAssembly VM](#webassembly). `--standalone --target NAME` builds a program as a
  [standalone executable](#standalone-executable), `build/NAME` (`build/NAME.exe` for
  Windows).
- `--locked` stops the build instead of changing `nexa.lock`: every Git dependency
  must already be in it, with nothing missing or left over. Use it where the build
  must be the same as the last one, for example in CI.
- There is no central package repository yet: a dependency given as a version
  string, such as `parser = "2.0"`, is refused.

### Public names and symbol versions

A library publishes each export as `Name@MAJOR.MINOR`, by default with its own name
at version 1.0. A `[version ...]` line above the declaration in the source chooses
another name or version, so that a library can offer an old and a new version side
by side. See [LANGUAGE.md](LANGUAGE.md#versions-of-exports).

### WebAssembly

```bash
nexac compile --target wasm32-unknown-unknown --out app.nxb Main.nxpp
```

This builds the program **for** the WebAssembly VM. It does not build the VM; that
is `./build-wasm.sh`. In this version the output is ordinary bytecode. The option
rejects blocks that the WebAssembly VM cannot execute. See the
[Web SDK](../sdk/web/README.md) for loading a program in a browser.

### Standalone executable

A standalone executable holds the VM, the program and its libraries in one file.

**Step 1.** Build a compiler that contains the VM templates. Choose the family:

| Command | Targets |
|---|---|
| `python3 tools/build_distribution.py standalone-macho` | `macos-x86_64`, `macos-arm64` |
| `python3 tools/build_distribution.py standalone-elf` | `linux-`, `android-`, `freebsd-`, `netbsd-` with `x86_64` or `arm64` |
| `python3 tools/build_distribution.py standalone-pe` | `windows-x86_64`, `windows-arm64` |
| `python3 tools/build_distribution.py standalone-all` | All of the above |

Each target needs its Rust target (`rustup target add ...`) and a linker and SDK for
that system. Building for another operating system therefore needs a cross
toolchain that is not part of this repository.

**Step 2.** Compile:

```bash
target/release/nexac compile --standalone --target macos-arm64 --out app Main.nxpp
```

```bash
./app
```

- A compiler without the template answers
  `standalone target template not included in this compiler`.
- Libraries given with `--lib` or `--static-lib` are packed into the executable. The executable
  accepts no other libraries.
- It takes the same run options as `nxvm run`.
- Program arguments follow `--`: `./app -- first second`.
- Like `nxvm run`, it starts with **full filesystem access** and shows the program
  all environment variables.
- macOS output is signed ad hoc by `nexac`. Windows output is not signed.
- The target machine needs no OpenSSL: for `ssh` it is linked in on Linux and
  macOS, and Windows uses its own cryptography. A security fix in OpenSSL
  therefore reaches a program only after you build it again.

### Passing programs on

A standalone executable, `nxvm`, the C library and `nexavm.wasm` contain
third-party code. Whoever passes one of them on has to include its licence
texts, see [RELEASE.md](RELEASE.md#licences-of-third-party-code).

### Checking what you built

| Command | Shows |
|---|---|
| `nexac verify app.nxb` | Whether the file is valid. |
| `nexac disasm app.nxb` | The decoded module with its bytecode. |
| `nexac exports lib.nxdynlb` | Exported functions, types and components with versions. |
| `nexac link-check --lib libs/demo/math.nxdynlb app.nxb` | Whether program and libraries fit together. |
| `nxldd --verbose app.nxb` | Which libraries are needed and where they are found. |

`nexac link-check` uses only the libraries you pass. `nxvm link-check` also searches
for them.

### Running

See [TOOLS.md](TOOLS.md) for every `nxvm` option. The short version:

| Program | Command |
|---|---|
| NX++ | `nxvm run app.nxb` |
| NX++ with arguments to an exported function | `nxvm run --entry Add --arg 2 --arg 3 app.nxb` |
| NX# with a view | `nxvm ui-preview app.nxb` prints the view. A window needs a display library (NDI). |
| With program arguments | `nxvm run app.nxb -- first second` |
| Interactive | `nxvm console app.nxb` |
| Untrusted | add `--fs-mode disabled --env-mode disabled` |

## Part 4: build a reduced VM

A VM, compiler or WebAssembly module can be built without selected features. Such a
build refuses programs that need them.

```bash
python3 tools/build_feature_profile.py -p nexa-vm --disable-feature network --disable-feature float512 -- --release
```

`--dry-run` prints the Cargo command instead of running it. Packages are
`nexa-core`, `nexa-compiler`, `nexa-vm` and `nexa-wasm`. Feature names:

| Group | Names |
|---|---|
| Host access | `info`, `fs`, `network`, `fetch`, `websocket`, `webrtc`, `tcp`, `udp`, `tls`, `ssh`, `dns`, `process`, `nsi`, `ndi`, `dynlibs` |
| Source forms | `assembly`, `resources`, `viewnml`, `viewnxdart`, `nxsharp`, `components` |
| Loops | `loop.for`, `loop.conditional`, `loop.unlimited`, `loop.range` |
| Types | `int`, `byte`, `bool`, `string`, `error`, `float8`, `float16`, `float32`, `float64`, `float128`, `float256`, `float512`, `array`, `slice`, `map`, `tuple`, `optional`, `struct`, `enum`, `reference` |
| Language | `generics`, `interfaces`, `methods`, `events`, `events.struct`, `async`, `await` |

The same names work without rebuilding: `nexac compile --disable-feature NAME`
rejects a program at compile time, and `nxvm run --disable-feature NAME` restricts
a VM.

## Common errors

`nexac` prints an error in a source file as `FILE:LINE: message`. Errors about
options, libraries or the finished module name no line. Programs that call the
`nexa-compiler` crate get `line N: message`, or `source K, line N: message` when
they pass several sources (`K` counts from 1). `compiler::name_sources` puts the
paths in place of the numbers.

| Message | What to do |
|---|---|
| `FILE:LINE: noncanonical formatting; run nexac fmt` | Run `nexac fmt` on the file. |
| `FILE:LINE: Nexa comments require /** ... **/` | Replace `//` and `/* */` comments. |
| `FILE:LINE: unclosed source block` | Close the bracket or `#` block that begins on this line. |
| ``FILE:LINE: expected `;`, got `int` `` | Something is missing or wrong on this line, here a `;`. |
| `FILE:LINE: expected int, got string` | A value has another type than the place where it is used. |
| `app.nxb: File exists` | Delete the output file or choose another name. |
| `output must end in .nxb` | Use `.nxb` for applications, `.nxdynlb` for libraries, `.nxa` for static libraries. |
| `--library and --static-library require --module LIBRARY_PATH` | Name the library. |
| `--static-lib expects a .nxa file` | Build the library with `--static-library`. |
| `cannot mix NX# and NX++ source files in one module` | Compile them as two modules. |
| `NX# entry must be component Main(), not fn Main()` | Use a component in `.nxsh` applications. |
| `missing declared library NAME` | Pass the library with `--lib` or `--static-lib`. |
| `dynamic library A cannot use the statically linked library B` | Give both with `--static-lib` or both with `--lib`. |
| `library NAME is part of the program and also of A` | Link `NAME` only once: inside `A` or inside the program. |
| `library NAME in A differs from the NAME of another library: ...` | The libraries hold different parts or versions of `NAME`. Give `NAME` to them with `--lib`, or link all of them into the program as `.nxa`. |
| `dependency cycle: A -> B -> A` | Two projects in `nexa.toml` use each other. |
| `library NAME comes from both X and Y` | Two dependencies are the same library from different places or commits. Use one. |
| `TAG not found in URL` | The tag or branch does not exist in that repository. |
| `the cached copy of COMMIT was changed` | Delete that directory in the dependency cache; the next build fetches it again. |
| `unknown standard package NAME` | Check the name in [STDLIB.md](STDLIB.md). |
| `NexaVM/SDK source pairing is stale` | Run `./sync-abi.sh --write`. |
| `missing library: NAME: not found` | Put it in `libs/` next to the program or set `NEXA_LIBRARY_PATH`. |
| `host response required` | The program calls a host function that `nxvm run` does not have. |
