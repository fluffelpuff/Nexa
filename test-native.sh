#!/usr/bin/env bash
# Run Rust tests and CLI regression checks against real compiled fixtures.
# Requires Cargo and the native toolchain; temporary bytecode is removed on exit.

set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
command -v cargo >/dev/null || { echo 'Rust/Cargo required: https://rustup.rs/' >&2; exit 1; }
python3 -m unittest discover -s tools -p 'test_*.py'
python3 editors/vscode/build.py
./sync-abi.sh --write
cargo test --workspace --locked --offline
# The optional native execution path is off by default; keep it building and tested.
cargo test -p nexa-core --no-default-features --features runtime,native-execution,jit --lib --locked --offline
# An NSI provider linked into nxvm registers like one loaded from the nsi folder.
NEXA_EMBED_NSI="fixture=tests/fixtures/nsi_provider.c" cargo test -p nexa-vm --bin nxvm --locked --offline nsi_loader
./build-native.sh
./test-embedded.sh
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cli=target/release/nexac
vm=target/release/nxvm
ldd=target/release/nxldd
if [[ -f "$cli.exe" ]]; then cli="$cli.exe"; vm="$vm.exe"; ldd="$ldd.exe"; fi

# Function return values are only inspected through the explicit diagnostic console.
check_result() {
  local expected=$1
  shift
  "$vm" console "$@" </dev/null > "$work/result.txt"
  grep -Fxq -- "=> $expected" "$work/result.txt"
}

# The Rust embedding example runs a real program through the public API.
"$cli" compile --out "$work/embed.nxb" crates/nexa-vm/examples/embed.nxpp
cargo run --locked --offline --release -p nexa-vm --example embed -- "$work/embed.nxb" > "$work/embed.txt"
grep -Fxq 'Total() = Some(Int(47))' "$work/embed.txt"

# The C example drives a view, a host function and a host event through the C interface.
cargo build --locked --offline --profile capi -p nexa-capi
if [[ "$cli" != *.exe ]] && command -v "${CC:-cc}" >/dev/null; then
capi="${CARGO_TARGET_DIR:-$PWD/target}/capi"
"$cli" compile --out "$work/counter.nxb" sdk/angular/example/Counter.nxsh
"${CC:-cc}" -std=c11 -Wall -Wextra -Werror -Iinclude crates/nexa-capi/examples/embed.c \
  -L"$capi" -lnexa_c -o "$work/embed-c"
LD_LIBRARY_PATH="$capi" DYLD_LIBRARY_PATH="$capi" "$work/embed-c" "$work/counter.nxb" > "$work/embed-c.txt"
grep -Fxq 'set 4 text = More than ten' "$work/embed-c.txt"
# The Go package links the static library from target/capi.
if command -v go >/dev/null && [[ -z "${CARGO_TARGET_DIR:-}" ]]; then
  (cd sdk/go && NEXAC="$OLDPWD/$cli" go test -count=1 ./...)
fi
fi

# Check public language branding without changing the existing command names.
"$cli" --help | grep -F "NX# (.nxsh), NX++ (.nxpp) and NexaAssembly (.nxasm) to NXBF (.nxb / .nxdynlb)" > /dev/null
"$vm" --help | grep -F "NexaVM: native NXBF (.nxb) runtime" > /dev/null

# Verify the assembly CLI uses the same binary and runtime pipeline.
cat > "$work/assembly.nxasm" <<'ASM'
fn Main() -> void { Return; }
export fn Calculate() -> int { Const 20; Const 22; Add int; Return; }
ASM
"$cli" compile --out "$work/assembly.nxb" "$work/assembly.nxasm"
"$cli" verify "$work/assembly.nxb"
"$vm" verify "$work/assembly.nxb" | grep -F "valid NXBF:" > /dev/null
"$vm" run "$work/assembly.nxb"
check_result 42 --entry Calculate "$work/assembly.nxb"

# Code between #jit and #end gives the interpreter's output; only macOS on ARM64
# has a code generator. Switching the feature off keeps the interpreter.
"$cli" compile --out "$work/jit.nxb" tests/fixtures/jit.nxpp
"$vm" run "$work/jit.nxb" > "$work/jit-on.txt"
"$vm" run --disable-feature jit "$work/jit.nxb" > "$work/jit-off.txt"
printf 'loop done\ninterpreter\n1106259\n' | cmp - "$work/jit-off.txt"
if [ "$(uname -s)/$(uname -m)" = Darwin/arm64 ]; then
  printf 'loop done\njit\n1106259\n' | cmp - "$work/jit-on.txt"
else
  cmp "$work/jit-off.txt" "$work/jit-on.txt"
fi
if "$cli" compile --out "$work/mixed.nxb" "$work/assembly.nxasm" tests/fixtures/main.nxsh; then
  echo 'Mixed assembly and NX sources were accepted' >&2; exit 1
fi

# Check library linking and reject missing dependencies.
"$cli" compile --library --module math --out "$work/math.nxdynlb" tests/fixtures/math.nxsh
"$cli" compile --lib "$work/math.nxdynlb" --out "$work/app.nxb" tests/fixtures/main.nxsh tests/fixtures/helpers.nxsh tests/fixtures/logic.host.nxsh
"$cli" verify "$work/app.nxb"
# The production entry points must not expose each other's execution role.
if "$vm" compile --out "$work/forbidden.nxb" tests/fixtures/main.nxsh; then
  echo 'Runtime unexpectedly accepts source compilation' >&2
  exit 1
fi
if "$cli" run --entry Evaluate --lib "$work/math.nxdynlb" "$work/app.nxb"; then
  echo 'Compiler unexpectedly accepts execution' >&2
  exit 1
fi
check_result 42 --entry Evaluate --lib "$work/math.nxdynlb" "$work/app.nxb"
check_result 42 --entry Evaluate "$work/app.nxb"
"$ldd" "$work/app.nxb" > "$work/ldd.txt"
"$vm" ldd "$work/app.nxb" > "$work/vm-ldd.txt"
cmp "$work/ldd.txt" "$work/vm-ldd.txt"
grep -Fq 'math.nxdynlb =>' "$work/ldd.txt"
mv "$work/math.nxdynlb" "$work/math-hidden.nxdynlb"
if "$vm" run --entry Evaluate "$work/app.nxb"; then
  echo 'Missing library was accepted' >&2
  exit 1
fi
if "$ldd" "$work/app.nxb" > "$work/missing-ldd.txt"; then
  echo 'Inspector accepted missing library' >&2; exit 1
else
  [[ $? == 1 ]]
fi
grep -Fq 'math.nxdynlb => not found' "$work/missing-ldd.txt"
mv "$work/math-hidden.nxdynlb" "$work/math.nxdynlb"

# A discoverable library with a missing export must fail full link validation with exit code 1.
mv "$work/math.nxdynlb" "$work/math-original.nxdynlb"
printf 'export fn Calls() int {\n\treturn 0;\n}\n' > "$work/math-incompatible.nxsh"
"$cli" compile --library --module math --out "$work/math.nxdynlb" "$work/math-incompatible.nxsh"
for inspector in standalone runtime; do
  if [[ "$inspector" == standalone ]]; then command=("$ldd"); else command=("$vm" ldd); fi
  if "${command[@]}" "$work/app.nxb" > "$work/incompatible-ldd.txt" 2>&1; then
    echo 'Inspector accepted incompatible library exports' >&2; exit 1
  else
    [[ $? == 1 ]]
  fi
