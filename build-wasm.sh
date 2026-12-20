#!/usr/bin/env bash
# Build the WebAssembly runtime and HTTP compression variants (requires Node.js).
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
"${NEXA_PYTHON:-python3}" tools/build_distribution.py wasm "$@"
printf '%s\n' 'WASM: target/wasm32-unknown-unknown/release/nexavm.wasm' 'WASM gzip: target/wasm32-unknown-unknown/release/nexavm.wasm.gz' 'WASM Brotli: target/wasm32-unknown-unknown/release/nexavm.wasm.br'
