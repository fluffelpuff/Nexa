#!/usr/bin/env bash
# Build both native executables and the WASM VM from a shared catalog, then package the SDK.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
"${NEXA_PYTHON:-python3}" tools/build_distribution.py all "$@"
./build-sdk.sh