done
mv -f "$work/math-original.nxdynlb" "$work/math.nxdynlb"

# Libraries inside a program or another library need no file of their own.
mkdir -p "$work/static/libs/demo"
printf 'export fn Double(int n) int {\n\treturn n * 2;\n}\n' > "$work/static/Base.nxpp"
printf '@use demo::base\nexport fn Four(int n) int {\n\treturn base::Double(base::Double(n));\n}\n' > "$work/static/Middle.nxpp"
printf '@use demo::middle\n@use demo::base\nfn Main() {}\nexport fn Evaluate() int {\n\treturn middle::Four(10) + base::Double(1);\n}\n' > "$work/static/Main.nxpp"
"$cli" compile --static-library --module demo/base --out "$work/static/base.nxa" "$work/static/Base.nxpp"
"$cli" compile --static-library --module demo/middle --static-lib "$work/static/base.nxa" --out "$work/static/middle.nxa" "$work/static/Middle.nxpp"
"$cli" compile --library --module demo/middle --static-lib "$work/static/base.nxa" --out "$work/static/libs/demo/middle.nxdynlb" "$work/static/Middle.nxpp"
"$cli" compile --lib "$work/static/libs/demo/middle.nxdynlb" --out "$work/static/dynamic.nxb" "$work/static/Main.nxpp"
"$cli" compile --static-lib "$work/static/middle.nxa" --static-lib "$work/static/base.nxa" --disable-feature dynlibs --out "$work/static/static.nxb" "$work/static/Main.nxpp"
# Like an `.a` file in C, a static library needs the libraries it uses next to it.
if "$cli" compile --static-lib "$work/static/middle.nxa" --out "$work/static/incomplete.nxb" "$work/static/Main.nxpp" 2>/dev/null; then
  echo 'Static library without its dependency was accepted' >&2; exit 1
fi
# The VM loads no static library.
if "$vm" run "$work/static/base.nxa" 2>/dev/null; then
  echo 'VM ran a static library' >&2; exit 1
fi
"$cli" verify "$work/static/static.nxb" | grep -F '2 contained libraries' > /dev/null
check_result 42 --entry Evaluate "$work/static/dynamic.nxb"
"$ldd" "$work/static/dynamic.nxb" > "$work/static/dynamic-ldd.txt"
grep -Fxq '    demo/base => static, inside another library' "$work/static/dynamic-ldd.txt"
if "$vm" run --entry Evaluate --disable-feature dynlibs "$work/static/dynamic.nxb"; then
  echo 'Disabled dynamic library was accepted' >&2; exit 1
fi
rm -r "$work/static/libs" "$work/static/base.nxa" "$work/static/middle.nxa"
check_result 42 --entry Evaluate "$work/static/static.nxb"
check_result 42 --entry Evaluate --disable-feature dynlibs "$work/static/static.nxb"
"$ldd" "$work/static/static.nxb" > "$work/static/static-ldd.txt"
grep -Fxq '    demo/middle => static' "$work/static/static-ldd.txt"
if "$vm" run "$work/static/dynamic.nxb"; then
  echo 'Missing library was accepted' >&2; exit 1
fi
if "$vm" run --static-lib "$work/math.nxdynlb" "$work/app.nxb"; then
  echo 'Runtime unexpectedly accepts static linking' >&2; exit 1
fi

# Dynamic data: nxvm changes the section of the program file, the program reads it.
"$cli" compile --dynamic-data 128 --out "$work/dyndata.nxb" tests/fixtures/dyndata.nxpp
chunks=(--grant '@app=0x4E58:0x0001:WriteChunk@1.0' --grant '@app=0x4E58:0x0001:DeleteChunk@1.0')
check_result '"no chunk with id 7"' --entry Problem --arg 7 "$work/dyndata.nxb"
check_result '"ok"' "${chunks[@]}" --entry Write --arg 7 --arg 3 "$work/dyndata.nxb"
check_result 3 --entry Size --arg 7 "$work/dyndata.nxb"
check_result '"dynamic data needs 515 bytes, the program reserves 128"' "${chunks[@]}" --entry Write --arg 7 --arg 500 "$work/dyndata.nxb"
check_result 3 --entry Size --arg 7 "$work/dyndata.nxb"
check_result '"ok"' "${chunks[@]}" --entry Delete --arg 7 "$work/dyndata.nxb"
check_result false --entry Has --arg 7 "$work/dyndata.nxb"
check_result '"ok"' "${chunks[@]}" --entry Write --arg 9 --arg 4 "$work/dyndata.nxb"
python3 -I -c 'import sys; p = sys.argv[1]; b = bytearray(open(p, "rb").read()); b[-1] ^= 0xff; open(p, "wb").write(b)' "$work/dyndata.nxb"
check_result '"dynamic data section is corrupted"' --entry Problem --arg 9 "$work/dyndata.nxb"
"$cli" compile --out "$work/nodyndata.nxb" tests/fixtures/dyndata.nxpp
check_result '"the program has no dynamic data section"' "${chunks[@]}" --entry Write --arg 1 --arg 1 "$work/nodyndata.nxb"
printf 'export fn Seven() int {\n\treturn 7;\n}\n' > "$work/dynlib.nxpp"
if "$cli" compile --library --module demo/dyn --dynamic-data 8 --out "$work/dyn.nxdynlb" "$work/dynlib.nxpp" 2> "$work/dynlib.txt"; then
  echo 'Library with dynamic data was accepted' >&2; exit 1
fi
grep -Fq 'only valid for programs' "$work/dynlib.txt"

# std/process: only programs in a shared native folder start; nxvm ends them on exit.
if [[ "$(uname -s)" == Linux || "$(uname -s)" == Darwin ]]; then
  mkdir -p "$work/process/tools"
  printf '#!/bin/sh\nread line\necho "$1 $(basename "$PWD") $GREETING $line"\nexit 3\n' > "$work/process/tools/tool.sh"
  printf '#!/bin/sh\nsleep 30\n' > "$work/process/tools/sleep.sh"
  chmod +x "$work/process/tools/tool.sh" "$work/process/tools/sleep.sh"
  ln -s /bin/sh "$work/process/tools/shell"
  "$cli" compile --out "$work/process/process.nxb" tests/fixtures/process.nxpp
  tools=(--share-dir "$work/process/tools:/tools:ro")
  check_result 3 "${tools[@]}" --entry Code "$work/process/process.nxb"
  [[ "$(GREETING=hello "$vm" run "${tools[@]}" --entry Talk "$work/process/process.nxb" </dev/null)" == 'hi tools hello ping' ]]
  check_result 137 "${tools[@]}" --entry Killed "$work/process/process.nxb"
  check_result 16 "${tools[@]}" --entry Many --arg 16 "$work/process/process.nxb"
  for case in 'Many --arg 17:at most 16 processes' 'Outside --string /bin/sh:not in a shared folder' 'Outside --string /tools/shell:outside the shared folder'; do
    read -r -a call <<< "${case%%:*}"
    if "$vm" console "${tools[@]}" --entry "${call[@]}" "$work/process/process.nxb" </dev/null > /dev/null 2> "$work/process/error.txt"; then
      echo "Process call was accepted: ${case%%:*}" >&2; exit 1
    fi
    grep -Fq "${case#*:}" "$work/process/error.txt"
  done
  if "$vm" console --disable-feature process "${tools[@]}" --entry Code "$work/process/process.nxb" </dev/null > /dev/null 2>&1; then
    echo 'Disabled process feature was accepted' >&2; exit 1
  fi
  sleep 1
  if pgrep -f "$work/process/tools/sleep.sh" > /dev/null; then
    echo 'nxvm left a started program running' >&2; exit 1
  fi
