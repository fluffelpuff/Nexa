# Command line reference

`nexac` compiles, `nxvm` runs, `nxldd` lists library dependencies. Each prints its
commands with `--help` and its version with `--version`. Errors go to standard error
with exit status 1. How to compile is described step by step in
[COMPILING.md](COMPILING.md).

## nexac

| Command | Purpose |
|---|---|
| `compile --out FILE [options] SOURCES...` | Compile to `.nxb`, `.nxdynlb`, a static library `.nxa` or an executable. |
| `build [DIR]` | Build the project described by `DIR/nexa.toml`, with its dependencies. See [projects](COMPILING.md#projects-with-nexatoml). |
| `update [DIR]` | Look up the commits of the project's Git dependencies again and rewrite `nexa.lock`. |
| `fmt FILES...` | Rewrite `.nxpp` and `.nxsh` files in the accepted layout. Nothing is written if one file fails. |
| `verify FILE` | Check a binary. |
| `disasm FILE` | Print the decoded module. |
| `link-check [--grant M=S]... [--lib L]... FILE` | Check that a program and the given libraries link. |
| `exports FILE` | List exported functions, types and components. |
| `std-list` | List every standard function with its signature. |
| `bundle-list` | List the libraries built into this executable. |

All `compile` options are listed in
[COMPILING.md](COMPILING.md#all-compile-options).

## nxvm

| Command | Purpose |
|---|---|
| `run FILE` | Run an application. |
| `console FILE` | Run the application, then read commands. |
| `ui-preview FILE` | Mount the view of an NX# application and print the UI patches. |
| `verify`, `disasm`, `link-check`, `exports`, `std-list`, `bundle-list` | As for `nexac`. |
| `ldd [--verbose] FILE` | The same as `nxldd`. |

### Options of run, console and ui-preview

| Option | Commands | Meaning |
|---|---|---|
| `--grant MODULE=SYMBOL` | run, console | Allow a module to use something, see [HOSTING.md](HOSTING.md#grants). Repeatable. |
| `--lib FILE.nxdynlb` | all | Add a library. Repeatable. |
| `--entry NAME` | run, console | Call this function instead of `Main`. |
| argument options, see below | all | Arguments for the entry function or the event. |
| `--fs-mode full\|restricted\|disabled` | all | Filesystem access. `run` and `console` default to `full`. |
| `--share-file HOST:VIRTUAL:ro\|rw` | all | Make one host file visible. |
| `--share-dir HOST:VIRTUAL:ro\|rw` | all | Make one host directory visible. |
| `--share-resources VIRTUAL` | all | Mount the files the program embedded. |
| `--net-mode full\|restricted\|disabled` | all | Network access. Default `restricted`. |
| `--allow-connect SCHEME://HOST:PORT` | all | Permit a destination. Repeatable. |
| `--env-mode full\|restricted\|disabled` | all | Environment variables the program sees. Default `full`. |
| `--env NAME` | all | With `--env-mode restricted`: show this variable. Repeatable. |
| `--disable-feature NAME` | all | Switch off a VM feature. |
| `-- ARGUMENTS` | all | Everything after `--` goes to the program, which reads it with [`args`](STDLIB.md#args-program-arguments). Must come last. |
| `--no-text-input` | all | Refuse `text::ReadLine`, `ReadChar`, `ReadKey`. |
| `--no-text-output` | all | Refuse `text::Print`, `PrintLine`. |
| `--trust-source-metadata` | all | Treat what the module says about its source as true. Only for modules you built yourself. |
| `--nsi-dir DIR` | run, console | Load native service modules from `DIR` instead of the `nsi` directory next to `nxvm`. |
| `--ndi-trust-dir DIR` | run | Permit a display library from `DIR`. Repeatable. |
| `--demo-host` | console | Provide the demonstration host functions. |
| `--event NODE:EVENT_ID` | ui-preview | After mounting, send one event to a node. |

### Argument options

These are the typed parameters of a function named with `--entry`, not the
arguments after `--`.

Arguments are passed in the order they are written.

| Option | Type |
|---|---|
| `--arg 42`, `--arg true` | `int` or `bool` |
| `--byte 7` | `byte` |
| `--string "text"` | `string` |
| `--float 1.5`, `--float64 1.5` | `float64` |
| `--float8`, `--float16`, `--float32`, `--float128`, `--float256`, `--float512` | the float of that width |

```nexa
@use(
	strings,
	text,
)

fn Main() {
}

export fn Add(int a, int b) int {
	return a + b;
}

export fn Hello(string name) {
	text::PrintLine(strings::Join(string[]{"Hello", name}, " "));
}
```

```bash
nxvm run --entry Hello --string Nexa app.nxb
```

`run` does not print return values. Use `console` and `call` to see them.

`run` continues until the program has finished, however long that takes. Stop a
program with an endless loop with Ctrl+C.

### What run does with each kind of application

| Application | Behaviour |
|---|---|
| NX++ | Calls `Main`. |
| NX# with `virtual component Main()` | Runs its mount hook and then timers and events. |
| NX# with a view | Needs a display library, see below. Without one: `UI host required`. |

### Console

```bash
nxvm console app.nxb
```

| Command | Meaning |
|---|---|
| `call NAME ARGS` | Call an exported function and print the result. Separate several arguments with a tab. A `byte[]` argument is written as hex. Enum arguments use the member name or number. |
| `exports` | List callable functions. |
| `tick MS` | Advance time by `MS` milliseconds, which fires due timers. |
| `continue` | Continue a paused execution. |
| `cancel SEQ` | Cancel a task or request. |
| `pending` | List open requests. |
| `persist save PATH`, `persist load PATH` | Save or restore `persist` state. |
| `privacy MODE` | Set the privacy state: `off`, `active`, `inactive`, `focus yes\|no\|unknown`, `visible ...`, `locked ...`, `status`. |
| `host manual`, `host auto` | With `--demo-host`: answer host calls yourself or automatically. |
| `reply SEQ TYPE VALUE` | Answer a host call. `TYPE` is `int`, `byte`, `bool`, `string`, `error`, `[]byte`, a float type, `tuple` or `void`. |
| `reject SEQ` | Reject a host call. |
| `help`, `quit` | |

`--demo-host` provides `demo::Double(int) int`, `demo::Notify(int)` and
`demo::TryDouble(int) (int, error)`.

### Where libraries are found

`nxvm` and `nxldd` search in this order. Relative paths count from the folder of the
program, not from the current folder.

1. Libraries given with `--lib`, and libraries built into the VM.
2. The folder of the program.
3. Its `libs` folder.
4. Each folder of `NEXA_LIBRARY_PATH`.
5. The `libs` folder next to `nxvm`.

Library `demo/math` is the file `demo/math.nxdynlb` in one of these folders. A library
that the program or one of its libraries
[contains](COMPILING.md#static-libraries-nxa) needs no file. A library that a program
[loads while running](LANGUAGE.md#libraries-loaded-while-running) is not searched
here: `LoadLib` reads it through the file system of the VM.

### Display library for NX# windows

A display library is a native library named `libnxdisplay.dylib` (macOS),
`libnxdisplay.so` (Linux) or `nxdisplay.dll` (Windows). Its interface is
[include/nexa/ndi.h](../include/nexa/ndi.h). The repository has only a small sample for
Linux/X11 that draws a single button,
[examples/ndi-x11/display.c](../examples/ndi-x11/display.c); there is no complete one.
`nxvm run` looks next to the program, next to `nxvm`, in the user's Nexa data folder
and in the system folder (`/usr/local/lib/nexa`, or `%ProgramFiles%\Nexa`). It
loads a library only from the folder of `nxvm` or from a folder given with
`--ndi-trust-dir`.

### Native service modules

Every library in the `nsi` folder next to `nxvm`, or in `--nsi-dir`, is loaded as a
native service module. Its interface is
[include/nexa/nsi.h](../include/nexa/nsi.h).

> Display libraries and service modules are native code with all the rights of the
> process. Load only ones you trust.

## nxldd

```bash
nxldd --verbose app.nxb
```

`--verbose` adds versions, symbol matches and required components. The place of each
library follows its name:

| Text | Meaning |
|---|---|
| a path | File that was found. |
| `static` | Inside the program. |
| `static, inside another library` | Inside one of the libraries found. |
| `embedded` | Built into the VM. |
| `not found` | Missing. |

| Exit status | Meaning |
|---|---|
| 0 | All dependencies found and linkable. |
| 1 | A dependency is missing, incompatible or broken. |
| 2 | Wrong usage or unreadable input. |

## Environment variables

| Variable | Used by | Meaning |
|---|---|---|
| `NEXA_LIBRARY_PATH` | `nxvm`, `nxldd` | More library folders. |
| `NEXA_CACHE_DIR` | `nexac build`, `nexac update` | Folder for fetched Git dependencies, instead of `~/.nexa/cache`. |
| `NEXA_PYTHON` | build | Python executable to use. |
| `NEXA_BROWSER` | tests, release | Chrome or Chromium executable. |
| `NEXA_FUZZ_CASES` | `fuzz.sh`, fuzz tests | Number of fuzz cases. |
| `NEXA_FUZZ_SEED` | `tests/grammar_fuzz.rs`, `tests/syntax_stability.rs`, `tests/bytecode_fuzz.rs` | Seed of the first case. |
| `NEXA_FUZZ_WASM` | `tests/grammar_fuzz.rs` | Folder to write the programs to, for `tools/fuzz_wasm.mjs`. |

## Editor support

[editors/vscode](../editors/vscode) holds a VS Code extension. Package it with
`python3 editors/vscode/build.py`.
