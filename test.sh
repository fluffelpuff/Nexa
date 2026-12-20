#!/usr/bin/env bash
# Run native, real WASM browser and packaged Web SDK tests in sequence.
# Stops on failure; a success message requires all three suites to pass.

set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
./test-native.sh
./test-wasm.sh
./test-sdk.sh
printf '%s\n' 'Native, real browser WebAssembly and Web SDK tests passed.'