fi

# A project with nexa.toml: the dependency is compiled to a static library and built in.
mkdir -p "$work/project/base/src" "$work/project/app/src"
printf '[project]\nname = "demo/base"\ntype = "static"\nversion = "1.0.0"\n' > "$work/project/base/nexa.toml"
cp "$work/static/Base.nxpp" "$work/project/base/src/"
printf '[project]\nname = "app"\ntype = "bin"\n\n[dependencies]\nbase = { path = "../base" }\n' > "$work/project/app/nexa.toml"
printf '@use demo::base\nfn Main() {}\nexport fn Evaluate() int {\n\treturn base::Double(21);\n}\n' > "$work/project/app/src/Main.nxpp"
[[ "$("$cli" build "$work/project/app")" == "$work/project/app/build/app.nxb" ]]
[[ -f "$work/project/app/build/deps/demo.base.nxa" ]]
check_result 42 --entry Evaluate "$work/project/app/build/app.nxb"
# An exact version, an alias, a WebAssembly build and a standalone build of the project.
printf '[project]\nname = "app"\ntype = "bin"\n\n[dependencies]\nbase = { path = "../base", version = "1.0.0", alias = "b" }\n' > "$work/project/app/nexa.toml"
printf '@use b\nfn Main() {}\nexport fn Evaluate() int {\n\treturn b::Double(21);\n}\n' > "$work/project/app/src/Main.nxpp"
"$cli" build "$work/project/app" > /dev/null
check_result 42 --entry Evaluate "$work/project/app/build/app.nxb"
"$cli" build --target wasm32-unknown-unknown --out "$work/project/app.wasm.nxb" "$work/project/app" > /dev/null
check_result 42 --entry Evaluate "$work/project/app.wasm.nxb"
if "$cli" build --standalone "$work/project/app" 2> "$work/project/standalone.log"; then
  echo 'Standalone build without a target was accepted' >&2; exit 1
fi
grep -Fq 'needs --target' "$work/project/standalone.log"
if ! "$cli" build --standalone --target linux-x86_64 "$work/project/app" > /dev/null 2> "$work/project/standalone.log"; then
  grep -Fq 'template not included' "$work/project/standalone.log"
else
  [[ -f "$work/project/app/build/app" ]]
fi
printf '[project]\nname = "app"\ntype = "bin"\n\n[dependencies]\nbase = { path = "../base", version = "1.0.1" }\n' > "$work/project/app/nexa.toml"
if "$cli" build "$work/project/app" 2> "$work/project/version.log"; then
  echo 'Wrong dependency version was accepted' >&2; exit 1
fi
grep -Fq 'version 1.0.1 is required, but demo/base has version 1.0.0' "$work/project/version.log"
printf '[project]\nname = "app"\ntype = "bin"\n\n[dependencies]\nbase = { path = "../base", alias = "std" }\n' > "$work/project/app/nexa.toml"
if "$cli" build "$work/project/app" 2> "$work/project/alias.log"; then
  echo 'Reserved alias was accepted' >&2; exit 1
fi
grep -Fq 'is not a free name' "$work/project/alias.log"
# --locked: a Git dependency must already be in nexa.lock, and nexa.lock must not change.
if command -v git > /dev/null; then
  (cd "$work/project/base" && git init -q && git add -A && git -c user.name=t -c user.email=t@t commit -qm base)
  printf '[project]\nname = "app"\ntype = "bin"\n\n[dependencies]\nbase = { git = "file://%s/project/base", alias = "b" }\n' "$work" > "$work/project/app/nexa.toml"
  printf '@use b\nfn Main() {}\nexport fn Evaluate() int {\n\treturn b::Double(21);\n}\n' > "$work/project/app/src/Main.nxpp"
  if NEXA_CACHE_DIR="$work/cache" "$cli" build --locked "$work/project/app" 2> "$work/project/locked.log"; then
    echo 'Build with --locked added to nexa.lock' >&2; exit 1
  fi
  grep -Fq 'nexa.lock has no entry' "$work/project/locked.log"
  [[ ! -e "$work/project/app/nexa.lock" ]]
  NEXA_CACHE_DIR="$work/cache" "$cli" build "$work/project/app" > /dev/null
  NEXA_CACHE_DIR="$work/cache" "$cli" build --locked "$work/project/app" > /dev/null
  check_result 42 --entry Evaluate "$work/project/app/build/app.nxb"
fi

# A library loaded while the program runs, with the library it needs next to it.
mkdir -p "$work/runtime/libs/demo"
printf '@use demo::base\nexport fn Add(int a, int b) int {\n\treturn base::Double(a) + b;\n}\n' > "$work/runtime/Math.nxpp"
printf '#dynlib\n\tAdd (int, int) -> int = ADD\n#end\n\nfn Main() {}\n\nexport fn Evaluate() int {\n\tstring lib, error err = LoadLib("libs/math.nxdynlb");\n\tif err != nil {\n\t\treturn -1;\n\t}\n\terr = ResolveFromLib(lib, ADD);\n\tif err != nil {\n\t\treturn -2;\n\t}\n\treturn ADD(20, 2);\n}\n' > "$work/runtime/Main.nxpp"
cp "$work/runtime/Main.nxpp" "$work/runtime/Before.nxpp"
"$cli" fmt "$work/runtime/Main.nxpp"
cmp "$work/runtime/Main.nxpp" "$work/runtime/Before.nxpp"
"$cli" compile --library --module demo/base --out "$work/runtime/libs/demo/base.nxdynlb" "$work/static/Base.nxpp"
"$cli" compile --library --module demo/math --lib "$work/runtime/libs/demo/base.nxdynlb" --out "$work/runtime/libs/math.nxdynlb" "$work/runtime/Math.nxpp"
"$cli" compile --out "$work/runtime/app.nxb" "$work/runtime/Main.nxpp"
root=$PWD
(cd "$work/runtime" && vm="$root/$vm" check_result 42 --entry Evaluate app.nxb)
(cd "$work/runtime" && vm="$root/$vm" check_result -1 --entry Evaluate --disable-feature dynlibs app.nxb)
(cd "$work/runtime" && vm="$root/$vm" check_result -1 --entry Evaluate --fs-mode disabled app.nxb)

