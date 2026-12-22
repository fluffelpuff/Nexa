#!/usr/bin/env bash
# Build and exercise the real WASM guest using a generated HTML regression harness.
# Requires Rust, Node.js (WASM compression) and Chrome/Chromium; NEXA_BROWSER overrides browser discovery.
# Leaves the HTML report under target/wasm-test and removes temporary fixtures on exit.

set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
./build-native.sh
./build-wasm.sh
cli=target/release/nexac
if [[ -f "$cli.exe" ]]; then cli="$cli.exe"; fi
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

# Compile real guest fixtures using the same contracts as the native regression suite.
"$cli" compile --out "$work/language.nxb" tests/fixtures/language.nxsh tests/fixtures/logic.host.nxsh
"$cli" compile --out "$work/stdlib-extended.nxb" tests/fixtures/stdlib-extended.nxsh tests/fixtures/logic.host.nxsh
"$cli" compile --out "$work/json-typed.nxb" tests/fixtures/json-typed.nxsh tests/fixtures/logic.host.nxsh
"$cli" compile --library --module demo/people --out "$work/json-typed-lib.nxdynlb" tests/fixtures/json-typed-lib.nxsh
"$cli" compile --lib "$work/json-typed-lib.nxdynlb" --out "$work/json-typed-linked.nxb" tests/fixtures/json-typed-linked.nxsh tests/fixtures/logic.host.nxsh
"$cli" compile --library --module numbers --out "$work/numbers.nxdynlb" tests/fixtures/stdlib-lib.nxsh
"$cli" compile --lib "$work/numbers.nxdynlb" --out "$work/linked.nxb" tests/fixtures/stdlib-linked.nxsh tests/fixtures/logic.host.nxsh
"$cli" compile --out "$work/host.nxb" tests/fixtures/language-host.nxsh tests/fixtures/language-host.host.nxsh
"$cli" compile --out "$work/ui.nxb" tests/fixtures/ui.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --out "$work/component-slot-budget.nxb" tests/fixtures/component-slot-budget.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --out "$work/privacy.nxb" tests/fixtures/privacy.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --out "$work/store.nxb" tests/fixtures/store.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --library --module demo/events --out "$work/events-lib.nxdynlb" tests/fixtures/events-lib.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --lib "$work/events-lib.nxdynlb" --out "$work/events.nxb" tests/fixtures/events.nxsh tests/fixtures/ui.host.nxsh
cp tests/fixtures/stdlib-lib.nxsh "$work/numbers.nxpp"
"$cli" compile --library --module numbers --out "$work/numbers-pp.nxdynlb" "$work/numbers.nxpp"
"$cli" compile --out "$work/pure.nxb" tests/fixtures/pure-app.nxpp
"$cli" compile --lib "$work/numbers-pp.nxdynlb" --out "$work/pure-linked.nxb" tests/fixtures/pure-linked.nxpp
bash tests/fixtures/build-library-exports.sh "$cli" "$work"
bash examples/build.sh "$cli" "$work"
"$cli" compile --out "$work/aggregate-host.nxb" tests/fixtures/aggregate-host.nxsh
"$cli" compile --library --module demo/bridge --out "$work/granted-library.nxdynlb" tests/fixtures/granted-library.nxsh
"$cli" compile --lib "$work/granted-library.nxdynlb" --out "$work/granted-app.nxb" tests/fixtures/granted-app.nxsh
# The same programs with their libraries inside, and a library that contains another.
"$cli" compile --static-library --module demo/models --out "$work/models.nxa" tests/fixtures/library-models.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --static-library --module demo/widgets --static-lib "$work/models.nxa" --out "$work/widgets.nxa" tests/fixtures/library-widgets.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --static-library --module demo/bridge --out "$work/granted-library.nxa" tests/fixtures/granted-library.nxsh
"$cli" compile --static-lib "$work/models.nxa" --static-lib "$work/widgets.nxa" --out "$work/exports-static.nxb" tests/fixtures/library-exports-app.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --library --module demo/widgets --static-lib "$work/models.nxa" --out "$work/widgets-static.nxdynlb" tests/fixtures/library-widgets.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --static-lib "$work/granted-library.nxa" --out "$work/granted-static.nxb" tests/fixtures/granted-app.nxsh
"$cli" compile --out "$work/task-cancel-fixture.nxb" tests/fixtures/task-cancel.nxsh tests/fixtures/task-cancel.host.nxsh

