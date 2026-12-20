#!/usr/bin/env bash
# Build separate native compiler and VM binaries from one verified library catalog.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
"${NEXA_PYTHON:-python3}" tools/build_distribution.py native "$@"
printf '%s\n' 'Native: target/release/nexac, target/release/nxvm and target/release/nxldd'