# Compile two generations of a function export and run both consumers against the update.
mkdir -p "$work/versions"
printf 'export fn Answer() int {\n\treturn 42;\n}\n' > "$work/versions/Old.nxsh"
printf '[version Answer@1.0]\nexport fn AnswerOld() int {\n\treturn 42;\n}\n[version Answer@2.0 default]\nexport fn AnswerNew() int {\n\treturn 84;\n}\n' > "$work/versions/New.nxsh"
printf '@use versioned "versioned"\nexport fn Evaluate() int {\n\treturn versioned::Answer();\n}\ncomponent Main() {\n\tviewnml {\n\t\t<testRoot/>\n\t}\n}\n' > "$work/versions/App.nxsh"
"$cli" compile --library --module versioned --out "$work/versions/versioned.nxdynlb" "$work/versions/Old.nxsh"
"$cli" compile --lib "$work/versions/versioned.nxdynlb" --out "$work/versions/old.nxb" "$work/versions/App.nxsh" tests/fixtures/logic.host.nxsh
rm "$work/versions/versioned.nxdynlb"
"$cli" compile --library --module versioned --library-version 1.1.0 --out "$work/versions/versioned.nxdynlb" "$work/versions/New.nxsh"
"$cli" compile --lib "$work/versions/versioned.nxdynlb" --out "$work/versions/new.nxb" "$work/versions/App.nxsh" tests/fixtures/logic.host.nxsh
check_result 42 --entry Evaluate "$work/versions/old.nxb"
check_result 84 --entry Evaluate "$work/versions/new.nxb"
"$ldd" --verbose "$work/versions/old.nxb" > "$work/versions/old-ldd.txt"
"$ldd" --verbose "$work/versions/new.nxb" > "$work/versions/new-ldd.txt"
grep -Fq 'versioned.Answer@1.0' "$work/versions/old-ldd.txt"
grep -Fq 'versioned.Answer@2.0' "$work/versions/new-ldd.txt"
cp "$work/versions/New.nxsh" "$work/versions/Formatted.nxsh"
"$cli" fmt "$work/versions/Formatted.nxsh"
cmp "$work/versions/New.nxsh" "$work/versions/Formatted.nxsh"
if "$cli" compile --out "$work/versions/invalid.nxb" "$work/versions/New.nxsh" 2> "$work/versions/invalid.log"; then
  echo 'Executable unexpectedly accepts [version]' >&2; exit 1
fi
grep -Fq 'only valid in libraries' "$work/versions/invalid.log"

# A program declares its host needs itself; the runner offers exactly those.
"$cli" compile --out "$work/host.nxb" tests/fixtures/host.nxsh tests/fixtures/host.host.nxsh
"$cli" link-check "$work/host.nxb"
"$cli" exports "$work/host.nxb"

# Verify UI bytecode against its registry and reject a missing registry.
"$cli" compile --out "$work/ui.nxb" tests/fixtures/ui.nxsh tests/fixtures/ui.host.nxsh
"$cli" verify "$work/ui.nxb"
"$cli" link-check "$work/ui.nxb"
"$vm" ui-preview --event 3:165751382520064371425036656259507559918 "$work/ui.nxb" > "$work/ui.txt"
grep -q '"2"' "$work/ui.txt"
# Without an installed trusted display, run/console cannot mount a graphical view.
for command in console run; do
  if "$vm" "$command" "$work/ui.nxb" > "$work/console-ui.txt" 2>&1; then
    echo 'UI accepted without host' >&2; exit 1
  fi
  grep -Fq 'UI host required' "$work/console-ui.txt"
done
# Explicit function entries retain one real VM across interactive commands.
printf '%s\n' 'call Increment' 'call Increment' 'call LibraryCalls' 'quit' | "$vm" console --entry Evaluate --lib "$work/math.nxdynlb" "$work/app.nxb" > "$work/console-lib.txt"
grep -Fq '=> 42' "$work/console-lib.txt"
grep -Fq 'nexa> => 41' "$work/console-lib.txt"
grep -Fq 'nexa> => 42' "$work/console-lib.txt"
grep -Fq 'nexa> => 1' "$work/console-lib.txt"
printf '%s\n' 'call Read' 'quit' | "$vm" console --entry Evaluate --demo-host "$work/host.nxb" > "$work/console-host.txt"
grep -Fq '[host demo.Notify] 40' "$work/console-host.txt"
grep -Fq '=> 42' "$work/console-host.txt"
grep -Fq 'nexa> => 40' "$work/console-host.txt"
if "$vm" console --entry Evaluate "$work/host.nxb" </dev/null; then
  echo 'Unregistered native host handler accepted' >&2
  exit 1
fi

# Exercise data operations and component state transitions.
"$cli" compile --out "$work/data.nxb" tests/fixtures/data.nxsh tests/fixtures/logic.host.nxsh
check_result 34 --entry Evaluate "$work/data.nxb"
"$cli" compile --out "$work/components.nxb" tests/fixtures/components.nxsh tests/fixtures/ui.host.nxsh
"$cli" verify "$work/components.nxb"
"$vm" ui-preview "$work/components.nxb" > "$work/components.txt"
{ echo '#registry'; grep 'function ' tests/fixtures/host.host.nxsh; echo '#end'; } > "$work/functions.host.nxsh"
"$cli" compile --out "$work/runtime.nxb" tests/fixtures/runtime.nxsh tests/fixtures/ui.host.nxsh "$work/functions.host.nxsh"
"$vm" ui-preview "$work/runtime.nxb" > "$work/runtime.txt"

# Cover error tuples, deferred cleanup and asynchronous host replies.
"$cli" compile --library --module math --out "$work/results-lib.nxdynlb" tests/fixtures/results-lib.nxsh
"$cli" compile --lib "$work/results-lib.nxdynlb" --out "$work/results.nxb" tests/fixtures/results.nxsh tests/fixtures/host.host.nxsh
printf '%s\n' 'call CleanupOrder' 'call Failure' 'call CleanupOrder' 'call LibraryCleanups' 'call Swap' 'call LibraryAsync 21' 'call HostAsync 21' 'host manual' 'call HostAsync 21' 'pending' $'reply 2 tuple 0\tdenied' 'quit' | "$vm" console --entry Evaluate --demo-host --lib "$work/results-lib.nxdynlb" "$work/results.nxb" > "$work/results.txt"
grep -Fq '=> (21, nil)' "$work/results.txt"
grep -Fq '=> (0, error("division by zero"))' "$work/results.txt"
grep -Fq '=> 2121' "$work/results.txt"
grep -Fq '=> 33' "$work/results.txt"
grep -Fq '=> (42, nil)' "$work/results.txt"
grep -Fq '=> (0, error("denied"))' "$work/results.txt"
if grep -Fq 'error:' "$work/results.txt"; then
  cat "$work/results.txt" >&2
  exit 1
fi
# The standard library requires no host functions or external library binaries; the regression view uses a host component.
"$cli" std-list > "$work/std-list.txt"
grep -Fq 'std/strings.ToUpper ' "$work/std-list.txt"
"$cli" compile --out "$work/stdlib.nxb" tests/fixtures/stdlib.nxsh tests/fixtures/logic.host.nxsh
"$cli" verify "$work/stdlib.nxb"
"$cli" link-check "$work/stdlib.nxb"
check_result '"NEXA | 42"' --entry Evaluate "$work/stdlib.nxb"
"$cli" disasm "$work/stdlib.nxb" > "$work/stdlib.disasm"
grep -Fq 'CallImport(' "$work/stdlib.disasm"
"$cli" compile --library --module numbers --out "$work/numbers.nxdynlb" tests/fixtures/stdlib-lib.nxsh
"$cli" compile --lib "$work/numbers.nxdynlb" --out "$work/stdlib-linked.nxb" tests/fixtures/stdlib-linked.nxsh tests/fixtures/logic.host.nxsh
check_result '"42"' --entry Evaluate --lib "$work/numbers.nxdynlb" "$work/stdlib-linked.nxb"
"$cli" compile --out "$work/stdlib-ui.nxb" tests/fixtures/stdlib-ui.nxsh tests/fixtures/ui.host.nxsh
"$vm" ui-preview "$work/stdlib-ui.nxb" > "$work/stdlib-ui.txt"

# Run representative language features through the same native entry-point interface.
"$cli" compile --out "$work/language.nxb" tests/fixtures/language.nxsh tests/fixtures/logic.host.nxsh
"$cli" verify "$work/language.nxb"
for entry in Evaluate Generic Interface MapRange RangeControl Inferred; do
  check_result 42 --entry "$entry" "$work/language.nxb"