# Native foreign fixtures are used only to test rejection by the WASM guest.
# Beta 1 tools must refuse them, so build them with a separate opted-in compiler.
cargo build --locked -p nexa-compiler --bin nexac --features vmscript,scriptrun-python --target-dir target/vmscript-fixtures
fixtures=target/vmscript-fixtures/debug/nexac
if [[ -f "$fixtures.exe" ]]; then fixtures="$fixtures.exe"; fi
cat > "$work/foreign.nxpp" <<'EOF'
#scriptrun python Calc
	#export fn Next() int;
	def Next(): return 42
#end
fn Main() {}
EOF
cat > "$work/foreign-lib.nxpp" <<'EOF'
#scriptrun python Calc
	#export fn Next() int;
	def Next(): return 42
#end
export fn Run() int {
	return Calc::Next();
}
EOF
if "$cli" compile --out "$work/rejected.nxb" "$work/foreign.nxpp" 2> "$work/rejected.log"; then
  printf 'Beta 1 compiler accepted VMScript.\n' >&2; exit 1
fi
grep -Fq 'not supported by Nexa 1.0.0 Beta 1' "$work/rejected.log"
"$fixtures" compile --out "$work/foreign.nxb" "$work/foreign.nxpp"
"$fixtures" compile --library --module demo/foreign --out "$work/foreign.nxdynlb" "$work/foreign-lib.nxpp"

