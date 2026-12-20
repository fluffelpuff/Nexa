#!/usr/bin/env bash
# Check the VM/SDK source pairing, compile TypeScript and package the Web SDK.
# Requires Node and npm; installs TypeScript if missing and writes to target/sdk.

set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"

# Reject mismatched VM and transport sources before producing an npm package.
./sync-abi.sh --check
command -v npm >/dev/null || { echo 'npm required to build the Web SDK' >&2; exit 1; }
mkdir -p target/sdk
(
    cd sdk/web
    if [[ ! -x node_modules/.bin/tsc ]]; then
        npm ci --include=dev || { echo 'Failed to install Web SDK dependencies (npm ci)' >&2; exit 1; }
    fi
    npm run build && npm pack --pack-destination "$PWD/../../target/sdk"
)

# Keep the source-pairing identifier alongside the distributable.
cp ABI-FINGERPRINT target/sdk/ABI-FINGERPRINT
version=$(node -p "JSON.parse(require('node:fs').readFileSync('sdk/web/package.json','utf8')).version")
printf 'Web SDK: target/sdk/nexa-web-%s.tgz\n' "$version"