done
check_result 4 --entry Float "$work/language.nxb"
check_result '"002aff"' --entry Encoding "$work/language.nxb"
printf '%s\n' 'language smoke tests passed.'

# Check public type exports, constraints and transitive library dependency closure.
bash tests/fixtures/build-library-exports.sh "$cli" "$work"
for entry in CheckExports CheckTransitively CheckInterface CheckConstraint; do
  check_result 42 --entry "$entry" --lib "$work/models.nxdynlb" --lib "$work/widgets.nxdynlb" "$work/exports-app.nxb"
done
check_result 42 --entry Evaluate --lib "$work/widgets.nxdynlb" --lib "$work/models.nxdynlb" "$work/transitive.nxb"
if "$cli" link-check --lib "$work/widgets.nxdynlb" "$work/transitive.nxb"; then
  echo 'Missing transitive dependency accepted' >&2
  exit 1
fi

# UI privacy, persistence and event behavior remain covered by Rust/WASM renderer tests.
"$cli" compile --out "$work/privacy.nxb" tests/fixtures/privacy.nxsh tests/fixtures/ui.host.nxsh
"$vm" ui-preview "$work/privacy.nxb" > "$work/privacy.txt"
"$cli" compile --out "$work/store.nxb" tests/fixtures/store.nxsh tests/fixtures/ui.host.nxsh
"$vm" ui-preview "$work/store.nxb" > "$work/store.txt"
"$cli" compile --library --module demo/events --out "$work/events-lib.nxdynlb" tests/fixtures/events-lib.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --lib "$work/events-lib.nxdynlb" --out "$work/events.nxb" tests/fixtures/events.nxsh tests/fixtures/ui.host.nxsh
"$vm" ui-preview --lib "$work/events-lib.nxdynlb" "$work/events.nxb" > "$work/events.txt"

# Exercise extended standard-library operations and enforce language profiles.
"$cli" compile --out "$work/stdlib-extended.nxb" tests/fixtures/stdlib-extended.nxsh tests/fixtures/logic.host.nxsh
check_result '"42.00 | ACr/"' --entry Evaluate "$work/stdlib-extended.nxb"
check_result true --entry JsonRoundtrip "$work/stdlib-extended.nxb"
check_result true --entry StdExpansion "$work/stdlib-extended.nxb"
check_result true --entry BinaryChecksum "$work/stdlib-extended.nxb"
check_result true --entry StdHelpers "$work/stdlib-extended.nxb"
check_result true --entry StdMathExtras "$work/stdlib-extended.nxb"
check_result true --entry StdRegexExtras "$work/stdlib-extended.nxb"
for entry in StdHash StdCompression StdFormats StdTextFormats StdBitcoin StdBitcoinWalletEncoding StdArchiveZip StdArchiveTar; do
  check_result true --entry "$entry" "$work/stdlib-extended.nxb"
done
"$cli" verify "$work/stdlib-extended.nxb" | grep -F 'valid NXBF:' > /dev/null
# NX++ uses the common compiler, standard library and imported logic libraries.
printf 'state int offset = 0;\nfn Main() {\n\toffset = 100;\n}\nexport fn Add(int a, int b) int {\n\treturn a + b + offset;\n}\n' > "$work/math.nxpp"
printf '@use(\n\tmath "math",\n\tcollections "std/collections",\n\tconvert "std/convert",\n\ttext "text",\n)\nfn Main() {\n\ttext::PrintLine(convert::IntToString(Calculate()));\n}\nexport fn Calculate() int {\n\treturn math::Add(collections::Sum(int[]{10, 10}), 22);\n}\n' > "$work/logic.nxpp"
"$cli" compile --library --module math --library-version 1.2.3 --out "$work/math-nxx.nxdynlb" "$work/math.nxpp"
"$cli" compile --lib "$work/math-nxx.nxdynlb" --out "$work/logic.nxb" "$work/logic.nxpp"
# Compiler file kind, explicit version and canonical identity checks.
if "$cli" compile --library --module math --out "$work/wrong-library.nxb" "$work/math.nxpp"; then
  echo 'Library output accepted executable extension' >&2; exit 1
fi
if "$cli" compile --library --out "$work/no-identity.nxdynlb" "$work/math.nxpp"; then
  echo 'Anonymous dynamic library accepted' >&2; exit 1
fi
if "$cli" compile --library --module math --library-version 1.2 --out "$work/bad-version.nxdynlb" "$work/math.nxpp"; then
  echo 'Malformed library version accepted' >&2; exit 1
fi
if "$cli" compile --lib "math=$work/math-nxx.nxdynlb" --out "$work/old-binding.nxb" "$work/logic.nxpp"; then
  echo 'Legacy compiler alias binding accepted' >&2; exit 1
fi
if "$cli" compile --lib "$work/math-nxx.nxdynlb" --lib "$work/math-nxx.nxdynlb" --out "$work/duplicate.nxb" "$work/logic.nxpp"; then
  echo 'Duplicate module identity accepted' >&2; exit 1
fi
if "$cli" compile --library-version 1.2.3 --lib "$work/math-nxx.nxdynlb" --out "$work/versioned-app.nxb" "$work/logic.nxpp"; then
  echo 'Application accepted library version option' >&2; exit 1
fi
if "$cli" compile --lib "$work/math-nxx.nxdynlb" --out "$work/wrong-app.nxdynlb" "$work/logic.nxpp"; then
  echo 'Application accepted library extension' >&2; exit 1
fi
"$vm" verify "$work/logic.nxb" | grep -F 'valid NXBF:' > /dev/null
if "$vm" run --lib "math=$work/math-nxx.nxdynlb" "$work/logic.nxb"; then
  echo 'Legacy runtime alias binding accepted' >&2; exit 1
fi
"$vm" run --lib "$work/math-nxx.nxdynlb" "$work/logic.nxb" > "$work/logic.txt"
printf '42\n' > "$work/logic-expected.txt"
cmp "$work/logic-expected.txt" "$work/logic.txt"
# Isolated deployment with canonical search names and a transitive dependency.
mkdir -p "$work/auto/libs/demo" "$work/auto/other/demo"
cp "$work/logic.nxb" "$work/auto/logic.nxb"
cp "$work/math-nxx.nxdynlb" "$work/auto/libs/math.nxdynlb"
"$vm" run "$work/auto/logic.nxb" > "$work/auto-output.txt"
cmp "$work/logic-expected.txt" "$work/auto-output.txt"
"$ldd" --verbose "$work/auto/logic.nxb" > "$work/auto-ldd.txt"
grep -Fq 'math.nxdynlb (1.2.3)' "$work/auto-ldd.txt"
grep -Fq 'math.Add@1.0 => matched' "$work/auto-ldd.txt"
if grep -Fxq '42' "$work/auto-ldd.txt"; then
  echo 'Inspector executed guest Main' >&2; exit 1
fi
"$ldd" "$work/auto/libs/math.nxdynlb" | grep -F 'no dynamic dependencies' > /dev/null
if "$vm" run "$work/auto/libs/math.nxdynlb"; then
  echo 'Library root was executed' >&2; exit 1
fi
# Same identity but a lower incompatible version in the higher priority directory.
"$cli" compile --library --module math --library-version 1.0.0 --out "$work/auto/math.nxdynlb" "$work/math.nxpp"
if "$ldd" "$work/auto/logic.nxb" > "$work/version-ldd.txt" 2>&1; then
  echo 'Inspector accepted incompatible version' >&2; exit 1
else
  [[ $? == 1 ]]
