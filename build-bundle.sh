#!/usr/bin/env bash
# Build an unbundled host compiler, then generate the trusted NXBC catalog.
# Requires Cargo and Python 3.11+; writes only beneath target/.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
command -v python3 >/dev/null || { echo 'Python 3.11+ required for library discovery' >&2; exit 1; }
python3 -c 'import tomllib'
# Refresh the source pairing after a library directory is added or removed.
./sync-abi.sh --write
# A distinct target directory prevents the bootstrap compiler from depending on its own output.
unset NEXA_BUNDLE_RS
cargo build --locked --offline --release -p nexa-compiler --bin nexac --target-dir target/bootstrap
cli=target/bootstrap/release/nexac
if [[ -f "$cli.exe" ]]; then cli="$cli.exe"; fi
python3 tools/bundle.py --root stdlib --cli "$cli" --output target/embedded --fingerprint ABI-FINGERPRINT
