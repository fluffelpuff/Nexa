#!/usr/bin/env bash
# Portable source fingerprint entry point for existing shell workflows.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
exec "${NEXA_PYTHON:-python3}" tools/sync_abi.py "$@"