fi
grep -Fq 'library version mismatch' "$work/version-ldd.txt"
rm "$work/auto/math.nxdynlb"
mv "$work/auto/libs/math.nxdynlb" "$work/auto/other/math.nxdynlb"
NEXA_LIBRARY_PATH=other "$vm" run "$work/auto/logic.nxb" > "$work/auto-output.txt"
cmp "$work/logic-expected.txt" "$work/auto-output.txt"
# Transitive NX# library graph; the inspector needs no runtime host grants.
cp "$work/transitive.nxb" "$work/auto/transitive.nxb"
cp "$work/widgets.nxdynlb" "$work/auto/libs/demo/widgets.nxdynlb"
cp "$work/models.nxdynlb" "$work/auto/libs/demo/models.nxdynlb"
"$ldd" --verbose "$work/auto/transitive.nxb" > "$work/transitive-ldd.txt"
grep -Fq 'demo/models.nxdynlb' "$work/transitive-ldd.txt"
grep -Fq 'demo/widgets.nxdynlb' "$work/transitive-ldd.txt"
check_result 42 --entry Evaluate "$work/auto/transitive.nxb"
# Removing a transitive dependency must fail in both tools.
mv "$work/auto/libs/demo/models.nxdynlb" "$work/auto/models-hidden.nxdynlb"
if "$ldd" "$work/auto/transitive.nxb" > "$work/transitive-missing.txt" 2>&1; then
  echo 'Inspector accepted missing transitive dependency' >&2; exit 1
else
  [[ $? == 1 ]]
fi
grep -Fq 'demo/models.nxdynlb => not found' "$work/transitive-missing.txt"
if "$vm" run --entry Evaluate "$work/auto/transitive.nxb"; then
  echo 'Runtime accepted missing transitive dependency' >&2; exit 1
fi
mv "$work/auto/models-hidden.nxdynlb" "$work/auto/libs/demo/models.nxdynlb"
if "$ldd" "$work/auto/nonexistent.nxb"; then
  echo 'Inspector accepted invalid input' >&2; exit 1
else
  [[ $? == 2 ]]
fi
# An explicitly invoked function can return a value without producing text.
"$vm" run --entry Calculate --lib "$work/math-nxx.nxdynlb" "$work/logic.nxb" > "$work/silent.txt"
[[ ! -s "$work/silent.txt" ]]
printf 'fn Main() {}\n' > "$work/silent.nxpp"
"$cli" compile --out "$work/silent.nxb" "$work/silent.nxpp"
"$vm" run "$work/silent.nxb" > "$work/silent.txt"
[[ ! -s "$work/silent.txt" ]]
printf '@use text "text"\nfn Main() {\n\ttext::PrintLine("Hello");\n\ttext::PrintLine(text::ReadLine());\n}\n' > "$work/text.nxpp"
"$cli" compile --out "$work/text-nxx.nxb" "$work/text.nxpp"
printf 'Ada\n' | "$vm" run "$work/text-nxx.nxb" > "$work/text.txt"
printf 'Hello\nAda\n' > "$work/text-expected.txt"
cmp "$work/text-expected.txt" "$work/text.txt"
printf '@use text "text"\nfn Main() {\n\ttext::Print(text::ReadChar());\n\ttext::Print(text::ReadChar());\n\ttext::PrintLine(text::ReadLine());\n}\n' > "$work/text-char.nxpp"
"$cli" compile --out "$work/text-char.nxb" "$work/text-char.nxpp"
printf 'ä😀rest\n' | "$vm" run "$work/text-char.nxb" > "$work/text-char.txt"
printf 'ä😀rest\n' > "$work/text-char-expected.txt"
cmp "$work/text-char-expected.txt" "$work/text-char.txt"
printf '@use text "text"\nfn Main() {\n\ttext::Print(text::ReadKey());\n\ttext::Print(text::ReadKey());\n\ttext::PrintLine(text::ReadLine());\n}\n' > "$work/text-key.nxpp"
"$cli" compile --out "$work/text-key.nxb" "$work/text-key.nxpp"
printf 'ä😀rest\n' | "$vm" run "$work/text-key.nxb" > "$work/text-key.txt"
cmp "$work/text-char-expected.txt" "$work/text-key.txt"
# Test actual Unix terminal echo independently of guest stdout.
if [[ "$(uname -s)" == Darwin || "$(uname -s)" == Linux ]]; then
  printf '@use text "text"\nfn Main() {\n\ttext::PrintLine(text::ReadChar());\n\ttext::PrintLine(text::ReadKey());\n\ttext::PrintLine(text::ReadLine());\n}\n' > "$work/text-echo.nxpp"
  "$cli" compile --out "$work/text-echo.nxb" "$work/text-echo.nxpp"
  python3 - "$vm" "$work/text-echo.nxb" <<'PYTHON'
import os
import pty
import select
import subprocess
import sys
import termios
import time

master, slave = pty.openpty()
child = None
try:
    original = termios.tcgetattr(slave)
    original[3] |= termios.ICANON | termios.ECHO
    termios.tcsetattr(slave, termios.TCSANOW, original)
    original = termios.tcgetattr(slave)
    child = subprocess.Popen([sys.argv[1], 'run', sys.argv[2]],
                             stdin=slave, stdout=subprocess.PIPE, stderr=subprocess.PIPE)

    def wait_mode(canonical, echo):
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            flags = termios.tcgetattr(slave)[3]
            if bool(flags & termios.ICANON) == canonical and bool(flags & termios.ECHO) == echo:
                return
            if child.poll() is not None:
                raise AssertionError('VM exited before expected terminal mode')
            time.sleep(0.01)
        raise AssertionError('terminal mode did not change')

    def assert_terminal_restored():
        # Darwin sets PENDIN when ICANON is restored. A readiness query
        # processes pending input without reading or flushing it.
        if sys.platform == 'darwin':
            select.select([slave], [], [], 0)
        assert termios.tcgetattr(slave) == original

    wait_mode(False, True)
    os.write(master, b'w')
    wait_mode(False, False)
    os.write(master, b'x')
    wait_mode(True, True)
    assert_terminal_restored()
    os.write(master, b'rest\n')
    stdout, stderr = child.communicate(timeout=10)
    assert child.returncode == 0, stderr
    assert stdout == b'w\nx\nrest\n', stdout
    echoed = b''
    while select.select([master], [], [], 0.1)[0]:
        echoed += os.read(master, 4096)
    assert echoed.replace(b'\r\n', b'\n') == b'wrest\n', echoed
    assert_terminal_restored()

    # An invalid UTF-8 scalar must also restore the terminal before reporting
    # the input error. Do not rely on a successful subsequent guest read.
    child = subprocess.Popen([sys.argv[1], 'run', sys.argv[2]],
                             stdin=slave, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    wait_mode(False, True)
    os.write(master, b'\xff')
    stdout, stderr = child.communicate(timeout=10)
    assert child.returncode != 0, stdout
    assert b'invalid UTF-8 input' in stderr, stderr
    assert_terminal_restored()
finally:
    if child is not None and child.poll() is None:
        child.kill()
        child.communicate()
    os.close(master)
    os.close(slave)
PYTHON
fi
# Main must have no parameters, generic parameters or return type.
for source in 'fn Main() int {
	return 42;
}' 'fn Main(int n) {}' 'fn Main[T numeric]() {}'; do
  printf '%s\n' "$source" > "$work/invalid-main.nxpp"
  if "$cli" compile --out "$work/invalid-main.nxb" "$work/invalid-main.nxpp"; then
    echo 'Invalid NX++ Main signature accepted' >&2; exit 1
  fi