# Generate a self-contained HTML report with binary payloads embedded as Base64.
mkdir -p target/wasm-test
report="$PWD/target/wasm-test/index.html"
# Encode a binary file as a single-line Base64 string for embedding in JavaScript.
# $1 (string): readable file path. Writes encoded bytes to stdout.
# Returns pipeline status (nonzero on read or encoding failure); does not modify the file.
encode() {
  base64 < "$1" | tr -d '\r\n'
}
{
  printf '%s\n' '<!doctype html><meta charset="utf-8"><title>Nexa WASM tests</title><pre id="result" data-status="PENDING">Running real WASM tests…</pre><script>'
  printf 'const ABI_FINGERPRINT="%s";\n' "$(cat ABI-FINGERPRINT)"
  for item in "WASM=target/wasm32-unknown-unknown/release/nexavm.wasm" "APP=$work/language.nxb" "FOREIGN_APP=$work/foreign.nxb" "FOREIGN_LIB=$work/foreign.nxdynlb" "PURE=$work/pure.nxb" "PURE_LINKED=$work/pure-linked.nxb" 'LOGIC_CONTRACT=tests/fixtures/logic.rows' "STD_EXT=$work/stdlib-extended.nxb" "RSA_TEST_PRIVATE=tests/fixtures/rsa-test-private.der" "RSA_TEST_PUBLIC=tests/fixtures/rsa-test-public.der" "STD_TYPED=$work/json-typed.nxb" "STD_TYPED_LIB=$work/json-typed-lib.nxdynlb" "STD_TYPED_LINKED=$work/json-typed-linked.nxb" "LINKED_APP=$work/linked.nxb" "LIBRARY=$work/numbers.nxdynlb" "PURE_LIBRARY=$work/numbers-pp.nxdynlb" "HOST_APP=$work/host.nxb" 'HOST_CONTRACT=tests/fixtures/language-host.rows' "UI_APP=$work/ui.nxb" "COMPONENT_SLOT_BUDGET=$work/component-slot-budget.nxb" "DASHBOARD=$work/dashboard.nxb" "JSON_EDITOR=$work/json-editor.nxb" "LIBRARY_APP=$work/library-app.nxb" "DEMO_WIDGETS=$work/libs/demo/widgets.nxdynlb" "PRIVACY_APP=$work/privacy.nxb" "STORE_APP=$work/store.nxb" "EVENTS_APP=$work/events.nxb" "EVENTS_LIB=$work/events-lib.nxdynlb" 'UI_CONTRACT=tests/fixtures/ui.rows' "MODELS=$work/models.nxdynlb" "WIDGETS=$work/widgets.nxdynlb" "EXPORT_APP=$work/exports-app.nxb" "TRANSITIVE_APP=$work/transitive.nxb" "EXPORT_STATIC=$work/exports-static.nxb" "WIDGETS_STATIC=$work/widgets-static.nxdynlb" "GRANTED_STATIC=$work/granted-static.nxb" "WINDOWS=$work/windows.nxb" "GENERIC_LIBRARY=$work/generic-library.nxb" "GENERIC_MATH=$work/libs/demo/math.nxdynlb" "AGGREGATE_APP=$work/aggregate-host.nxb" "GRANTED_APP=$work/granted-app.nxb" "GRANTED_LIB=$work/granted-library.nxdynlb" 'AGGREGATE_CONTRACT=tests/fixtures/aggregate-host.rows' "EVENT_ARGUMENTS=$work/event-arguments.nxb" "TASK_CANCEL=$work/task-cancel-fixture.nxb" 'TASK_CANCEL_CONTRACT=tests/fixtures/task-cancel.rows'; do
    name=${item%%=*}; file=${item#*=}; printf 'const %s="%s";\n' "$name" "$(encode "$file")"
  done
  printf 'const EXPORTS=`\n'; "$cli" exports "$work/pure.nxb" | awk '{print $1, $2}'; "$cli" exports "$work/language.nxb" | awk '{print $1, $2}'; "$cli" exports "$work/stdlib-extended.nxb" | awk '{print $1, $2}'; "$cli" exports "$work/json-typed.nxb" | awk '{print $1, $2}'; "$cli" exports "$work/exports-app.nxb" | awk '{print $1, $2}'; "$cli" exports "$work/windows.nxb" | awk '{print $1, $2}'; printf '`;\n'
  # Append the trusted test renderer before the guest regression harness.
  cat tests/privacy_host.js
  cat tests/wasm_host.js
  printf '%s\n' '</script>'
} > "$report"
# Headless Chrome/Chromium on the user's own machine.
browser=${NEXA_BROWSER:-}
if [[ -z "$browser" ]]; then
  for candidate in '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' '/Applications/Chromium.app/Contents/MacOS/Chromium' chromium chromium-browser google-chrome; do
    if [[ -x "$candidate" ]]; then
      browser=$candidate
      break
    fi
    if command -v "$candidate" >/dev/null 2>&1; then
      browser=$(command -v "$candidate")
      break
    fi
  done
fi
if [[ -z "$browser" ]]; then
  printf 'WASM compiled, but a real browser test has NOT run. Open %s in a browser and check PASS, or set NEXA_BROWSER to a Chrome/Chromium executable.\n' "$report" >&2
  exit 2
fi

# Use an isolated browser profile and require an explicit PASS marker.
profile="$work/browser-profile"
if ! "$browser" --headless --disable-background-networking --no-first-run --user-data-dir="$profile" --virtual-time-budget=120000 --dump-dom "file://$report" > "$work/dom.html" 2> "$work/browser.log"; then
  cat "$work/browser.log" >&2; printf 'Browser test failed to launch: %s\n' "$report" >&2; exit 1
fi
if ! grep -Fq 'id="result" data-status="PASS"' "$work/dom.html"; then
  grep -F 'id="result"' "$work/dom.html" >&2 || true
  printf 'WASM test failed or did not finish: %s\n' "$report" >&2; exit 1
fi
printf 'Real browser WASM tests passed: %s\n' "$report"
