#!/usr/bin/env bash
# Run SDK unit tests and, unless --sdk-only is supplied, packaged browser integration.
# Full mode requires Rust, Node, npm, Clang with a WASM linker (WASM_CC) and a supported browser.
# Installs into a temporary consumer.

set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
command -v node >/dev/null && command -v npm >/dev/null || { echo 'Node/npm required for SDK developer tests' >&2; exit 1; }

# Run the transport-only tests before requiring the native or browser toolchain.
./sync-abi.sh --check
(
    cd sdk/web
    if [[ ! -x node_modules/.bin/tsc ]]; then
        npm ci --include=dev || { echo 'Failed to install Web SDK dependencies (npm ci)' >&2; exit 1; }
    fi
    npm test
)
node --test tools/test_angular.mjs
if [[ "${1:-}" == --sdk-only ]]; then
  exit 0
fi
if [[ $# != 0 ]]; then
  echo 'Usage: test-sdk.sh [--sdk-only]' >&2
  exit 1
fi

# Build real guest artifacts for the full integration path.
./build-native.sh
./build-wasm.sh
cli=target/release/nexac
if [[ -f "$cli.exe" ]]; then cli="$cli.exe"; fi

# Keep generated fixtures and the installed SDK outside the source checkout.
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
"$cli" compile --out "$work/dashboard.nxb" examples/dashboard/Main.nxsh examples/dashboard/Counter.nxsh examples/ui.host.nxsh
cp target/wasm32-unknown-unknown/release/nexavm.wasm "$work/nexa.wasm"
"$cli" compile --out "$work/event-arguments.nxb" examples/event-arguments/Main.nxsh examples/ui.host.nxsh
"$cli" compile --out "$work/conditional-events.nxb" examples/conditional-events/Main.nxsh examples/ui.host.nxsh
"$cli" compile --out "$work/task-cancel.nxb" examples/task-cancel/Main.nxsh examples/task-cancel/host.nxsh
# Real NSI provider and compiler-generated fixtures for the packaged browser suite.
# Unlike transport-only tests, full integration must not silently skip a provider.
"${WASM_CC:-clang}" --target=wasm32 -DNSI_TEST_IMPORTS -O2 -ffreestanding -fno-builtin \
    -nostdlib -Wl,--no-entry -Wl,--export-memory -o "$work/nsi-provider.wasm" tests/fixtures/nsi_wasm_provider.c
"$cli" compile --library --module system_test --out "$work/nsi-lib.nxdynlb" tests/fixtures/wasm-nsi-lib.nxpp
"$cli" compile --lib "$work/nsi-lib.nxdynlb" --out "$work/nsi-app.nxb" tests/fixtures/wasm-nsi-app.nxpp
"$cli" compile --out "$work/nsi-assembly.nxb" tests/fixtures/wasm-nsi-assembly.nxasm
"$cli" compile --out "$work/nsi-ui.nxb" tests/fixtures/wasm-nsi-ui.nxsh examples/ui.host.nxsh
for name in nsi-app nsi-assembly; do
    "$cli" exports "$work/$name.nxb" > "$work/$name.exports"
done
./build-sdk.sh
version=$(node -p "JSON.parse(require('node:fs').readFileSync('sdk/web/package.json','utf8')).version")
mkdir -p "$work/consumer"

# Test the actual packed SDK as an offline consumer, not a direct source import.
npm install --prefix "$work/consumer" --offline --ignore-scripts --no-audit --no-fund "$PWD/target/sdk/nexa-web-$version.tgz"
(cd sdk/web && node tests/browser-run.mjs "$work" "$work/consumer/node_modules/@nexa/web")