done
cp tests/fixtures/stdlib-extended.nxsh "$work/invalid-ui.nxpp"
if "$cli" compile --out "$work/invalid.nxb" "$work/invalid-ui.nxpp"; then
  echo 'NX++ UI source accepted' >&2
  exit 1
fi
if "$cli" compile --out "$work/mixed.nxb" "$work/logic.nxpp" tests/fixtures/helpers.nxsh; then
  echo 'Mixed source profiles accepted' >&2
  exit 1
fi
# Reject old and unknown extensions instead of falling back to NX#.
for suffix in nxs nxx txt; do
  cp "$work/text.nxpp" "$work/invalid-source.$suffix"
  if "$cli" compile --out "$work/invalid-extension.nxb" "$work/invalid-source.$suffix" > "$work/invalid-extension.txt" 2>&1; then
    echo 'Unsupported source extension accepted' >&2; exit 1
  fi
  grep -Fq 'source must end in .nxsh or .nxpp' "$work/invalid-extension.txt"
done
cp "$work/math.nxpp" "$work/sharp-math.nxsh"
"$cli" compile --library --module math --out "$work/sharp-math.nxdynlb" "$work/sharp-math.nxsh"
# NXBF records UI presence, not source language: a view-less NX# library is logic-only.
"$cli" compile --lib "$work/sharp-math.nxdynlb" --out "$work/cross-profile.nxb" "$work/logic.nxpp"

# generic JSON calls must execute entirely in the VM.
"$cli" compile --out "$work/json-typed.nxb" tests/fixtures/json-typed.nxsh tests/fixtures/logic.host.nxsh
"$cli" verify "$work/json-typed.nxb"
"$cli" link-check "$work/json-typed.nxb"
check_result '"Typed JSON OK"' --entry Evaluate "$work/json-typed.nxb"
check_result 42 --entry JsonTypedGeneric "$work/json-typed.nxb"
check_result true --entry JsonTypedRoundtrip "$work/json-typed.nxb"
check_result true --entry JsonTypedInvalid "$work/json-typed.nxb"
check_result true --entry JsonTypedOptional "$work/json-typed.nxb"
"$cli" disasm "$work/json-typed.nxb" > "$work/json-typed.disasm"
grep -Fq 'CallImport(' "$work/json-typed.disasm"
"$cli" compile --library --module demo/people --out "$work/json-typed-lib.nxdynlb" tests/fixtures/json-typed-lib.nxsh
"$cli" compile --lib "$work/json-typed-lib.nxdynlb" --out "$work/json-typed-linked.nxb" tests/fixtures/json-typed-linked.nxsh tests/fixtures/logic.host.nxsh
check_result true --entry Evaluate --lib "$work/json-typed-lib.nxdynlb" "$work/json-typed-linked.nxb"
printf '%s\n' 'typed JSON native smoke tests passed.'
# Native display: independently compile a test backend and run the actual NX# view.
case "$(uname -s)" in
  Linux|Darwin)
    if command -v "${CC:-cc}" >/dev/null; then
      mkdir -p "$work/ndi"
      if [[ $(uname -s) == Darwin ]]; then
        display="$work/ndi/libnxdisplay.dylib"; shared=-dynamiclib
      else
        display="$work/ndi/libnxdisplay.so"; shared=-shared
      fi
      "${CC:-cc}" -std=c11 -Wall -Wextra -Werror -fPIC "$shared" -I include tests/fixtures/ndi_provider.c -o "$display"
      "$cli" compile --out "$work/ndi/app.nxb" tests/fixtures/ndi.nxsh tests/fixtures/ui.host.nxsh
      "$vm" run --ndi-trust-dir "$work/ndi" "$work/ndi/app.nxb"
    fi
    ;;
esac
# Native system integration: real compiler, linked guest library, separate
# native NSI provider and the headless NDI renderer in the same VM process.
case "$(uname -s)" in
  Linux|Darwin)
    if command -v "${CC:-cc}" >/dev/null; then
      mkdir -p "$work/system/nsi" "$work/system/empty" "$work/system/ndi" "$work/system/delayed"
      if [[ $(uname -s) == Darwin ]]; then
        extension=dylib; shared=-dynamiclib
      else
        extension=so; shared=-shared
      fi
      "${CC:-cc}" -std=c11 -Wall -Wextra -Werror -fPIC "$shared" -I include tests/fixtures/nsi_provider.c -o "$work/system/nsi/provider.$extension"
      "${CC:-cc}" -std=c11 -Wall -Wextra -Werror -fPIC "$shared" -DNEXA_TEST_DELAYED_NSI -I include tests/fixtures/nsi_provider.c -o "$work/system/delayed/provider.$extension"
      "${CC:-cc}" -std=c11 -Wall -Wextra -Werror -fPIC "$shared" -DNEXA_TEST_DELAYED_NSI -I include tests/fixtures/ndi_provider.c -o "$work/system/ndi/libnxdisplay.$extension"
      cat > "$work/system/library.nxpp" <<'NXPP'
#registry
	0x0001:0x0002 Echo@1.0 (int) -> int = NSI_ECHO
	0x0001:0x0002 async Later@1.0 (int) -> int = NSI_LATER
#end
export fn Echo(int n) int {
	return NSI_ECHO(n);
}
export async fn Later(int n) int {
	return await NSI_LATER(n);
}

NXPP
      cat > "$work/system/app.nxpp" <<'NXPP'
#registry
	0x0001:0x0002 event Ready@1.0 (int) = NSI_READY
	event demo::Ready(int)
#end
@use system_test "system_test"
@use demo "demo"
@use text "text"
state int count = 0;
fn Main() {
	if system_test::Echo(42) == 42 {
		text::PrintLine("native sync OK");
	}
}
export async fn RunAsync() {
	int n = await system_test::Later(42);
	if n == 42 {
		await text::PrintLine("native async OK");
	}
}
export fn ListenNSI() {
	NsiSubscription sub = subscribeNSI(NSI_READY, Handle);
}
export fn ListenHost() {
	HostSubscription sub = subscribeHost(demo::Ready, Handle);
}
fn Handle(int n) {
	count = n;
}
export fn Current() int {
	return count;
}

NXPP
      cat > "$work/system/app.nxasm" <<'ASM'
registry { 0x0001:0x0002 Echo@1.0 (int) -> int = NSI_ECHO }
fn Main() -> void { Return; }
export fn Evaluate() -> int { Const 42; CallNSI NSI_ECHO; Return; }
ASM
      cat > "$work/system/ndi/app.nxsh" <<'NXSH'
#registry
	0x0001:0x0002 async Later@1.0 (int) -> int = NSI_LATER
	component button(string text, bool disabled) {
		event click();
	}
#end
component Main() {
	state string message = "before";
	async fn clicked() {
		int n = await NSI_LATER(42);
		if n == 42 {
			message = "after";
		}
	}
	viewnml {
		<button on:click={clicked}>{message}</button>
	}
}

NXSH
      "$cli" compile --library --module system_test --out "$work/system/system_test.nxdynlb" "$work/system/library.nxpp"
      "$cli" compile --lib "$work/system/system_test.nxdynlb" --out "$work/system/app.nxb" "$work/system/app.nxpp"
      "$cli" compile --out "$work/system/assembly.nxb" "$work/system/app.nxasm"
      "$cli" compile --out "$work/system/ndi/app.nxb" "$work/system/ndi/app.nxsh"
      for app in app assembly ndi/app; do "$cli" verify "$work/system/$app.nxb"; done
      # Bound every execution, including negative cases, so a scheduler
      # regression cannot hang the full native suite indefinitely.
      python3 - "$vm" "$work/system" <<'PYTHON'
