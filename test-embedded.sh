#!/usr/bin/env bash
# Build and test a synthetic catalog without modifying the distribution library tree.
# Requires Cargo, Python 3.11+, the WASM target and the SDK toolchain.
# --native-only skips the real WASM/SDK test explicitly. Test artifacts stay temporary.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
[[ $# -le 1 && ( $# -eq 0 || "$1" == --native-only ) ]] || { echo "Usage: $0 [--native-only]" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
./sync-abi.sh --check
if [[ $# -eq 0 ]]; then
    command -v node >/dev/null && command -v npm >/dev/null || { echo 'Node/npm required for embedded WASM/SDK tests' >&2; exit 1; }
    if [[ ! -x sdk/web/node_modules/.bin/tsc ]]; then
        npm ci --prefix sdk/web --include=dev || { echo 'Failed to install Web SDK dependencies (npm ci)' >&2; exit 1; }
    fi
fi
unset NEXA_BUNDLE_RS
cargo build --locked --offline --release -p nexa-compiler --bin nexac --target-dir target/bootstrap
bootstrap=target/bootstrap/release/nexac
if [[ -f "$bootstrap.exe" ]]; then bootstrap="$bootstrap.exe"; fi
fixtures=tests/fixtures/bundle
python3 tools/bundle.py --root "$fixtures" --cli "$bootstrap" --output "$work/catalog" --fingerprint ABI-FINGERPRINT
# Build a separate test executable; never publish this synthetic catalog as a distribution.
NEXA_BUNDLE_RS="$work/catalog/bundle.rs" cargo build --locked --offline --release -p nexa-compiler --bin nexac --target-dir "$work/target"
NEXA_BUNDLE_RS="$work/catalog/bundle.rs" cargo build --locked --offline --release -p nexa-vm --bin nxvm --target-dir "$work/target"
cli="$work/target/release/nexac"
vm="$work/target/release/nxvm"
if [[ -f "$cli.exe" ]]; then cli="$cli.exe"; vm="$vm.exe"; fi
"$cli" bundle-list | grep -q '^fixture/pure '
"$cli" bundle-list | grep -q '^fixture/host '
"$cli" compile --out "$work/pure.nxb" tests/fixtures/bundle-pure.nxsh
"$vm" console --entry Evaluate "$work/pure.nxb" </dev/null > "$work/pure-result.txt"
grep -Fxq '=> 42' "$work/pure-result.txt"
"$cli" link-check "$work/pure.nxb"
"$vm" ui-preview "$work/pure.nxb"
# The embedded library may call the host only where the runner grants it.
grant=(--grant 'fixture/host=demo::Double')
"$cli" compile --out "$work/host.nxb" tests/fixtures/bundle-host.nxsh
"$cli" link-check "${grant[@]}" "$work/host.nxb"
if "$cli" link-check "$work/host.nxb"; then
    echo 'Missing runtime grant accepted' >&2
    exit 1
fi
if "$vm" console --entry Evaluate "${grant[@]}" "$work/host.nxb" </dev/null; then
    echo 'Missing host implementation accepted' >&2
    exit 1
fi
printf 'quit\n' | "$vm" console --entry Evaluate --demo-host "${grant[@]}" "$work/host.nxb" > "$work/console.txt"
grep -Fq '=> 43' "$work/console.txt"
if "$cli" compile --library --module fixture/pure --out "$work/shadow.nxdynlb" "$fixtures/pure/src/Library.nxsh"; then
    echo 'Embedded module identity shadowed' >&2
    exit 1
fi
printf '%s\n' 'Native embedded library smoke tests passed.'
if [[ $# -eq 0 ]]; then
    # Build exactly the same synthetic bytecode/definition catalog into the guest.
    NEXA_BUNDLE_RS="$work/catalog/bundle.rs" cargo build --locked --offline --release -p nexa-wasm --lib --target wasm32-unknown-unknown --target-dir "$work/target"
    npm --prefix sdk/web run build
    pure_id=$("$cli" exports "$work/pure.nxb" | awk '$2 == "Evaluate" {print $1}')
    host_id=$("$cli" exports "$work/host.nxb" | awk '$2 == "Evaluate" {print $1}')
    node sdk/web/tests/embedded-real.mjs "$work/target/wasm32-unknown-unknown/release/nexavm.wasm" "$work/pure.nxb" "$work/host.nxb" "$pure_id" "$host_id"
    "$cli" compile --out "$work/counter.nxb" sdk/angular/example/Counter.nxsh
    "$cli" compile --out "$work/launch.nxb" tests/fixtures/launch.nxpp
    arguments_id=$("$cli" exports "$work/launch.nxb" | awk '$2 == "Arguments" {print $1}')
    names_id=$("$cli" exports "$work/launch.nxb" | awk '$2 == "Names" {print $1}')
    node sdk/web/tests/events-real.mjs "$work/target/wasm32-unknown-unknown/release/nexavm.wasm" "$work/counter.nxb" "$work/launch.nxb" "$arguments_id" "$names_id"
    "$cli" compile --library --module demo/base --out "$work/dynload-base.nxdynlb" tests/fixtures/dynload-base.nxpp
    "$cli" compile --library --module demo/math --lib "$work/dynload-base.nxdynlb" --out "$work/dynload-math.nxdynlb" tests/fixtures/dynload-math.nxpp
    "$cli" compile --out "$work/dynload.nxb" tests/fixtures/dynload.nxpp
    evaluate_id=$("$cli" exports "$work/dynload.nxb" | awk '$2 == "Evaluate" {print $1}')
    node sdk/web/tests/dynload-real.mjs "$work/target/wasm32-unknown-unknown/release/nexavm.wasm" "$work/dynload.nxb" "$work/dynload-math.nxdynlb" "$work/dynload-base.nxdynlb" "$evaluate_id"
else
    printf '%s\n' 'Real WASM/SDK smoke test skipped (--native-only).'
fi
