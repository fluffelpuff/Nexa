#!/usr/bin/env bash
# Build the Angular package and its example, then click through the example in a headless browser.
# Downloads the locked Angular packages from npm. Requires Rust, Python 3.11+, Node.js, npm and
# Chrome/Chromium; NEXA_BROWSER overrides browser discovery. Not part of test.sh.

set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
./sync-abi.sh --check
./build-native.sh
# Builds nexavm.wasm and the Web SDK and stages both under target/angular/assets.
node tools/prepare-angular.mjs
cli=$PWD/target/release/nexac
if [[ -f "$cli.exe" ]]; then cli="$cli.exe"; fi

# Install and build in a copy, so that no node_modules appear in the source checkout.
work=$(mktemp -d)
work=$(cd -- "$work" && pwd -P)
trap 'rm -rf -- "$work"' EXIT
package=$work/sdk/angular
example=$package/example
mkdir -p "$work/sdk/web" "$example"
cp -R sdk/web/package.json sdk/web/dist "$work/sdk/web/"
(cd sdk/angular && cp -R package.json package-lock.json ng-package.json tsconfig.lib.json LICENSE src "$package/")
(cd sdk/angular/example && cp -R package.json package-lock.json angular.json tsconfig.json Counter.nxsh Linked.nxsh Math.nxsh Blocked.nxsh Launch.nxsh src "$example/")

export NG_CLI_ANALYTICS=false
(cd "$package" && npm ci --ignore-scripts --no-audit --no-fund && npm run build)
(cd "$example" && npm ci --ignore-scripts --no-audit --no-fund)
mkdir -p "$example/public"
# The program links a library; the folders follow its module path.
mkdir -p "$work/libs/demo"
"$cli" compile --library --module demo/math --out "$work/libs/demo/math.nxdynlb" "$example/Math.nxsh"
cp "$work/libs/demo/math.nxdynlb" "$example/public/math.nxdynlb"
"$cli" compile --lib "$work/libs/demo/math.nxdynlb" --out "$example/public/linked.nxb" "$example/Linked.nxsh"
# The same program with the library inside; the page loads one file.
"$cli" compile --static-library --module demo/math --out "$work/math.nxa" "$example/Math.nxsh"
"$cli" compile --static-lib "$work/math.nxa" --out "$example/public/static.nxb" "$example/Linked.nxsh"
"$cli" compile --out "$example/public/app.nxb" "$example/Counter.nxsh"
"$cli" compile --out "$example/public/blocked.nxb" "$example/Blocked.nxsh"
"$cli" compile --out "$example/public/launch.nxb" "$example/Launch.nxsh"
(cd "$example" && npm run build)
node sdk/angular/tests/run-example.mjs "$example/dist/browser"
# Angular checks more in development mode, which `ng serve` uses, than in a production build.
(cd "$example" && npm run build -- --optimization=false --output-path=dist-dev)
node sdk/angular/tests/run-example.mjs "$example/dist-dev/browser"