from pathlib import Path
import subprocess
import sys

vm, root = sys.argv[1], Path(sys.argv[2])
app = root / 'app.nxb'
# The application's permissions, and those of the library that makes the calls.
app_grants = ['@app=0x0001:0x0002:%s@1.0' % name for name in ('Echo', 'Later', 'Ready')]
all_grants = app_grants + ['system_test=0x0001:0x0002:%s@1.0' % name for name in ('Echo', 'Later')]

def invoke(command, binary, grants=all_grants, provider='nsi', args=(), commands='', error=None):
    options = [option for grant in grants for option in ('--grant', grant)]
    p = subprocess.run([vm, command, *options, '--nsi-dir', str(root / provider),
                        *args, str(binary)], input=commands, capture_output=True, text=True, timeout=30)
    if error is not None:
        assert p.returncode != 0 and error in p.stderr, (p.returncode, p.stdout, p.stderr)
    else:
        assert p.returncode == 0, (p.returncode, p.stdout, p.stderr)
        assert 'error:' not in p.stdout, p.stdout
    return p.stdout

assert invoke('run', app) == 'native sync OK\n'
assert invoke('run', app, args=('--entry', 'RunAsync'), provider='delayed') == 'native async OK\n'
assert '=> 42' in invoke('console', root / 'assembly.nxb', grants=['@app=0x0001:0x0002:Echo@1.0'],
                        args=('--entry', 'Evaluate')).splitlines()
for entry, value in [('ListenNSI', 42), ('ListenHost', 43)]:
    output = invoke('console', app, args=('--entry', entry), commands='\ncall Current\nquit\n')
    assert f'nexa> => {value}' in output, output
# App grants must not authorize the library containing the actual instruction.
invoke('run', app, grants=app_grants, error='NSI function not granted to module')
invoke('run', app, provider='empty', error='native NSI ')
# The renderer requires at least one idle POLL between click and the final
# patch; the separate NSI provider returns PENDING on its first POLL_CALL.
invoke('run', root / 'ndi/app.nxb', grants=['@app=0x0001:0x0002:Later@1.0'], provider='delayed',
       args=('--ndi-trust-dir', str(root / 'ndi')))
PYTHON
      printf '%s\n' 'Native NSI/NDI CLI integration passed.'
    else
      printf '%s\n' 'Native NSI/NDI CLI integration skipped: C compiler unavailable.' >&2
    fi
    ;;
esac
# public examples: inspect the actual view without requiring an installed display.
bash examples/build.sh "$cli" "$work"
"$vm" ui-preview "$work/dashboard.nxb" > "$work/default-view.txt"
grep -Fq 'Create {' "$work/default-view.txt"
if "$vm" run --entry Main "$work/dashboard.nxb"; then
  echo 'Synthetic Main function accepted' >&2
  exit 1
fi
printf 'fn Main() int {\n\treturn 42;\n}\n' > "$work/no-view.nxsh"
if "$cli" compile --out "$work/no-view.nxb" "$work/no-view.nxsh" examples/ui.host.nxsh; then
  echo 'Viewless NX# app accepted' >&2
  exit 1
fi
printf 'export fn Answer() int {\n\treturn 42;\n}\n' > "$work/logic-lib.nxsh"
"$cli" compile --library --module logic --out "$work/logic-lib.nxdynlb" "$work/logic-lib.nxsh"
"$cli" verify "$work/logic-lib.nxdynlb"
if "$vm" run "$work/logic-lib.nxdynlb"; then
  echo "Library launched as an app" >&2
  exit 1
fi
# Example views are inspected explicitly, never launched in the text console.
"$vm" ui-preview "$work/dashboard.nxb" > "$work/dashboard.txt"
"$vm" ui-preview "$work/json-editor.nxb" > "$work/json-editor.txt"
"$vm" ui-preview "$work/library-app.nxb" > "$work/library-app.txt"
"$ldd" "$work/library-app.nxb" > "$work/example-ldd.txt"
grep -Fq 'demo/widgets.nxdynlb =>' "$work/example-ldd.txt"
"$vm" ui-preview "$work/generic-library.nxb" > "$work/generic-library.txt"
"$vm" ui-preview "$work/task-cancel.nxb" > "$work/task-cancel.txt"
"$vm" ui-preview "$work/event-arguments.nxb" > "$work/event-arguments.txt"

# Program arguments follow `--`; options of the VM stay invisible to the program.
"$cli" compile --out "$work/launch.nxb" tests/fixtures/launch.nxpp
[[ "$("$vm" run "$work/launch.nxb")" == "$work/launch.nxb" ]]
[[ "$("$vm" run --fs-mode disabled "$work/launch.nxb" -- 'a b' '' --fs-mode 'Grüße')" == "$work/launch.nxb|a b||--fs-mode|Grüße" ]]
export NEXA_TEST_SHOWN='x y' NEXA_TEST_EMPTY=
check_result '"x y"' --entry Get --string NEXA_TEST_SHOWN "$work/launch.nxb"
check_result '""' --entry Get --string NEXA_TEST_EMPTY "$work/launch.nxb"
check_result '"NEXA_TEST_SHOWN"' --entry Names --env-mode restricted --env NEXA_TEST_SHOWN --env NEXA_TEST_MISSING "$work/launch.nxb"
check_result '"environment disabled"' --entry Get --string PATH --env-mode disabled "$work/launch.nxb"
unset NEXA_TEST_SHOWN NEXA_TEST_EMPTY
if "$vm" run --env PATH "$work/launch.nxb" 2>/dev/null || "$cli" compile --out "$work/x.nxb" tests/fixtures/launch.nxpp -- a 2>/dev/null; then
  echo 'Misplaced launch option accepted' >&2; exit 1
fi
if [[ "$cli" != *.exe ]]; then
  if "$vm" run "$work/launch.nxb" -- $'\xff' > "$work/utf8.txt" 2>&1; then
    echo 'Invalid UTF-8 argument accepted' >&2; exit 1
  fi
  grep -Fq 'argument is not valid UTF-8' "$work/utf8.txt"
fi

# Text I/O is default-enabled, independently revocable and does not mount a view.
"$cli" compile --out "$work/text-host.nxb" tests/fixtures/text-host.nxsh tests/fixtures/logic.host.nxsh
printf 'Ada\n' | "$vm" run --entry Echo "$work/text-host.nxb" > "$work/echo.txt"
printf 'Name: Ada\n' > "$work/echo-expected.txt"
cmp "$work/echo-expected.txt" "$work/echo.txt"
for spec in '--no-text-input:Read:text input disabled by host' '--no-text-input:ReadChar:text input disabled by host' '--no-text-input:ReadKey:text input disabled by host' '--no-text-output:Write:text output disabled by host'; do
  flag=${spec%%:*}; rest=${spec#*:}; entry=${rest%%:*}; error=${rest#*:}
  if "$vm" run "$flag" --entry "$entry" "$work/text-host.nxb" > "$work/text-error.txt" 2>&1; then
    echo 'Disabled text capability accepted' >&2; exit 1
  fi
  grep -Fq "$error" "$work/text-error.txt"
done
printf '%s\n' 'Native unit, integration and CLI smoke tests passed.'
